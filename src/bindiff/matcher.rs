//! Staged, deterministic matching of the functions of two builds.
//!
//! Stages: observed names, identical code, then structure to a bounded
//! fixed point. Every collection is walked by ordinal or address, scores
//! are integers in thousandths, and a tie never decides a match: tied
//! candidates are reported as ambiguous groups instead.

use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

use crate::function_index::{FunctionIndex, NameKind, evidence};
use crate::image::SlotLookup;

use super::features::{
    FOLLOWED, Features, Hash, INSIDE, Limits, Place, RefKind, Reference, TLS_UNKNOWN,
    entire_object, flag, indirect_slot, indirect_target, is_thread_local, near_object,
    sequence_hash,
};

mod twins;

/// Lowest structural score a match needs.
pub(crate) const MIN_SCORE: u32 = 450;
/// How far a runner-up must trail the best candidate on both sides.
pub(crate) const MARGIN: u32 = 50;
const MAX_ROUNDS: u32 = 64;
const MAX_SCORES: u64 = 20_000_000;
const MIN_EXACT_TOKENS: u32 = 3;
/// Largest lists multiplied into candidate pairs.
const MAX_NEIGHBOUR_LIST: usize = 32;
const MAX_BUCKET: usize = 16;
/// Members of an ambiguous group that are stored.
pub(crate) const MAX_GROUP_MEMBERS: usize = 64;

pub(crate) mod basis {
    pub const NAME: u8 = 0;
    pub const IMPORT_THUNK: u8 = 1;
    pub const EXACT_CODE: u8 = 2;
    pub const STRUCTURE: u8 = 3;
    /// The same slot of the virtual tables of one class.
    pub const VTABLE_SLOT: u8 = 4;
    /// Stubs of indirect functions whose resolvers are paired.
    pub const IFUNC_RESOLVER: u8 = 5;

    pub fn name(basis: u8) -> &'static str {
        match basis {
            NAME => "name",
            IMPORT_THUNK => "import_thunk",
            EXACT_CODE => "exact_code",
            VTABLE_SLOT => "vtable_slot",
            IFUNC_RESOLVER => "ifunc_resolver",
            _ => "structure",
        }
    }
}

/// Which candidate sources proposed a structural match.
pub(crate) mod source {
    pub const CALLEE: u8 = 1;
    pub const CALLER: u8 = 2;
    pub const GAP: u8 = 4;
    pub const SIGNATURE: u8 = 8;
    /// The pair holds the same slot of the one virtual table of one class
    /// in each build (see `confirm_vtable_slots`): evidence from data.
    pub const SLOT: u8 = 16;

    pub fn names(bits: u8) -> Vec<&'static str> {
        [
            (CALLEE, "callee_of_matched_pair"),
            (CALLER, "caller_of_matched_pair"),
            (GAP, "address_gap_between_matches"),
            (SIGNATURE, "equal_signature"),
            (SLOT, "same_slot_of_class"),
        ]
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, name)| *name)
        .collect()
    }
}

/// Which references of a `same_code` pair are not proven to correspond.
pub(crate) mod unproven {
    pub const CALLS: u8 = 1;
    pub const DATA: u8 = 2;
    /// A part of the function's own code whose extent is not proven: no
    /// table gives its end, or the decode did not read all of it.
    pub const EXTENT: u8 = 4;
    /// Where an exception goes from the function's calls: a table that is
    /// not read, or one that says the same of the calls and not of the
    /// instructions between them.
    pub const EXCEPTIONS: u8 = 8;
    /// Both name the same read-only text up to its NUL, and nothing says
    /// that the object the text is in starts there and ends there (a literal
    /// may hold a NUL and go on, a record may hold a number before its
    /// text). All else of the data is proven.
    pub const TEXT_END: u8 = 16;

    pub fn names(bits: u8) -> Vec<&'static str> {
        [
            (CALLS, "calls"),
            (DATA, "data"),
            (EXTENT, "part_extent"),
            (EXCEPTIONS, "exception_table"),
            (TEXT_END, "text_end"),
        ]
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, name)| *name)
        .collect()
    }
}

/// What differs in a changed pair.
pub(crate) mod change {
    pub const INSTRUCTIONS: u16 = 1;
    pub const CALL_TARGETS: u16 = 2;
    pub const STRINGS: u16 = 4;
    pub const CONSTANTS: u16 = 8;
    pub const SIZE: u16 = 16;
    /// The same instructions in the same order, with other registers,
    /// immediates, displacements or branch targets.
    pub const OPERANDS: u16 = 32;
    /// Data references other than strings: a function or import taken as
    /// data, another place, or read-only data that holds something else.
    pub const DATA: u16 = 64;
    /// A part of the function's own code (a cold block, a split-off
    /// part) differs.
    pub const PART: u16 = 128;
    /// Only how a name of the C++ runtime's is bound differs, and nothing
    /// else in the pair: one build imports it and the other has the
    /// runtime's own definition in the image (see [`super::Rebound`]).
    pub const RUNTIME_IMPORT: u16 = 256;
    /// The same where both images define it, and a slot of one is bound to
    /// it by its name (another module may take its place) and that of the
    /// other directly.
    pub const RUNTIME_BY_NAME: u16 = 512;
    /// A pair with one of these bits has no other.
    pub const RUNTIME: u16 = RUNTIME_IMPORT | RUNTIME_BY_NAME;

    /// Where an exception goes that one of the function's calls throws: the
    /// types its handlers take, their code, the cleanups before it, or
    /// whether it leaves the function at all (see [`super::exceptions`]).
    pub const EXCEPTION_TABLE: u16 = 1024;

    /// As [`RUNTIME_IMPORT`], of a name that is not proven to be the
    /// runtime's: nothing says that the definition the other build has does
    /// what the import does.
    pub const SYMBOL_IMPORT: u16 = 2048;
    /// As [`RUNTIME_BY_NAME`], of a function that is not proven to be the
    /// runtime's. Its own row says whether it changed.
    pub const SYMBOL_BY_NAME: u16 = 4096;
    /// A pair with one of these bits keeps its other kinds: they say what
    /// the binding changes, and nothing else does.
    pub const SYMBOL: u16 = SYMBOL_IMPORT | SYMBOL_BY_NAME;

    pub fn names(bits: u16) -> Vec<&'static str> {
        [
            (INSTRUCTIONS, "instructions"),
            (PART, "cold_part"),
            (OPERANDS, "operands"),
            (CALL_TARGETS, "call_targets"),
            (STRINGS, "strings"),
            (DATA, "data"),
            (CONSTANTS, "constants"),
            (EXCEPTION_TABLE, "exception_table"),
            (SIZE, "size"),
            (RUNTIME, "runtime_binding"),
        ]
        .iter()
        .filter(|(bit, _)| bits & bit != 0)
        .map(|(_, name)| *name)
        .collect()
    }

    /// What each bit of [`RUNTIME`] and [`SYMBOL`] says, as the rows and
    /// counts name it.
    const REASONS: [(u16, &str); 2] = [
        (
            RUNTIME_IMPORT | SYMBOL_IMPORT,
            "import_against_own_definition",
        ),
        (
            RUNTIME_BY_NAME | SYMBOL_BY_NAME,
            "bound_by_name_against_bound_directly",
        ),
    ];

    /// How the names are bound that differ in nothing else.
    pub fn binding_reasons(bits: u16) -> Vec<&'static str> {
        REASONS
            .iter()
            .filter(|(bit, _)| bits & bit != 0)
            .map(|(_, name)| *name)
            .collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Pair {
    pub old: u32,
    pub new: u32,
    pub basis: u8,
    pub confidence: u16,
    /// Thousandths; 1000 for identical code and references.
    pub similarity: u16,
    pub identical: bool,
    /// The same code, but some reference names something the mapping of
    /// the builds does not place (see [`UNPROVEN`]).
    pub same_code: bool,
    /// For a `same_code` pair: which references are unproven (see
    /// [`unproven`]). For a changed one: the same, where it would be the
    /// same code but for a runtime binding ([`change::RUNTIME`]).
    pub unproven: u8,
    pub changes: u16,
    /// Candidate sources of a structural match.
    pub sources: u8,
    /// A pair of parts of paired functions' code (see [`Side::part_of`]):
    /// what differs in it is the owner pair's `cold_part`, so the lists
    /// show the owner alone.
    pub part: bool,
    /// The function's code jumps or calls into the middle of another
    /// function whose pair differs (see [`Side::within`]; bytes no decoding
    /// reaches read that way too): the pair is not proven the same, though
    /// its own code and parts are (`may_enter_changed_part`).
    pub enters_changed: bool,
    /// For a changed pair: another function of the same instructions may as
    /// well be the partner of one of the two (see [`twins`]), so a call to
    /// the pair is not proven to go to the same function.
    pub open: bool,
    /// The assumptions the pair is identical or the same code on, as the
    /// key qualifiers that carry them ([`ASSUMED`], [`TERMINATED`]); zero
    /// for none.
    pub assumes: u8,
}

impl Pair {
    /// Two parts of paired owners to compare, whatever the matching made of
    /// them.
    fn of_parts(old: u32, new: u32) -> Self {
        Self {
            old,
            new,
            basis: basis::STRUCTURE,
            confidence: 0,
            similarity: 0,
            identical: false,
            same_code: false,
            unproven: 0,
            changes: 0,
            sources: 0,
            part: true,
            enters_changed: false,
            open: false,
            assumes: 0,
        }
    }

    /// Whether nothing differs but how names of the C++ runtime are bound.
    pub fn is_runtime_binding(&self) -> bool {
        self.changes & change::RUNTIME != 0
    }

    /// Whether nothing differs but how names are bound, some of them not
    /// proven to be the runtime's.
    pub fn is_symbol_binding(&self) -> bool {
        self.changes & change::SYMBOL != 0 && self.unproven == 0
    }

    fn is_binding(&self) -> bool {
        self.changes & (change::RUNTIME | change::SYMBOL) != 0
    }

    /// What differs in a changed pair, as its row names it.
    pub fn kinds(&self) -> Vec<&'static str> {
        let mut kinds = change::names(self.changes);
        if self.is_symbol_binding() {
            kinds.push("symbol_binding");
        }
        kinds.extend(self.binding_unproven());
        kinds
    }

    /// Where a changed pair stands in the list: first what may be a change
    /// of the source, then what the build alone explains (another binding
    /// of a name), the least proven and the least known name first.
    pub fn rank(&self) -> u8 {
        if self.is_runtime_binding() {
            3
        } else if self.is_symbol_binding() {
            1
        } else {
            match self.binding_unproven() {
                None => 0,
                Some(_) if self.changes & change::SYMBOL != 0 => 1,
                Some(_) => 2,
            }
        }
    }

    /// The kind of a changed pair of which nothing is seen to differ but
    /// how names are bound, something of it being unproven
    /// (`unproven`): the other kinds say what the binding changes.
    pub fn binding_unproven(&self) -> Option<&'static str> {
        if self.identical || self.same_code || self.unproven == 0 {
            None
        } else if self.changes & change::SYMBOL != 0 {
            Some("symbol_binding_unproven")
        } else {
            Some("runtime_binding_unproven")
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct Outcome {
    pub pairs: Vec<Pair>,
    /// Old ordinals with no counterpart and no tie.
    pub removed: Vec<u32>,
    /// New ordinals with no counterpart and no tie.
    pub added: Vec<u32>,
    /// Old and new ordinals of each group of tied candidates.
    pub groups: Vec<(Vec<u32>, Vec<u32>)>,
    pub rounds: u32,
    pub scores: u64,
    pub work_bound_reached: bool,
}

/// What a reference names, independent of where either build put it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(crate) enum Identity {
    /// A function of the same build, by ordinal.
    Function(u32),
    /// What the function of this ordinal, the resolver of an indirect
    /// function, returns.
    Indirect(u32),
    /// An import, by the hash of its name.
    Import(u64),
    /// A function or object of the C++ runtime's that one build imports and
    /// the other defines, by the hash of its name, where that is no
    /// difference (see [`Rebound`]).
    Runtime(u64),
    /// A string, by the hash of its content.
    String(u64),
    /// A slot or data address that names nothing else.
    Other,
}

/// The thunk key of a lazy PLT entry whose import is not proven.
const UNBOUND_THUNK: u64 = u64::MAX;

/// The resolver of an indirect function's stub whose slot's resolver
/// starts no function: the stub pairs with nothing.
const NO_RESOLVER: u32 = u32::MAX;

/// What tells thunks of one import apart (see [`Side::thunk_class`]):
/// their code's hash and length, and whether the import tables name them.
type ThunkClass = (u64, u64, bool);

pub(crate) fn name_hash(text: &str) -> u64 {
    let mut hash = Hash::new(b'N');
    hash.bytes(text.as_bytes());
    hash.finish()
}

/// A data reference as the hash of the name of the place it lands in and
/// the offset into that place (see [`Resolver::data_name_key`]).
fn data_place_key(name: u64, offset: u64) -> u64 {
    let mut hash = Hash::new(b'D');
    hash.u64(name);
    hash.u64(offset);
    hash.finish()
}

/// What a lazy PLT entry stands for when its slot binds a function the
/// image defines itself: that function, by name and version. Its own tag,
/// apart from every other key, and each field with its length, so that
/// no two (name, version) pairs read the same.
fn defined_function_key(name: &str, version: &str) -> u64 {
    let mut hash = Hash::new(b'E');
    for field in [name, version] {
        hash.u64(field.len() as u64);
        hash.bytes(field.as_bytes());
    }
    hash.finish()
}

/// Which bindings of the C++ runtime's names a comparison takes for no
/// difference, each proven (see [`super::runtime`]): it says whether a pair
/// differs in anything else (see [`bindings`]).
#[derive(Debug, Clone, Default)]
struct Rebound<'a> {
    /// The names one build imports and the other defines.
    imported: HashSet<&'a str>,
    /// The names both define: bound by name in one, directly in the other.
    defined: HashSet<&'a str>,
    /// What this build defines of `imported`, by address.
    own: HashMap<u64, &'a str>,
}

/// What the instructions of each function of a build hash to (see
/// [`code_hash`]), by ordinal.
#[derive(Clone)]
struct Codes {
    hashes: Vec<u64>,
    counts: HashMap<u64, u32>,
}

impl Codes {
    /// Whether another function has the same instructions.
    fn is_twin(&self, ordinal: u32) -> bool {
        self.counts[&self.hashes[ordinal as usize]] > 1
    }
}

/// What the references of one build name.
#[derive(Clone)]
pub(crate) struct Resolver<'a> {
    pub features: &'a Features,
    pub index: &'a FunctionIndex,
    /// Per place of the features, whether a running program may write it, or
    /// what a pointer in it leads to.
    leads_to_writable: Vec<bool>,
    /// The texts all the same in both builds between two bounds (see
    /// [`Self::is_closed_text`]).
    closed_texts: HashSet<u64>,
    /// Import names by slot address.
    pub imports_at: HashMap<u64, &'a str>,
    /// The library the import table names for an import slot.
    import_libraries: HashMap<u64, &'a str>,
    /// The version an ELF import slot's entry asks for, by slot, where
    /// some entry of that name in each build asks for a version (see
    /// [`Self::import_hash`]).
    import_versions: HashMap<u64, &'a str>,
    /// The ELF import slots whose name the other build imports too, but by
    /// no entry looked up as the slot's is (see [`looked_up_alike`]).
    unproven_imports: HashSet<u64>,
    /// The variables of other modules the loader copies into the image, by
    /// address, where the other build has a copy of the name too and one of
    /// the two asks for a version (see [`Self::copied_import`]).
    copied_imports: BTreeMap<u64, CopiedImport<'a>>,
    /// Whether the other build copies one of them at another version, or
    /// at none (see [`Self::may_name_a_copy`]).
    copies_differ: bool,
    /// The symbol a slot binds that the image defines itself, by slot (see
    /// [`Self::defined_key`]).
    defined_slots: HashMap<u64, Defined<'a>>,
    /// The same symbols by the address they stand for, where one symbol
    /// alone has slots that bind it: what a read of such a slot reads
    /// (see [`Reference::through`]).
    defined_reads: HashMap<u64, Option<Defined<'a>>>,
    /// The address of the image's own that a GOT slot a call goes through
    /// holds, by slot: a symbol's (see [`Self::defined_slots`]), or one
    /// the loader fills in without a name.
    slot_holds: HashMap<u64, u64>,
    /// Data names the tables give, as (address, name hash, name), by
    /// address.
    data_names: Vec<(u64, u64, &'a str)>,
    /// The resolver whose result fills an indirect function's slot, by
    /// slot (an `IRELATIVE` relocation, or a slot bound to an indirect
    /// function the image defines).
    irelative: HashMap<u64, u64>,
    /// Per slot of `irelative` that no relocation binds by a symbol's name:
    /// which run of its resolver fills it (see [`Self::same_run`]).
    runs: HashMap<u64, ResolverRun>,
    /// The addresses of the places whose pointers lead to indirect
    /// functions, through data to the end.
    leads_to_indirect: HashSet<u64>,
    /// See [`Self::codes`].
    codes: OnceCell<Codes>,
    /// How far data is compared.
    limits: Limits,
    /// Per pointer of `features`: what it names (see [`Self::named`]), once
    /// asked. Every place that holds a pointer shares it.
    named: Vec<Cell<u32>>,
    /// How many more pointers [`same_graph`] and [`Self::run_key`] may read,
    /// over every body they compare (see [`Limits::graphs`]).
    unread: Cell<usize>,
    /// Whether a limit ended one of those comparisons: a body that calls
    /// what it compared may be unproven for that alone.
    limited: Cell<bool>,
    /// The names symbols give indirect functions of this build, at their
    /// resolvers' addresses, that the other build gives none (see
    /// [`Self::function_name`]).
    indirect_names: HashSet<(u64, &'a str)>,
    /// The first other name the tables give a function `indirect_names` has
    /// a name of, by its address.
    other_names: HashMap<u64, &'a str>,
    /// The hashes of data names the tables of either build give to more
    /// than one place (static data of one name in two units): such a name
    /// tells none of its places from another, so it keys none of them.
    shared_data_names: HashSet<u64>,
    /// Where the objects data symbols size end, by address: known in
    /// the pair view and while pairs are made (see [`Tied::objects`]).
    object_ends: HashMap<u64, u64>,
    /// `None` but where [`bindings`] compares.
    rebound: Option<Rebound<'a>>,
}

/// Which run of an indirect function's resolver fills a slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ResolverRun {
    /// How many runs of the resolver come before it, and how many there
    /// are.
    before: u32,
    runs: u32,
}

/// See [`Resolver::runs`].
fn resolver_runs(features: &Features) -> HashMap<u64, ResolverRun> {
    let header = &features.header;
    let named: HashSet<u64> = header.defined_slots.iter().map(|slot| slot.0).collect();
    let mut counts: HashMap<u64, u32> = HashMap::new();
    let before: Vec<u32> = header
        .irelative
        .iter()
        .map(|(_, resolver)| {
            let count = counts.entry(*resolver).or_default();
            *count += 1;
            *count - 1
        })
        .collect();
    header
        .irelative
        .iter()
        .zip(before)
        .filter(|((slot, _), _)| !named.contains(slot))
        .map(|((slot, resolver), before)| {
            let runs = counts[resolver];
            (*slot, ResolverRun { before, runs })
        })
        .collect()
}

/// The data names the tables of one build give, as (address, name hash,
/// name), by address, one per address.
fn data_name_rows<'a>(
    features: &'a Features,
    index: &'a FunctionIndex,
) -> Vec<(u64, u64, &'a str)> {
    let mut data_names = Vec::new();
    for ordinal in 0..index.name_count() {
        let name = index.name(ordinal);
        if name.kind == NameKind::Data && name.inferred_from.is_none() && !name.name.is_empty() {
            data_names.push((name.address, name_hash(name.name), name.name));
        }
    }
    // Thread-local variables, where the decoder places them.
    for (address, name) in &features.header.tls_names {
        data_names.push((*address, name_hash(name), name.as_str()));
    }
    data_names.sort_unstable();
    data_names.dedup_by_key(|row| row.0);
    data_names
}

/// The hashes of the names `rows` gives to more than one place.
fn shared_names(rows: &[(u64, u64, &str)], shared: &mut HashSet<u64>) {
    let mut seen = HashSet::new();
    for (_, name, _) in rows {
        if !seen.insert(*name) {
            shared.insert(*name);
        }
    }
}

/// Of each name some entries of a build import, whether one asks for it at
/// no version, and whether one asks for it at a version.
fn import_presence<'n>(
    entries: impl Iterator<Item = (&'n String, &'n String)>,
) -> HashMap<&'n str, (bool, bool)> {
    let mut names: HashMap<&str, (bool, bool)> = HashMap::new();
    for (name, version) in entries {
        let presence = names.entry(name.as_str()).or_default();
        presence.0 |= version.is_empty();
        presence.1 |= !version.is_empty();
    }
    names
}

/// Whether the other build, whose entries of a name are `other` (see
/// [`import_presence`]), has one looked up as an entry at `version` (empty
/// for none) is. An entry with no version binds to the version the library
/// makes the default, or to the symbol of a library with no versions, and
/// the image does not say which; one at a version binds to that version.
/// So one against the other is neither proven the same nor another.
fn looked_up_alike(version: &str, other: (bool, bool)) -> bool {
    if version.is_empty() { other.0 } else { other.1 }
}

/// A symbol of the image's own that slots bind (see
/// [`Resolver::defined_key`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Defined<'a> {
    name: &'a str,
    /// As the slot's relocation gives it, empty for none; empty too where
    /// the reference is not proven (see `proven`).
    version: &'a str,
    /// Whether the other build binds slots to a symbol of its own of the
    /// name at a version where this one has a version, and at none where
    /// this one has none, in the same way (see [`SlotLookup`]), or imports
    /// the name: then the two references are looked up alike, and the keys
    /// say whether they bind the same.
    proven: bool,
}

/// A variable of another module the loader copies into an executable (see
/// [`Resolver::copied_import`]).
#[derive(Debug, Clone, Copy)]
struct CopiedImport<'a> {
    size: u64,
    name: &'a str,
    /// As the entry asks for it, empty for none.
    version: &'a str,
    /// Whether the other build has an entry of the name looked up as this
    /// one is (see [`looked_up_alike`]).
    proven: bool,
    /// Whether the other build has an entry of the name at this version,
    /// and, where either build copies the name at two versions, at this
    /// address: `x@V1` and `x@V2` may have changed places.
    same_version: bool,
}

/// Of the names of the symbols of its own a build binds slots to, whether
/// some slot binds the name at a version, and how the loader looks it up
/// (as a unique symbol where some slot's is one).
fn defined_names(features: &Features) -> HashMap<&str, (bool, SlotLookup)> {
    let mut names = HashMap::new();
    for (_, name, version, _, lookup) in &features.header.defined_slots {
        let known = names.entry(name.as_str()).or_insert((false, *lookup));
        known.0 |= !version.is_empty();
        known.1 = known.1.max(*lookup);
    }
    names
}

/// The variables of other modules the loader copies into a build, by
/// address, that compare by the versions their entries ask for (see
/// [`Resolver::copied_import`]).
fn copied_imports<'a>(features: &'a Features, other: &Features) -> BTreeMap<u64, CopiedImport<'a>> {
    let own = import_presence(
        features
            .header
            .copied_imports
            .iter()
            .map(|row| (&row.2, &row.3)),
    );
    let theirs = import_presence(
        other
            .header
            .copied_imports
            .iter()
            .map(|row| (&row.2, &row.3)),
    );
    let other_entries: HashSet<(&str, &str)> = other
        .header
        .copied_imports
        .iter()
        .map(|row| (row.2.as_str(), row.3.as_str()))
        .collect();
    let several = |features: &Features, name: &str| {
        let mut entries = features.header.copied_imports.iter();
        let first = entries.find(|row| row.2 == name);
        first.is_some_and(|first| entries.any(|row| row.2 == name && row.3 != first.3))
    };
    let moved = |address: u64, name: &str, version: &str| {
        !other
            .header
            .copied_imports
            .iter()
            .any(|row| row.0 == address && row.2 == name && row.3 == version)
    };
    let mut places = BTreeMap::new();
    for (address, size, name, version) in &features.header.copied_imports {
        let name = name.as_str();
        let Some(theirs) = theirs.get(name) else {
            continue;
        };
        if !own.get(name).is_some_and(|own| own.1) && !theirs.1 {
            continue;
        }
        places.entry(*address).or_insert(CopiedImport {
            size: *size,
            name,
            version,
            proven: looked_up_alike(version, *theirs),
            same_version: other_entries.contains(&(name, version.as_str()))
                && !(moved(*address, name, version)
                    && (several(features, name) || several(other, name))),
        });
    }
    places
}

/// Whether a data reference takes an address, to compare it, to pass it or
/// to add a register to it, rather than read what lies there.
fn takes_address(reference: &Reference) -> bool {
    reference.kind == RefKind::Data
        && !reference.through
        && !is_thread_local(reference.target)
        && (reference.width == 0 || reference.indexed || reference.view != 0)
}

/// Give the references of a pair's two functions that may name one variable
/// at a version in one build only (see [`Resolver::one_copy`]) one key,
/// unproven, where what lies at the two addresses keys apart.
pub(crate) fn align_copies(
    (old, old_references, old_keys): (&Resolver<'_>, &[Reference], &mut [(u8, u64)]),
    (new, new_references, new_keys): (&Resolver<'_>, &[Reference], &mut [(u8, u64)]),
) {
    if !old.copies_differ || old_references.len() != new_references.len() {
        return;
    }
    let keys = old_keys.iter_mut().zip(new_keys);
    for ((left, right), (old_key, new_key)) in old_references.iter().zip(new_references).zip(keys) {
        if left.instruction == right.instruction
            && takes_address(left)
            && takes_address(right)
            && *old_key != *new_key
            && old.one_copy(new, left.target, right.target, true)
        {
            *old_key = (6 | UNPROVEN, 0);
            *new_key = *old_key;
        }
    }
}

/// What a pointer in data names, as far as every reader of it is told the
/// same.
#[derive(Clone, Copy)]
enum Named {
    Function(u32),
    /// Data, by its place in the table.
    Place(u32),
    /// Anything else (see [`KeyContext::pointee`]).
    Other,
}

impl Named {
    /// How [`Resolver::named`] keeps them: the ordinal of a function, or
    /// this and more for a place.
    const PLACE: u32 = 1 << 31;
    const OTHER: u32 = u32::MAX - 1;
    const UNKNOWN: u32 = u32::MAX;
}

/// Per place, whether it is writable or a pointer in it leads to one that is.
fn places_that_lead_to_writable(features: &Features) -> Vec<bool> {
    // A descriptor of MSVC's lies in writable data for what the runtime keeps
    // in it; it is the class' name, whole though no symbol sizes it.
    let is_type_descriptor = |place: &Place| {
        place.whole
            && place.width == 0
            && place.view == 0
            && place.pointer_count == 1
            && !place.sized
            && !place.text
    };
    let mut found: Vec<bool> = features
        .places
        .iter()
        .map(|place| place.writable && !is_type_descriptor(place))
        .collect();
    let mut open: Vec<u32> = Vec::new();
    // Who holds a pointer to each place that is not writable itself.
    let mut holders: Vec<(u32, u32)> = Vec::new();
    for (at, place) in features.places.iter().enumerate() {
        if place.writable {
            continue;
        }
        for pointer in features.pointers_of(place) {
            if let Some(pointee) = features.pointed_index(*pointer) {
                if found[pointee] {
                    if !found[at] {
                        found[at] = true;
                        open.push(at as u32);
                    }
                } else {
                    holders.push((pointee as u32, at as u32));
                }
            }
        }
    }
    holders.sort_unstable();
    holders.dedup();
    while let Some(at) = open.pop() {
        let first = holders.partition_point(|row| row.0 < at);
        for (_, holder) in holders[first..].iter().take_while(|row| row.0 == at) {
            if !std::mem::replace(&mut found[*holder as usize], true) {
                open.push(*holder);
            }
        }
    }
    found
}

/// By the key of each read-only text a pointer of the source leads to, what
/// the image holds around it (see `Place::open`): zero
/// where two copies of the text lie in something else, and where
/// another copy is whole. (A copy of which that is not known is unproven
/// itself.)
fn texts_followed(features: &Features) -> HashMap<u64, u64> {
    let mut texts = HashMap::new();
    for place in &features.places {
        let follows = match place {
            place if !place.text || place.writable => continue,
            place if place.whole => 0,
            place if place.view == FOLLOWED && place.open != 0 => place.open,
            _ => continue,
        };
        texts
            .entry(place.content)
            .and_modify(|known| {
                if *known != follows {
                    *known = 0;
                }
            })
            .or_insert(follows);
    }
    for (_, text) in &features.strings {
        if let Some(follows) = texts.get_mut(text) {
            *follows = 0;
        }
    }
    texts
}

/// Furthest a reference may lie past a data name and still be read as an
/// offset into it, or past a mapped place to be placed by it.
const MAX_DATA_SPAN: u64 = 64 * 1024;

impl<'a> Resolver<'a> {
    /// Whether a reference is to data that may be written, or leads to some
    /// (see [`WRITABLE`]).
    fn reaches_writable(&self, reference: &Reference) -> bool {
        reference.kind == RefKind::Data
            && self
                .features
                .place_index(reference.target, reference.access())
                .is_some_and(|at| self.leads_to_writable[at])
    }

    /// Whether all that a reference to text leaves unproven is where the
    /// object that holds it ends (see [`unproven::TEXT_END`]).
    fn is_open_text(&self, reference: &Reference) -> bool {
        reference.kind == RefKind::Data
            && !reference.through
            && !self.own_unproven(reference.kind, reference.target)
            && self
                .features
                .place_at(reference.target, reference.access())
                .is_some_and(|place| place.text && !place.short && !place.writable && !place.whole)
    }

    /// Whether text whose bounds no object's extent shows is all the same in
    /// both builds, whatever object it is in: everything from the bound
    /// before it to the next is.
    fn is_closed_text(&self, place: &Place) -> bool {
        place.view == FOLLOWED && place.open != 0 && self.closed_texts.contains(&place.content)
    }

    /// `other` and `other_index` are the build this one is compared
    /// with: see [`Self::import_hash`] and [`Self::data_name_key`].
    pub fn new(
        features: &'a Features,
        index: &'a FunctionIndex,
        other: &Features,
        other_index: &FunctionIndex,
    ) -> Self {
        let copied_imports = copied_imports(features, other);
        // A reference through a slot bound to a symbol of the image's own
        // is proven alike only where the other build's is looked up alike:
        // through a slot bound to its own symbol of the name, both at a
        // version or both at none (an unversioned reference and a
        // versioned one bind apart under a module that defines the name
        // at versions), and both in the same way (a unique symbol, one
        // that is not, and a unique one of a `DT_SYMBOLIC` image are three:
        // see `SlotLookup`); or to an import of the name. Bound to its own
        // definition (a `RELATIVE` slot) the other build's reference cannot
        // be interposed, and this one can: unproven. (A direct call in
        // place of one through the PLT goes to the function and not to its
        // stub: another callee, whatever is proven here.)
        let (own, other_own) = (defined_names(features), defined_names(other));
        let other_imports: HashSet<&str> = (0..other_index.name_count())
            .map(|ordinal| other_index.name(ordinal))
            .filter(|name| name.kind == NameKind::Import)
            .map(|name| name.name)
            .collect();
        let other_presence = import_presence(
            other
                .header
                .import_versions
                .iter()
                .map(|(_, name, version)| (name, version)),
        );
        let mut import_versions = HashMap::new();
        let mut unproven_imports = HashSet::new();
        for (slot, name, version) in &features.header.import_versions {
            let theirs = match other_presence.get(name.as_str()) {
                Some(presence) => *presence,
                // An import whose entries were not read: nothing says how
                // they are looked up.
                None if other_imports.contains(name.as_str()) => (false, false),
                None => continue,
            };
            if !looked_up_alike(version, theirs) {
                unproven_imports.insert(*slot);
            } else if !version.is_empty() {
                import_versions.insert(*slot, version.as_str());
            }
        }
        let mut slot_holds: HashMap<u64, u64> =
            features.header.called_slots.iter().copied().collect();
        let irelative: HashMap<u64, u64> = features.header.irelative.iter().copied().collect();
        let mut defined_slots = HashMap::new();
        let mut defined_reads: HashMap<u64, Option<Defined>> = HashMap::new();
        for (slot, name, version, address, _) in &features.header.defined_slots {
            slot_holds.insert(*slot, *address);
            let name = name.as_str();
            let proven = match other_own.get(name) {
                Some(looked_up) => own.get(name) == Some(looked_up),
                None => other_imports.contains(name),
            };
            let version = if proven { version.as_str() } else { "" };
            let defined = Defined {
                name,
                version,
                proven,
            };
            defined_slots.entry(*slot).or_insert(defined);
            let read = if irelative.contains_key(slot) {
                indirect_target(*slot)
            } else {
                *address
            };
            defined_reads
                .entry(read)
                .and_modify(|known| {
                    if *known != Some(defined) {
                        *known = None;
                    }
                })
                .or_insert(Some(defined));
        }
        let mut imports_at = HashMap::new();
        let mut import_libraries = HashMap::new();
        for ordinal in 0..index.name_count() {
            let name = index.name(ordinal);
            if name.kind == NameKind::Import
                && !name.name.is_empty()
                && let std::collections::hash_map::Entry::Vacant(slot) =
                    imports_at.entry(name.address)
            {
                slot.insert(name.name);
                if let Some(library) = name.detail {
                    import_libraries.insert(name.address, library);
                }
            }
        }
        let other_indirect: HashSet<&str> = other
            .header
            .indirect_functions
            .iter()
            .map(|(_, name)| name.as_str())
            .collect();
        let indirect_names: HashSet<(u64, &str)> = features
            .header
            .indirect_functions
            .iter()
            .map(|(address, name)| (*address, name.as_str()))
            .filter(|(_, name)| !other_indirect.contains(name))
            .collect();
        let resolvers: HashSet<u64> = indirect_names.iter().map(|row| row.0).collect();
        let mut other_names: HashMap<u64, &str> = HashMap::new();
        if !resolvers.is_empty() {
            for ordinal in 0..index.name_count() {
                let name = index.name(ordinal);
                if name.kind == NameKind::Function
                    && name.inferred_from.is_none()
                    && !name.name.is_empty()
                    && resolvers.contains(&name.address)
                    && !indirect_names.contains(&(name.address, name.name))
                {
                    other_names
                        .entry(name.address)
                        .and_modify(|known| *known = name.name.min(*known))
                        .or_insert(name.name);
                }
            }
        }
        let mut data_names = data_name_rows(features, index);
        // A symbol table may name a copy with the version its entry asks
        // for (GNU ld: `x@V1`), which would tell a place after it apart
        // from the one after `x`.
        for row in &mut data_names {
            if let Some(copied) = copied_imports.get(&row.0).filter(|copy| !copy.proven) {
                (row.1, row.2) = (name_hash(copied.name), copied.name);
            }
        }
        let mut shared_data_names = HashSet::new();
        shared_names(&data_names, &mut shared_data_names);
        shared_names(&data_name_rows(other, other_index), &mut shared_data_names);
        let limits = Limits::get();
        let (closed, other_closed) = (texts_followed(features), texts_followed(other));
        let closed_texts = closed
            .into_iter()
            .filter(|(text, follows)| *follows != 0 && other_closed.get(text) == Some(follows))
            .map(|(text, _)| text)
            .collect();
        let mut resolver = Self {
            closed_texts,
            features,
            index,
            imports_at,
            import_libraries,
            import_versions,
            unproven_imports,
            copies_differ: copied_imports.values().any(|copied| !copied.same_version),
            copied_imports,
            defined_slots,
            defined_reads,
            slot_holds,
            data_names,
            irelative,
            runs: resolver_runs(features),
            leads_to_indirect: HashSet::new(),
            leads_to_writable: Vec::new(),
            unread: Cell::new(limits.graphs),
            limited: Cell::new(false),
            limits,
            codes: OnceCell::new(),
            named: vec![Cell::new(Named::UNKNOWN); features.pointers.len()],
            indirect_names,
            other_names,
            shared_data_names,
            object_ends: HashMap::new(),
            rebound: None,
        };
        resolver.leads_to_writable = places_that_lead_to_writable(features);
        resolver.leads_to_indirect = resolver.places_that_lead_to_indirect();
        resolver
    }

    /// See [`Self::leads_to_indirect`].
    fn places_that_lead_to_indirect(&self) -> HashSet<u64> {
        let mut found = HashSet::new();
        if self.irelative.is_empty() {
            return found;
        }
        let mut holders: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut open = Vec::new();
        for place in &self.features.places {
            for pointer in self.features.pointers_of(place) {
                if indirect_slot(*pointer).is_some() || self.stub_slot(*pointer).is_some() {
                    open.push(place.address);
                } else {
                    let target = entire_object(*pointer).unwrap_or(*pointer);
                    holders.entry(target).or_default().push(place.address);
                }
            }
        }
        while let Some(address) = open.pop() {
            if found.insert(address) {
                open.extend(holders.get(&address).into_iter().flatten());
            }
        }
        found
    }

    /// The resolver function whose result fills an indirect function's
    /// slot: a call or jump through the slot, or a read of it, goes where
    /// that resolver says. The function is the image's own, so the two
    /// builds compare it by its pair.
    pub fn ifunc_resolver(&self, slot: u64) -> Option<u32> {
        let resolver = self.irelative.get(&slot)?;
        Some(self.index.at_entry(*resolver)?.ordinal as u32)
    }

    /// The indirect function's slot the linker's stub of it jumps through,
    /// at its first instruction or after an `endbr64`, whatever name a
    /// table gives the stub. A compiled function that starts with such a
    /// jump is no stub: it is the image's own, and may set an argument
    /// first.
    pub fn ifunc_slot(&self, ordinal: usize) -> Option<u64> {
        let function = self.features.functions.get(ordinal)?;
        self.features
            .header
            .stub_ranges
            .iter()
            .any(|range| (range.0..range.1).contains(&function.address))
            .then_some(())?;
        let first = self.features.references_of(function).first()?;
        (first.kind == RefKind::SlotJump
            && first.instruction <= 1
            && self.irelative.contains_key(&first.target))
        .then_some(first.target)
    }

    /// The slot of the indirect function a reference names, where it names
    /// one (see [`Target::Indirect`]): of a call or a jump, the slot itself,
    /// the slot of the stub it goes to, or a slot of the GOT that holds a
    /// stub's address; of a read, the slot in the GOT, which the loader fills
    /// once. A pointer elsewhere may be written, and compares as the place
    /// it is.
    fn indirect(&self, kind: RefKind, target: u64, width: u8) -> Option<u64> {
        if self.irelative.is_empty() {
            return None;
        }
        let slot = match kind {
            RefKind::Call | RefKind::Jump => self.stub_slot(target)?,
            RefKind::Data => match indirect_slot(target) {
                Some(slot) => slot,
                None if width == 8 && self.in_import_table(target) => target,
                None => return None,
            },
            RefKind::SlotCall | RefKind::SlotJump if self.irelative.contains_key(&target) => {
                self.in_import_table(target).then_some(target)?
            }
            RefKind::SlotCall | RefKind::SlotJump if self.defined_slots.contains_key(&target) => {
                return None;
            }
            RefKind::SlotCall | RefKind::SlotJump => {
                self.stub_slot(*self.slot_holds.get(&target)?)?
            }
        };
        self.irelative.contains_key(&slot).then_some(slot)
    }

    /// The slot of the indirect function whose stub starts at `address`.
    fn stub_slot(&self, address: u64) -> Option<u64> {
        self.ifunc_slot(self.index.at_entry(address)?.ordinal)
    }

    /// The slot of the indirect function a reference names or takes the
    /// address of the stub of.
    fn slot_reached(&self, reference: &Reference) -> Option<u64> {
        if self.irelative.is_empty() {
            return None;
        }
        self.indirect(reference.kind, reference.target, reference.width)
            .or_else(|| {
                (!matches!(reference.kind, RefKind::Call | RefKind::Jump))
                    .then(|| self.stub_slot(reference.target))
                    .flatten()
            })
    }

    /// The slot of the indirect function a pointer in data names.
    fn slot_pointed(&self, pointer: u64) -> Option<u64> {
        if self.irelative.is_empty() {
            return None;
        }
        indirect_slot(pointer).or_else(|| self.stub_slot(pointer))
    }

    /// What the pointer at `at` of the image's names.
    fn named(&self, at: usize) -> Named {
        let known = &self.named[at];
        if known.get() == Named::UNKNOWN {
            let pointer = self.features.pointers[at];
            let data = entire_object(pointer).is_some()
                || indirect_slot(pointer).is_none()
                    && match self.target(RefKind::Data, pointer, 0) {
                        Target::Function(ordinal) if ordinal < Named::PLACE => {
                            known.set(ordinal);
                            false
                        }
                        Target::Other => {
                            self.copied_import(pointer, 0).is_none() && !self.is_number(pointer)
                        }
                        _ => false,
                    };
            if known.get() == Named::UNKNOWN {
                let place = data
                    .then(|| self.features.pointed_index(pointer))
                    .flatten()
                    .and_then(|place| u32::try_from(place).ok())
                    .filter(|place| *place < Named::OTHER - Named::PLACE);
                known.set(place.map_or(Named::OTHER, |place| Named::PLACE + place));
            }
        }
        match known.get() {
            Named::OTHER => Named::Other,
            ordinal @ 0..Named::PLACE => Named::Function(ordinal),
            place => Named::Place(place - Named::PLACE),
        }
    }

    /// Take `pointers` from what may still be read (see [`Limits::graphs`]);
    /// `false`, and nothing from then on, where that is less.
    fn may_read(&self, pointers: usize) -> bool {
        let left = self.unread.get().checked_sub(pointers);
        self.unread.set(left.unwrap_or(0));
        self.limited.set(self.limited.get() || left.is_none());
        left.is_some()
    }

    /// Whether two slots keyed alike hold the same indirect function, as far
    /// as the builds say. A slot is known by its resolver alone, and several
    /// indirect functions may share one: nothing in a slot says which of
    /// them it is, and a resolver may return another function each time it
    /// runs. Two slots correspond only where the same run of the resolver,
    /// of as many, fills them. Symbols prove no more: a table may lack those
    /// of local functions. (A slot bound by a symbol's name is keyed by the
    /// name.)
    fn same_run(&self, slot: Option<u64>, other: &Resolver<'_>, theirs: Option<u64>) -> bool {
        let (Some(slot), Some(theirs)) = (slot, theirs) else {
            return false;
        };
        self.runs.get(&slot) == other.runs.get(&theirs)
    }

    /// What tells the slots a reference reaches from others of the same
    /// resolvers in one build and between builds (see [`Self::same_run`]),
    /// by the pointers that lead to each: nothing where each resolver fills
    /// one slot. `None` where that takes too long to say.
    fn run_key(&self, reference: &Reference) -> Option<u64> {
        let mut hash = Hash::new(b'U');
        let none = hash.finish();
        if self.irelative.is_empty() {
            return Some(none);
        }
        let shared = |slot: &u64| self.runs.get(slot).copied().filter(|run| run.runs > 1);
        if let Some(slot) = self.slot_reached(reference) {
            if let Some(run) = shared(&slot) {
                hash.u32(run.before);
                hash.u32(run.runs);
            }
            return Some(hash.finish());
        }
        let leads = |place: &&Place| self.leads_to_indirect.contains(&place.address);
        if matches!(reference.kind, RefKind::Call | RefKind::Jump) {
            return Some(none);
        }
        let mut places: Vec<&Place> = self
            .features
            .place_at(reference.target, reference.access())
            .filter(leads)
            .into_iter()
            .collect();
        let mut numbers = HashMap::new();
        let (mut at, mut found) = (0, false);
        while let Some(place) = places.get(at).copied() {
            at += 1;
            if !self.may_read(place.pointer_count as usize) {
                return None;
            }
            for (position, pointer) in self.features.pointers_of(place).iter().enumerate() {
                if let Some(slot) = self.slot_pointed(*pointer) {
                    if let Some(run) = shared(&slot) {
                        found = true;
                        hash.u32(position as u32);
                        hash.u32(run.before);
                        hash.u32(run.runs);
                    }
                } else if let Some(next) = self.features.place_pointed(*pointer).filter(leads) {
                    let number = *numbers.entry(*pointer).or_insert_with(|| {
                        places.push(next);
                        places.len()
                    });
                    hash.u32(position as u32);
                    hash.u64(number as u64);
                }
            }
        }
        Some(if found { hash.finish() } else { none })
    }

    /// The name that says which function of the other build a function is:
    /// one its tables give it (see [`observed_name`]), but not the name of
    /// an indirect function whose resolver it is where the other build has
    /// no indirect function of that name. There the name, if it has it, is
    /// that of the function itself, not of what returns its address.
    pub fn function_name(&self, ordinal: usize) -> Option<&'a str> {
        let name = observed_name(self.index, ordinal)?;
        if self.indirect_names.is_empty() {
            return Some(name);
        }
        let address = self.index.function(ordinal).address;
        if !self.indirect_names.contains(&(address, name)) {
            return Some(name);
        }
        self.other_names.get(&address).copied()
    }

    /// The display label of a function whose shown name is an indirect
    /// function's: code that goes to it goes to the resolver. `None` for any
    /// other function.
    pub fn resolver_label(&self, ordinal: usize) -> Option<String> {
        let functions = &self.features.header.indirect_functions;
        if functions.is_empty() {
            return None;
        }
        let name = observed_name(self.index, ordinal)?;
        let address = self.index.function(ordinal).address;
        functions
            .iter()
            .any(|(resolver, function)| *resolver == address && function == name)
            .then(|| format!("resolver of {name} (0x{address:x})"))
    }

    /// An indirect function as a display label: its name where the symbols
    /// give the slot's resolver one, and the resolver's address.
    pub fn indirect_label(&self, slot: u64) -> String {
        let resolver = self.irelative.get(&slot).copied().unwrap_or_default();
        let bound = self.defined_slots.get(&slot).map(|defined| defined.name);
        let functions = &self.features.header.indirect_functions;
        let mut names = functions.iter().filter(|row| row.0 == resolver);
        let only = match (names.next(), names.next()) {
            (Some((_, name)), None) => Some(name.as_str()),
            _ => None,
        };
        match bound.or(only) {
            Some(name) => format!("indirect function {name} (resolver 0x{resolver:x})"),
            None => format!("indirect function of resolver 0x{resolver:x}"),
        }
    }

    /// A data reference as the name the tables give the place at or
    /// before it, and the offset into that place. `None` for a name either
    /// build gives to more than one place.
    pub fn data_name_key(&self, target: u64) -> Option<u64> {
        let at = self.data_names.partition_point(|row| row.0 <= target);
        let (address, name, _) = *self.data_names.get(at.checked_sub(1)?)?;
        (target - address < MAX_DATA_SPAN && !self.shared_data_names.contains(&name))
            .then(|| data_place_key(name, target - address))
    }

    /// The named objects that have one size in this build and in `other`:
    /// where each starts and ends. An object no symbol sizes is none of them.
    fn lasting_objects(&self, other: &Self) -> HashMap<u64, u64> {
        let sizes: HashMap<u64, u64> = other
            .data_names
            .iter()
            .filter_map(|(start, name, _)| Some((*name, other.object_ends.get(start)? - start)))
            .collect();
        self.data_names
            .iter()
            .filter(|(_, name, _)| !self.shared_data_names.contains(name))
            .filter_map(|(start, name, _)| {
                let end = *self.object_ends.get(start)?;
                (sizes.get(name) == Some(&(end - start))).then_some((*start, end))
            })
            .collect()
    }

    /// Whether the name [`Self::data_name_key`] gives `target` says which
    /// place it is: its own name, or that of an object it lies in that is
    /// one of `lasting` (see [`Self::lasting_objects`]). Past an object the
    /// name may be a neighbour's, and in one that grew or shrank another
    /// member may lie where this one lay.
    fn is_told_by_name(&self, target: u64, lasting: &HashMap<u64, u64>) -> bool {
        let at = self.data_names.partition_point(|row| row.0 <= target);
        at.checked_sub(1).is_some_and(|at| {
            let start = self.data_names[at].0;
            target == start || lasting.get(&start).is_some_and(|end| target < *end)
        })
    }

    /// Read where each sized data symbol's object ends, for
    /// [`Self::data_name_at`].
    pub fn read_object_ends(&mut self, image: &crate::image::Image) {
        self.keep_object_ends(&image.data_objects(super::features::MAX_RELATIVE_RELOCATIONS));
    }

    fn keep_object_ends(&mut self, objects: &[(u64, u64)]) {
        for (start, end) in objects {
            let known = self.object_ends.entry(*start).or_insert(*end);
            *known = (*end).max(*known);
        }
    }

    /// The data name at or before `target` and the offset into its object.
    /// `None` past the end the symbol's size gives the object.
    pub fn data_name_at(&self, target: u64) -> Option<(&'a str, u64)> {
        let at = self.data_names.partition_point(|row| row.0 <= target);
        let (address, _, name) = *self.data_names.get(at.checked_sub(1)?)?;
        let inside = match self.object_ends.get(&address) {
            Some(end) => target < *end || target == address,
            None => target - address < MAX_DATA_SPAN,
        };
        inside.then_some((name, target - address))
    }

    /// A data address as the name the tables give the place at or before
    /// it and the offset into it, then the address.
    pub fn data_label(&self, target: u64) -> String {
        match self.data_name_at(target) {
            Some((name, 0)) => format!("{name} (0x{target:x})"),
            Some((name, offset)) => format!("{name}+0x{offset:x} (0x{target:x})"),
            None => format!("0x{target:x}"),
        }
    }

    /// How a reference to a place that is no function, import or string
    /// compares: `access` is how the reference reads it (see
    /// [`Reference::access`]), None for a pointer stored in data.
    pub fn place(&self, target: u64, access: Option<(u8, u16)>, use_names: bool) -> PlaceKind<'a> {
        let place = match access {
            Some(access) => self.features.place_at(target, access),
            None => self.features.place_pointed(target),
        };
        let initial = match place {
            Some(place) if !place.writable => return PlaceKind::ReadOnly(place),
            place => place,
        };
        match use_names.then(|| self.data_name_key(target)).flatten() {
            Some(key) => PlaceKind::Named(key, initial),
            None => PlaceKind::Plain(initial),
        }
    }

    /// The import an import thunk jumps through. An ELF PLT stub is named
    /// `<import>@plt` after the slot its relocation binds.
    pub fn thunk(&self, ordinal: usize) -> Option<&'a str> {
        thunk_import(self.index, ordinal)
    }

    /// Whether an import slot lies in the import table proper: a PE
    /// image's import address table, an ELF image's `.got` or `.got.plt`
    /// (any ELF slot when the image gives neither). An ELF import slot
    /// elsewhere is a word of a record the loader fills.
    fn in_import_table(&self, slot: u64) -> bool {
        self.features
            .header
            .import_tables
            .as_ref()
            .is_none_or(|ranges| {
                ranges
                    .iter()
                    .any(|range| (range.0..range.1).contains(&slot))
            })
    }

    /// The import, function, or string a reference names. `width` is the
    /// bytes the reference reads at the target, zero when it takes or
    /// indexes the address or is a pointer stored in data. A read of an
    /// import slot names the import, and so does the address of a slot in
    /// the import table proper; an address that only starts with a slot
    /// the loader fills is a record of its own (a C++ type's information,
    /// whose first word another module's table fills).
    pub fn target(&self, kind: RefKind, target: u64, width: u8) -> Target<'a> {
        // An indirect function: what its resolver returns, never the
        // resolver, which a direct reference to it names.
        if let Some(slot) = self.indirect(kind, target, width) {
            return match self.ifunc_resolver(slot) {
                Some(resolver) => Target::Indirect(slot, resolver),
                None => Target::Other,
            };
        }
        match kind {
            // A slot bound to a function of the image's own is keyed by
            // that function (see `Self::import_hash`).
            RefKind::SlotCall | RefKind::SlotJump => self
                .imports_at
                .get(&target)
                .copied()
                .or_else(|| {
                    self.defined_slots
                        .get(&target)
                        .filter(|defined| defined.proven)
                        .map(|defined| defined.name)
                })
                .map_or(Target::Other, Target::Import),
            RefKind::Call | RefKind::Jump => match self.index.at_entry(target) {
                Some(function) => match self.thunk(function.ordinal) {
                    Some(name) => Target::Import(name),
                    None => Target::Function(function.ordinal as u32),
                },
                None => Target::Other,
            },
            RefKind::Data => {
                // Text in writable data is a place like any other: what it
                // holds says nothing of which place it is.
                if let Some(hash) = self.features.string_hash_at(target)
                    && !self
                        .features
                        .place_any(target)
                        .is_some_and(|place| place.writable)
                {
                    Target::String(hash)
                } else if let Some(name) = self.imports_at.get(&target)
                    && (width != 0 || self.in_import_table(target))
                {
                    Target::Import(name)
                } else if let Some(function) = self.index.at_entry(target) {
                    Target::Function(function.ordinal as u32)
                } else {
                    Target::Other
                }
            }
        }
    }

    pub fn identity(&self, kind: RefKind, target: u64, width: u8) -> Identity {
        let named = self.target(kind, target, width);
        if let Some(rebound) = &self.rebound
            && let Some(identity) = self.rebound_identity(rebound, (kind, width), target, named)
        {
            return identity;
        }
        match named {
            Target::Function(ordinal) => Identity::Function(ordinal),
            Target::Indirect(_, resolver) => Identity::Indirect(resolver),
            Target::Import(name) => Identity::Import(self.import_hash(name, kind, target)),
            Target::String(hash) => Identity::String(hash),
            Target::Other => Identity::Other,
        }
    }

    /// What a reference that is `named` so names where it does not matter
    /// how `rebound` is bound. `None` where that says nothing of it.
    fn rebound_identity(
        &self,
        rebound: &Rebound<'_>,
        (kind, width): (RefKind, u8),
        target: u64,
        named: Target<'a>,
    ) -> Option<Identity> {
        let runtime = |name: &str| Some(Identity::Runtime(name_hash(name)));
        let own = |address: u64| rebound.own.get(&address).and_then(|name| runtime(name));
        let through_slot = match named {
            Target::Import(_) => true,
            Target::Other => matches!(kind, RefKind::SlotCall | RefKind::SlotJump),
            _ => false,
        };
        let slot = through_slot
            .then(|| self.import_slot(kind, target))
            .flatten();
        if let Some((slot, defined)) =
            slot.and_then(|slot| Some((slot, self.defined_slots.get(&slot)?)))
        {
            if rebound.imported.contains(defined.name) {
                return runtime(defined.name);
            }
            if !rebound.defined.contains(defined.name) {
                return None;
            }
            let function = self.index.at_entry(*self.slot_holds.get(&slot)?)?;
            return Some(Identity::Function(function.ordinal as u32));
        }
        match named {
            Target::Import(name) if rebound.imported.contains(name) => runtime(name),
            // What is read there is no address of it, as an import slot
            // holds.
            _ if width != 0 && !kind.is_transfer() => None,
            Target::Function(ordinal) => {
                own(self.features.functions.get(ordinal as usize)?.address)
            }
            Target::Other if kind == RefKind::Data => own(target),
            _ => None,
        }
    }

    /// This build with `features` in place of its own, which differ in what
    /// their places hold alone, and `rebound`.
    fn rebound<'b>(&self, features: &'b Features, rebound: Rebound<'b>) -> Resolver<'b>
    where
        'a: 'b,
    {
        Resolver {
            features,
            codes: OnceCell::new(),
            named: vec![Cell::new(Named::UNKNOWN); features.pointers.len()],
            rebound: Some(rebound),
            ..self.clone()
        }
    }

    /// The instructions of the functions, as hashes.
    fn codes(&self) -> &Codes {
        self.codes.get_or_init(|| {
            let mut counts: HashMap<u64, u32> = HashMap::new();
            let hashes: Vec<u64> = (0..self.features.functions.len() as u32)
                .map(|ordinal| code_hash(self.features, ordinal))
                .collect();
            for hash in &hashes {
                *counts.entry(*hash).or_default() += 1;
            }
            Codes { hashes, counts }
        })
    }

    /// The import slot a reference to an import goes through: the slot
    /// itself, or for a call or jump to an import thunk, the slot the
    /// thunk jumps through.
    fn import_slot(&self, kind: RefKind, target: u64) -> Option<u64> {
        match kind {
            RefKind::Call | RefKind::Jump => {
                let function = self.index.at_entry(target)?;
                let function = self.features.functions.get(function.ordinal)?;
                self.features
                    .references_of(function)
                    .iter()
                    .find(|reference| reference.kind == RefKind::SlotJump)
                    .map(|reference| reference.target)
            }
            _ => Some(target),
        }
    }

    /// The version the import slot of a reference (see `target`) asks
    /// for, where it keys the import.
    pub fn import_version(&self, kind: RefKind, target: u64) -> Option<&'a str> {
        let slot = self.import_slot(kind, target)?;
        self.import_versions.get(&slot).copied()
    }

    /// The key of the symbol of the image's own a slot binds: its name and
    /// the version the slot's relocation gives it (none is not `V1`),
    /// where the reference is proven (see [`Defined::proven`]); the name
    /// alone otherwise, which pairs such slots' stubs but proves no call.
    pub fn defined_key(&self, slot: u64) -> Option<u64> {
        let defined = self.defined_slots.get(&slot)?;
        Some(defined_function_key(defined.name, defined.version))
    }

    /// [`Self::defined_key`] of the slot of a reference (see
    /// [`Self::import_hash`]) where the reference is proven.
    fn proven_defined_key(&self, kind: RefKind, target: u64) -> Option<u64> {
        let slot = self.import_slot(kind, target)?;
        self.defined_slots
            .get(&slot)
            .filter(|defined| defined.proven)?;
        self.defined_key(slot)
    }

    /// Whether the slot of a reference (see [`Self::import_hash`]) is an
    /// import's and the two builds do not look the name up alike: one asks
    /// for a version and the other for none (see [`looked_up_alike`]).
    fn import_unproven(&self, kind: RefKind, target: u64) -> bool {
        !self.unproven_imports.is_empty()
            && self
                .import_slot(kind, target)
                .is_some_and(|slot| self.unproven_imports.contains(&slot))
    }

    /// Whether what the slot of a reference (see [`Self::import_hash`])
    /// binds is not proven, an import (see [`Self::import_unproven`]) or a
    /// symbol of the image's own (see [`Self::own_unproven`]): keyed by the
    /// name, and never proven the same.
    pub fn slot_unproven(&self, kind: RefKind, target: u64) -> bool {
        self.import_unproven(kind, target) || self.own_unproven(kind, target)
    }

    /// The import the stub that starts at a function stands for, as a
    /// reference to the stub's address names it (the address of an import
    /// in an executable with a fixed base), and whether it is unproven,
    /// where the versions of the import's entries say (see
    /// [`Self::import_hash`]). `None` for any other function.
    fn stub_import(&self, ordinal: u32) -> Option<(u64, bool)> {
        if self.unproven_imports.is_empty() && self.import_versions.is_empty() {
            return None;
        }
        let name = self.thunk(ordinal as usize)?;
        let address = self.features.functions.get(ordinal as usize)?.address;
        let unproven = self.import_unproven(RefKind::Jump, address);
        (unproven || self.import_version(RefKind::Jump, address).is_some())
            .then(|| (self.import_hash(name, RefKind::Jump, address), unproven))
    }

    /// Whether a function is a stub that binds an import (a lazy PLT entry
    /// beside `.plt.sec` too) by a slot the two builds do not look up alike
    /// (see [`Self::import_unproven`]).
    fn binds_unproven(&self, ordinal: u32) -> bool {
        if self.unproven_imports.is_empty() {
            return false;
        }
        if self.thunk(ordinal as usize).is_some() {
            return self.stub_import(ordinal).is_some_and(|stub| stub.1);
        }
        let Some(function) = self.features.functions.get(ordinal as usize) else {
            return false;
        };
        self.features
            .header
            .lazy_plt
            .iter()
            .find(|entry| entry.0 == function.address)
            .and_then(|entry| entry.1)
            .is_some_and(|slot| self.unproven_imports.contains(&slot))
    }

    /// What a data reference to `target` names in a variable of another
    /// module that the loader copies into the image (`COPY`): a key of the
    /// variable's name, the version its entry asks for and the offset into
    /// it, and whether the reference is proven. Code and place are the same
    /// whatever version the entry asks for, as for an import's slot. `None`
    /// where the versions say nothing: the other build copies no variable
    /// of the name (it defines it, say), or neither asks for a version.
    ///
    /// The address right past the variable, where the reference only takes
    /// it (`width` zero), may be the variable's end or what the linker put
    /// next: it is keyed as any other place (no key here), and unproven
    /// where the two builds copy the variable at other versions.
    fn copied_import(&self, target: u64, width: u8) -> Option<(Option<u64>, bool)> {
        let (address, copied) = self.copied_imports.range(..=target).next_back()?;
        let offset = target - address;
        let size = copied.size.max(1);
        if offset >= size {
            return (offset == size && width == 0 && !copied.same_version).then_some((None, false));
        }
        let version = if copied.proven { copied.version } else { "" };
        let mut hash = Hash::new(b'B');
        hash.u64(defined_function_key(copied.name, version));
        hash.u64(offset);
        Some((Some(hash.finish()), copied.proven))
    }

    /// Whether a reference takes an address that may stand for a variable
    /// the two builds copy at other versions. A compiler folds constants
    /// into the address of an object: `table[c - 97]` reads at `table`
    /// less 97 elements, and a loop's bound is an element before the start
    /// or past the end. So the address may lie anywhere, in another copy,
    /// in an object of the image's own or in no segment, and the code
    /// looks the same whichever it means. Only a place read at its fixed
    /// address, and an address loaded from a slot bound by name, are what
    /// they say.
    fn may_name_a_copy(&self, reference: &Reference) -> bool {
        self.copies_differ && takes_address(reference)
    }

    /// Whether `function` holds a number that may be such an address (see
    /// [`Self::may_name_a_copy`]).
    fn holds_far_address(&self, function: &super::features::Function) -> bool {
        self.copies_differ && function.flags & flag::FAR_FROM_COPY != 0
    }

    /// Whether `target` lies in no segment of an executable with a fixed
    /// base: a number, whatever object it was computed from.
    fn is_number(&self, target: u64) -> bool {
        let segments = &self.features.header.fixed_segments;
        !segments.is_empty()
            && !is_thread_local(target)
            && !segments
                .iter()
                .any(|range| (range.0..range.1).contains(&target))
    }

    /// Whether the addresses `old` of this build and `new` of the other
    /// may be one expression of a variable the two copy at other versions:
    /// as far from its copy in both, and near it (see [`near_object`]). A
    /// linker may order the copies by names that hold the version, so what
    /// lies there differs for the version alone. `one_sided` takes only a
    /// variable one build copies at no version.
    fn one_copy(&self, other: &Self, old: u64, new: u64, one_sided: bool) -> bool {
        self.copies_differ
            && self.copied_imports.iter().any(|(left, copied)| {
                let offset = old.wrapping_sub(*left);
                !(copied.same_version || one_sided && copied.proven)
                    && other
                        .copied_imports
                        .get(&new.wrapping_sub(offset))
                        .is_some_and(|counterpart| {
                            counterpart.name == copied.name
                                && near_object(offset as i64, copied.size.max(counterpart.size))
                        })
            })
    }

    /// Whether the slot of a reference (see [`Self::import_hash`]) binds
    /// a symbol of the image's own and the reference is not proven (see
    /// [`Defined::proven`]): keyed by the name as an import is, and never
    /// proven the same.
    fn own_unproven(&self, kind: RefKind, target: u64) -> bool {
        self.import_slot(kind, target)
            .and_then(|slot| self.defined_slots.get(&slot))
            .is_some_and(|defined| !defined.proven)
    }

    /// The function of the image's own whose address the slot of a call or
    /// jump through a GOT slot holds (see [`Self::slot_holds`]).
    fn slot_function(&self, reference: &Reference) -> Option<u32> {
        matches!(reference.kind, RefKind::SlotCall | RefKind::SlotJump).then_some(())?;
        let address = self.slot_holds.get(&reference.target)?;
        Some(self.index.at_entry(*address)?.ordinal as u32)
    }

    /// The symbol of the image's own, by name and version, that the slot
    /// of a reference (see [`Self::import_hash`]) binds, where the
    /// reference is proven (see [`Defined::proven`]).
    pub fn defined_at(&self, kind: RefKind, target: u64) -> Option<(&'a str, &'a str)> {
        self.defined_slots
            .get(&self.import_slot(kind, target)?)
            .filter(|defined| defined.proven)
            .map(|defined| (defined.name, defined.version))
    }

    /// What a read of a slot bound to the symbol of the image's own at
    /// `address` reads (see [`Reference::through`]): the symbol's key
    /// where the read is proven (see [`Defined::proven`]); `None` where it
    /// is not, no one symbol is bound at the address, or `address` is a
    /// place in the slot itself.
    pub fn defined_read(&self, address: u64) -> Option<u64> {
        self.defined_reads
            .get(&address)
            .copied()
            .flatten()
            .filter(|defined| defined.proven)
            .map(|defined| defined_function_key(defined.name, defined.version))
    }

    /// What a reference reads of the slot of a symbol of the image's own,
    /// beside the function or the place it is keyed by: a read of the slot
    /// (see [`Self::defined_read`]), or a call or jump through the slot of
    /// an indirect function the image exports, which its resolver fills
    /// only where no other module interposes it. `None` for a reference
    /// through no such slot, `Some(None)` where it is not proven.
    fn slot_symbol(&self, reference: &Reference) -> Option<Option<u64>> {
        if reference.through {
            return Some(self.defined_read(reference.target));
        }
        let slot = match reference.kind {
            RefKind::SlotCall | RefKind::SlotJump => reference.target,
            RefKind::Call | RefKind::Jump => {
                self.ifunc_slot(self.index.at_entry(reference.target)?.ordinal)?
            }
            RefKind::Data => return None,
        };
        if !self.irelative.contains_key(&slot) {
            return None;
        }
        let defined = self.defined_slots.get(&slot)?;
        Some(
            defined
                .proven
                .then(|| defined_function_key(defined.name, defined.version)),
        )
    }

    /// An import by its name and the version its own slot's entry asks
    /// for: `ext@VERS_1` and `ext@VERS_2` are two functions, even in one
    /// image. A reference with no version binds to the version the library
    /// makes the default, which the image does not say, so an entry with
    /// no version is keyed by the name alone, and so is every entry of a
    /// name the other build imports at no version only (the diff's summary
    /// lists both). Such a reference is unproven, unless both builds import
    /// the name at no version (see [`Self::import_unproven`]). A PE image's
    /// import is keyed by its DLL too: `x` of another DLL is another
    /// function. `kind` and `target` are the
    /// reference's.
    ///
    /// A slot bound to a function the image defines itself (which another
    /// module may interpose, so the image's own calls go through the slot)
    /// is keyed by that function instead (see [`Self::defined_key`]): a
    /// call through it reaches another function than an import of the
    /// name does, and than the name at another version does.
    pub fn import_hash(&self, name: &str, kind: RefKind, target: u64) -> u64 {
        if let Some(key) = self.proven_defined_key(kind, target) {
            return key;
        }
        let named = match self.import_version(kind, target) {
            Some(version) => {
                let mut hash = Hash::new(b'v');
                hash.u64(name_hash(name));
                hash.bytes(version.as_bytes());
                hash.finish()
            }
            None => name_hash(name),
        };
        match self
            .import_library(kind, target)
            .filter(|_| self.features.header.format == "pe")
        {
            Some(library) => {
                let mut hash = Hash::new(b'd');
                hash.u64(named);
                hash.bytes(library.to_ascii_lowercase().as_bytes());
                hash.finish()
            }
            None => named,
        }
    }

    /// The library the import table names for the import a reference
    /// goes through: for a call or jump, that of the import thunk it goes
    /// to.
    fn import_library(&self, kind: RefKind, target: u64) -> Option<&'a str> {
        match kind {
            RefKind::Call | RefKind::Jump => self
                .index
                .at_entry(target)
                .and_then(|function| self.index.function_name(&function))
                .filter(|name| name.kind == NameKind::ImportThunk)
                .and_then(|name| name.detail),
            _ => self.import_libraries.get(&target).copied(),
        }
    }
}

/// How a data place compares between builds.
#[derive(Debug, Clone, Copy)]
pub(crate) enum PlaceKind<'a> {
    /// Read-only data: by what it holds, never by where it lies or the
    /// name before it (the tables give no sizes, so the nearest name may
    /// belong to another object).
    ReadOnly(&'a Place),
    /// Writable data by the data name the tables give and the offset into
    /// it, and by its initial bytes.
    Named(u64, Option<&'a Place>),
    /// Writable data by where the pairing maps it (see [`DataMap`]), and
    /// by its initial bytes.
    Plain(Option<&'a Place>),
}

/// Whether two writable places start with the same bytes. A place the
/// table has no row for holds nothing to compare.
fn same_initial(left: Option<&Place>, right: Option<&Place>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => {
            left.content == right.content && left.pointer_count == right.pointer_count
        }
        (None, None) => true,
        _ => false,
    }
}

/// Where the places of the old build lie in the new one: one mapping of
/// the whole image, conflict-free and one-to-one. It is learnt from the
/// pairs whose instructions are the same: their references to places that
/// are neither read-only nor named, taken in order, are votes, when both
/// places start with the same bytes. A place is mapped when every vote for
/// it agrees and two pairs or more cast them (an anchor), or else when the
/// nearest anchors put it at the same distance and no vote says otherwise.
/// A place with votes for two targets, two places voted onto one target,
/// and two places voted onto each other are not mapped: no majority
/// decides. With names, a function that has several (a body a linker
/// folded, `/OPT:ICF` or `--icf`) is one target under each: where the
/// other build gives one of its names to another function, that function
/// votes too, so the folded body's places must map the same way under
/// every name it has.
pub(crate) struct DataMap {
    /// Old place to the new place every vote names.
    voted: HashMap<u64, u64>,
    /// Old places whose votes disagree, or that share a target.
    conflicted: HashSet<u64>,
    /// Old places two or more pairs map to one new place.
    anchors: BTreeMap<u64, u64>,
    /// The anchors by their new place.
    targets: BTreeMap<u64, u64>,
    /// Each new place some vote names, with the old place that names it
    /// (`None` when several do).
    claimed: HashMap<u64, Option<u64>>,
    /// Per build (old, new), for each place whose votes disagree: every
    /// vote, as the place of the other build and the pair that cast it.
    disputed: [HashMap<u64, Vec<(u64, u32)>>; 2],
    /// Per build (old, new): the open extent of each writable place that
    /// has one, by address and width (see `Place::open`).
    open: [HashMap<(u64, u8), u64>; 2],
    /// The same by the key of the name the place lies at (see
    /// [`Resolver::data_name_key`]).
    open_named: [HashMap<(u64, u8), u64>; 2],
}

/// Each function's names from the symbol or export tables (not inferred),
/// and the function each name gives, `None` when it names several.
fn function_names<'a>(
    resolver: &Resolver<'a>,
) -> (HashMap<u32, Vec<&'a str>>, HashMap<&'a str, Option<u32>>) {
    let index = resolver.index;
    let mut names: HashMap<u32, Vec<&'a str>> = HashMap::new();
    let mut by_name: HashMap<&'a str, Option<u32>> = HashMap::new();
    for ordinal in 0..index.name_count().min(MAX_ALIAS_NAMES) {
        let name = index.name(ordinal);
        if name.kind != NameKind::Function || name.inferred_from.is_some() || name.name.is_empty() {
            continue;
        }
        if resolver.indirect_names.contains(&(name.address, name.name)) {
            continue;
        }
        let Some(function) = index.at_entry(name.address) else {
            continue;
        };
        let function = function.ordinal as u32;
        let list = names.entry(function).or_default();
        if !list.contains(&name.name) {
            list.push(name.name);
        }
        by_name
            .entry(name.name)
            .and_modify(|slot| {
                if *slot != Some(function) {
                    *slot = None;
                }
            })
            .or_insert(Some(function));
    }
    (names, by_name)
}

/// Most names read for [`with_aliases`].
const MAX_ALIAS_NAMES: usize = 1 << 22;

/// The pairs whose own code proves nothing of the data they read: a pair
/// by structure (not by name, import or exact code) of code that has a
/// twin, another function of the same instructions, in either build. Such
/// a pair is the callers' choice among the twins, so the data the code
/// reads maps only as far as that choice goes: its votes alone anchor no
/// place.
fn twinned_pairs(
    old: &Resolver<'_>,
    new: &Resolver<'_>,
    pairs: &[(u32, u32, u32, u8)],
) -> HashSet<u32> {
    let structural = |pair_basis: u8| {
        !matches!(
            pair_basis,
            basis::NAME | basis::IMPORT_THUNK | basis::EXACT_CODE
        )
    };
    if !pairs.iter().any(|pair| structural(pair.3)) {
        return HashSet::new();
    }
    let (old_codes, new_codes) = (old.codes(), new.codes());
    pairs
        .iter()
        .filter(|(_, o, n, pair_basis)| {
            structural(*pair_basis) && (old_codes.is_twin(*o) || new_codes.is_twin(*n))
        })
        .map(|(at, ..)| *at)
        .collect()
}

/// The pairs, and for each one whose function has a name the other build
/// gives to another function, that function with the same pair index:
/// what one body does under each of its names.
fn with_aliases(
    old: &Resolver<'_>,
    new: &Resolver<'_>,
    pairs: Vec<(u32, u32, u32)>,
) -> Vec<(u32, u32, u32)> {
    let (old_names, old_by_name) = function_names(old);
    let (new_names, new_by_name) = function_names(new);
    let mut out = Vec::with_capacity(pairs.len());
    for (at, o, n) in pairs {
        out.push((at, o, n));
        let (left, right) = (
            old_names.get(&o).map_or(&[][..], Vec::as_slice),
            new_names.get(&n).map_or(&[][..], Vec::as_slice),
        );
        if left.len() < 2 && right.len() < 2 {
            continue;
        }
        for name in left.iter().filter(|name| !right.contains(name)) {
            if let Some(Some(other)) = new_by_name.get(name)
                && *other != n
            {
                out.push((at, o, *other));
            }
        }
        for name in right.iter().filter(|name| !left.contains(name)) {
            if let Some(Some(other)) = old_by_name.get(name)
                && *other != o
            {
                out.push((at, *other, n));
            }
        }
    }
    out
}

impl DataMap {
    /// `pairs` gives (pair index, old ordinal, new ordinal, basis).
    pub fn build(
        old: &Resolver<'_>,
        new: &Resolver<'_>,
        pairs: impl Iterator<Item = (u32, u32, u32, u8)>,
        use_names: bool,
    ) -> Self {
        let mut votes: HashMap<u64, Vec<(u64, u32)>> = HashMap::new();
        // Places read alike up to where the next begins, with other data
        // behind that: one of two such tables may stand for the other.
        let mut ends_differ: HashSet<u64> = HashSet::new();
        let pairs: Vec<(u32, u32, u32, u8)> = pairs.collect();
        let twinned = twinned_pairs(old, new, &pairs);
        let pairs: Vec<(u32, u32, u32)> =
            pairs.into_iter().map(|(at, o, n, _)| (at, o, n)).collect();
        let pairs = if use_names {
            with_aliases(old, new, pairs)
        } else {
            pairs
        };
        for (at, o, n) in pairs {
            let (of, nf) = (
                &old.features.functions[o as usize],
                &new.features.functions[n as usize],
            );
            if old.features.loose_of(of) != new.features.loose_of(nf) {
                continue;
            }
            let (left, right) = (
                old.features.references_of(of),
                new.features.references_of(nf),
            );
            if left.len() != right.len() {
                continue;
            }
            for (l, r) in left.iter().zip(right) {
                if l.kind != r.kind || l.instruction != r.instruction {
                    continue;
                }
                if old.identity(l.kind, l.target, l.width) != Identity::Other
                    || new.identity(r.kind, r.target, r.width) != Identity::Other
                {
                    continue;
                }
                // What lies there may not be what the code means.
                if takes_address(l) && old.one_copy(new, l.target, r.target, false)
                    || old.is_number(l.target)
                    || new.is_number(r.target)
                {
                    continue;
                }
                let (PlaceKind::Plain(left_place), PlaceKind::Plain(right_place)) = (
                    old.place(l.target, Some(l.access()), use_names),
                    new.place(r.target, Some(r.access()), use_names),
                ) else {
                    continue;
                };
                if !same_initial(left_place, right_place) {
                    continue;
                }
                let ends = |place: Option<&Place>| place.map(|place| place.open);
                if ends(left_place) != ends(right_place) {
                    ends_differ.insert(l.target);
                }
                let list = votes.entry(l.target).or_default();
                if !list.contains(&(r.target, at)) {
                    list.push((r.target, at));
                }
            }
        }
        let mut map = Self::from_votes(votes, &twinned, &ends_differ);
        for (side, resolver) in [old, new].into_iter().enumerate() {
            for place in resolver
                .features
                .places
                .iter()
                .filter(|place| place.open != 0)
            {
                map.open[side].insert((place.address, place.width), place.open);
                if let Some(key) = resolver.data_name_key(place.address) {
                    map.open_named[side].insert((key, place.width), place.open);
                }
            }
        }
        map
    }

    /// [`Self::open_differs`] for the places a data name's key gives.
    pub fn named_open_differs(&self, key: u64, width: u8) -> bool {
        self.open_named[0].get(&(key, width)) != self.open_named[1].get(&(key, width))
    }

    /// Whether the old place `old` and the new place `new`, accessed
    /// `width` bytes at a time, run to their next places over extents of
    /// different lengths, or with other data behind them: what each holds
    /// past its last byte that is not zero is not proven the same.
    pub fn open_differs(&self, old: u64, new: u64, width: u8) -> bool {
        self.open[0].get(&(old, width)) != self.open[1].get(&(new, width))
    }

    /// `twinned` lists the pairs whose votes anchor no place by
    /// themselves (see [`twinned_pairs`]), `ends_differ` the places no
    /// vote anchors.
    fn from_votes(
        votes: HashMap<u64, Vec<(u64, u32)>>,
        twinned: &HashSet<u32>,
        ends_differ: &HashSet<u64>,
    ) -> Self {
        let mut voted = HashMap::new();
        let mut conflicted = HashSet::new();
        // Each place's voting pairs, and whether one of them is proven
        // apart from its callers.
        let mut voters: HashMap<u64, (usize, bool)> = HashMap::new();
        let mut claimed: HashMap<u64, Option<u64>> = HashMap::new();
        for (place, list) in &votes {
            for (target, _) in list {
                claimed
                    .entry(*target)
                    .and_modify(|by| {
                        if *by != Some(*place) {
                            *by = None;
                        }
                    })
                    .or_insert(Some(*place));
            }
        }
        for (place, list) in &votes {
            let target = list[0].0;
            if list.iter().any(|(other, _)| *other != target) {
                conflicted.insert(*place);
                continue;
            }
            voted.insert(*place, target);
            let mut pairs: Vec<u32> = list.iter().map(|(_, pair)| *pair).collect();
            pairs.sort_unstable();
            pairs.dedup();
            let proven = pairs.iter().any(|pair| !twinned.contains(pair));
            voters.insert(*place, (pairs.len(), proven));
        }
        // One-to-one: places voted onto one target, or onto each other.
        let mut by_target: HashMap<u64, Vec<u64>> = HashMap::new();
        for (place, target) in &voted {
            by_target.entry(*target).or_default().push(*place);
        }
        for places in by_target.values().filter(|places| places.len() > 1) {
            conflicted.extend(places.iter().copied());
        }
        for (place, target) in &voted {
            if place != target && voted.get(target) == Some(place) {
                conflicted.insert(*place);
            }
        }
        voted.retain(|place, _| !conflicted.contains(place));
        let mut disputed: [HashMap<u64, Vec<(u64, u32)>>; 2] = Default::default();
        for (place, list) in &votes {
            for (target, pair) in list {
                if conflicted.contains(place) {
                    let votes = disputed[0].entry(*place).or_default();
                    votes.push((*target, *pair));
                }
                if claimed[target].is_none_or(|by| conflicted.contains(&by)) {
                    let votes = disputed[1].entry(*target).or_default();
                    votes.push((*place, *pair));
                }
            }
        }
        let anchors: BTreeMap<u64, u64> = voted
            .iter()
            .filter(|(place, _)| {
                !ends_differ.contains(*place)
                    && voters
                        .get(*place)
                        .is_some_and(|(count, proven)| *count >= 2 && *proven)
            })
            .map(|(place, target)| (*place, *target))
            .collect();
        let targets = anchors
            .iter()
            .map(|(place, target)| (*target, *place))
            .collect();
        Self {
            voted,
            conflicted,
            anchors,
            targets,
            claimed,
            disputed,
            open: Default::default(),
            open_named: Default::default(),
        }
    }

    /// Where the old place `old` lies in the new build, when the mapping
    /// places it.
    pub fn mapped(&self, old: u64) -> Option<u64> {
        if let Some(target) = self.anchors.get(&old) {
            return Some(*target);
        }
        if self.conflicted.contains(&old) {
            return None;
        }
        let below = self
            .anchors
            .range(..old)
            .next_back()
            .filter(|(anchor, _)| old - **anchor < MAX_DATA_SPAN)
            .and_then(|(anchor, target)| target.checked_add(old - anchor));
        let above = self
            .anchors
            .range(old.saturating_add(1)..)
            .next()
            .filter(|(anchor, _)| **anchor - old < MAX_DATA_SPAN)
            .and_then(|(anchor, target)| target.checked_sub(anchor - old));
        let target = match (below, above) {
            (Some(below), Some(above)) if below != above => return None,
            (below, above) => below.or(above)?,
        };
        // Another place's anchor, a vote that says otherwise, or a place
        // another old place's vote names: that one is no more placed than
        // this, so neither is (a static object of one name in many units,
        // whose neighbours moved).
        if self.targets.contains_key(&target)
            || self.voted.get(&old).is_some_and(|voted| *voted != target)
            || self.claimed.get(&target).is_some_and(|by| *by != Some(old))
        {
            return None;
        }
        Some(target)
    }

    /// Where a place lies in the other build when it keeps its distance from
    /// the anchors next to it, and they agree.
    fn beside_anchor(&self, is_new: bool, place: u64) -> Option<u64> {
        let anchors = if is_new { &self.targets } else { &self.anchors };
        let near = |(anchor, other): (&u64, &u64)| {
            (anchor.abs_diff(place) < MAX_DATA_SPAN)
                .then(|| other.wrapping_add(place.wrapping_sub(*anchor)))
        };
        let below = anchors.range(..place).next_back().and_then(near);
        let above = anchors.range(place..).next().and_then(near);
        match (below, above) {
            (Some(below), Some(above)) if below != above => None,
            (below, above) => below.or(above),
        }
    }

    /// Where the votes of the pairs other than `own` put a place in the
    /// other build, for one the mapping does not place: at the address more
    /// of them name than any other, or (`Some(None)`) at several alike.
    /// `None` when none of them names the place. That proves nothing; it
    /// says which place is not to be taken for it.
    pub fn elsewhere(&self, is_new: bool, place: u64, own: Option<u32>) -> Option<Option<u64>> {
        let Some(list) = self.disputed[usize::from(is_new)].get(&place) else {
            let by = if is_new {
                self.claimed.get(&place).copied().flatten()
            } else {
                self.voted.get(&place).copied()
            };
            return by.map(Some);
        };
        let mut counts: BTreeMap<u64, usize> = BTreeMap::new();
        for (other, _) in list.iter().filter(|(_, pair)| Some(*pair) != own) {
            *counts.entry(*other).or_default() += 1;
        }
        let most = *counts.values().max()?;
        // One pair against another: which of them changed, the layout says.
        if most == 1
            && let Some(near) = self.beside_anchor(is_new, place)
        {
            return Some(Some(near));
        }
        let mut best = counts.iter().filter(|(_, count)| **count == most);
        let first = best.next().map(|(other, _)| *other);
        Some(first.filter(|_| best.next().is_none()))
    }

    /// The old place the mapping puts at the new place `new`, if any.
    pub fn covering(&self, new: u64) -> Option<u64> {
        if let Some(old) = self.targets.get(&new) {
            return Some(*old);
        }
        let below = self
            .targets
            .range(..new)
            .next_back()
            .filter(|(target, _)| new - **target < MAX_DATA_SPAN)
            .and_then(|(target, anchor)| anchor.checked_add(new - target));
        let above = self
            .targets
            .range(new.saturating_add(1)..)
            .next()
            .filter(|(target, _)| **target - new < MAX_DATA_SPAN)
            .and_then(|(target, anchor)| anchor.checked_sub(target - new));
        [below, above]
            .into_iter()
            .flatten()
            .find(|old| self.mapped(*old) == Some(new))
    }
}

/// Set on the tag of a reference key when the reference names something
/// the mapping of the two builds does not place: a function with no pair
/// and no name, code that starts no function, a place the data mapping
/// leaves unmapped, or data that points at one of these. Such keys compare
/// by what the place or code holds, so equal keys say the code is the
/// same, not that the references correspond.
pub(crate) const UNPROVEN: u8 = 0x80;

/// Set on the tag of a reference key whose place compares as a whole
/// object only on the assumption that code reads an object within its
/// data symbol's size (see `Place::sized`): an equal key holds on that
/// assumption, which the pair then states.
pub(crate) const ASSUMED: u8 = 0x40;

/// Set on the tag of a reference key that is, or whose place points to,
/// text compared up to its NUL: an equal key holds on the assumption that
/// code reads text only up to its terminator, which the pair then states.
pub(crate) const TERMINATED: u8 = 0x20;

/// Set, with [`UNPROVEN`], on the tag of a key that lacks data a limit kept
/// from being read or compared (see `FeaturesHeader::places_cut` and
/// `Limits::group`), and on every key made of it: it may differ from the
/// other build's though nothing changed, and equal it though something did.
const CUT: u8 = 0x10;

/// What a comparison of two references, or of what they name, says. Every
/// limit, cycle and cache has its say through [`Verdict::and`], so none can
/// take back a difference that was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Verdict {
    Same,
    /// No difference was found, and that there is none is not proven.
    Unproven,
    Different,
}

impl Verdict {
    /// What two comparisons say together: a difference either finds is
    /// final, and a doubt only takes from what was the same.
    fn and(self, other: Self) -> Self {
        self.max(other)
    }

    /// What two keys say of what they name. Not for keys that lack data a
    /// limit kept from being read ([`CUT`]): see [`compare_references`].
    fn of_keys(left: (u8, u64), right: (u8, u64)) -> Self {
        if left.1 != right.1 || (left.0 ^ right.0) & !(UNPROVEN | CUT) != 0 {
            Self::Different
        } else if (left.0 | right.0) & (UNPROVEN | CUT) != 0 {
            Self::Unproven
        } else {
            Self::Same
        }
    }
}

/// The qualifiers that carry an assumption.
pub(crate) const ASSUMPTIONS: u8 = ASSUMED | TERMINATED;

/// Set in `Pair::assumes`, and in no key: the code refers to data a running
/// program may write, or to data that leads there. Both builds have the same
/// object there with the same initial content (its bytes, and what its
/// pointers name). What it holds when the code runs is what the code that
/// writes it stored, and where that differs, it has a row of its own.
pub(crate) const WRITABLE: u8 = 1;

/// What a row says of [`WRITABLE`] data.
pub(crate) const WRITABLE_STATE: &str = "same_object_same_initial_content";

/// The tag bits that qualify a key rather than say what it names.
pub(crate) const QUALIFIERS: u8 = UNPROVEN | ASSUMPTIONS | CUT;

/// The assumption a pair rests on when a key carries [`ASSUMED`].
pub(crate) const SYMBOL_SIZE_ASSUMPTION: &str = "an address at an object's start is that object's, and objects are read within their symbol size";

/// The assumption a pair rests on when a key carries [`TERMINATED`].
pub(crate) const TERMINATOR_ASSUMPTION: &str = "text is read up to its terminator";

/// The assumptions the qualifiers `bits` carry, each once.
pub(crate) fn assumptions(bits: u8) -> Vec<&'static str> {
    [
        (ASSUMED, SYMBOL_SIZE_ASSUMPTION),
        (TERMINATED, TERMINATOR_ASSUMPTION),
    ]
    .into_iter()
    .filter(|(bit, _)| bits & bit != 0)
    .map(|(_, text)| text)
    .collect()
}

/// The tag of a read-only place that holds no pointer: a constant the code
/// reads from memory (a float, a mask, a table of numbers), which compares
/// as a constant, not as a data reference.
pub(crate) const READ_ONLY_VALUE: u8 = 12;

/// The tag of a function of the image with no pair, keyed by its name: never
/// the key of an import of that name (tag 3), as a call into the image's
/// own copy of a function runs other code than a call through the import
/// (a runtime linked statically in one build and dynamically in the other).
const LOCAL_NAME: u8 = 7;

/// The tag of a call into an ambiguous group whose members all do the
/// same, keyed by what they do.
const GROUP: u8 = 13;

/// The tag of an indirect function, keyed by its resolver.
const INDIRECT: u8 = 14;

/// The tag of [`Identity::Runtime`].
pub(crate) const RUNTIME: u8 = 15;

/// How one build's references are keyed for comparison with the other's.
pub(crate) struct KeyContext<'k, 'a> {
    pub resolver: &'k Resolver<'a>,
    pub pair_of: &'k dyn Fn(u32) -> Option<u32>,
    pub name_of: &'k dyn Fn(u32) -> Option<u64>,
    pub use_names: bool,
    pub map: &'k DataMap,
    /// The old build's side: places are keyed by where the map puts them.
    pub is_old: bool,
    /// Keys of code with no pair already computed, by function ordinal
    /// or piece address and depth.
    pub deep: &'k DeepKeys,
    /// Whether a pair (by index) rests on a virtual table slot alone: it
    /// says which function the slot holds, so a table that points to it
    /// is not proven by it.
    pub slot_only: &'k dyn Fn(u32) -> bool,
    /// Per function with no pair: the key every member of its ambiguous
    /// group shares, when every member in both builds has the same code,
    /// constants and proven references (see `group_keys`).
    pub group_key: &'k dyn Fn(u32) -> Option<u64>,
    /// Whether a pair (by index) rests on its callers' evidence and is not
    /// proven by its own code and data (see [`rests_on_callers`]): a call
    /// or pointer to it is not proven to name the same function.
    pub dependent: &'k dyn Fn(u32) -> bool,
}

/// The keys of places, by their index in the table.
#[derive(Default)]
struct PlaceKeys {
    /// Per place, one more than where its key is; zero where it is not known.
    at: Vec<u32>,
    keys: Vec<(u8, u64)>,
}

impl PlaceKeys {
    fn get(&self, place: u32) -> Option<(u8, u64)> {
        let at = self.at.get(place as usize)?.checked_sub(1)?;
        self.keys.get(at as usize).copied()
    }

    /// Keep the key of one of `places` places.
    fn insert(&mut self, places: usize, place: u32, key: (u8, u64)) {
        self.at.resize(places, 0);
        self.keys.push(key);
        self.at[place as usize] = self.keys.len() as u32;
    }
}

/// Code with no pair: whether it is a piece outside every function, its
/// address or its function's number, and its depth.
type CodeAt = (bool, u64, u32);

/// See [`KeyContext::deep`].
#[derive(Default)]
pub(crate) struct DeepKeys {
    /// With [`CUT`] where it lacks data.
    keys: RefCell<HashMap<CodeAt, (u8, u64)>>,
    /// The key of each place a pointer in data names, by the depth of the
    /// code that leads to it.
    places: RefCell<[PlaceKeys; MAX_DEPTH as usize + 2]>,
    /// The key of each place code refers to, by its address, how the code
    /// reads it and the depth of the code.
    read: RefCell<HashMap<ReadPlace, (u8, u64)>>,
    /// The key of each place of no proven extent that such a place points
    /// to (see [`KeyContext::place`]).
    behind: RefCell<HashMap<(u64, u32), (u8, u64)>>,
    /// What was read of data a limit cut, side by side with the other
    /// build's (kept by the old build's keys).
    unsaid: RefCell<Unsaid>,
    /// Whether data is followed no further than no limit applies: the object
    /// the code names, those its pointers name, and no more.
    is_near: bool,
    /// The keys of that kind, where these lack data.
    near: OnceCell<Box<DeepKeys>>,
    /// The objects pointers lead into, by address and level, as near keys
    /// take them (see [`KeyContext::near_pointed`]).
    whole: RefCell<HashMap<(u64, u32), (u8, u64)>>,
    /// Whether code with no pair is keyed with where the data mapping
    /// puts the places it reads. Only to choose among rivals for a pair:
    /// the layout tells apart the copies of one function that each unit
    /// defines with an object of its own, but proves nothing of what
    /// they hold, so a pair's changes are never keyed by it.
    placed: bool,
    /// Where nothing is keyed by where it lies, neither by where the data
    /// mapping puts it nor by its distance from a name: the objects in which
    /// an offset counts all the same (see [`Resolver::lasting_objects`]).
    unplaced: Option<Rc<HashMap<u64, u64>>>,
}

/// A place's address, how code reads it (see [`Reference::access`]) and
/// the depth of that code.
type ReadPlace = (u64, Option<(u8, u16)>, u32);

impl DeepKeys {
    /// The key of a place of the table, if it is known.
    fn pointed(&self, place: u32, level: u32) -> Option<(u8, u64)> {
        self.places.borrow().get(level as usize)?.get(place)
    }

    /// Keys that choose among rivals for a pair (see `placed`).
    pub fn placed() -> Self {
        Self {
            placed: true,
            ..Self::default()
        }
    }

    /// Keys of what there is to read alone (see `unplaced`).
    fn unplaced(lasting: HashMap<u64, u64>) -> Self {
        Self {
            unplaced: Some(Rc::new(lasting)),
            ..Self::default()
        }
    }

    /// The keys no limit takes anything from (see `is_near`).
    fn near(&self) -> &Self {
        if self.is_near {
            return self;
        }
        self.near.get_or_init(|| {
            Box::new(Self {
                is_near: true,
                placed: self.placed,
                unplaced: self.unplaced.clone(),
                ..Self::default()
            })
        })
    }
}

/// How deep code with no pair is compared through what it refers to:
/// beyond this, by its instructions alone.
const MAX_DEPTH: u32 = 3;

/// See [`member_key`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Member {
    key: u64,
    proven: bool,
    cut: bool,
}

/// What a function is, as rivals for one pair compare: its instructions
/// with their operands, its constants, and the key of each reference
/// (see [`reference_keys`]); and whether every one of those references is
/// proven, or some key lacks data a limit left out. None for code that could
/// not be read.
#[allow(clippy::too_many_arguments)]
fn member_key(
    side: &Side<'_>,
    ordinal: u32,
    pair_of: &dyn Fn(u32) -> Option<u32>,
    slot_only: &dyn Fn(u32) -> bool,
    dependent: &dyn Fn(u32) -> bool,
    use_names: bool,
    map: &DataMap,
    is_old: bool,
    deep: &DeepKeys,
) -> Option<Member> {
    if !side.usable(ordinal as usize) {
        return None;
    }
    let features = side.features;
    let function = &features.functions[ordinal as usize];
    let mut hash = Hash::new(b'M');
    hash.u64(function.strict_hash);
    hash.u32(function.constant_count);
    for constant in features.constants_of(function) {
        hash.u64(*constant);
    }
    let mut cut = false;
    let mut proven = !side.resolver.holds_far_address(function);
    let keys = side.keys(
        ordinal,
        pair_of,
        slot_only,
        &|_| None,
        dependent,
        use_names,
        map,
        is_old,
        deep,
    );
    for (key, reference) in keys.iter().zip(features.references_of(function)) {
        proven &= key.0 & UNPROVEN == 0;
        cut |= key.0 & CUT != 0;
        hash.byte(key.0);
        hash.u64(key.1);
        if deep.is_near {
            continue;
        }
        match side.resolver.run_key(reference) {
            Some(run) => hash.u64(run),
            None => (proven, cut) = (false, true),
        }
    }
    Some(Member {
        key: hash.finish(),
        proven,
        cut,
    })
}

/// Per function of each build: the key of the ambiguous group it is a
/// member of, when every member in both builds keys alike with every
/// reference proven ([`member_key`]). A call into such a group runs the
/// same code whichever member it reaches.
#[allow(clippy::too_many_arguments)]
fn group_keys(
    old: &Side<'_>,
    new: &Side<'_>,
    groups: &[(Vec<u32>, Vec<u32>)],
    old_pair: &[Option<u32>],
    new_pair: &[Option<u32>],
    slot_pairs: &[bool],
    dependent_pairs: &[bool],
    use_names: bool,
    map: &DataMap,
) -> (HashMap<u32, u64>, HashMap<u32, u64>) {
    let old_of = |ordinal: u32| old_pair.get(ordinal as usize).copied().flatten();
    let new_of = |ordinal: u32| new_pair.get(ordinal as usize).copied().flatten();
    let slot_only = |pair: u32| slot_pairs.get(pair as usize).copied().unwrap_or(false);
    let dependent = |pair: u32| dependent_pairs.get(pair as usize).copied().unwrap_or(false);
    let (old_deep, new_deep) = (DeepKeys::default(), DeepKeys::default());
    let (mut old_keys, mut new_keys) = (HashMap::new(), HashMap::new());
    for (olds, news) in groups {
        let members = || {
            let olds = olds.iter().map(|o| (old, *o));
            olds.chain(news.iter().map(|n| (new, *n)))
        };
        let mut keys = olds
            .iter()
            .map(|o| {
                member_key(
                    old, *o, &old_of, &slot_only, &dependent, use_names, map, true, &old_deep,
                )
            })
            .chain(news.iter().map(|n| {
                member_key(
                    new, *n, &new_of, &slot_only, &dependent, use_names, map, false, &new_deep,
                )
            }));
        let Some(Some(first @ Member { proven: true, .. })) = keys.next() else {
            continue;
        };
        let alike = |(side, member): (&Side<'_>, u32)| {
            let references = |side: &Side<'_>, member: u32| {
                let function = &side.features.functions[member as usize];
                side.features.references_of(function).to_vec()
            };
            same_graph(
                (&old.resolver, &references(old, olds[0])),
                (&side.resolver, &references(side, member)),
            )
        };
        if keys.all(|key| key == Some(first)) && members().skip(1).all(alike) {
            old_keys.extend(olds.iter().map(|o| (*o, first.key)));
            new_keys.extend(news.iter().map(|n| (*n, first.key)));
        }
    }
    (old_keys, new_keys)
}

/// What a function's instructions hash to, for a function with no pair.
pub(crate) fn code_hash(features: &Features, ordinal: u32) -> u64 {
    let function = &features.functions[ordinal as usize];
    let mut hash = Hash::new(b'K');
    for token in features.loose_of(function) {
        hash.u32(*token);
    }
    hash.finish()
}

impl KeyContext<'_, '_> {
    /// A function with no pair and no name is keyed by its instructions
    /// and, to a bounded depth, by the keys of its own references: equal
    /// keys mean the same code reading the same data, all the way down.
    /// A member of an ambiguous group every member of which, in both
    /// builds, does the same (see [`KeyContext::group_key`]) is keyed by
    /// what they all do, proven: whichever member is called, the same code
    /// runs.
    /// An import's stub is the import, where versions tell its entries
    /// apart or leave them unproven (see [`Resolver::stub_import`]).
    fn function(&self, ordinal: u32, level: u32) -> (u8, u64) {
        if let Some((import, unproven)) = self.resolver.stub_import(ordinal) {
            return (if unproven { 3 | UNPROVEN } else { 3 }, import);
        }
        match (self.pair_of)(ordinal) {
            Some(pair) if (self.dependent)(pair) => (1 | UNPROVEN, u64::from(pair)),
            Some(pair) => (1, u64::from(pair)),
            None => (self.name_of)(ordinal).map_or_else(
                || {
                    if let Some(key) = (self.group_key)(ordinal) {
                        return (GROUP, key);
                    }
                    let features = self.resolver.features;
                    let function = &features.functions[ordinal as usize];
                    let (cut, key) = self.deep(
                        (false, u64::from(ordinal)),
                        code_hash(features, ordinal),
                        features.references_of(function),
                        level,
                    );
                    (2 | UNPROVEN | cut, key)
                },
                |name| (LOCAL_NAME, name),
            ),
        }
    }

    /// What a resolver returns, by the resolver's own `key`: a function
    /// apart from the resolver.
    fn indirect(&self, key: (u8, u64)) -> (u8, u64) {
        let mut hash = Hash::new(b'I');
        hash.byte(key.0 & !QUALIFIERS);
        hash.u64(key.1);
        (INDIRECT | key.0 & QUALIFIERS, hash.finish())
    }

    /// Code keyed by `seed` (its instructions) and the keys of its
    /// references one level down.
    fn deep(&self, at: (bool, u64), seed: u64, references: &[Reference], level: u32) -> (u8, u64) {
        if let Some(key) = self.deep.keys.borrow().get(&(at.0, at.1, level)) {
            return *key;
        }
        let mut hash = Hash::new(b'K');
        let mut cut = 0;
        hash.u64(seed);
        if level >= MAX_DEPTH {
            hash.byte(0xff);
        } else {
            let keys = self.keys_of(references, level + 1);
            for (reference, key) in references.iter().zip(keys) {
                hash.u32(reference.instruction);
                hash.byte(reference.kind as u8);
                cut |= key.0 & CUT;
                hash.byte(key.0);
                hash.u64(key.1);
            }
        }
        let key = (cut, hash.finish());
        self.deep.keys.borrow_mut().insert((at.0, at.1, level), key);
        key
    }

    /// The key of each of a body's references.
    fn keys_of(&self, references: &[Reference], level: u32) -> Vec<(u8, u64)> {
        let identity = |reference: &Reference| {
            let resolver = self.resolver;
            resolver.identity(reference.kind, reference.target, reference.width)
        };
        let identities: Vec<Identity> = references.iter().map(identity).collect();
        self.keys_at(&identities, references, level)
    }

    /// These keys without what a limit may leave out (see
    /// [`DeepKeys::near`]).
    fn near(&self) -> Self {
        Self {
            deep: self.deep.near(),
            ..*self
        }
    }

    /// Code a call or jump goes to that starts no function: a place
    /// inside a function, by that function and the offset; a piece of
    /// code outside every function, by what it holds (unproven).
    fn code_at(&self, target: u64, level: u32, order: u64) -> (u8, u64) {
        let features = self.resolver.features;
        if let Some(ordinal) = features.function_holding(target) {
            let (tag, key) = self.function(ordinal, level);
            let mut hash = Hash::new(b'O');
            hash.u64(key);
            hash.u64(target - features.functions[ordinal as usize].address);
            return (10 | (tag & QUALIFIERS), hash.finish());
        }
        if let Some(piece) = features.piece_at(target) {
            let (cut, key) = self.deep(
                (true, target),
                piece.code,
                features.references_of_piece(piece),
                level,
            );
            return (8 | UNPROVEN | cut, key);
        }
        (11 | UNPROVEN, order)
    }

    fn keys_at(
        &self,
        identities: &[Identity],
        references: &[Reference],
        level: u32,
    ) -> Vec<(u8, u64)> {
        let mut code: HashMap<u64, u64> = HashMap::new();
        identities
            .iter()
            .zip(references)
            .map(|(identity, reference)| {
                // A call through a copied pointer reads the copy.
                let copied = (!matches!(reference.kind, RefKind::Call | RefKind::Jump)
                    && matches!(identity, Identity::Other | Identity::String(_)))
                .then(|| {
                    self.resolver
                        .copied_import(reference.target, reference.width)
                })
                .flatten();
                if let Identity::Runtime(name) = identity {
                    let unproven = if reference.indexed { UNPROVEN } else { 0 };
                    return (RUNTIME | unproven, *name);
                }
                let (tag, key) = Self::copied_import(copied, || {
                    self.reference_key(*identity, reference, level, &mut code)
                });
                // What lies at an address a register is added to is not
                // proven to be what the code reads, whatever it is (see
                // `Reference::indexed`).
                let unproven = if reference.indexed || self.resolver.may_name_a_copy(reference) {
                    UNPROVEN
                } else {
                    0
                };
                let key = (tag | unproven, key);
                match self.resolver.slot_symbol(reference) {
                    Some(symbol) => Self::through_slot(symbol, key),
                    None => key,
                }
            })
            .collect()
    }

    /// A place in a variable the loader copies into the image (see
    /// [`Resolver::copied_import`]), keyed as a named place is; `place`
    /// gives the key of any other place.
    fn copied_import(
        copied: Option<(Option<u64>, bool)>,
        place: impl FnOnce() -> (u8, u64),
    ) -> (u8, u64) {
        let Some((key, proven)) = copied else {
            return place();
        };
        let (tag, key) = key.map_or_else(place, |key| (6, key));
        (if proven { tag } else { tag | UNPROVEN }, key)
    }

    /// A reference through a slot bound to a symbol of the image's own
    /// (see [`Resolver::slot_symbol`]), keyed as what the slot holds in the
    /// image is (`key`) and by the symbol's key where the reference is
    /// proven to be looked up alike in both builds; unproven otherwise.
    fn through_slot(symbol: Option<u64>, key: (u8, u64)) -> (u8, u64) {
        match symbol {
            Some(symbol) => {
                let mut hash = Hash::new(b'G');
                hash.u64(key.1);
                hash.u64(symbol);
                (key.0, hash.finish())
            }
            None => (key.0 | UNPROVEN, key.1),
        }
    }

    /// What a key that may lack data is keyed by: the code or the place, and
    /// what else the key takes in. `None` for a key that lacks none.
    fn names(&self, reference: &Reference) -> Option<(u64, Node)> {
        let (resolver, target) = (self.resolver, reference.target);
        let features = resolver.features;
        let label = |kind: u8, more: u64| {
            let mut hash = Hash::new(kind);
            hash.u64(more);
            hash.finish()
        };
        let function = |ordinal: u32| Node::Code(false, u64::from(ordinal));
        match resolver.identity(reference.kind, target, reference.width) {
            Identity::Function(ordinal) => Some((label(b'f', 0), function(ordinal))),
            Identity::Indirect(ordinal) => Some((label(b'i', 0), function(ordinal))),
            Identity::Other if matches!(reference.kind, RefKind::Call | RefKind::Jump) => {
                if let Some(ordinal) = features.function_holding(target) {
                    let offset = target - features.functions[ordinal as usize].address;
                    Some((label(b'o', offset), function(ordinal)))
                } else {
                    let piece = features.piece_at(target)?;
                    Some((label(b'p', 0), Node::Code(true, piece.address)))
                }
            }
            Identity::Other => match resolver.slot_function(reference) {
                Some(ordinal) => Some((label(b's', 0), function(ordinal))),
                None => {
                    let symbol = self.keyed_by_place(reference)?;
                    let place = Node::Place(target, Some(reference.access()), false);
                    let bound = label(symbol.map_or(b'd', |_| b'b'), symbol.unwrap_or(0));
                    Some((bound, place))
                }
            },
            _ => None,
        }
    }

    /// The same for a pointer in data that names no data.
    fn function_named(&self, pointer: u64) -> Option<(u64, Node)> {
        let node = |ordinal: u32| Node::Code(false, u64::from(ordinal));
        match self.resolver.target(RefKind::Data, pointer, 0) {
            Target::Function(ordinal) => Some((0, node(ordinal))),
            Target::Indirect(_, ordinal) => Some((1, node(ordinal))),
            _ => None,
        }
    }

    /// The references of code with no pair, and what its own instructions
    /// are keyed by.
    fn body(&self, piece: bool, at: u64) -> Option<(&[Reference], u64)> {
        let features = self.resolver.features;
        if piece {
            let piece = features.piece_at(at)?;
            return Some((features.references_of_piece(piece), piece.code));
        }
        let ordinal = u32::try_from(at).ok()?;
        let function = features.functions.get(ordinal as usize)?;
        Some((
            features.references_of(function),
            code_hash(features, ordinal),
        ))
    }

    /// Whether a reference is keyed by the place it refers to (see
    /// [`Self::reference_key`]), and by which symbol its slot is bound.
    fn keyed_by_place(&self, reference: &Reference) -> Option<Option<u64>> {
        let (resolver, target) = (self.resolver, reference.target);
        let copied = resolver.copied_import(target, reference.width);
        let place = !matches!(reference.kind, RefKind::Call | RefKind::Jump)
            && resolver.identity(reference.kind, target, reference.width) == Identity::Other
            && !copied.is_some_and(|(key, _)| key.is_some())
            && (reference.indexed || !resolver.is_number(target))
            && resolver.slot_function(reference).is_none();
        place.then(|| resolver.slot_symbol(reference).flatten())
    }

    fn reference_key(
        &self,
        identity: Identity,
        reference: &Reference,
        level: u32,
        code: &mut HashMap<u64, u64>,
    ) -> (u8, u64) {
        match identity {
            Identity::Function(ordinal) => self.function(ordinal, level),
            Identity::Indirect(resolver) => self.indirect(self.function(resolver, level)),
            Identity::Import(name)
                if self
                    .resolver
                    .slot_unproven(reference.kind, reference.target) =>
            {
                (3 | UNPROVEN, name)
            }
            Identity::Import(name) => (3, name),
            Identity::Runtime(name) => (RUNTIME, name),
            Identity::String(text) => (4 | TERMINATED, text),
            Identity::Other if matches!(reference.kind, RefKind::Call | RefKind::Jump) => {
                let next = code.len() as u64;
                let order = *code.entry(reference.target).or_insert(next);
                self.code_at(reference.target, level, order)
            }
            Identity::Other if !reference.indexed && self.resolver.is_number(reference.target) => {
                Self::number(reference.target)
            }
            Identity::Other => {
                let place = self.place(reference.target, Some(reference.access()), level);
                // A call or jump through a slot of the image's own function
                // the reference does not prove, or that no name binds: by
                // that function, wherever each linker put the slot, and no
                // better proven than the slot's place is.
                let own = self.resolver.own_unproven(reference.kind, reference.target);
                let unproven = if own { UNPROVEN } else { 0 };
                let (tag, key) = match self.resolver.slot_function(reference) {
                    Some(ordinal) => {
                        // Not the function's own key: that is the key of
                        // the slot of an indirect function it resolves,
                        // where a call reaches what it returns.
                        let (tag, key) = self.function(ordinal, level);
                        let mut hash = Hash::new(b'H');
                        hash.u64(key);
                        (tag | place.0 & QUALIFIERS, hash.finish())
                    }
                    None => place,
                };
                (tag | unproven, key)
            }
        }
    }

    /// What a place that is no function, import or string is and holds,
    /// before what its pointers name (see [`Self::place`]). A plain place
    /// the mapping does not place is keyed by what it holds alone, and
    /// unproven.
    fn place_head(&self, target: u64, access: Option<(u8, u16)>, level: u32) -> PlaceHead<'_> {
        // The whole of an object, which the pointer into it places.
        if entire_object(target).is_some() {
            return match self.resolver.features.place_pointed(target) {
                Some(place) => {
                    let unproven = if place.whole { 0 } else { UNPROVEN };
                    PlaceHead::Holds(7 | ASSUMED | unproven, 0, place)
                }
                None => PlaceHead::Key(7 | UNPROVEN | CUT, 0),
            };
        }
        if target == TLS_UNKNOWN {
            return PlaceHead::Key(9 | UNPROVEN, 0);
        }
        let place = match self.resolver.place(target, access, self.use_names) {
            PlaceKind::Named(_, initial)
                if let Some(lasting) = &self.deep.unplaced
                    && !self.resolver.is_told_by_name(target, lasting) =>
            {
                PlaceKind::Plain(initial)
            }
            place => place,
        };
        let (tag, key, initial) = match place {
            // Read-only bytes that may not be all the code reads (see
            // `Place::whole`): equal content is not proven to correspond.
            // Text, keyed as a string is (see `Place::text`).
            PlaceKind::ReadOnly(place) if place.text => {
                let whole = place.whole || self.resolver.is_closed_text(place);
                let unproven = if whole { 0 } else { UNPROVEN };
                let start = if whole && !place.whole { ASSUMED } else { 0 };
                return PlaceHead::Key(4 | TERMINATED | start | unproven, place.content);
            }
            PlaceKind::ReadOnly(place) => {
                let tag = if self.resolver.features.pointers_of(place).is_empty() {
                    READ_ONLY_VALUE
                } else {
                    7
                };
                let tag = if place.whole { tag } else { tag | UNPROVEN };
                (tag, 0, place)
            }
            PlaceKind::Named(key, initial) => match initial {
                // As for a plain place below: open extents of different
                // lengths, or with other data behind them, prove nothing past
                // the bytes that are equal. A place with none holds all the
                // function reads.
                Some(initial)
                    if initial.open != 0 && self.map.named_open_differs(key, initial.width) =>
                {
                    (6 | UNPROVEN, key, initial)
                }
                Some(initial) => (6, key, initial),
                None => return PlaceHead::Key(6 | self.unread(target), key),
            },
            PlaceKind::Plain(initial) => {
                // Within the key of code no pair names (`level` above 0),
                // which never proves that two references correspond, a
                // place is keyed by what it holds alone: where the mapping
                // puts it would tell apart the copies of one function that
                // each unit defines with an object of its own (a function
                // and the static object it returns, from a header many
                // units include), when nothing says which copy is which.
                // Choosing among rivals for a pair, it still may (see
                // `DeepKeys::placed`).
                // The old place and the new one the mapping puts it at.
                let mapped = if self.deep.unplaced.is_some() || level > 0 && !self.deep.placed {
                    None
                } else if self.is_old {
                    self.map.mapped(target).map(|new| (target, new))
                } else {
                    self.map.covering(target).map(|old| (old, target))
                };
                let (tag, at) = match mapped {
                    Some((_, new)) => (5, new),
                    None => (9 | UNPROVEN, 0),
                };
                match initial {
                    // Equal bytes over open extents of different lengths
                    // (an object the next place follows after another
                    // gap, or one that grew by trailing zeros), or with other
                    // data behind the next place (which may be a part of the
                    // object that other code reads): nothing says what lies
                    // past them is the same.
                    Some(initial)
                        if initial.open != 0
                            && mapped.is_some_and(|(old, new)| {
                                self.map.open_differs(old, new, initial.width)
                            }) =>
                    {
                        (tag | UNPROVEN, at, initial)
                    }
                    Some(initial) => (tag, at, initial),
                    // No place holds the target: data the code reads in an
                    // executable segment of an image without section
                    // headers, where nothing says where it ends. Where it
                    // lies says nothing of what it holds, so the reference
                    // is not proven to correspond.
                    None if self.in_headerless_code(target) => {
                        return PlaceHead::Key(tag | UNPROVEN, at);
                    }
                    None => return PlaceHead::Key(tag | self.unread(target), at),
                }
            }
        };
        let assumed =
            if initial.sized { ASSUMED } else { 0 } | if initial.text { TERMINATED } else { 0 };
        PlaceHead::Holds(tag | assumed, key, initial)
    }

    /// A place the code refers to, by what it is and holds and by what each
    /// pointer in it names, through data to the end (see [`Self::pointed`]).
    fn place(&self, target: u64, access: Option<(u8, u16)>, level: u32) -> (u8, u64) {
        let at = (target, access, level);
        if let Some(key) = self.deep.read.borrow().get(&at) {
            return *key;
        }
        let key = self.place_with(target, access, level, &|pointee, place| {
            if self.deep.is_near {
                return self.near_pointed(pointee, place, level);
            }
            if self.bounded(pointee, place, level) {
                return self.pointed(pointee, place, level);
            }
            let known = self.deep.behind.borrow().get(&(pointee, level)).copied();
            known.unwrap_or_else(|| {
                let key = self.place_with(pointee, None, level, &|deeper, place| {
                    self.pointed(deeper, place, level)
                });
                let mut behind = self.deep.behind.borrow_mut();
                behind.insert((pointee, level), key);
                key
            })
        });
        self.deep.read.borrow_mut().insert(at, key);
        key
    }

    /// The key of the data a pointer in what the code refers to names, by
    /// what it is and holds and what its pointers name, data aside: all of it
    /// is read whatever the limits. A pointer into an object names the whole
    /// of it.
    fn near_pointed(&self, target: u64, place: Option<u32>, level: u32) -> (u8, u64) {
        if let Some(key) = place.and_then(|at| self.deep.pointed(at, level)) {
            return key;
        }
        let features = self.resolver.features;
        let inside = place.is_some_and(|at| features.places[at as usize].view == INSIDE);
        let key = self.place_with(target, None, level, &|deeper, _| {
            if !inside {
                return (0, 0);
            }
            // The object once, however many pointers lead into it.
            if let Some(key) = self.deep.whole.borrow().get(&(deeper, level)) {
                return *key;
            }
            let key = match self.held(deeper, None, level, true).0 {
                PlaceHead::Key(tag, key) => (tag, key),
                PlaceHead::Holds(..) => self.place_with(deeper, None, level, &|_, _| (0, 0)),
            };
            self.deep.whole.borrow_mut().insert((deeper, level), key);
            key
        });
        if let Some(at) = place {
            let table = self.resolver.features.places.len();
            self.deep.places.borrow_mut()[level as usize].insert(table, at, key);
        }
        key
    }

    /// Whether the data a pointer names (`place` of the table) is keyed by
    /// itself. Of data of no proven extent, bytes that may run into its
    /// neighbour's still count right behind the place code refers to: more
    /// likely than not they are its own, and where they differ the row says
    /// so.
    fn bounded(&self, pointee: u64, place: Option<u32>, level: u32) -> bool {
        place.is_some_and(|place| self.resolver.features.places[place as usize].whole)
            || !matches!(self.place_head(pointee, None, level),
                PlaceHead::Holds(tag, _, place) if tag & UNPROVEN != 0 && !place.whole)
    }

    /// See [`Self::place`]: `data` keys the data its pointers name, by
    /// address and by place in the table.
    fn place_with(
        &self,
        target: u64,
        access: Option<(u8, u16)>,
        level: u32,
        data: &dyn Fn(u64, Option<u32>) -> (u8, u64),
    ) -> (u8, u64) {
        let (mut tag, key, initial) = match self.place_head(target, access, level) {
            PlaceHead::Key(tag, key) => return (tag, key),
            PlaceHead::Holds(tag, key, initial) => (tag, key, initial),
        };
        let mut hash = Hash::new(b'R');
        hash.u64(key);
        hash.u64(initial.content);
        for (target, pointee) in self.pointees(initial, level) {
            let (pointee_tag, value) = match pointee {
                Pointee::Key(tag, value) => (tag, value),
                Pointee::Data(qualifiers, place) => {
                    let (tag, value) = data(target, place);
                    (tag | qualifiers, value)
                }
            };
            // Whether a pointee is proven is the place's qualifier, not
            // what it holds: the same pointee proven in one build only
            // leaves the place unproven, not different.
            tag |= pointee_tag & QUALIFIERS;
            hash.byte(pointee_tag & !(UNPROVEN | CUT));
            hash.u64(value);
        }
        (tag, hash.finish())
    }

    /// The key of the data a pointer in data names, by what it holds and
    /// what each pointer in it names in turn. Places whose pointers lead
    /// back to them (a list, a type's information and its virtual table)
    /// are keyed together, each by the graph of them seen from itself. Equal
    /// keys mean that following the same pointers gives the same values, not
    /// that two paths meet at one object in both builds or in neither: that
    /// is left to [`Graphs`]. A place of no proven extent, whose bytes may be
    /// its neighbour's, is unproven and keyed by where it lies alone. `place`
    /// is the data's place in the table, `None` where it has none.
    fn pointed(&self, target: u64, place: Option<u32>, level: u32) -> (u8, u64) {
        let Some(root) = place else {
            return match self.place_head(target, None, level) {
                PlaceHead::Key(tag, key) => (tag, key),
                PlaceHead::Holds(..) => (UNPROVEN | CUT, 0),
            };
        };
        let known = |at: u32| self.deep.pointed(at, level);
        let complete = |target: u64, place: Option<u32>| match place {
            Some(place) => known(place).unwrap_or((UNPROVEN | CUT, 0)),
            None => self.pointed(target, None, level),
        };
        if let Some(key) = known(root) {
            return key;
        }
        // Tarjan's algorithm, without recursion: a group of places that
        // reach each other is complete after every place it leads to.
        struct Node<'n> {
            place: u32,
            head: PlaceHead<'n>,
            pointees: Vec<(u64, Pointee)>,
            next: usize,
            low: usize,
            open: bool,
        }
        let node = |target: u64, place: u32, at: usize| {
            let (head, pointees) = self.held(target, None, level, true);
            Node {
                place,
                head,
                pointees,
                next: 0,
                low: at,
                open: true,
            }
        };
        let limit = self.resolver.limits.group;
        let mut nodes = vec![node(target, root, 0)];
        let mut index = HashMap::from([(root, 0)]);
        let (mut path, mut group) = (vec![0], vec![0]);
        while let Some(at) = path.last().copied() {
            let Some((target, pointee)) = nodes[at].pointees.get(nodes[at].next).copied() else {
                path.pop();
                let low = nodes[at].low;
                if let Some(parent) = path.last() {
                    nodes[*parent].low = nodes[*parent].low.min(low);
                }
                if low == at {
                    let start = group.iter().rposition(|member| *member == at).unwrap_or(0);
                    let members = group.split_off(start);
                    let places: HashMap<u32, usize> = members
                        .iter()
                        .enumerate()
                        .map(|(order, member)| (nodes[*member].place, order))
                        .collect();
                    let graph: Vec<_> = members
                        .iter()
                        .map(|member| (&nodes[*member].head, nodes[*member].pointees.as_slice()))
                        .collect();
                    let keys: Vec<(u8, u64)> = (0..members.len())
                        .map(|from| group_key_from(from, &graph, &places, &complete, limit))
                        .collect();
                    let mut places = self.deep.places.borrow_mut();
                    let table = self.resolver.features.places.len();
                    for (member, key) in members.iter().zip(keys) {
                        nodes[*member].open = false;
                        places[level as usize].insert(table, nodes[*member].place, key);
                    }
                }
                continue;
            };
            nodes[at].next += 1;
            let Pointee::Data(_, Some(place)) = pointee else {
                continue;
            };
            if known(place).is_some() {
                continue;
            }
            if let Some(seen) = index.get(&place).copied() {
                if nodes[seen].open {
                    nodes[at].low = nodes[at].low.min(seen);
                }
                continue;
            }
            let new = nodes.len();
            nodes.push(node(target, place, new));
            index.insert(place, new);
            path.push(new);
            group.push(new);
        }
        known(root).unwrap_or((UNPROVEN | CUT, 0))
    }

    /// What a place is and holds, and what each pointer in it names, by
    /// address too. Of a place of no proven extent that data deeper than
    /// right behind the code (`inside`) points to, where it lies alone.
    fn held(
        &self,
        target: u64,
        access: Option<(u8, u16)>,
        level: u32,
        inside: bool,
    ) -> (PlaceHead<'_>, Vec<(u64, Pointee)>) {
        match self.place_head(target, access, level) {
            // Whether it holds pointers is not known either (see
            // `place_rows`).
            PlaceHead::Holds(tag, key, place) if inside && tag & UNPROVEN != 0 && !place.whole => {
                let kind = match tag & !QUALIFIERS {
                    READ_ONLY_VALUE => 7,
                    kind => kind,
                };
                (PlaceHead::Key(kind | tag & QUALIFIERS, key), Vec::new())
            }
            PlaceHead::Holds(tag, key, place) => (
                PlaceHead::Holds(tag, key, place),
                self.pointees(place, level).collect(),
            ),
            head => (head, Vec::new()),
        }
    }

    /// What each pointer of `place` names, and the address it holds.
    fn pointees(&self, place: &Place, level: u32) -> impl Iterator<Item = (u64, Pointee)> {
        let start = place.pointer_start as usize;
        let pointers = self.resolver.features.pointers_of(place).iter();
        pointers.enumerate().map(move |(at, pointer)| {
            let pointee = match self.resolver.named(start + at) {
                Named::Function(ordinal) => {
                    let (tag, key) = self.pointed_function(ordinal, level);
                    Pointee::Key(tag, key)
                }
                Named::Place(place) => Pointee::Data(0, Some(place)),
                Named::Other => self.pointee(*pointer, level),
            };
            (*pointer, pointee)
        })
    }

    /// The qualifiers of an address with no place: unproven where not all
    /// the data the image's pointers lead to was read.
    fn unread(&self, target: u64) -> u8 {
        let features = self.resolver.features;
        if features.header.places_cut
            && !self.deep.is_near
            && features.place_pointed(target).is_none()
        {
            UNPROVEN | CUT
        } else {
            0
        }
    }

    /// Whether `target` lies in an executable segment of an image without
    /// section headers, where data has no place.
    fn in_headerless_code(&self, target: u64) -> bool {
        self.resolver
            .features
            .header
            .headerless_code
            .iter()
            .any(|range| range.0 <= target && target < range.1)
    }

    /// An address in no segment (see [`Resolver::is_number`]): its value.
    fn number(target: u64) -> (u8, u64) {
        let mut hash = Hash::new(b'#');
        hash.u64(target);
        (6, hash.finish())
    }

    /// What a pointer in data to a function names.
    fn pointed_function(&self, ordinal: u32, level: u32) -> (u8, u64) {
        match self.function(ordinal, level + 1) {
            (1, pair) if (self.slot_only)(pair as u32) => (1 | UNPROVEN, pair),
            key => key,
        }
    }

    /// What a pointer in data names, unless it is data.
    fn pointee(&self, target: u64, level: u32) -> Pointee {
        let function = |ordinal| self.pointed_function(ordinal, level);
        let data = |qualifiers| {
            let place = self.resolver.features.pointed_index(target);
            Pointee::Data(
                qualifiers,
                place.and_then(|place| u32::try_from(place).ok()),
            )
        };
        if entire_object(target).is_some() {
            return data(0);
        }
        // An indirect function whose resolver starts no function.
        if indirect_slot(target).is_some()
            && self.resolver.identity(RefKind::Data, target, 0) == Identity::Other
        {
            return Pointee::Key(INDIRECT | UNPROVEN, 0);
        }
        let (tag, key) = match self.resolver.target(RefKind::Data, target, 0) {
            Target::Function(ordinal) => function(ordinal),
            Target::Indirect(_, resolver) => self.indirect(function(resolver)),
            Target::Import(name) => (
                if self.resolver.slot_unproven(RefKind::Data, target) {
                    3 | UNPROVEN
                } else {
                    3
                },
                self.resolver.import_hash(name, RefKind::Data, target),
            ),
            named => {
                // The address past a variable the loader copies is what
                // lies there, and may be unproven.
                let (copied, qualifiers) = match self.resolver.copied_import(target, 0) {
                    Some((key, proven)) => (key, if proven { 0 } else { UNPROVEN }),
                    None => (None, 0),
                };
                let (tag, key) = match (copied, named) {
                    (Some(copied), _) => (6, copied),
                    (None, Target::String(hash)) => (4 | TERMINATED, hash),
                    (None, _) if self.resolver.is_number(target) => Self::number(target),
                    (None, _) => return data(qualifiers),
                };
                (tag | qualifiers, key)
            }
        };
        Pointee::Key(tag, key)
    }
}

/// What a place is and holds, before what its pointers name (see
/// [`KeyContext::place_head`]).
enum PlaceHead<'a> {
    /// All of its key.
    Key(u8, u64),
    /// Its tag, the key of where it lies, and what it holds.
    Holds(u8, u64, &'a Place),
}

/// What a pointer in data names (see [`KeyContext::pointee`]).
#[derive(Clone, Copy)]
enum Pointee {
    Key(u8, u64),
    /// Data, keyed by [`KeyContext::pointed`], with the qualifiers its key
    /// takes from the pointer, and its place in the table where it has one.
    Data(u8, Option<u32>),
}

impl Pointee {
    fn qualifiers(self) -> u8 {
        match self {
            Self::Key(tag, _) => tag & QUALIFIERS,
            Self::Data(qualifiers, _) => qualifiers,
        }
    }
}

/// The key of place `from` of a group whose places all lead to each other,
/// given what each is and what its pointers name: the places in the order
/// the pointers reach them from it, each with what it holds, its pointers
/// inside the group by that order and those that leave it by their keys
/// (`known`). `places` gives where a place of the table is in the group. The
/// pointers inside a group of more than `limit` places are not compared.
fn group_key_from(
    from: usize,
    group: &[(&PlaceHead<'_>, &[(u64, Pointee)])],
    places: &HashMap<u32, usize>,
    known: &dyn Fn(u64, Option<u32>) -> (u8, u64),
    limit: usize,
) -> (u8, u64) {
    let inside = |pointee: &Pointee| match pointee {
        Pointee::Data(_, Some(place)) => places.get(place).copied(),
        _ => None,
    };
    if let PlaceHead::Key(tag, key) = group[from].0 {
        return (*tag, *key);
    }
    let alone = !group[from]
        .1
        .iter()
        .any(|(_, pointee)| inside(pointee).is_some());
    let mut hash = Hash::new(if alone { b'R' } else { b'Y' });
    let mut order = vec![from];
    let mut reached: HashMap<usize, u64> = HashMap::from([(from, 0)]);
    let (mut first, mut qualifiers) = (None, 0);
    let mut at = 0;
    while let Some(member) = order.get(at).copied() {
        at += 1;
        let (PlaceHead::Holds(tag, key, place), pointees) = group[member] else {
            continue;
        };
        first.get_or_insert(tag & !QUALIFIERS);
        qualifiers |= tag & QUALIFIERS;
        if !alone {
            hash.byte(tag & !QUALIFIERS);
            hash.u32(pointees.len() as u32);
        }
        hash.u64(*key);
        hash.u64(place.content);
        for (target, pointee) in pointees {
            let (tag, value) = match (inside(pointee), pointee) {
                (Some(_), _) if group.len() > limit => (UNPROVEN | CUT, 0),
                (Some(inner), pointee) => {
                    let next = order.len() as u64;
                    let number = *reached.entry(inner).or_insert_with(|| {
                        order.push(inner);
                        next
                    });
                    (pointee.qualifiers(), number)
                }
                (None, Pointee::Key(tag, value)) => (*tag, *value),
                (None, Pointee::Data(qualifiers, place)) => {
                    let (tag, value) = known(*target, *place);
                    (tag | qualifiers, value)
                }
            };
            qualifiers |= tag & QUALIFIERS;
            hash.byte(tag & !(UNPROVEN | CUT));
            hash.u64(value);
        }
    }
    (first.unwrap_or(0) | qualifiers, hash.finish())
}

/// A reference target with the import's name.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Target<'a> {
    Function(u32),
    /// The indirect function the slot holds: what the function of the
    /// ordinal, its resolver, returns.
    Indirect(u64, u32),
    Import(&'a str),
    String(u64),
    Other,
}

/// What a compiler adds to a function's name for a part of its code that it
/// moves out of it.
const PART_SUFFIXES: [&str; 2] = [".cold", ".part."];

/// The functions of a build that its image's unwind tables and jumps tie
/// together, by ordinal, and the data its symbols do.
#[derive(Debug, Default)]
pub(crate) struct Tied {
    /// (part, owner): a PE chained unwind record, or an x86-64 ELF cold
    /// part whose unwind entry starts in the frame of the one function that
    /// enters it. These decide a part before names do.
    pub chained: Vec<(u32, u32)>,
    /// The functions only conditional jumps enter (an x86-64 ELF row no
    /// direct call, unconditional jump or address names): the functions
    /// that jump there run them as their own code (see
    /// [`Side::find_parts`]).
    pub branched: Vec<u32>,
    /// (part, owner) by any symbol at their starts, whichever name each is
    /// shown under (see [`split_names`]).
    pub split: Vec<(u32, u32)>,
    /// A jump into a function may enter code of the function that jumps:
    /// an x86-64 ELF image, whose proven tail calls the features mark.
    pub branches: bool,
    /// Where the objects start and end whose size a symbol gives.
    pub objects: Vec<(u64, u64)>,
}

/// Where the suffix starts that a compiler gives the name of a part it
/// moves out of a function, if `name` has one.
fn part_suffix(name: &str) -> Option<usize> {
    PART_SUFFIXES
        .iter()
        .filter_map(|suffix| name.find(suffix))
        .min()
        .filter(|at| *at > 0)
}

/// The functions with a name of the form `f.cold` or `f.part.0`, each with
/// every function that has the name `f`: by all their names, since one
/// address may have several and a row shows one of them. A linker that folds
/// equal code gives a part the name of another function, and a function
/// without code has the address of what follows it.
pub(crate) fn split_names(index: &FunctionIndex) -> Vec<(u32, u32)> {
    let mut parts: HashMap<&str, Vec<u32>> = HashMap::new();
    let functions = || {
        (0..index.name_count())
            .map(|ordinal| index.name(ordinal))
            .filter(|name| name.kind == NameKind::Function && name.inferred_from.is_none())
            .filter_map(|name| Some((name.name, name.function? as u32)))
    };
    for (name, part) in functions() {
        // Each suffix: `f.part.0.cold` was split off `f.part.0`.
        for suffix in PART_SUFFIXES {
            for (at, _) in name.match_indices(suffix).filter(|(at, _)| *at > 0) {
                parts.entry(&name[..at]).or_default().push(part);
            }
        }
    }
    let mut pairs: Vec<(u32, u32)> = Vec::new();
    if parts.is_empty() {
        return pairs;
    }
    for (name, owner) in functions() {
        for part in parts.get(name).into_iter().flatten() {
            if *part != owner {
                pairs.push((*part, owner));
            }
        }
    }
    pairs.sort_unstable();
    pairs.dedup();
    pairs
}

/// One build, prepared for matching.
#[derive(Clone)]
pub(crate) struct Side<'a> {
    pub features: &'a Features,
    pub resolver: Resolver<'a>,
    /// Per function: the identity of each reference, in reference order,
    /// where it was asked for (see [`Side::identities`]).
    identities: Vec<OnceCell<Vec<Identity>>>,
    /// The same however names are bound (see [`Side::rebound`]).
    built: Arc<Built<'a>>,
}

impl<'a> std::ops::Deref for Side<'a> {
    type Target = Built<'a>;

    fn deref(&self) -> &Built<'a> {
        &self.built
    }
}

/// While a side is built, and nothing shares what it keeps.
impl std::ops::DerefMut for Side<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        Arc::make_mut(&mut self.built)
    }
}

/// What a side keeps of its functions.
#[derive(Clone)]
pub(crate) struct Built<'a> {
    /// Per function: the import an import thunk or a lazy PLT entry binds
    /// (see [`Side::thunk_key`]).
    thunk: Vec<Option<u64>>,
    /// Per function: the resolver an indirect function's stub stands for
    /// (see [`Side::ifunc_stub`]), [`NO_RESOLVER`] when it starts no
    /// function.
    ifunc: Vec<Option<u32>>,
    /// Per function: an observed name, if the tables give one.
    observed: Vec<Option<&'a str>>,
    /// The hashes of observed names either build gives to more than one
    /// function (static functions of one name in two units): such a name
    /// tells none of them from another.
    shared_names: HashSet<u64>,
    callees: Vec<Vec<u32>>,
    callers: Vec<Vec<u32>>,
    /// Per function: the function whose own code it is part of (see
    /// [`Side::part_of`]).
    part_of: Vec<Option<u32>>,
    /// Per function: its parts.
    parts: Vec<Vec<u32>>,
    /// Per function: the other functions it jumps or calls into the
    /// middle of (the code it runs there is theirs), its parent aside.
    within: Vec<Vec<u32>>,
    /// Per function: the other functions a jump table of its with no
    /// proven extent lands in the middle of, as the analysis recovers it,
    /// its parts aside.
    /// Its keys say nothing of that code (the table is not proven), so it
    /// is only checked for a change there (see [`compare_parts`]).
    lands_in: Vec<Vec<u32>>,
    /// Per function: the other functions it jumps to the start of that
    /// jump back into its middle, that a symbol says were split off it, or
    /// that only conditional jumps enter, its parts aside: code of its own
    /// that nothing ties to it as a part (see [`Side::find_parts`]). A
    /// change there is a change in what it runs.
    jumps_back: Vec<Vec<u32>>,
    /// Per function: the other functions a jump of it enters, directly or
    /// through a jump table, where nothing says whether that code is its
    /// own or a function it ends in a tail call to. A change there leaves
    /// what it runs unproven.
    may_run: Vec<Vec<u32>>,
    sorted_strict: Vec<Vec<u32>>,
    sorted_loose: Vec<Vec<u32>>,
    strings: Vec<Vec<u64>>,
    imports: Vec<Vec<u64>>,
    constants: Vec<Vec<u64>>,
    signatures: Vec<[u64; 5]>,
}

/// What a reference names, as two builds compare it: a matched function by
/// its pair; an unmatched one by its observed name, when names are used
/// (never the key of an import of that name); an import by name; a string by
/// content; read-only data by what it holds; a named place by its name and
/// offset; any other place by where the pairing maps it (see [`DataMap`]).
/// A direct call or jump to code that starts no function is keyed by the
/// function that holds it and the offset, or, for code outside every
/// function (a cold block with no unwind entry), by what that code holds.
/// Code with no pair is unproven: the pairing does not place it.
pub(crate) fn reference_keys(
    identities: &[Identity],
    references: &[Reference],
    context: &KeyContext<'_, '_>,
) -> Vec<(u8, u64)> {
    context.keys_at(identities, references, 0)
}

/// What a function's code is, keyed so that two builds compare without a
/// pairing (see [`CodeKeys::key`]).
pub(crate) struct CodeKeys<'k, 'a> {
    resolver: &'k Resolver<'a>,
    /// The function each symbol or export name gives, `None` when it names
    /// several (static functions of one name in two units).
    functions_by_name: HashMap<&'a str, Option<u32>>,
    /// How many places the tables give each data name.
    data_name_count: HashMap<u64, u32>,
    /// The assumptions the last [`CodeKeys::key`] rests on, as key
    /// qualifiers (see [`assumptions`]).
    assumed: std::cell::Cell<u8>,
    /// The read-only objects the references of the function being keyed
    /// name, and the pointers in them, in the order they are named.
    objects: RefCell<HashMap<u64, u64>>,
}

impl<'k, 'a> CodeKeys<'k, 'a> {
    pub fn new(resolver: &'k Resolver<'a>) -> Self {
        let (_, functions_by_name) = function_names(resolver);
        let mut data_name_count: HashMap<u64, u32> = HashMap::new();
        for (_, name, _) in &resolver.data_names {
            *data_name_count.entry(*name).or_default() += 1;
        }
        Self {
            resolver,
            functions_by_name,
            data_name_count,
            assumed: std::cell::Cell::new(0),
            objects: RefCell::default(),
        }
    }

    /// The assumptions the last [`CodeKeys::key`] rests on, as key
    /// qualifiers (see [`assumptions`]).
    pub fn assumed(&self) -> u8 {
        self.assumed.get()
    }

    /// A function a reference names, by what proves it the same in every
    /// build: its observed name, when that names this function alone in
    /// its build, with its own instructions and constants (the code of
    /// one name in another unit is other code). `None` otherwise. One
    /// level deep: what the callee calls or reads in turn is not compared;
    /// a change there is the callee's own, on its own row.
    fn callee(&self, ordinal: u32) -> Option<u64> {
        let resolver = self.resolver;
        if let Some((import, unproven)) = resolver.stub_import(ordinal) {
            return (!unproven).then_some(import);
        }
        let name = resolver.function_name(ordinal as usize)?;
        if self.functions_by_name.get(name) != Some(&Some(ordinal)) {
            return None;
        }
        let features = resolver.features;
        let function = features.functions.get(ordinal as usize)?;
        let mut hash = Hash::new(b'c');
        hash.u64(name_hash(name));
        hash.u32(function.token_count);
        for token in features.strict_of(function) {
            hash.u32(*token);
        }
        hash.u32(function.constant_count);
        for constant in features.constants_of(function) {
            hash.u64(*constant);
        }
        hash.u64(features.exceptions_of(ordinal).key()?);
        Some(hash.finish())
    }

    /// An indirect function, by its resolver as a callee.
    fn indirect(&self, resolver: u32) -> Option<u64> {
        let mut hash = Hash::new(b'I');
        hash.u64(self.callee(resolver)?);
        Some(hash.finish())
    }

    /// An import by the library the import table names and its name (an
    /// ordinal-only import is named by its ordinal): the same name from
    /// another library is another function.
    fn import(&self, kind: RefKind, target: u64, name: &str) -> u64 {
        let resolver = self.resolver;
        let library = resolver.import_library(kind, target);
        let mut hash = Hash::new(b'i');
        hash.u64(resolver.import_hash(name, kind, target));
        match library {
            Some(library) => {
                hash.byte(1);
                hash.bytes(library.to_ascii_lowercase().as_bytes());
            }
            None => hash.byte(0),
        }
        hash.finish()
    }

    /// A named place by its name, when the tables give that name to one
    /// place alone in the build (static data of one name in two units is
    /// two places).
    fn data_name(&self, key: u64, target: u64) -> Option<u64> {
        let at = self
            .resolver
            .data_names
            .partition_point(|row| row.0 <= target);
        let (_, name, _) = *self.resolver.data_names.get(at.checked_sub(1)?)?;
        (self.data_name_count.get(&name) == Some(&1)).then_some(key)
    }

    /// Note the assumptions comparing `place` whole rests on.
    fn assume(&self, place: &super::features::Place) {
        let bits = if place.sized { ASSUMED } else { 0 } | if place.text { TERMINATED } else { 0 };
        self.assumed.set(self.assumed.get() | bits);
    }

    /// Which of the objects named before a read-only place is of, and where
    /// in it (see [`Graphs`]).
    fn object(&self, place: &super::features::Place) -> u64 {
        let mut objects = self.objects.borrow_mut();
        let next = objects.len() as u64;
        let mut hash = Hash::new(b'o');
        hash.u64(*objects.entry(place.object).or_insert(next));
        hash.u64(place.address - place.object);
        hash.finish()
    }

    /// What a read-only place with no pointer holds, or the object without
    /// one that it lies in.
    fn plain_content(&self, place: &super::features::Place) -> Option<u64> {
        let features = self.resolver.features;
        let mut key = Hash::new(b'e');
        key.u64(place.content);
        let holds = match features.pointers_of(place) {
            [] => Some(place),
            [object] if place.view == INSIDE => features.place_pointed(*object),
            _ => None,
        }?;
        key.u64(holds.content);
        (place.whole && holds.whole && holds.pointer_count == 0).then(|| key.finish())
    }

    /// A place by its bytes and, for each pointer it holds, what that
    /// names in every build alike: a function as a callee, an import, a
    /// string, a named place with no pointers, or read-only bytes with no
    /// pointer.
    fn place(&self, place: &super::features::Place) -> Option<u64> {
        self.assume(place);
        let resolver = self.resolver;
        let features = resolver.features;
        let mut key = Hash::new(b'p');
        key.u64(place.content);
        // An open extent is no length of the object's, but equal keys here
        // say the code is the same with no pairing to check it apart.
        key.u64(place.open);
        for pointee in features.pointers_of(place) {
            let target = resolver.target(RefKind::Data, *pointee, 0);
            if matches!(target, Target::Other | Target::String(_))
                && let Some((copied, proven)) = resolver.copied_import(*pointee, 0)
            {
                key.u64(copied.filter(|_| proven)?);
                continue;
            }
            let named = match target {
                Target::Function(callee) => self.callee(callee)?,
                Target::Indirect(_, resolver) => self.indirect(resolver)?,
                Target::Import(_) if resolver.slot_unproven(RefKind::Data, *pointee) => {
                    return None;
                }
                Target::Import(name) => self.import(RefKind::Data, *pointee, name),
                Target::String(content) => {
                    self.assumed.set(self.assumed.get() | TERMINATED);
                    content
                }
                Target::Other => match resolver.place(*pointee, None, true) {
                    PlaceKind::Named(name, initial) => {
                        let mut named = Hash::new(b'n');
                        named.u64(self.data_name(name, *pointee)?);
                        if let Some(initial) = initial {
                            if initial.pointer_count != 0 {
                                return None;
                            }
                            named.u64(initial.content);
                            named.u64(initial.open);
                        }
                        named.finish()
                    }
                    PlaceKind::ReadOnly(inner) => {
                        self.assume(inner);
                        // The same text is one string.
                        if !inner.text {
                            key.u64(self.object(inner));
                        }
                        self.plain_content(inner)?
                    }
                    PlaceKind::Plain(_) => return None,
                },
            };
            key.u64(named);
        }
        Some(key.finish())
    }

    /// What a function's code is: its instructions with their operands,
    /// its constants, and each reference by what names it in every build
    /// alike (a callee by a name it alone carries and its own code, an
    /// import by library and name, a string by content, a named place by
    /// a name it alone carries, its offset and its initial bytes,
    /// read-only data by its bytes, and the pointers such data holds by
    /// what they name). `None` when a reference names nothing that proves
    /// it the same across builds (a callee with no name or a shared name,
    /// code that starts no function, a plain place, a pointer to one of
    /// these): such code is never taken to be the same.
    pub fn key(&self, ordinal: u32) -> Option<u64> {
        self.assumed.set(0);
        self.objects.borrow_mut().clear();
        let resolver = self.resolver;
        let features = resolver.features;
        let function = features.functions.get(ordinal as usize)?;
        if resolver.holds_far_address(function) {
            return None;
        }
        let mut hash = Hash::new(b'Q');
        hash.u32(function.token_count);
        hash.u32(function.constant_count);
        hash.u32(function.reference_count);
        for token in features.strict_of(function) {
            hash.u32(*token);
        }
        for constant in features.constants_of(function) {
            hash.u64(*constant);
        }
        hash.u64(features.exceptions_of(ordinal).key()?);
        for target in features.exception_targets_of(ordinal) {
            hash.u64(self.callee(*target)?);
        }
        for reference in features.references_of(function) {
            hash.u32(reference.instruction);
            hash.byte(reference.kind as u8);
            hash.byte(reference.width);
            // An address a register is added to names nothing (see
            // `Reference::indexed`).
            if reference.indexed || resolver.may_name_a_copy(reference) {
                return None;
            }
            let named = resolver.target(reference.kind, reference.target, reference.width);
            if !matches!(reference.kind, RefKind::Call | RefKind::Jump)
                && matches!(named, Target::Other | Target::String(_))
                && let Some((copied, proven)) =
                    resolver.copied_import(reference.target, reference.width)
            {
                hash.u64(copied.filter(|_| proven)?);
                continue;
            }
            let key = match named {
                Target::Function(callee) => self.callee(callee)?,
                Target::Indirect(_, resolver) => self.indirect(resolver)?,
                Target::Import(_) if resolver.slot_unproven(reference.kind, reference.target) => {
                    return None;
                }
                Target::Import(name) => self.import(reference.kind, reference.target, name),
                Target::String(content) => {
                    self.assumed.set(self.assumed.get() | TERMINATED);
                    content
                }
                Target::Other if reference.kind.is_transfer() => return None,
                Target::Other => {
                    match resolver.place(reference.target, Some(reference.access()), true) {
                        PlaceKind::ReadOnly(place) if place.whole => {
                            if reference.width == 0 && !place.jump_table && !place.text {
                                hash.u64(self.object(place));
                            }
                            self.place(place)?
                        }
                        PlaceKind::ReadOnly(_) => return None,
                        PlaceKind::Named(key, initial) => {
                            let mut named = Hash::new(b'n');
                            named.u64(self.data_name(key, reference.target)?);
                            if let Some(initial) = initial {
                                named.u64(self.place(initial)?);
                            }
                            named.finish()
                        }
                        PlaceKind::Plain(_) => return None,
                    }
                }
            };
            hash.u64(key);
            hash.u64(resolver.run_key(reference)?);
            // A reference through a slot of the image's own symbol, by the
            // symbol (see `KeyContext::through_slot`).
            if let Some(symbol) = resolver.slot_symbol(reference) {
                hash.u64(symbol?);
            }
        }
        Some(hash.finish())
    }
}

/// The name a function shows when it comes from a symbol or export table:
/// not inferred from bytes and not a kernelcache guess.
/// The import a function jumps through, when it is an import thunk.
pub(crate) fn thunk_import(index: &FunctionIndex, ordinal: usize) -> Option<&str> {
    let function = index.function(ordinal);
    let name = index.function_name(&function)?;
    match name.kind {
        NameKind::ImportThunk => Some(name.name),
        NameKind::Function if function.has_evidence(evidence::IMPORT_THUNK) => name
            .name
            .strip_suffix("@plt")
            .filter(|import| !import.is_empty()),
        _ => None,
    }
}

pub(crate) fn observed_name<'a>(index: &'a FunctionIndex, ordinal: usize) -> Option<&'a str> {
    let function = index.function(ordinal);
    let name = index.function_name(&function)?;
    (name.kind == NameKind::Function
        && name.inferred_from.is_none()
        && !function.has_evidence(evidence::HELPER_SIGNATURE)
        && !name.name.is_empty())
    .then_some(name.name)
}

impl<'a> Side<'a> {
    /// `tied` is what the image's unwind tables and jumps tie together.
    /// `other` and `other_index` are the build this one is compared with.
    pub fn new(
        features: &'a Features,
        index: &'a FunctionIndex,
        tied: &Tied,
        other: &Features,
        other_index: &FunctionIndex,
    ) -> Self {
        let count = features.functions.len();
        let mut resolver = Resolver::new(features, index, other, other_index);
        resolver.keep_object_ends(&tied.objects);
        // A PE function with an exception directory row of its own that
        // is not chained has its own unwind record: it is never a part.
        let own_unwind: Vec<bool> = (0..count)
            .map(|ordinal| {
                let function = index.function(ordinal);
                index.header.format == "pe"
                    && function.has_evidence(evidence::UNWIND_TABLE)
                    && !function.has_evidence(evidence::FRAGMENT)
            })
            .collect();
        let observed = (0..count)
            .map(|ordinal| resolver.function_name(ordinal))
            .collect();
        let mut shared_names = HashSet::new();
        for (index, count) in [(index, count), (other_index, other.functions.len())] {
            let mut seen = HashSet::new();
            for ordinal in 0..count {
                if let Some(name) = observed_name(index, ordinal)
                    && !seen.insert(name_hash(name))
                {
                    shared_names.insert(name_hash(name));
                }
            }
        }
        let mut side = Self {
            features,
            resolver,
            identities: Vec::with_capacity(count),
            built: Arc::new(Built {
                thunk: Vec::new(),
                ifunc: Vec::new(),
                observed,
                shared_names,
                callees: vec![Vec::new(); count],
                callers: vec![Vec::new(); count],
                part_of: vec![None; count],
                parts: vec![Vec::new(); count],
                within: vec![Vec::new(); count],
                lands_in: vec![Vec::new(); count],
                jumps_back: vec![Vec::new(); count],
                may_run: vec![Vec::new(); count],
                sorted_strict: Vec::with_capacity(count),
                sorted_loose: Vec::with_capacity(count),
                strings: Vec::with_capacity(count),
                imports: Vec::with_capacity(count),
                constants: Vec::with_capacity(count),
                signatures: Vec::with_capacity(count),
            }),
        };
        let lazy: HashMap<u64, Option<u64>> = features.header.lazy_plt.iter().copied().collect();
        side.ifunc = (0..count)
            .map(|ordinal| side.ifunc_stub(ordinal, &lazy))
            .collect();
        side.thunk = (0..count)
            .map(|ordinal| side.thunk_key(ordinal, &lazy))
            .collect();
        for ordinal in 0..count {
            let function = &features.functions[ordinal];
            let mut identities = Vec::with_capacity(function.reference_count as usize);
            let (mut strings, mut imports) = (Vec::new(), Vec::new());
            for reference in features.references_of(function) {
                let identity =
                    side.resolver
                        .identity(reference.kind, reference.target, reference.width);
                match identity {
                    // A call of an indirect function is evidence for the
                    // pair of its resolver, which nothing else calls.
                    Identity::Function(callee) | Identity::Indirect(callee)
                        if reference.kind.is_transfer() =>
                    {
                        side.callees[ordinal].push(callee);
                    }
                    Identity::Import(hash) => imports.push(hash),
                    Identity::String(hash) => strings.push(hash),
                    // Text not proven whole: the same key as a string
                    // (see `Place::text`), so that the strings a function
                    // uses are the same set whichever build proves them.
                    Identity::Other if !reference.kind.is_transfer() => {
                        if let Some(place) = features
                            .place_at(reference.target, reference.access())
                            .filter(|place| place.text && !place.writable)
                        {
                            strings.push(place.content);
                        }
                    }
                    _ => {}
                }
                identities.push(identity);
            }
            side.callees[ordinal].sort_unstable();
            side.callees[ordinal].dedup();
            strings.sort_unstable();
            strings.dedup();
            imports.sort_unstable();
            imports.dedup();
            let mut strict = features.strict_of(function).to_vec();
            strict.sort_unstable();
            let mut loose = features.loose_of(function).to_vec();
            let loose_hash = sequence_hash(loose.iter().copied());
            loose.sort_unstable();
            let mut constants = features.constants_of(function).to_vec();
            constants.sort_unstable();
            let set_hash = |tag: u8, values: &[u64]| {
                if values.is_empty() {
                    return 0;
                }
                let mut hash = Hash::new(tag);
                for value in values {
                    hash.u64(*value);
                }
                hash.finish()
            };
            let mut shape = Hash::new(b'Z');
            shape.u64(function.shape_hash);
            shape.u32(function.token_count / 8);
            side.signatures.push([
                if function.token_count >= MIN_EXACT_TOKENS {
                    function.strict_hash
                } else {
                    0
                },
                if function.token_count >= MIN_EXACT_TOKENS {
                    loose_hash
                } else {
                    0
                },
                set_hash(b's', &strings),
                set_hash(b'i', &imports),
                if function.token_count >= MIN_EXACT_TOKENS {
                    shape.finish()
                } else {
                    0
                },
            ]);
            side.identities.push(identities.into());
            side.sorted_strict.push(strict);
            side.sorted_loose.push(loose);
            side.strings.push(strings);
            side.imports.push(imports);
            side.constants.push(constants);
        }
        for caller in 0..count {
            for at in 0..side.callees[caller].len() {
                let callee = side.callees[caller][at] as usize;
                side.callers[callee].push(caller as u32);
            }
        }
        let symbols: Vec<bool> = (0..count)
            .map(|ordinal| index.function(ordinal).has_evidence(evidence::SYMBOL))
            .collect();
        side.find_parts(tied, &own_unwind, &symbols);
        side
    }

    /// See [`Resolver::rebound`].
    fn rebound<'b>(&self, features: &'b Features, rebound: Rebound<'b>) -> Side<'b>
    where
        'a: 'b,
    {
        let resolver = self.resolver.rebound(features, rebound);
        Side {
            features,
            resolver,
            identities: vec![Default::default(); self.identities.len()],
            built: self.built.clone(),
        }
    }

    /// The parts of each function's own code, taken only on proof: a part
    /// the unwind tables tie to its function (`chained`), or a
    /// function named after another with a `.cold` or `.part.` suffix,
    /// which that one refers to. A function that only jumps from one other
    /// function reach is not a part on that alone: a tail call reaches a
    /// separate function the same way, and its change would show on the
    /// caller's row. A PE function with an unwind record of its own that is
    /// not chained (`own_unwind`) is never a part.
    ///
    /// Code a function jumps to the start of (directly, or through a jump
    /// table) that is no part of it, but that it runs as its own, is listed
    /// apart for it (`jumps_back`): a function whose code jumps back into
    /// the middle of it; one with a symbol `f.cold` or `f.part.0` where the
    /// function has the name `f` (`tied.split`); and one in
    /// `tied.branched`, which only conditional jumps enter (gcc's tail call
    /// is no conditional jump), unless a symbol gives it a name of another
    /// form.
    ///
    /// Such a name proves neither one nor the other. clang does make a
    /// tail call conditional where it optimises for size, and the name is
    /// then that of a function of its own. But the name may also be all
    /// that is left on a cold part: of a function a linker folded the part
    /// into (`--icf=all`), or of one without code that lies at the same
    /// address. That other parts have their names says nothing: each
    /// object may have been stripped of its local symbols before the link
    /// or not. The same goes for a function something else enters or
    /// names as well. So any other function a conditional jump or a jump
    /// table enters is listed as code that may be the jumping function's
    /// own (`may_run`). A switch's table goes to parts of its function, but
    /// an array of functions called under a range check reads the same.
    ///
    /// So is one an unconditional jump enters: gcc reaches a cold part that
    /// way where no test decides it (past the last case of a switch), and a
    /// function that keeps no frame tail-calls with the same instruction.
    /// Only where the jump is proven to enter no part of the function that
    /// jumps (`Reference::tail`: by the epilogue before it, or by the order of
    /// the unwind table) is the function it enters another one, whose own row
    /// shows its change. A
    /// linker's stub (a lazy PLT entry jumps to the table's start) is no
    /// compiled code and has no parts.
    fn find_parts(&mut self, tied: &Tied, own_unwind: &[bool], symbols: &[bool]) {
        let count = self.len();
        let mut only_branched = vec![false; count];
        for &target in &tied.branched {
            let target = target as usize;
            if let Some(slot) = only_branched.get_mut(target) {
                *slot = !(symbols[target]
                    && self.observed[target].is_some_and(|name| part_suffix(name).is_none()));
            }
        }
        let mut chained_owner: Vec<Option<u32>> = vec![None; count];
        for &(part, owner) in &tied.chained {
            if (part as usize) < count && (owner as usize) < count && part != owner {
                chained_owner[part as usize] = Some(owner);
            }
        }
        let mut by_name: HashMap<&str, Option<u32>> = HashMap::new();
        for (ordinal, name) in self.observed.iter().enumerate() {
            if let Some(name) = name {
                by_name
                    .entry(name)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(ordinal as u32));
            }
        }
        for part in 0..count {
            if own_unwind[part] {
                continue;
            }
            let parent = chained_owner[part].or_else(|| {
                let name = self.observed[part]?;
                let at = part_suffix(name)?;
                by_name
                    .get(&name[..at])
                    .copied()
                    .flatten()
                    .filter(|parent| self.callees[*parent as usize].contains(&(part as u32)))
            });
            if let Some(parent) = parent.filter(|parent| *parent as usize != part) {
                self.part_of[part] = Some(parent);
                self.parts[parent as usize].push(part as u32);
            }
        }
        for ordinal in 0..count {
            let function = &self.features.functions[ordinal];
            let mut within: Vec<u32> = self
                .features
                .references_of(function)
                .iter()
                .zip(self.identities(ordinal as u32))
                .filter(|(reference, identity)| {
                    **identity == Identity::Other
                        && matches!(reference.kind, RefKind::Call | RefKind::Jump)
                })
                .filter_map(|(reference, _)| self.features.function_holding(reference.target))
                .filter(|holder| {
                    *holder as usize != ordinal && self.part_of[ordinal] != Some(*holder)
                })
                .collect();
            within.sort_unstable();
            within.dedup();
            self.within[ordinal] = within;
            let mut lands_in: Vec<u32> = self
                .features
                .landings_of(function)
                .filter_map(|target| self.features.function_holding(target))
                .filter(|holder| {
                    *holder as usize != ordinal
                        && self.part_of[ordinal] != Some(*holder)
                        && self.part_of[*holder as usize] != Some(ordinal as u32)
                })
                .collect();
            lands_in.sort_unstable();
            lands_in.dedup();
            self.lands_in[ordinal] = lands_in;
        }
        for ordinal in 0..count {
            let function = &self.features.functions[ordinal];
            let (mut jumps_back, mut may_run) = (Vec::new(), Vec::new());
            let mut run = |target: u32, may: bool| {
                if target as usize == ordinal
                    || self.part_of[target as usize] == Some(ordinal as u32)
                {
                    return;
                }
                if self.within[target as usize].contains(&(ordinal as u32))
                    || only_branched[target as usize]
                    || tied.split.binary_search(&(target, ordinal as u32)).is_ok()
                {
                    jumps_back.push(target);
                } else if tied.branches
                    && may
                    && self.part_of[ordinal] != Some(target)
                    && self.thunk[ordinal].is_none()
                {
                    may_run.push(target);
                }
            };
            for (reference, identity) in self
                .features
                .references_of(function)
                .iter()
                .zip(self.identities(ordinal as u32))
            {
                if let (RefKind::Jump, Identity::Function(target)) = (reference.kind, *identity) {
                    run(target, !reference.tail);
                } else if tied.branches {
                    for target in self.table_entries(reference).flatten() {
                        run(target, true);
                    }
                }
            }
            for list in [&mut jumps_back, &mut may_run] {
                list.sort_unstable();
                list.dedup();
            }
            self.may_run[ordinal] = may_run;
            self.jumps_back[ordinal] = jumps_back;
        }
    }

    /// Whether a reference of `ordinal` goes to code it runs as its own:
    /// a function that is its part, code outside every function, or the
    /// middle of another function (not its parent).
    fn goes_to_part(&self, ordinal: u32, reference: &Reference, identity: Identity) -> bool {
        match identity {
            Identity::Function(callee) => self.part_of[callee as usize] == Some(ordinal),
            Identity::Other if matches!(reference.kind, RefKind::Call | RefKind::Jump) => {
                self.features.piece_at(reference.target).is_some()
                    || self
                        .features
                        .function_holding(reference.target)
                        .is_some_and(|holder| self.within[ordinal as usize].contains(&holder))
            }
            _ => false,
        }
    }

    /// The function each entry outside its own function goes to of the jump
    /// table `reference` reads, in the order of the entries (none for an
    /// entry at no function's start). A jump through a table enters code as
    /// a direct jump does.
    fn table_entries(&self, reference: &Reference) -> impl Iterator<Item = Option<u32>> + '_ {
        matches!(reference.kind, RefKind::Data | RefKind::SlotJump)
            .then(|| self.features.place_at(reference.target, reference.access()))
            .flatten()
            .filter(|place| place.jump_table)
            .into_iter()
            .flat_map(|place| self.features.pointers_of(place))
            .map(
                |pointee| match self.resolver.target(RefKind::Data, *pointee, 0) {
                    Target::Function(target) => Some(target),
                    _ => None,
                },
            )
    }

    /// Whether a direct jump of `ordinal`, or one through a jump table, goes
    /// to the start of `target`.
    fn jumps_to(&self, ordinal: u32, target: u32) -> bool {
        self.features
            .references_of(&self.features.functions[ordinal as usize])
            .iter()
            .zip(self.identities(ordinal))
            .any(|(reference, identity)| {
                reference.kind == RefKind::Jump && *identity == Identity::Function(target)
                    || self
                        .table_entries(reference)
                        .any(|entry| entry == Some(target))
            })
    }

    pub fn len(&self) -> usize {
        self.features.functions.len()
    }

    pub fn identities(&self, ordinal: u32) -> &[Identity] {
        self.identities[ordinal as usize].get_or_init(|| {
            let function = &self.features.functions[ordinal as usize];
            let references = self.features.references_of(function).iter();
            references
                .map(|reference| {
                    self.resolver
                        .identity(reference.kind, reference.target, reference.width)
                })
                .collect()
        })
    }

    /// What refers to each function and place (see [`Referrers`]).
    fn referrers(&self) -> Referrers {
        let features = self.features;
        let functions = self.len();
        let nodes = functions + features.places.len();
        let code = |entry: &mut dyn FnMut(u32, u32)| {
            let mut targets = Vec::new();
            for (ordinal, function) in features.functions.iter().enumerate() {
                for reference in features.references_of(function) {
                    self.reached(reference, &mut targets, 0);
                }
                targets.sort_unstable();
                targets.dedup();
                for target in targets.drain(..) {
                    entry(target, ordinal as u32);
                }
            }
        };
        let named = |at: usize| {
            let pointer = features.pointers[at];
            let place = |place: usize| (functions + place) as u32;
            Some(match self.resolver.named(at) {
                Named::Function(ordinal) => ordinal,
                Named::Place(at) => place(at as usize),
                Named::Other => match self.resolver.target(RefKind::Data, pointer, 0) {
                    Target::Function(ordinal) | Target::Indirect(_, ordinal) => ordinal,
                    _ => place(features.pointed_index(pointer)?),
                },
            })
        };
        let pointers = |entry: &mut dyn FnMut(u32, u32)| {
            for at in 0..features.pointers.len() {
                if let Some(node) = named(at) {
                    entry(node, at as u32);
                }
            }
        };
        Referrers {
            functions,
            code: Rows::new(nodes, code),
            pointers: Rows::new(nodes, pointers),
            holders: Holders::new(&features.places),
        }
    }

    /// The functions, and the places by their index past the functions, that
    /// a reference's key can name (see [`Side::referrers`]), through pieces
    /// of code as deep as their keys go.
    fn reached(&self, reference: &Reference, targets: &mut Vec<u32>, depth: u32) {
        let features = self.features;
        match self
            .resolver
            .target(reference.kind, reference.target, reference.width)
        {
            Target::Function(callee) | Target::Indirect(_, callee) => targets.push(callee),
            Target::Other if reference.kind.is_transfer() => {
                if let Some(holder) = features.function_holding(reference.target) {
                    targets.push(holder);
                } else if depth <= MAX_DEPTH
                    && let Some(piece) = features.piece_at(reference.target)
                {
                    for inner in features.references_of_piece(piece) {
                        self.reached(inner, targets, depth + 1);
                    }
                }
            }
            Target::Other => {
                let place = features
                    .place_index(reference.target, reference.access())
                    .or_else(|| features.any_index(reference.target));
                targets.extend(place.map(|place| (self.len() + place) as u32));
            }
            Target::Import(_) | Target::String(_) => {}
        }
    }

    /// The import name hash an unmatched function stands for when names
    /// are used: its observed name, when neither build gives it to
    /// another function.
    fn name_key(&self, ordinal: u32, use_names: bool) -> Option<u64> {
        use_names
            .then(|| self.observed[ordinal as usize].map(name_hash))
            .flatten()
            // The stub of an indirect function is not the function its name
            // is in the other build.
            .filter(|_| self.ifunc[ordinal as usize].is_none())
            .filter(|name| !self.shared_names.contains(name))
    }

    /// The comparison keys of a function's references.
    #[allow(clippy::too_many_arguments)]
    fn keys(
        &self,
        ordinal: u32,
        pair_of: &dyn Fn(u32) -> Option<u32>,
        slot_only: &dyn Fn(u32) -> bool,
        group_key: &dyn Fn(u32) -> Option<u64>,
        dependent: &dyn Fn(u32) -> bool,
        use_names: bool,
        map: &DataMap,
        is_old: bool,
        deep: &DeepKeys,
    ) -> Vec<(u8, u64)> {
        let context = KeyContext {
            group_key,
            resolver: &self.resolver,
            pair_of,
            name_of: &|callee| self.name_key(callee, use_names),
            use_names,
            map,
            is_old,
            deep,
            slot_only,
            dependent,
        };
        self.keys_in(ordinal, &context)
    }

    /// [`Self::keys`] in a context made for several functions or steps.
    fn keys_in(&self, ordinal: u32, context: &KeyContext<'_, '_>) -> Vec<(u8, u64)> {
        let function = &self.features.functions[ordinal as usize];
        let references = self.features.references_of(function);
        reference_keys(self.identities(ordinal), references, context)
    }

    /// What an import thunk stands for: the import its slot binds, by name,
    /// the version its slot's entry asks for and the library the import
    /// table names (`x@V1` and `x@V2` are two imports, and so are `x` of
    /// two libraries, whatever the thunks' bytes). A lazy-binding PLT entry
    /// stands apart (beside `.plt.sec`): it is keyed by the import of the
    /// slot it binds where that is proven (or the function the image
    /// defines that the slot binds), and otherwise by [`UNBOUND_THUNK`],
    /// which pairs with nothing.
    fn thunk_key(&self, ordinal: usize, lazy: &HashMap<u64, Option<u64>>) -> Option<u64> {
        if self.ifunc[ordinal].is_some() {
            return None;
        }
        let address = self.features.functions[ordinal].address;
        if let Some(name) = self.resolver.thunk(ordinal) {
            return Some(self.resolver.import_hash(name, RefKind::Jump, address));
        }
        let slot = (*lazy.get(&address)?).and_then(|slot| {
            if let Some(name) = self.resolver.imports_at.get(&slot) {
                return Some(self.resolver.import_hash(name, RefKind::Data, slot));
            }
            // A slot bound to a function the image defines itself (which
            // another module may interpose): that function.
            self.resolver.defined_key(slot)
        });
        Some(slot.map_or(UNBOUND_THUNK, |key| {
            let mut hash = Hash::new(b'l');
            hash.u64(key);
            hash.finish()
        }))
    }

    /// How thunks of one import tell apart, coarsest last: their code
    /// (the instructions and the length), then their kind (a thunk the
    /// import tables name, or a function whose one jump goes through the
    /// slot, such as a compiled wrapper), then nothing.
    fn thunk_class(&self, ordinal: usize, level: usize) -> ThunkClass {
        let function = &self.features.functions[ordinal];
        let named = self
            .resolver
            .index
            .function_name(&self.resolver.index.function(ordinal))
            .is_some_and(|name| name.kind == NameKind::ImportThunk);
        match level {
            0 => (function.strict_hash, function.end - function.address, named),
            1 => (0, 0, named),
            _ => (0, 0, false),
        }
    }

    /// The resolver an indirect function's stub stands for: a function
    /// whose first jump goes through a slot the resolver fills (see
    /// [`Resolver::ifunc_slot`]), or a lazy PLT entry that pushes the
    /// index of such a slot's relocation. Its bytes are
    /// those of every other stub, and the slot's resolver is known by its
    /// address alone, so it pairs only with the stub of the resolver's
    /// pair (see [`pair_ifunc_stubs`]).
    fn ifunc_stub(&self, ordinal: usize, lazy: &HashMap<u64, Option<u64>>) -> Option<u32> {
        let address = self.features.functions[ordinal].address;
        let slot = match lazy.get(&address) {
            Some(slot) => (*slot)?,
            None => self.resolver.ifunc_slot(ordinal)?,
        };
        self.resolver
            .irelative
            .contains_key(&slot)
            .then(|| self.resolver.ifunc_resolver(slot).unwrap_or(NO_RESOLVER))
    }

    /// Whether code and structure may pair the function. An import thunk
    /// pairs only by the import its slot binds (stage 1): two thunks hold
    /// the same few instructions whatever import they jump through, so
    /// their code says nothing of which import that is.
    fn usable(&self, ordinal: usize) -> bool {
        let function = &self.features.functions[ordinal];
        function.flags & (flag::UNREADABLE | flag::SKIPPED) == 0
            && function.token_count != 0
            && self.thunk[ordinal].is_none()
            && self.ifunc[ordinal].is_none()
    }
}

/// Shared items of two sorted lists, counted with multiplicity.
pub(crate) fn shared<T: Ord>(left: &[T], right: &[T]) -> usize {
    let (mut i, mut j, mut count) = (0, 0, 0);
    while i < left.len() && j < right.len() {
        match left[i].cmp(&right[j]) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                count += 1;
                i += 1;
                j += 1;
            }
        }
    }
    count
}

/// 2 * shared / (left + right) in thousandths, or `None` when both are
/// empty.
pub(crate) fn dice<T: Ord>(left: &[T], right: &[T]) -> Option<u32> {
    let total = left.len() + right.len();
    (total != 0).then(|| (2000 * shared(left, right) / total) as u32)
}

struct Matching<'s, 'a> {
    old: &'s Side<'a>,
    new: &'s Side<'a>,
    old_pair: Vec<Option<u32>>,
    new_pair: Vec<Option<u32>>,
    pairs: Vec<Pair>,
    content: HashMap<(u32, u32), u32>,
    scores: u64,
    before: Vec<Option<u32>>,
    after: Vec<Option<u32>>,
}

impl Matching<'_, '_> {
    fn accept(&mut self, old: u32, new: u32, basis: u8, confidence: u16, sources: u8) {
        // An import thunk pairs only with a thunk of the same import, and
        // a lazy PLT entry of no proven import with nothing.
        let thunks = (self.old.thunk[old as usize], self.new.thunk[new as usize]);
        if thunks.0 != thunks.1 || thunks.0 == Some(UNBOUND_THUNK) {
            return;
        }
        // An indirect function's stub pairs only with the stub of its
        // resolver's pair.
        match (self.old.ifunc[old as usize], self.new.ifunc[new as usize]) {
            (None, None) => {}
            (Some(left), Some(right))
                if left != NO_RESOLVER
                    && right != NO_RESOLVER
                    && self.old_pair[left as usize].is_some()
                    && self.old_pair[left as usize] == self.new_pair[right as usize] => {}
            _ => return,
        }
        let at = self.pairs.len() as u32;
        self.old_pair[old as usize] = Some(at);
        self.new_pair[new as usize] = Some(at);
        self.pairs.push(Pair {
            old,
            new,
            basis,
            confidence,
            similarity: 0,
            identical: false,
            same_code: false,
            unproven: 0,
            changes: 0,
            sources,
            part: false,
            enters_changed: false,
            open: false,
            assumes: 0,
        });
    }

    fn content(&mut self, old: u32, new: u32) -> u32 {
        if let Some(score) = self.content.get(&(old, new)) {
            return *score;
        }
        let (o, n) = (old as usize, new as usize);
        let parts = [
            (
                3,
                dice(&self.old.sorted_strict[o], &self.new.sorted_strict[n]),
            ),
            (
                2,
                dice(&self.old.sorted_loose[o], &self.new.sorted_loose[n]),
            ),
            (1, dice(&self.old.strings[o], &self.new.strings[n])),
            (1, dice(&self.old.imports[o], &self.new.imports[n])),
            (1, dice(&self.old.constants[o], &self.new.constants[n])),
        ];
        let (mut sum, mut weight) = (0, 0);
        for (part_weight, part) in parts {
            if let Some(part) = part {
                sum += part_weight * part;
                weight += part_weight;
            }
        }
        let score = if weight == 0 { 0 } else { sum / weight };
        self.content.insert((old, new), score);
        score
    }

    /// Agreement of matched neighbours in the call graph, in thousandths.
    fn agreement(&self, old_list: &[u32], new_list: &[u32]) -> Option<u32> {
        let counterparts: Vec<u32> = {
            let mut counterparts: Vec<u32> = old_list
                .iter()
                .filter_map(|ordinal| self.old_pair[*ordinal as usize])
                .map(|pair| self.pairs[pair as usize].new)
                .collect();
            counterparts.sort_unstable();
            counterparts
        };
        let matched_new = new_list
            .iter()
            .filter(|ordinal| self.new_pair[**ordinal as usize].is_some())
            .count();
        let total = counterparts.len() + matched_new;
        if total == 0 {
            return None;
        }
        let agree = new_list
            .iter()
            .filter(|ordinal| counterparts.binary_search(ordinal).is_ok())
            .count();
        Some((2000 * agree / total).min(1000) as u32)
    }

    /// For every old ordinal, the new counterparts of the nearest matched
    /// functions before and after it.
    fn refresh_neighbours(&mut self) {
        let count = self.old.len();
        self.before = vec![None; count];
        self.after = vec![None; count];
        let mut last = None;
        for ordinal in 0..count {
            self.before[ordinal] = last;
            if let Some(pair) = self.old_pair[ordinal] {
                last = Some(self.pairs[pair as usize].new);
            }
        }
        last = None;
        for ordinal in (0..count).rev() {
            self.after[ordinal] = last;
            if let Some(pair) = self.old_pair[ordinal] {
                last = Some(self.pairs[pair as usize].new);
            }
        }
    }

    fn neighbours(&self, old: u32, new: u32) -> u32 {
        let before = self.before[old as usize].is_none_or(|counterpart| counterpart < new);
        let after = self.after[old as usize].is_none_or(|counterpart| counterpart > new);
        500 * u32::from(before) + 500 * u32::from(after)
    }

    fn score(&mut self, old: u32, new: u32, sources: u8) -> Option<u32> {
        self.scores += 1;
        let content = self.content(old, new);
        // Address order can reinforce a match with similar code, but occupying
        // the same gap in two builds cannot establish the identity of weakly
        // related functions.
        if sources == source::GAP && content < MIN_SCORE {
            return None;
        }
        let (o, n) = (old as usize, new as usize);
        let parts = [
            self.agreement(&self.old.callers[o], &self.new.callers[n]),
            self.agreement(&self.old.callees[o], &self.new.callees[n]),
            Some(self.neighbours(old, new)),
        ];
        let present: Vec<u32> = parts.into_iter().flatten().collect();
        let context = present.iter().sum::<u32>() / present.len() as u32;
        Some((600 * content + 400 * context) / 1000)
    }
}

/// Virtual tables of one class (by the content of the class name its
/// type information gives, and the offset to the top) in both builds: the
/// functions in the same slot are the same virtual function. A slot whose
/// two functions are both unpaired pairs them, unless another table
/// proposes otherwise for either. A table with another slot count, or
/// whose paired slots disagree with the pairing, proposes nothing; an
/// existing pair is never overridden. Returns the pairs accepted.
fn pair_vtable_slots(matching: &mut Matching<'_, '_>) -> usize {
    let (old, new) = (matching.old, matching.new);
    let classes = |side: &Side<'_>| {
        let mut map: BTreeMap<(u64, i64), Vec<usize>> = BTreeMap::new();
        for (at, vtable) in side.features.vtables.iter().enumerate() {
            map.entry((vtable.class, vtable.offset_to_top))
                .or_default()
                .push(at);
        }
        map
    };
    let function_at = |side: &Side<'_>, address: u64| {
        let function = side.resolver.index.at_entry(address)?;
        side.resolver
            .thunk(function.ordinal)
            .is_none()
            .then_some(function.ordinal as u32)
    };
    let old_classes = classes(old);
    let new_classes = classes(new);
    let mut proposed: BTreeMap<u32, Option<u32>> = BTreeMap::new();
    let mut proposed_new: BTreeMap<u32, Option<u32>> = BTreeMap::new();
    for (key, olds) in &old_classes {
        let Some(news) = new_classes.get(key) else {
            continue;
        };
        let ([o], [n]) = (olds.as_slice(), news.as_slice()) else {
            continue;
        };
        let left = old.features.slots_of(&old.features.vtables[*o]);
        let right = new.features.slots_of(&new.features.vtables[*n]);
        if left.len() != right.len() {
            continue;
        }
        let slots: Vec<(Option<u32>, Option<u32>)> = left
            .iter()
            .zip(right)
            .map(|(l, r)| (function_at(old, *l), function_at(new, *r)))
            .collect();
        let disagrees = slots.iter().any(|slot| match *slot {
            (Some(l), Some(r)) => {
                let l_pair =
                    matching.old_pair[l as usize].map(|at| matching.pairs[at as usize].new);
                let r_pair =
                    matching.new_pair[r as usize].map(|at| matching.pairs[at as usize].old);
                l_pair.is_some_and(|pair| pair != r) || r_pair.is_some_and(|pair| pair != l)
            }
            (Some(_), None) | (None, Some(_)) => true,
            (None, None) => false,
        });
        if disagrees {
            continue;
        }
        for (l, r) in slots.into_iter().filter_map(|slot| match slot {
            (Some(l), Some(r)) => Some((l, r)),
            _ => None,
        }) {
            if matching.old_pair[l as usize].is_some() || matching.new_pair[r as usize].is_some() {
                continue;
            }
            for (map, from, to) in [(&mut proposed, l, r), (&mut proposed_new, r, l)] {
                map.entry(from)
                    .and_modify(|slot| {
                        if *slot != Some(to) {
                            *slot = None;
                        }
                    })
                    .or_insert(Some(to));
            }
        }
    }
    let mut accepted = 0;
    for (l, r) in proposed {
        let Some(r) = r else { continue };
        if proposed_new.get(&r) == Some(&Some(l))
            && matching.old_pair[l as usize].is_none()
            && matching.new_pair[r as usize].is_none()
        {
            matching.accept(l, r, basis::VTABLE_SLOT, 900, 0);
            accepted += 1;
        }
    }
    accepted
}

/// Pairs thunks of one import where either build holds several. They
/// are interchangeable: each jumps through the same import, so whichever
/// pairs with whichever, the row they make is true. A class of
/// [`Side::thunk_class`] with one thunk on each side pairs them, finest
/// class first; then the thunks left of one kind pair in address order,
/// as many as the side with fewer holds, and at last those left among all
/// kinds pair in address order where both sides hold as many. Any left
/// over are added or removed.
fn pair_thunks(
    old: &Side<'_>,
    new: &Side<'_>,
    olds: &[u32],
    news: &[u32],
    found: &mut Vec<(u32, u32)>,
) {
    let by_address = |side: &Side<'_>, list: &[u32]| {
        let mut list = list.to_vec();
        list.sort_by_key(|ordinal| side.features.functions[*ordinal as usize].address);
        list
    };
    let (mut olds, mut news) = (by_address(old, olds), by_address(new, news));
    // (level, whether a class pairs in order rather than only when unique,
    // whether in order with unequal counts too)
    for (level, in_order, unequal) in [
        (0, false, false),
        (1, false, false),
        (1, true, true),
        (2, true, false),
    ] {
        let mut classes: BTreeMap<ThunkClass, (Vec<u32>, Vec<u32>)> = BTreeMap::new();
        for ordinal in &olds {
            let class = old.thunk_class(*ordinal as usize, level);
            classes.entry(class).or_default().0.push(*ordinal);
        }
        for ordinal in &news {
            let class = new.thunk_class(*ordinal as usize, level);
            classes.entry(class).or_default().1.push(*ordinal);
        }
        let mut paired = Vec::new();
        for (in_old, in_new) in classes.values() {
            let unique = in_old.len() == 1 && in_new.len() == 1;
            if unique || (in_order && (unequal || in_old.len() == in_new.len())) {
                paired.extend(in_old.iter().copied().zip(in_new.iter().copied()));
            }
        }
        olds.retain(|ordinal| !paired.iter().any(|pair| pair.0 == *ordinal));
        news.retain(|ordinal| !paired.iter().any(|pair| pair.1 == *ordinal));
        found.extend(paired);
    }
}

/// Pairs the stubs of indirect functions whose resolvers are paired:
/// the stubs of one resolver go where it says, so they pair with the
/// stubs of its pair as thunks of one import do (see [`pair_thunks`]).
/// Returns how many pairs it made.
fn pair_ifunc_stubs(matching: &mut Matching<'_, '_>) -> usize {
    let stubs = |side: &Side<'_>, pairs: &[Option<u32>]| {
        let mut by_resolver: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (ordinal, resolver) in side.ifunc.iter().enumerate() {
            if let Some(resolver) = resolver.filter(|resolver| *resolver != NO_RESOLVER)
                && pairs[ordinal].is_none()
            {
                by_resolver
                    .entry(resolver)
                    .or_default()
                    .push(ordinal as u32);
            }
        }
        by_resolver
    };
    let (olds, news) = (
        stubs(matching.old, &matching.old_pair),
        stubs(matching.new, &matching.new_pair),
    );
    let mut found = Vec::new();
    for (resolver, old_stubs) in &olds {
        let Some(pair) = matching.old_pair[*resolver as usize] else {
            continue;
        };
        let pair = &matching.pairs[pair as usize];
        if let Some(new_stubs) = news.get(&pair.new) {
            pair_thunks(matching.old, matching.new, old_stubs, new_stubs, &mut found);
        }
    }
    let mut made = 0;
    for (old, new) in found {
        let resolver = matching.old.ifunc[old as usize].unwrap_or(NO_RESOLVER);
        let confidence = matching.old_pair[resolver as usize]
            .map_or(0, |pair| matching.pairs[pair as usize].confidence);
        let before = matching.pairs.len();
        matching.accept(old, new, basis::IFUNC_RESOLVER, confidence, 0);
        made += matching.pairs.len() - before;
    }
    made
}

/// Marks the pairs the virtual tables of one class confirm: where each
/// build has exactly one table of the class (its type information's
/// content and the offset to the top), both have as many slots, and every
/// slot's two functions are paired with each other (or neither slot holds
/// a function of the image), each of those pairs holds the same slot of
/// the same class in both builds. That is evidence from data, not from
/// callers: the slot says which virtual function the code is, whatever
/// the callers do. It pairs nothing and proves no code the same.
fn confirm_vtable_slots(matching: &mut Matching<'_, '_>) {
    let (old, new) = (matching.old, matching.new);
    let classes = |side: &Side<'_>| {
        let mut map: BTreeMap<(u64, i64), Vec<usize>> = BTreeMap::new();
        for (at, vtable) in side.features.vtables.iter().enumerate() {
            map.entry((vtable.class, vtable.offset_to_top))
                .or_default()
                .push(at);
        }
        map
    };
    let function_at = |side: &Side<'_>, address: u64| {
        let function = side.resolver.index.at_entry(address)?;
        side.resolver
            .thunk(function.ordinal)
            .is_none()
            .then_some(function.ordinal as u32)
    };
    let old_classes = classes(old);
    let new_classes = classes(new);
    let mut confirmed: Vec<u32> = Vec::new();
    for (key, olds) in &old_classes {
        let Some(news) = new_classes.get(key) else {
            continue;
        };
        let ([o], [n]) = (olds.as_slice(), news.as_slice()) else {
            continue;
        };
        let left = old.features.slots_of(&old.features.vtables[*o]);
        let right = new.features.slots_of(&new.features.vtables[*n]);
        if left.len() != right.len() {
            continue;
        }
        let mut pairs = Vec::with_capacity(left.len());
        let agrees = left.iter().zip(right).all(|(l, r)| {
            match (function_at(old, *l), function_at(new, *r)) {
                (Some(l), Some(r)) => matching.old_pair[l as usize]
                    .filter(|at| matching.pairs[*at as usize].new == r)
                    .map(|at| pairs.push(at))
                    .is_some(),
                (None, None) => true,
                _ => false,
            }
        });
        if agrees {
            confirmed.extend(pairs);
        }
    }
    for at in confirmed {
        matching.pairs[at as usize].sources |= source::SLOT;
    }
}

/// The matches (old, new ordinal), in old order, of the longest run that
/// is in the same address order in both builds. Of runs of one length,
/// the one each step of which ends at the lowest new ordinal.
fn in_order(matching: &Matching<'_, '_>) -> Vec<(u32, u32)> {
    let matches: Vec<(u32, u32)> = (0..matching.old.len() as u32)
        .filter_map(|o| {
            matching.old_pair[o as usize].map(|pair| (o, matching.pairs[pair as usize].new))
        })
        .collect();
    // ends[k]: the match ending the best run of length k + 1 found so far;
    // before[i]: the match before match i in its run.
    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = vec![None; matches.len()];
    for (at, (_, n)) in matches.iter().enumerate() {
        let k = ends.partition_point(|end| matches[*end].1 < *n);
        before[at] = k.checked_sub(1).map(|k| ends[k]);
        if k == ends.len() {
            ends.push(at);
        } else {
            ends[k] = at;
        }
    }
    let mut run = Vec::with_capacity(ends.len());
    let mut at = ends.last().copied();
    while let Some(i) = at {
        run.push(matches[i]);
        at = before[i];
    }
    run.reverse();
    run
}

fn stage_key(side: &Side<'_>, stage: u8, ordinal: usize) -> Option<u64> {
    match stage {
        basis::NAME => side.observed[ordinal].map(name_hash),
        _ => side.thunk[ordinal],
    }
}

fn add_products(
    candidates: &mut BTreeMap<(u32, u32), u8>,
    old: &[u32],
    new: &[u32],
    bits: u8,
    max: usize,
) {
    if old.is_empty() || new.is_empty() || old.len() > max || new.len() > max {
        return;
    }
    for o in old {
        for n in new {
            *candidates.entry((*o, *n)).or_insert(0) |= bits;
        }
    }
}

/// The environment variable that makes the classification classify every
/// pair in every round rather than only those a newly marked pair can
/// reach: the same rows, more slowly. Tests compare the two.
const RECLASSIFY_ALL: &str = "ZWORD_DIFF_RECLASSIFY_ALL";

/// Match the functions of two builds.
pub(crate) fn run(old: &Side<'_>, new: &Side<'_>, use_names: bool) -> Outcome {
    let mut matching = Matching {
        old,
        new,
        old_pair: vec![None; old.len()],
        new_pair: vec![None; new.len()],
        pairs: Vec::new(),
        content: HashMap::new(),
        scores: 0,
        before: Vec::new(),
        after: Vec::new(),
    };
    // Stage 1: observed names and import thunks, unique on both sides.
    let unique = |side: &Side<'_>, key: &dyn Fn(usize) -> Option<u64>| {
        let mut map: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
        for ordinal in 0..side.len() {
            if let Some(key) = key(ordinal) {
                map.entry(key).or_default().push(ordinal as u32);
            }
        }
        map
    };
    let stages: [(u8, u16, bool); 2] = [
        (basis::NAME, 1000, use_names),
        (basis::IMPORT_THUNK, 1000, true),
    ];
    for (stage_basis, confidence, enabled) in stages {
        if !enabled {
            continue;
        }
        let old_keys = unique(old, &|ordinal| stage_key(old, stage_basis, ordinal));
        let new_keys = unique(new, &|ordinal| stage_key(new, stage_basis, ordinal));
        let mut found: Vec<(u32, u32)> = Vec::new();
        for (key, olds) in &old_keys {
            let Some(news) = new_keys.get(key) else {
                continue;
            };
            if olds.len() == 1 && news.len() == 1 {
                found.push((olds[0], news[0]));
            } else if stage_basis == basis::IMPORT_THUNK && *key != UNBOUND_THUNK {
                // Thunks a name already paired are not among those left.
                let free = |list: &[u32], pairs: &[Option<u32>]| -> Vec<u32> {
                    let list = list.iter().copied();
                    list.filter(|ordinal| pairs[*ordinal as usize].is_none())
                        .collect()
                };
                let olds = free(olds, &matching.old_pair);
                let news = free(news, &matching.new_pair);
                pair_thunks(old, new, &olds, &news, &mut found);
            }
        }
        found.sort_unstable();
        for (o, n) in found {
            if matching.old_pair[o as usize].is_none() && matching.new_pair[n as usize].is_none() {
                matching.accept(o, n, stage_basis, confidence, 0);
            }
        }
    }
    // Stage 2: the same strict code, unique among the unmatched.
    {
        let key = |side: &Side<'_>, pairs: &[Option<u32>]| {
            let mut map: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
            for ordinal in 0..side.len() {
                let function = &side.features.functions[ordinal];
                if pairs[ordinal].is_none()
                    && side.usable(ordinal)
                    && function.token_count >= MIN_EXACT_TOKENS
                {
                    map.entry(function.strict_hash)
                        .or_default()
                        .push(ordinal as u32);
                }
            }
            map
        };
        let old_keys = key(old, &matching.old_pair);
        let new_keys = key(new, &matching.new_pair);
        let mut found: Vec<(u32, u32)> = old_keys
            .iter()
            .filter_map(|(key, olds)| {
                let news = new_keys.get(key)?;
                (olds.len() == 1 && news.len() == 1).then(|| (olds[0], news[0]))
            })
            .collect();
        found.sort_unstable();
        for (o, n) in found {
            matching.accept(o, n, basis::EXACT_CODE, 950, 0);
        }
    }
    // Stage 3: structure, to a fixed point.
    let mut candidates: BTreeMap<(u32, u32), u8> = BTreeMap::new();
    for slot in 0..5 {
        let bucket = |side: &Side<'_>, pairs: &[Option<u32>]| {
            let mut map: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
            for ordinal in 0..side.len() {
                let key = side.signatures[ordinal][slot];
                if key != 0 && pairs[ordinal].is_none() && side.usable(ordinal) {
                    map.entry(key).or_default().push(ordinal as u32);
                }
            }
            map
        };
        let old_buckets = bucket(old, &matching.old_pair);
        let new_buckets = bucket(new, &matching.new_pair);
        for (key, olds) in &old_buckets {
            if let Some(news) = new_buckets.get(key) {
                add_products(&mut candidates, olds, news, source::SIGNATURE, MAX_BUCKET);
            }
        }
    }
    let mut seeded = 0;
    let mut outcome = Outcome::default();
    'rounds: while outcome.rounds < MAX_ROUNDS {
        outcome.rounds += 1;
        // Neighbours of pairs matched since the last round.
        let unmatched_old = |list: &[u32], m: &Matching<'_, '_>| -> Vec<u32> {
            list.iter()
                .copied()
                .filter(|o| m.old_pair[*o as usize].is_none() && old.usable(*o as usize))
                .collect()
        };
        let unmatched_new = |list: &[u32], m: &Matching<'_, '_>| -> Vec<u32> {
            list.iter()
                .copied()
                .filter(|n| m.new_pair[*n as usize].is_none() && new.usable(*n as usize))
                .collect()
        };
        for at in seeded..matching.pairs.len() {
            let pair = matching.pairs[at];
            let (o, n) = (pair.old as usize, pair.new as usize);
            let olds = unmatched_old(&old.callees[o], &matching);
            let news = unmatched_new(&new.callees[n], &matching);
            add_products(
                &mut candidates,
                &olds,
                &news,
                source::CALLEE,
                MAX_NEIGHBOUR_LIST,
            );
            let olds = unmatched_old(&old.callers[o], &matching);
            let news = unmatched_new(&new.callers[n], &matching);
            add_products(
                &mut candidates,
                &olds,
                &news,
                source::CALLER,
                MAX_NEIGHBOUR_LIST,
            );
        }
        seeded = matching.pairs.len();
        // Address gaps between consecutive matches. The gaps are bounded
        // by the longest run of matches in the same address order in both
        // builds: a match out of that order (a function moved, or a wrong
        // match) bounds no gap, so it cannot hide the gaps after it.
        {
            let mut previous: Option<(u32, u32)> = None;
            let mut anchors = in_order(&matching);
            anchors.push((old.len() as u32, new.len() as u32));
            for (o, n) in anchors {
                let (start_old, start_new) = previous.map_or((0, 0), |(po, pn)| (po + 1, pn + 1));
                if o >= start_old && n >= start_new {
                    let olds: Vec<u32> = (start_old..o).collect();
                    let news: Vec<u32> = (start_new..n).collect();
                    let olds = unmatched_old(&olds, &matching);
                    let news = unmatched_new(&news, &matching);
                    if olds.len() <= MAX_NEIGHBOUR_LIST && news.len() <= MAX_NEIGHBOUR_LIST {
                        add_products(
                            &mut candidates,
                            &olds,
                            &news,
                            source::GAP,
                            MAX_NEIGHBOUR_LIST,
                        );
                    } else if olds.len() == news.len() {
                        // A long run of the same length on both sides, such
                        // as a table of stubs: the same position only.
                        for (o, n) in olds.iter().zip(&news) {
                            *candidates.entry((*o, *n)).or_insert(0) |= source::GAP;
                        }
                    }
                }
                if previous.is_none_or(|(_, pn)| n > pn) {
                    previous = Some((o, n));
                }
            }
        }
        candidates.retain(|(o, n), _| {
            matching.old_pair[*o as usize].is_none() && matching.new_pair[*n as usize].is_none()
        });
        if candidates.is_empty() {
            if pair_vtable_slots(&mut matching) == 0 {
                break;
            }
            continue;
        }
        // Best and runner-up of each side.
        matching.refresh_neighbours();
        let mut best_old: HashMap<u32, (u32, u32, u32)> = HashMap::new();
        let mut best_new: HashMap<u32, (u32, u32, u32)> = HashMap::new();
        let mut scored: Vec<(u32, u32, u32, u8)> = Vec::with_capacity(candidates.len());
        let keys: Vec<((u32, u32), u8)> = candidates.iter().map(|(k, v)| (*k, *v)).collect();
        for ((o, n), bits) in keys {
            if matching.scores >= MAX_SCORES {
                outcome.work_bound_reached = true;
                break 'rounds;
            }
            let Some(score) = matching.score(o, n, bits) else {
                continue;
            };
            scored.push((o, n, score, bits));
            for (map, key, other) in [(&mut best_old, o, n), (&mut best_new, n, o)] {
                let entry = map.entry(key).or_insert((0, u32::MAX, 0));
                if score > entry.0 || (score == entry.0 && entry.1 == u32::MAX) {
                    entry.2 = entry.0;
                    *entry = (score, other, entry.2);
                } else if score > entry.2 {
                    entry.2 = score;
                }
            }
        }
        let mut accepted = 0;
        for (o, n, score, bits) in scored {
            let (Some(left), Some(right)) = (best_old.get(&o), best_new.get(&n)) else {
                continue;
            };
            if score >= MIN_SCORE
                && left.0 == score
                && left.1 == n
                && right.0 == score
                && right.1 == o
                && left.2 + MARGIN <= score
                && right.2 + MARGIN <= score
                && matching.old_pair[o as usize].is_none()
                && matching.new_pair[n as usize].is_none()
            {
                matching.accept(o, n, basis::STRUCTURE, score.min(900) as u16, bits);
                accepted += 1;
            }
        }
        if accepted + pair_ifunc_stubs(&mut matching) == 0 && pair_vtable_slots(&mut matching) == 0
        {
            break;
        }
    }
    pair_ifunc_stubs(&mut matching);
    // Leftovers: tied candidates form groups; the rest are added or removed.
    let mut ties: Vec<(u32, u32)> = Vec::new();
    // The score and sources of each tie, for a tie that turns out to have
    // no rival.
    let mut tie_scores: HashMap<(u32, u32), (u16, u8)> = HashMap::new();
    if !outcome.work_bound_reached {
        matching.refresh_neighbours();
        let mut best_old: HashMap<u32, u32> = HashMap::new();
        let mut best_new: HashMap<u32, u32> = HashMap::new();
        let mut scored = Vec::new();
        let keys: Vec<((u32, u32), u8)> = candidates
            .iter()
            .map(|(k, v)| (*k, *v))
            .filter(|((o, n), _)| {
                matching.old_pair[*o as usize].is_none() && matching.new_pair[*n as usize].is_none()
            })
            .collect();
        for ((o, n), bits) in keys {
            if matching.scores >= MAX_SCORES {
                outcome.work_bound_reached = true;
                break;
            }
            if let Some(score) = matching.score(o, n, bits)
                && score >= MIN_SCORE
            {
                scored.push((o, n, score));
                tie_scores.insert((o, n), (score.min(900) as u16, bits));
                let entry = best_old.entry(o).or_insert(0);
                *entry = (*entry).max(score);
                let entry = best_new.entry(n).or_insert(0);
                *entry = (*entry).max(score);
            }
        }
        for (o, n, score) in scored {
            if score + MARGIN > best_old[&o] && score + MARGIN > best_new[&n] {
                ties.push((o, n));
            }
        }
    }
    // A structural pair of code that has a twin (another function with the
    // same instructions on either side), whose data references the
    // mapping does not carry onto each other: the call graph chose one of
    // the twins, but what the code reads says otherwise. No tie is
    // guessed: the twins are left in a group.
    let (old_codes, new_codes) = (old.resolver.codes(), new.resolver.codes());
    let map = DataMap::build(
        &old.resolver,
        &new.resolver,
        matching
            .pairs
            .iter()
            .enumerate()
            // A slot pairing says which function a slot holds, not which
            // data that function reads: it casts no vote.
            .filter(|(_, pair)| pair.basis != basis::VTABLE_SLOT)
            .map(|(at, pair)| (at as u32, pair.old, pair.new, pair.basis)),
        use_names,
    );
    let (old_deep, new_deep) = (DeepKeys::placed(), DeepKeys::placed());
    let mut doubtful: Vec<(u32, u32)> = matching
        .pairs
        .iter()
        .filter(|pair| {
            let (o, n) = (pair.old as usize, pair.new as usize);
            pair.basis == basis::STRUCTURE
                && old_codes.hashes[o] == new_codes.hashes[n]
                && (old_codes.is_twin(pair.old) || new_codes.is_twin(pair.new))
        })
        .filter(|pair| {
            let old_of = |ordinal: u32| matching.old_pair[ordinal as usize];
            let new_of = |ordinal: u32| matching.new_pair[ordinal as usize];
            let slot_only = |pair: u32| matching.pairs[pair as usize].basis == basis::VTABLE_SLOT;
            let data = |side: &Side<'_>, ordinal: u32, keys: Vec<(u8, u64)>| -> Vec<(u8, u64)> {
                let function = &side.features.functions[ordinal as usize];
                side.features
                    .references_of(function)
                    .iter()
                    .zip(keys)
                    .filter(|(reference, _)| !reference.kind.is_transfer())
                    .map(|(_, key)| key)
                    .collect()
            };
            let keys = |old_deep: &DeepKeys, new_deep: &DeepKeys| {
                let slot = &slot_only;
                let (group, dependent) = (&|_: u32| None, &|_: u32| false);
                let olds = old.keys(
                    pair.old, &old_of, slot, group, dependent, use_names, &map, true, old_deep,
                );
                let news = new.keys(
                    pair.new, &new_of, slot, group, dependent, use_names, &map, false, new_deep,
                );
                (data(old, pair.old, olds), data(new, pair.new, news))
            };
            let (mut left, mut right) = keys(&old_deep, &new_deep);
            // Where one lacks data, by what no limit applies to.
            if left.iter().chain(&right).any(|key| key.0 & CUT != 0) {
                (left, right) = keys(old_deep.near(), new_deep.near());
            }
            left != right
        })
        .map(|pair| (pair.old, pair.new))
        .collect();
    // The stubs of a resolver no longer paired are no longer paired either.
    let stubs_of_doubtful: Vec<(u32, u32)> = matching
        .pairs
        .iter()
        .filter(|pair| {
            let resolver = matching.old.ifunc[pair.old as usize].unwrap_or(NO_RESOLVER);
            resolver != NO_RESOLVER && doubtful.iter().any(|(o, _)| *o == resolver)
        })
        .map(|pair| (pair.old, pair.new))
        .collect();
    let stub_count = stubs_of_doubtful.len();
    doubtful.extend(stubs_of_doubtful);
    if !doubtful.is_empty() {
        for (o, n) in &doubtful {
            matching.old_pair[*o as usize] = None;
            matching.new_pair[*n as usize] = None;
            if let Some(pair) = matching
                .pairs
                .iter()
                .find(|pair| (pair.old, pair.new) == (*o, *n))
            {
                tie_scores.insert((*o, *n), (pair.confidence, pair.sources));
            }
        }
        matching
            .pairs
            .retain(|pair| !doubtful.contains(&(pair.old, pair.new)));
        for (at, pair) in matching.pairs.iter().enumerate() {
            matching.old_pair[pair.old as usize] = Some(at as u32);
            matching.new_pair[pair.new as usize] = Some(at as u32);
        }
        let structural = &doubtful[..doubtful.len() - stub_count];
        for (o, _) in structural {
            for (_, n) in structural {
                if old_codes.hashes[*o as usize] == new_codes.hashes[*n as usize] {
                    ties.push((*o, *n));
                }
            }
        }
    }
    // Union-find over old ordinals and new ordinals offset by the old count.
    let offset = old.len() as u32;
    let mut parent: HashMap<u32, u32> = HashMap::new();
    fn find(parent: &mut HashMap<u32, u32>, node: u32) -> u32 {
        let mut root = node;
        while let Some(&up) = parent.get(&root) {
            if up == root {
                break;
            }
            root = up;
        }
        let mut node = node;
        while node != root {
            let up = parent[&node];
            parent.insert(node, root);
            node = up;
        }
        root
    }
    for (o, n) in &ties {
        parent.entry(*o).or_insert(*o);
        parent.entry(offset + n).or_insert(offset + n);
        let (a, b) = (find(&mut parent, *o), find(&mut parent, offset + n));
        if a != b {
            let (low, high) = (a.min(b), a.max(b));
            parent.insert(high, low);
        }
    }
    let mut components: BTreeMap<u32, (Vec<u32>, Vec<u32>)> = BTreeMap::new();
    let nodes: Vec<u32> = {
        let mut nodes: Vec<u32> = parent.keys().copied().collect();
        nodes.sort_unstable();
        nodes
    };
    for node in nodes {
        let root = find(&mut parent, node);
        let entry = components.entry(root).or_default();
        if node < offset {
            entry.0.push(node);
        } else {
            entry.1.push(node - offset);
        }
    }
    let mut in_group_old = vec![false; old.len()];
    let mut in_group_new = vec![false; new.len()];
    // Keyed afresh: the doubtful pairs above are no longer pairs.
    let (old_deep, new_deep) = (DeepKeys::placed(), DeepKeys::placed());
    for (_, (olds, news)) in components {
        if olds.is_empty() || news.is_empty() {
            continue;
        }
        // Rivals whose code, constants and references key alike (see
        // `member_key`), one on each side and no other of the group with
        // that key: a pair. The rest stay rivals.
        let (olds, news) = if olds.len() > 1 || news.len() > 1 {
            let old_of = |ordinal: u32| matching.old_pair[ordinal as usize];
            let new_of = |ordinal: u32| matching.new_pair[ordinal as usize];
            let slot_only = |pair: u32| matching.pairs[pair as usize].basis == basis::VTABLE_SLOT;
            let keys = |side: &Side<'_>,
                        members: &[u32],
                        of: &dyn Fn(u32) -> Option<u32>,
                        is_old: bool,
                        deep: &DeepKeys| {
                let mut cut = false;
                let mut keys: BTreeMap<u64, Vec<u32>> = BTreeMap::new();
                for member in members {
                    if let Some(member_key) = member_key(
                        side,
                        *member,
                        of,
                        &slot_only,
                        &|_| false,
                        use_names,
                        &map,
                        is_old,
                        deep,
                    ) {
                        cut |= member_key.cut;
                        keys.entry(member_key.key).or_default().push(*member);
                    }
                }
                (keys, cut)
            };
            let (mut old_keys, old_cut) = keys(old, &olds, &old_of, true, &old_deep);
            let (mut new_keys, new_cut) = keys(new, &news, &new_of, false, &new_deep);
            // Where one of them lacks data, by what no limit applies to.
            if old_cut || new_cut {
                (old_keys, _) = keys(old, &olds, &old_of, true, old_deep.near());
                (new_keys, _) = keys(new, &news, &new_of, false, new_deep.near());
            }
            let found: Vec<(u32, u32)> = old_keys
                .iter()
                .filter_map(
                    |(key, members)| match (members.as_slice(), new_keys.get(key)) {
                        ([o], Some(news)) if news.len() == 1 => Some((*o, news[0])),
                        _ => None,
                    },
                )
                .collect();
            for (o, n) in &found {
                let (confidence, sources) = tie_scores
                    .get(&(*o, *n))
                    .copied()
                    .unwrap_or((MIN_SCORE as u16, 0));
                matching.accept(*o, *n, basis::STRUCTURE, confidence, sources);
            }
            (
                olds.into_iter()
                    .filter(|o| matching.old_pair[*o as usize].is_none())
                    .collect::<Vec<u32>>(),
                news.into_iter()
                    .filter(|n| matching.new_pair[*n as usize].is_none())
                    .collect::<Vec<u32>>(),
            )
        } else {
            (olds, news)
        };
        if olds.is_empty() || news.is_empty() {
            continue;
        }
        // One candidate on each side: no rival, so a pair, classified
        // like any other.
        if let ([o], [n]) = (olds.as_slice(), news.as_slice()) {
            let (confidence, sources) = tie_scores
                .get(&(*o, *n))
                .copied()
                .unwrap_or((MIN_SCORE as u16, 0));
            matching.accept(*o, *n, basis::STRUCTURE, confidence, sources);
            continue;
        }
        for o in &olds {
            in_group_old[*o as usize] = true;
        }
        for n in &news {
            in_group_new[*n as usize] = true;
        }
        outcome.groups.push((olds, news));
    }
    // The stubs of resolvers the twins and ties above paired.
    pair_ifunc_stubs(&mut matching);
    outcome.removed = (0..old.len() as u32)
        .filter(|o| matching.old_pair[*o as usize].is_none() && !in_group_old[*o as usize])
        .collect();
    outcome.added = (0..new.len() as u32)
        .filter(|n| matching.new_pair[*n as usize].is_none() && !in_group_new[*n as usize])
        .collect();
    outcome.scores = matching.scores;
    confirm_vtable_slots(&mut matching);
    // Classification.
    let mut pairs = std::mem::take(&mut matching.pairs);
    let map = DataMap::build(
        &old.resolver,
        &new.resolver,
        pairs
            .iter()
            .enumerate()
            // A slot pairing says which function a slot holds, not which
            // data that function reads: it casts no vote.
            .filter(|(_, pair)| pair.basis != basis::VTABLE_SLOT)
            .map(|(at, pair)| (at as u32, pair.old, pair.new, pair.basis)),
        use_names,
    );
    let slot_pairs: Vec<bool> = pairs
        .iter()
        .map(|pair| pair.basis == basis::VTABLE_SLOT)
        .collect();
    // A pair that rests on its callers' evidence proves none of their calls
    // unless its own code and data are proven: classify, mark the pairs
    // that rest on callers and are only the same code, and those that are
    // changed where a twin may be the partner, and classify again until no
    // more are marked. Marking only turns identical into the same code, so
    // the set only grows and the loop ends. After the first round only the
    // pairs whose keys can reach a newly marked pair are classified again
    // (see `referring_pairs`), unless the group keys moved.
    let unclassified = pairs.clone();
    let mut classified = unclassified.clone();
    let twins = twins::Twins::new(
        [old, new],
        [&matching.old_pair, &matching.new_pair],
        &pairs,
        use_names,
    );
    // Those of other instructions are changed: what is known of them before
    // any round spares a round that classifies their callers again.
    let mut open: Vec<bool> = (0..pairs.len())
        .map(|at| twins.is_open_from_the_start(at, &pairs, &map))
        .collect();
    let mut dependent_pairs = open.clone();
    let mut queue: Option<Vec<usize>> = None;
    let mut previous_groups = None;
    let mut referrers = None;
    // What the data of the pairs says of which object is which, over all of
    // them and every round.
    let graphs = RefCell::new(Graphs::new(&old.resolver, &new.resolver, use_names));
    // A check of the worklist: with this set, every round classifies every
    // pair, which must give the same rows (see `referring_pairs`).
    let reclassify_all = std::env::var_os(RECLASSIFY_ALL).is_some();
    loop {
        let (old_deep, new_deep) = (DeepKeys::default(), DeepKeys::default());
        let limited = || old.resolver.limited.get() || new.resolver.limited.get();
        let was_limited = limited();
        let groups = group_keys(
            old,
            new,
            &outcome.groups,
            &matching.old_pair,
            &matching.new_pair,
            &slot_pairs,
            &dependent_pairs,
            use_names,
            &map,
        );
        if reclassify_all || previous_groups.as_ref() != Some(&groups) || was_limited != limited() {
            queue = None;
        }
        let (old_groups, new_groups) = &groups;
        let todo = queue
            .take()
            .unwrap_or_else(|| (0..classified.len()).collect());
        for at in todo {
            let pair = &mut classified[at];
            *pair = unclassified[at];
            classify(
                old,
                new,
                &matching.old_pair,
                &matching.new_pair,
                &slot_pairs,
                &dependent_pairs,
                use_names,
                &map,
                (&old_deep, &new_deep),
                (old_groups, new_groups),
                &graphs,
                pair,
            );
        }
        // Two parts of paired owners compared as classify compares a pair,
        // whatever the matching made of them (see `compare_parts`).
        let judge = |old_part: u32, new_part: u32| {
            let mut pair = Pair::of_parts(old_part, new_part);
            classify(
                old,
                new,
                &matching.old_pair,
                &matching.new_pair,
                &slot_pairs,
                &dependent_pairs,
                use_names,
                &map,
                (&old_deep, &new_deep),
                (old_groups, new_groups),
                &graphs,
                &mut pair,
            );
            unprove_pair(old, new, &graphs.borrow(), &mut pair);
            pair
        };
        // Again where two parts compared say more of the data, until every
        // row is judged by all of it.
        loop {
            graphs.borrow_mut().settle((&old.resolver, &new.resolver));
            pairs.clone_from(&classified);
            for pair in &mut pairs {
                unprove_pair(old, new, &graphs.borrow(), pair);
            }
            compare_handlers(old, new, &matching.old_pair, &judge, &mut pairs);
            compare_parts(
                old,
                new,
                &matching.old_pair,
                &matching.new_pair,
                &judge,
                &mut pairs,
            );
            if graphs.borrow().is_settled() {
                break;
            }
        }
        for (at, open) in open.iter_mut().enumerate() {
            *open = *open || twins.is_open(at, &pairs, &map);
        }
        let marked: Vec<bool> = pairs
            .iter()
            .zip(&dependent_pairs)
            .zip(&open)
            .map(|((pair, marked), open)| *marked || *open || rests_on_callers(pair))
            .collect();
        if marked == dependent_pairs {
            break;
        }
        let newly: Vec<usize> = (0..marked.len())
            .filter(|at| marked[*at] && !dependent_pairs[*at])
            .collect();
        dependent_pairs = marked;
        drop((old_deep, new_deep));
        let referrers = referrers.get_or_insert_with(|| (old.referrers(), new.referrers()));
        queue = Some(referring_pairs(
            &pairs,
            &newly,
            (&referrers.0, &referrers.1),
            (&matching.old_pair, &matching.new_pair),
        ));
        previous_groups = Some(groups);
    }
    if use_names {
        for runtime in [true, false] {
            bindings(
                runtime,
                (old, new),
                (&matching.old_pair, &matching.new_pair),
                &outcome.groups,
                (&slot_pairs, &dependent_pairs),
                &map,
                &graphs.borrow(),
                &unclassified,
                &mut pairs,
            );
        }
    }
    for (pair, open) in pairs.iter_mut().zip(open) {
        pair.open = open && !pair.identical && !pair.same_code;
    }
    // A part pair whose owners are paired with each other is folded into
    // the owner pair, which compare_parts marked if the part differs.
    let parts: Vec<bool> = pairs
        .iter()
        .map(|pair| {
            match (
                old.part_of[pair.old as usize],
                new.part_of[pair.new as usize],
            ) {
                (Some(old_owner), Some(new_owner)) => matching.old_pair[old_owner as usize]
                    .is_some_and(|at| pairs[at as usize].new == new_owner),
                _ => false,
            }
        })
        .collect();
    for (pair, part) in pairs.iter_mut().zip(parts) {
        pair.part = part;
    }
    // A pair that lists a kind of change is never identical.
    for pair in &mut pairs {
        if pair.identical && pair.changes != 0 {
            pair.identical = false;
            pair.similarity = pair.similarity.min(999);
        }
    }
    pairs.sort_unstable_by_key(|pair| pair.old);
    outcome.pairs = pairs;
    outcome
}

/// Names that two builds bind in ways of their own (see [`bindings`]).
#[derive(Clone)]
pub(crate) struct BoundNames<'a> {
    /// The names each build defines, and where.
    definitions: [HashMap<&'a str, u64>; 2],
    /// Those one build imports and the other defines.
    imported: HashSet<&'a str>,
    /// Those both define, and bind alike in all else.
    defined: HashSet<&'a str>,
}

impl<'a> BoundNames<'a> {
    /// The names whose definition is proven to be the C++ runtime's (see
    /// [`super::runtime`]). `None` where neither build defines any.
    pub fn of_the_runtime(resolvers: [&Resolver<'a>; 2]) -> Option<Self> {
        let definitions = resolvers.map(|resolver| {
            let bodies = &resolver.features.header.runtime_bodies;
            super::runtime::definitions(resolver.index, bodies)
        });
        Self::of(resolvers, definitions, true)
    }

    /// Those, and every other function a slot of either build is bound to by
    /// its name. That one build defines it and the other imports it says
    /// nothing of whether the two do the same.
    pub fn of_every_function(resolvers: [&Resolver<'a>; 2]) -> Option<Self> {
        let mut bound: HashSet<&str> = HashSet::new();
        for resolver in resolvers {
            bound.extend(resolver.imports_at.values());
            bound.extend(resolver.defined_slots.values().map(|slot| slot.name));
        }
        let definitions = resolvers.map(|resolver| {
            let bodies = &resolver.features.header.runtime_bodies;
            let mut definitions = super::runtime::definitions(resolver.index, bodies);
            definitions.extend(
                super::runtime::functions(resolver.index).filter(|(name, _)| bound.contains(name)),
            );
            definitions
        });
        Self::of(resolvers, definitions, false)
    }

    /// `runtime`: only what the runtime defines.
    fn of(
        resolvers: [&Resolver<'a>; 2],
        definitions: [HashMap<&'a str, u64>; 2],
        runtime: bool,
    ) -> Option<Self> {
        if definitions.iter().all(HashMap::is_empty) {
            return None;
        }
        // What a build imports: the names no symbol of its own has. Of a name
        // that a program may define in the runtime's place, only what the build
        // was linked to find in the runtime's library, by the version its slot
        // asks for, is the runtime's.
        let imports = resolvers.map(|resolver| {
            let slots = resolver.imports_at.iter();
            let mut names: HashSet<&str> = slots
                .filter(|(slot, _)| !resolver.defined_slots.contains_key(slot))
                .map(|(_, name)| *name)
                .collect();
            for (_, name, version) in &resolver.features.header.import_versions {
                if runtime
                    && super::runtime::needs_body(name)
                    && !super::runtime::is_version(version)
                {
                    names.remove(name.as_str());
                }
            }
            names
        });
        let mut imported: HashSet<&str> = HashSet::new();
        for (one, other) in [(0, 1), (1, 0)] {
            let names = definitions[one].keys().copied();
            imported.extend(
                names.filter(|name| imports[other].contains(name) && !imports[one].contains(name)),
            );
        }
        // How slots of code, and slots in data, are bound to what each build
        // defines itself: where both builds bind a name so and not alike, that
        // is another difference.
        type Bound<'a> = HashMap<&'a str, BTreeSet<(Option<SlotLookup>, &'a str)>>;
        let slots = resolvers.map(|resolver| {
            let header = &resolver.features.header;
            let mut code: Bound<'_> = HashMap::new();
            for (_, name, version, _, lookup) in &header.defined_slots {
                let how = (Some(*lookup), version.as_str());
                code.entry(name).or_default().insert(how);
            }
            let mut data: Bound<'_> = HashMap::new();
            for slot in header.runtime_places.iter().flat_map(|place| &place.slots) {
                if slot.by_name
                    && let Some(name) = resolver.features.runtime_name(slot.name)
                {
                    let version = slot
                        .version
                        .and_then(|at| resolver.features.runtime_name(at));
                    let how = (None, version.unwrap_or_default());
                    data.entry(name).or_default().insert(how);
                }
            }
            [code, data]
        });
        let alike = |name: &str| {
            slots[0].iter().zip(&slots[1]).all(|(one, other)| {
                match (one.get(name), other.get(name)) {
                    (Some(one), Some(other)) => one == other,
                    _ => true,
                }
            })
        };
        let defined: HashSet<&str> = definitions[0]
            .keys()
            .copied()
            .filter(|name| definitions[1].contains_key(name) && alike(name))
            .collect();
        Some(Self {
            definitions,
            imported,
            defined,
        })
    }

    /// Only the names one build imports, only those both define, or both.
    fn only(&self, imported: bool, defined: bool) -> Self {
        let mut out = self.clone();
        if !imported {
            out.imported.clear();
        }
        if !defined {
            out.defined.clear();
        }
        out
    }

    /// The features of a build (`side`) with these names bound alike.
    pub fn features(&self, side: usize, features: &Features) -> Features {
        features.rebound(&|slot: &super::features::RuntimeSlot| {
            let name = features.runtime_name(slot.name)?;
            if self.imported.contains(name) {
                // Of what this build defines, not of an address that
                // carries the name in one place of several.
                (slot.pointer.is_none() || self.definitions[side].contains_key(name))
                    .then_some((100, false))
            } else if self.defined.contains(name) && slot.pointer.is_some() {
                Some((101, true))
            } else {
                None
            }
        })
    }

    fn rebound(&self, side: usize) -> Rebound<'a> {
        let mut own: HashMap<u64, &str> = HashMap::new();
        for (name, address) in &self.definitions[side] {
            if let Some(name) = self.imported.get(*name) {
                own.entry(*address)
                    .and_modify(|known| *known = (*known).min(name))
                    .or_insert(name);
            }
        }
        Rebound {
            imported: self.imported.clone(),
            defined: self.defined.clone(),
            own,
        }
    }

    /// The build `resolver` is of, with `features` of [`Self::features`].
    pub fn resolver<'b>(
        &self,
        side: usize,
        resolver: &Resolver<'a>,
        features: &'b Features,
    ) -> Resolver<'b>
    where
        'a: 'b,
    {
        resolver.rebound(features, self.rebound(side))
    }
}

/// Mark the pairs of which nothing differs but how names are bound: of the
/// C++ runtime ([`change::RUNTIME`]) where `runtime`, else of any function
/// ([`change::SYMBOL`]).
///
/// The pairs whose instructions are the same and that differ are compared
/// again as before, with one thing changed in both builds: a name that one
/// imports and the other defines is itself, whoever defines it, and a slot
/// bound by the name of what the image defines holds its address, as one
/// bound directly does. Of the runtime, only names whose definition is proven
/// to be the runtime's take part (see [`super::runtime`]). A pair that is then
/// proven identical differs in no more than that. Any other stays as it was
/// found, with all its kinds: one that is then only the same code says what is
/// unproven of it. Each of the two alone then says which the pair needs.
#[allow(clippy::too_many_arguments)]
fn bindings(
    runtime: bool,
    (old, new): (&Side<'_>, &Side<'_>),
    (old_pair, new_pair): (&[Option<u32>], &[Option<u32>]),
    groups: &[(Vec<u32>, Vec<u32>)],
    (slot_pairs, dependent_pairs): (&[bool], &[bool]),
    map: &DataMap,
    graphs: &Graphs,
    unclassified: &[Pair],
    pairs: &mut [Pair],
) {
    let resolvers = [&old.resolver, &new.resolver];
    let names = if runtime {
        BoundNames::of_the_runtime(resolvers)
    } else {
        BoundNames::of_every_function(resolvers)
    };
    let Some(names) = names else {
        return;
    };
    let differ: Vec<usize> = (0..pairs.len())
        .filter(|at| {
            let pair = &pairs[*at];
            let (of, nf) = (
                &old.features.functions[pair.old as usize],
                &new.features.functions[pair.new as usize],
            );
            !(pair.identical || pair.same_code || pair.is_binding() || pair.unproven != 0)
                && old.features.strict_of(of) == new.features.strict_of(nf)
                && old.features.constants_of(of) == new.features.constants_of(nf)
        })
        .collect();
    if differ.is_empty() {
        return;
    }
    let compare = |import: bool, by_name: bool, which: &[usize], pairs: &[Pair]| -> Vec<Pair> {
        let names = names.only(import, by_name);
        let features = [
            names.features(0, old.features),
            names.features(1, new.features),
        ];
        let old = &old.rebound(&features[0], names.rebound(0));
        let new = &new.rebound(&features[1], names.rebound(1));
        let (old_deep, new_deep) = (DeepKeys::default(), DeepKeys::default());
        let (old_groups, new_groups) = &group_keys(
            old,
            new,
            groups,
            old_pair,
            new_pair,
            slot_pairs,
            dependent_pairs,
            true,
            map,
        );
        // With what the data of the pairs before says of which object is
        // which.
        let graphs = RefCell::new(graphs.clone());
        let classify = |pair: &mut Pair| {
            classify(
                old,
                new,
                old_pair,
                new_pair,
                slot_pairs,
                dependent_pairs,
                true,
                map,
                (&old_deep, &new_deep),
                (old_groups, new_groups),
                &graphs,
                pair,
            );
        };
        let mut classified = pairs.to_vec();
        for at in which {
            classified[*at] = unclassified[*at];
            classify(&mut classified[*at]);
        }
        let judge = |old_part: u32, new_part: u32| {
            let mut pair = Pair::of_parts(old_part, new_part);
            classify(&mut pair);
            unprove_pair(old, new, &graphs.borrow(), &mut pair);
            pair
        };
        loop {
            graphs.borrow_mut().settle((&old.resolver, &new.resolver));
            let mut pairs = classified.clone();
            for at in which {
                unprove_pair(old, new, &graphs.borrow(), &mut pairs[*at]);
            }
            compare_handlers(old, new, old_pair, &judge, &mut pairs);
            compare_parts(old, new, old_pair, new_pair, &judge, &mut pairs);
            if graphs.borrow().is_settled() {
                return pairs;
            }
        }
    };
    let both = compare(true, true, &differ, pairs);
    let alone = |found: &[Pair]| -> Vec<usize> {
        let differ = differ.iter().copied();
        differ.filter(|at| found[*at].identical).collect()
    };
    let mut only = alone(&both);
    for at in &differ {
        if both[*at].same_code {
            pairs[*at].unproven = both[*at].unproven;
            // Which bindings differ is said of these too.
            if !runtime {
                only.push(*at);
            }
        }
    }
    if only.is_empty() {
        return;
    }
    let import = compare(true, false, &only, pairs);
    let by_name = compare(false, true, &only, pairs);
    let [of_import, of_by_name] = if runtime {
        [change::RUNTIME_IMPORT, change::RUNTIME_BY_NAME]
    } else {
        [change::SYMBOL_IMPORT, change::SYMBOL_BY_NAME]
    };
    for at in only {
        let pair = &mut pairs[at];
        let suffices = |found: &Pair| found.identical || both[at].same_code && found.same_code;
        let which = if suffices(&import[at]) {
            of_import
        } else if suffices(&by_name[at]) {
            of_by_name
        } else {
            of_import | of_by_name
        };
        if !runtime {
            // With the other kinds: a definition another module may take
            // the place of, or an import, may do something else.
            pair.changes |= which;
        }
        if both[at].same_code {
            continue;
        }
        if runtime {
            pair.changes = which;
        }
        pair.assumes = both[at].assumes;
        pair.enters_changed = false;
        pair.similarity = pair.similarity.min(999);
    }
}

/// Whether a pair rests on its callers' evidence and is not proven by its
/// own code and data: it is only the same code, and was made by structure
/// or a table slot rather than by a name, an import or code unique to it; or
/// it is changed, and another function may as well be the partner of one of
/// the two ([`Pair::open`]).
/// A function pairing that rests on its callers' evidence never proves
/// those callers' calls unchanged unless the pair's own code and data are
/// proven: the callers' calls are what made it.
pub(crate) fn rests_on_callers(pair: &Pair) -> bool {
    pair.open
        || pair.same_code
            && pair.sources & source::SLOT == 0
            && !matches!(
                pair.basis,
                basis::NAME | basis::IMPORT_THUNK | basis::EXACT_CODE
            )
}

/// Two places of the two builds that the same pointers lead to, by their
/// index in each build's table.
type PlacePair = (usize, usize);

/// The pairs of places the pointers of two places keyed alike name, in
/// order. `None` where a pointer names an indirect function that is not
/// proven the same (see [`Resolver::same_run`]).
fn pointed_pairs(
    (old, new): (&Resolver<'_>, &Resolver<'_>),
    (left, right): PlacePair,
) -> Option<Vec<PlacePair>> {
    let (left, right) = (&old.features.places[left], &new.features.places[right]);
    let (left, right) = (
        old.features.pointers_of(left),
        new.features.pointers_of(right),
    );
    if left.len() != right.len() {
        return None;
    }
    let mut pairs = Vec::new();
    for (left, right) in left.iter().zip(right) {
        let slots = (old.slot_pointed(*left), new.slot_pointed(*right));
        if slots != (None, None) {
            if !old.same_run(slots.0, new, slots.1) {
                return None;
            }
            continue;
        }
        // Functions, imports and strings have no place: their keys say
        // which they are. Text read here is its key too.
        if let (Some(left), Some(right)) = (
            old.features.pointed_index(*left),
            new.features.pointed_index(*right),
        ) && !old.features.places[left].text
            && !new.features.places[right].text
        {
            pairs.push((left, right));
        }
    }
    Some(pairs)
}

/// The new object an old one is, and how much further into it the same place
/// lies; and whether a name says so.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Same {
    object: u64,
    further: u64,
    named: bool,
}

/// Which read-only objects of two builds are the same, as the names of both
/// and the data of the functions keyed alike say. Keys say what each pointer
/// leads to holds, not which of several objects that hold the same it names:
/// `{&a, &a, &b}` and `{&a, &b, &b}` are keyed alike where a and b hold the
/// same, and so is a ring that comes back to its head and one that comes
/// back to a copy of it. So the pointers of both are followed side by side:
/// each object must stand for one of the other build and no other, wherever
/// code takes its address or data points to it. One that stands for two
/// proves nothing for any function that reaches it, unless a name says which
/// it is. (Writable data is keyed by where it lies, which says as much.)
#[derive(Clone, Default)]
pub(crate) struct Graphs {
    /// Each old object's new one; `None` where it stands for two.
    new_of: HashMap<u64, Option<Same>>,
    /// The same the other way, without the distance.
    old_of: HashMap<u64, Option<u64>>,
    followed: HashSet<PlacePair>,
    /// The pairs that hold, or lead to, data that is not proven the same, as
    /// of `settled` contradictions found.
    apart: HashSet<PlacePair>,
    settled: usize,
    contradictions: usize,
    /// The objects, and the distances, found not to be the same: each is one
    /// contradiction, however often it is met.
    refuted: HashSet<(u64, Same)>,
    /// Whether a limit kept a build's data from being read: what was not
    /// read may show any object to stand for two, unless a name says which
    /// it is.
    incomplete: bool,
}

impl Graphs {
    /// With the objects whose name each build gives to one place, by that
    /// name. A compiler numbers the names it makes up (`table.3`): one says
    /// nothing in another build.
    fn new(old: &Resolver<'_>, new: &Resolver<'_>, use_names: bool) -> Self {
        let incomplete = old.features.header.places_cut || new.features.header.places_cut;
        let mut graphs = Self {
            incomplete,
            contradictions: usize::from(incomplete),
            ..Self::default()
        };
        if !use_names {
            return graphs;
        }
        let unique = |resolver: &Resolver<'_>| -> Vec<(u64, u64)> {
            let shared = &resolver.shared_data_names;
            let rows = resolver.data_names.iter();
            rows.filter(|(_, hash, name)| !shared.contains(hash) && !name.contains('.'))
                .map(|(address, hash, _)| (*hash, *address))
                .collect()
        };
        let new_names: HashMap<u64, u64> = unique(new).into_iter().collect();
        for (name, object) in unique(old) {
            if let Some(to) = new_names.get(&name) {
                let same = Same {
                    object: *to,
                    further: 0,
                    named: true,
                };
                graphs.new_of.insert(object, Some(same));
                graphs.old_of.insert(*to, Some(object));
            }
        }
        graphs
    }

    fn same_of(old: &Place, new: &Place) -> Same {
        Same {
            object: new.object,
            further: (new.address - new.object).wrapping_sub(old.address - old.object),
            named: false,
        }
    }

    /// Note that `old` and `new` are named in the same way.
    fn note(&mut self, old: &Place, new: &Place) {
        if old.writable || new.writable {
            return;
        }
        if self.holds(old, new) {
            return;
        }
        let same = Self::same_of(old, new);
        let named = |object: Option<&u64>| {
            let same = object.and_then(|object| self.new_of.get(object).copied().flatten());
            same.is_some_and(|same| same.named)
        };
        let holder = self.old_of.get(&new.object).copied().flatten();
        let mut refuted = named(Some(&old.object)) || named(holder.as_ref());
        if !refuted {
            let to = self.new_of.entry(old.object).or_insert(Some(same));
            if *to != Some(same) {
                *to = None;
                refuted = true;
            }
            let from = self.old_of.entry(new.object).or_insert(Some(old.object));
            if *from != Some(old.object) {
                *from = None;
                refuted = true;
            }
        }
        if refuted && self.refuted.insert((old.object, same)) {
            self.contradictions += 1;
        }
    }

    /// Whether `old` and `new` are the same object, as far as is known.
    fn holds(&self, old: &Place, new: &Place) -> bool {
        if old.writable || new.writable {
            return true;
        }
        let same = Self::same_of(old, new);
        let known = self.new_of.get(&old.object).copied().flatten();
        known.is_some_and(|known| {
            known.object == same.object
                && known.further == same.further
                && (known.named || !self.incomplete)
        }) && self.old_of.get(&new.object) == Some(&Some(old.object))
    }

    /// Follow the data two bodies keyed alike refer to. `false` where that
    /// takes more than `limit` places, or more pointers than the old build
    /// may still read (see [`Limits::graphs`]) where there is a limit.
    fn follow(
        &mut self,
        (old, own): (&Resolver<'_>, &[Reference]),
        (new, theirs): (&Resolver<'_>, &[Reference]),
        limit: usize,
    ) -> bool {
        let mut open = Vec::new();
        for (own, theirs) in own.iter().zip(theirs) {
            if let Some((root, takes)) = places_read((old, own), (new, theirs)) {
                if takes {
                    self.note(&old.features.places[root.0], &new.features.places[root.1]);
                }
                open.push(root);
            }
        }
        while let Some(pair) = open.pop() {
            if !self.followed.insert(pair) {
                continue;
            }
            let pointers = old.features.places[pair.0].pointer_count as usize + 1;
            if self.followed.len() > limit || limit != usize::MAX && !old.may_read(pointers) {
                old.limited.set(true);
                return false;
            }
            let Some(pointees) = pointed_pairs((old, new), pair) else {
                self.contradictions += 1;
                continue;
            };
            for (left, right) in &pointees {
                self.note(&old.features.places[*left], &new.features.places[*right]);
            }
            open.extend(pointees);
        }
        true
    }

    /// Whether no contradiction was found since `apart` was last filled.
    fn is_settled(&self) -> bool {
        self.settled == self.contradictions
    }

    /// Find the pairs that lead to a contradiction, where one was found
    /// since this was last done.
    fn settle(&mut self, builds: (&Resolver<'_>, &Resolver<'_>)) {
        if self.is_settled() {
            return;
        }
        self.settled = self.contradictions;
        let mut holders: HashMap<PlacePair, Vec<PlacePair>> = HashMap::new();
        let mut open = Vec::new();
        for pair in &self.followed {
            let Some(pointees) = pointed_pairs(builds, *pair) else {
                open.push(*pair);
                continue;
            };
            for pointee in pointees {
                let (old, new) = (
                    &builds.0.features.places[pointee.0],
                    &builds.1.features.places[pointee.1],
                );
                if self.holds(old, new) {
                    holders.entry(pointee).or_default().push(*pair);
                } else {
                    open.push(*pair);
                }
            }
        }
        self.apart.clear();
        while let Some(pair) = open.pop() {
            if self.apart.insert(pair) {
                open.extend(holders.get(&pair).into_iter().flatten());
            }
        }
    }

    /// The references of two bodies keyed alike, followed and settled before,
    /// whose data is not proven the same.
    fn apart<'r>(
        &'r self,
        (old, own): (&'r Resolver<'_>, &'r [Reference]),
        (new, theirs): (&'r Resolver<'_>, &'r [Reference]),
    ) -> impl Iterator<Item = usize> + 'r {
        let references = own.iter().zip(theirs).enumerate();
        references.filter_map(move |(at, (own, theirs))| {
            let (root, takes) = places_read((old, own), (new, theirs))?;
            let (left, right) = (&old.features.places[root.0], &new.features.places[root.1]);
            (takes && !self.holds(left, right) || self.apart.contains(&root)).then_some(at)
        })
    }
}

/// What a reference or a pointer in data names, where its key lacks data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Node {
    /// A place: its address, how code reads it, and whether data deeper than
    /// right behind the code points to it (see [`KeyContext::held`]).
    Place(u64, Option<(u8, u16)>, bool),
    /// Code with no pair, as [`DeepKeys`] names it.
    Code(bool, u64),
}

/// What two references, or two pointers in data, of the two builds name,
/// and the depth of the code that leads there.
type Beside = ([Node; 2], u32);

/// The comparison of what the two builds read, where a limit cut some of
/// it. Keys of data that leads to a cut say nothing: read in one build only,
/// it is no change, and elsewhere a change still is. So the two are read
/// side by side, each pair once for all that lead to it.
#[derive(Default)]
struct Unsaid {
    pairs: HashMap<Beside, usize>,
    /// Per pair: whether it differs or leads to one that does, and the pairs
    /// that lead to it. No pair is ever said to be the same.
    found: Vec<(Verdict, Vec<usize>)>,
}

impl Unsaid {
    fn compare(
        &mut self,
        old: &KeyContext<'_, '_>,
        new: &KeyContext<'_, '_>,
        root: Beside,
    ) -> Verdict {
        if let Some(at) = self.pairs.get(&root) {
            return self.found[*at].0;
        }
        let first = self.found.len();
        self.pairs.insert(root, first);
        self.found.push((Verdict::Unproven, Vec::new()));
        let mut open = vec![root];
        let mut differing = Vec::new();
        let mut at = first;
        while let Some(beside) = open.get(at - first).copied() {
            let (verdict, pointees) = compare_beside(old, new, beside);
            if verdict == Verdict::Different {
                differing.push(at);
            }
            // What is left past the limit stays unproven.
            if self.found.len() + pointees.len() <= old.resolver.limits.graphs {
                for pointee in pointees {
                    let next = self.found.len();
                    let to = *self.pairs.entry(pointee).or_insert(next);
                    if to == next {
                        self.found.push((Verdict::Unproven, Vec::new()));
                        open.push(pointee);
                    }
                    if self.found[to].0 == Verdict::Different {
                        differing.push(at);
                    }
                    self.found[to].1.push(at);
                }
            }
            at += 1;
        }
        while let Some(at) = differing.pop() {
            let (verdict, holders) = &mut self.found[at];
            if *verdict != Verdict::Different {
                *verdict = verdict.and(Verdict::Different);
                differing.extend(&*holders);
            }
        }
        self.found[first].0
    }
}

/// Whether what two nodes are and hold differs, as far as both builds read
/// it, and the pairs of what they name that is left to compare.
fn compare_beside(
    old: &KeyContext<'_, '_>,
    new: &KeyContext<'_, '_>,
    beside: Beside,
) -> (Verdict, Vec<Beside>) {
    let mut pairs = Vec::new();
    let verdict = match beside {
        (
            [
                Node::Place(own, access, deeper),
                Node::Place(theirs, read, _),
            ],
            level,
        ) => {
            let places = [(own, access), (theirs, read)];
            compare_places(old, new, places, deeper, level, &mut pairs)
        }
        ([Node::Code(piece, own), Node::Code(theirs_piece, theirs)], level) => {
            if piece == theirs_piece {
                compare_code(old, new, piece, [own, theirs], level, &mut pairs)
            } else {
                Verdict::Different
            }
        }
        _ => Verdict::Different,
    };
    (verdict, pairs)
}

/// [`compare_beside`] for code with no pair, as [`KeyContext::deep`] keys it.
fn compare_code(
    old: &KeyContext<'_, '_>,
    new: &KeyContext<'_, '_>,
    piece: bool,
    [own, theirs]: [u64; 2],
    level: u32,
    pairs: &mut Vec<Beside>,
) -> Verdict {
    let (Some((own, own_seed)), Some((theirs, seed))) =
        (old.body(piece, own), new.body(piece, theirs))
    else {
        return Verdict::Unproven;
    };
    if own_seed != seed || own.len() != theirs.len() {
        return Verdict::Different;
    }
    if level >= MAX_DEPTH {
        return Verdict::Unproven;
    }
    let keys = old.keys_of(own, level + 1).into_iter();
    let keys = keys.zip(new.keys_of(theirs, level + 1));
    let mut verdict = Verdict::Unproven;
    for ((own, theirs), (left, right)) in own.iter().zip(theirs).zip(keys) {
        let one = if (own.instruction, own.kind as u8) != (theirs.instruction, theirs.kind as u8) {
            Verdict::Different
        } else if (left.0 | right.0) & CUT == 0 {
            // As the key of the whole takes them: one that is proven is no
            // other's equal that is not.
            if left == right {
                Verdict::Unproven
            } else {
                Verdict::Different
            }
        } else {
            let named = [old.names(own), new.names(theirs)];
            compare_named(named, [left, right], level + 1, pairs)
        };
        verdict = verdict.and(one);
    }
    verdict
}

/// What two keys of which one lacks data say, by what they are keyed by
/// (see [`KeyContext::names`]): `pairs` takes what is left to compare.
fn compare_named(
    named: [Option<(u64, Node)>; 2],
    [left, right]: [(u8, u64); 2],
    level: u32,
    pairs: &mut Vec<Beside>,
) -> Verdict {
    if (left.0 ^ right.0) & !QUALIFIERS != 0 {
        return Verdict::Different;
    }
    match named {
        [Some((own, left)), Some((theirs, right))] if own == theirs => {
            pairs.push(([left, right], level));
            Verdict::Unproven
        }
        [Some(_), Some(_)] => Verdict::Different,
        _ => Verdict::Unproven,
    }
}

/// [`compare_beside`] for places.
fn compare_places(
    old: &KeyContext<'_, '_>,
    new: &KeyContext<'_, '_>,
    [own, theirs]: [(u64, Option<(u8, u16)>); 2],
    deeper: bool,
    level: u32,
    pairs: &mut Vec<Beside>,
) -> Verdict {
    // Right behind the place code refers to, then deeper (see
    // `KeyContext::place`).
    let next_deeper = own.1.is_none();
    // Data not read is keyed by where it lies, which says nothing of what it
    // holds, nor whether it is writable and known by its place.
    let place = |left: (u8, u64), right: (u8, u64)| {
        if (left.0 | right.0) & CUT == 0 {
            Verdict::of_keys(left, right)
        } else {
            Verdict::Unproven
        }
    };
    let (left, left_pointees) = old.held(own.0, own.1, level, deeper);
    let (right, right_pointees) = new.held(theirs.0, theirs.1, level, deeper);
    let mut verdict = match (&left, &right) {
        (PlaceHead::Key(left, own), PlaceHead::Key(right, theirs)) => {
            place((*left, *own), (*right, *theirs))
        }
        (PlaceHead::Key(tag, _), PlaceHead::Holds(..))
        | (PlaceHead::Holds(..), PlaceHead::Key(tag, _)) => {
            return if tag & CUT == 0 {
                Verdict::Different
            } else {
                Verdict::Unproven
            };
        }
        (PlaceHead::Holds(left, own, holds), PlaceHead::Holds(right, theirs, held)) => {
            if holds.content != held.content || left_pointees.len() != right_pointees.len() {
                return Verdict::Different;
            }
            place((*left, *own), (*right, *theirs))
        }
    };
    for ((own, left), (theirs, right)) in left_pointees.into_iter().zip(right_pointees) {
        let one = match (left, right) {
            (Pointee::Data(..), Pointee::Data(..)) => {
                let node = |pointer: u64| Node::Place(pointer, None, next_deeper);
                pairs.push(([node(own), node(theirs)], level));
                Verdict::Unproven
            }
            (Pointee::Key(left, own_key), Pointee::Key(right, their_key)) => {
                let keys = [(left, own_key), (right, their_key)];
                if (left | right) & CUT == 0 {
                    Verdict::of_keys(keys[0], keys[1])
                } else {
                    let named = [old.function_named(own), new.function_named(theirs)];
                    compare_named(named, keys, level + 1, pairs)
                }
            }
            // Text is a string or a place that holds one, which may not have
            // been read; what else is no data is known to be none.
            (Pointee::Key(tag, key), Pointee::Data(..)) => {
                same_text((tag, key), new.held(theirs, None, level, true).0)
            }
            (Pointee::Data(..), Pointee::Key(tag, key)) => {
                same_text((tag, key), old.held(own, None, level, true).0)
            }
        };
        verdict = verdict.and(one);
    }
    verdict.and(Verdict::Unproven)
}

/// Whether the key of what a pointer names may be that of the data another
/// build's pointer names.
fn same_text(key: (u8, u64), data: PlaceHead<'_>) -> Verdict {
    let same = match data {
        PlaceHead::Key(tag, _) if tag & CUT != 0 => key.0 & !QUALIFIERS == 4,
        PlaceHead::Key(tag, text) => Verdict::of_keys(key, (tag, text)) != Verdict::Different,
        PlaceHead::Holds(..) => false,
    };
    if same {
        Verdict::Unproven
    } else {
        Verdict::Different
    }
}

/// The places two references read or take the address of, and whether they
/// take it: a value read, or called through, says nothing of which object
/// holds it.
fn places_read(
    (old, own): (&Resolver<'_>, &Reference),
    (new, theirs): (&Resolver<'_>, &Reference),
) -> Option<(PlacePair, bool)> {
    // A function, an import or a string is what it is keyed by, not the
    // slot or the bytes that say so.
    let place = |resolver: &Resolver<'_>, reference: &Reference| {
        !matches!(reference.kind, RefKind::Call | RefKind::Jump)
            && resolver.identity(reference.kind, reference.target, reference.width)
                == Identity::Other
    };
    if !place(old, own) || !place(new, theirs) {
        return None;
    }
    let left = old.features.place_index(own.target, own.access())?;
    let right = new.features.place_index(theirs.target, theirs.access())?;
    let takes =
        own.kind == RefKind::Data && own.width == 0 && !old.features.places[left].jump_table;
    Some(((left, right), takes))
}

/// Whether two references name no indirect function, or the same (see
/// [`Resolver::same_run`]).
fn same_slots(
    (old, own): (&Resolver<'_>, &Reference),
    (new, theirs): (&Resolver<'_>, &Reference),
) -> bool {
    let slots = (old.slot_reached(own), new.slot_reached(theirs));
    slots == (None, None) || old.same_run(slots.0, new, slots.1)
}

/// Whether two bodies keyed alike, of one build or of two, reach the same
/// indirect functions and data of one shape (see [`Graphs`]). Not where that
/// takes more than [`Limits::graph`] places, or all of them more than
/// [`Limits::graphs`] pointers.
fn same_graph(
    (old, own): (&Resolver<'_>, &[Reference]),
    (new, theirs): (&Resolver<'_>, &[Reference]),
) -> bool {
    let mut graphs = Graphs::default();
    if own.len() != theirs.len()
        || !own
            .iter()
            .zip(theirs)
            .all(|(own, theirs)| same_slots((old, own), (new, theirs)))
        || !old.may_read(own.len())
        || !graphs.follow((old, own), (new, theirs), old.limits.graph)
    {
        return false;
    }
    graphs.settle((old, new));
    graphs.apart((old, own), (new, theirs)).next().is_none()
}

/// The references of one body, with how they are keyed and their keys.
pub(crate) type Keyed<'r, 'k, 'a> = (&'r KeyContext<'k, 'a>, &'r [Reference], &'r mut [(u8, u64)]);

/// Whether a limit may be why two bodies with these keys, taken before
/// [`compare_references`], are not proven the same. What the data of such
/// bodies says of which object is which is still followed (see [`Graphs`]):
/// it must not go unsaid for the limit.
fn may_be_cut(old: &Keyed<'_, '_, '_>, new: &Keyed<'_, '_, '_>) -> bool {
    [old, new].iter().any(|(context, _, keys)| {
        context.resolver.limited.get() || keys.iter().any(|key| key.0 & CUT != 0)
    })
}

/// Compares the references of two bodies one by one, and gives their keys
/// the outcome: equal and proven for the same, equal and unproven where no
/// difference was found but the same is not proven, not equal for a
/// difference. What they say together.
///
/// Where a limit left data out of a key, the key is not asked: what no limit
/// applies to says whether they differ (see [`KeyContext::near`]), and so
/// does all that both builds read (see [`Unsaid`]); neither says they are the
/// same.
pub(crate) fn compare_references(old: Keyed<'_, '_, '_>, new: Keyed<'_, '_, '_>) -> Verdict {
    let ((old, old_references, old_keys), (new, new_references, new_keys)) = (old, new);
    if old_keys.len() != new_keys.len() {
        return Verdict::Different;
    }
    let mut near = None;
    let mut all = Verdict::Same;
    for (at, (own, theirs)) in old_references.iter().zip(new_references).enumerate() {
        let (left, right) = (&mut old_keys[at], &mut new_keys[at]);
        let verdict = if (left.0 | right.0) & CUT != 0 {
            let (near_old, near_new) = near.get_or_insert_with(|| {
                (
                    old.near().keys_of(old_references, 0),
                    new.near().keys_of(new_references, 0),
                )
            });
            let mut pairs = Vec::new();
            let named = [old.names(own), new.names(theirs)];
            let mut verdict = Verdict::Unproven
                .and(Verdict::of_keys(near_old[at], near_new[at]))
                .and(compare_named(named, [*left, *right], 0, &mut pairs));
            let mut unsaid = old.deep.unsaid.borrow_mut();
            for pair in pairs {
                verdict = verdict.and(unsaid.compare(old, new, pair));
            }
            verdict
        } else {
            let slots = if same_slots((old.resolver, own), (new.resolver, theirs)) {
                Verdict::Same
            } else {
                Verdict::Unproven
            };
            Verdict::of_keys(*left, *right).and(slots)
        };
        match verdict {
            Verdict::Same => {}
            Verdict::Unproven => {
                left.0 = (left.0 | right.0 | UNPROVEN) & !CUT;
                *right = *left;
            }
            Verdict::Different => {
                (left.0, right.0) = (left.0 & !CUT, right.0 & !CUT);
                // What makes them differ may be what their keys lack.
                if *left == *right {
                    right.1 = !left.1;
                }
            }
        }
        all = all.and(verdict);
    }
    all
}

/// [`compare_references`] for one pair shown by itself, and marks the references
/// whose data the pair itself or the names of both builds show to be another
/// (see [`Graphs`]). What the data of other pairs says of it is left out.
pub(crate) fn unprove_apart(old: Keyed<'_, '_, '_>, new: Keyed<'_, '_, '_>, use_names: bool) {
    let ((old, old_references, old_keys), (new, new_references, new_keys)) = (old, new);
    let keyed = (
        (old, old_references, &mut *old_keys),
        (new, new_references, &mut *new_keys),
    );
    let cut = may_be_cut(&keyed.0, &keyed.1);
    match compare_references(keyed.0, keyed.1) {
        Verdict::Same => {}
        Verdict::Unproven if cut => {}
        _ => return,
    }
    let (old, new) = (old.resolver, new.resolver);
    let mut graphs = Graphs::new(old, new, use_names);
    graphs.follow((old, old_references), (new, new_references), usize::MAX);
    graphs.settle((old, new));
    for at in graphs.apart((old, old_references), (new, new_references)) {
        old_keys[at].0 |= UNPROVEN;
        new_keys[at].0 |= UNPROVEN;
    }
}

/// Two thunks of one import with the same instructions: what differs is the
/// index of the stub's relocation, a placement.
fn same_thunk(old: &Side<'_>, new: &Side<'_>, pair: &Pair) -> bool {
    let (of, nf) = (
        &old.features.functions[pair.old as usize],
        &new.features.functions[pair.new as usize],
    );
    let import = old.thunk[pair.old as usize];
    import.is_some()
        && import == new.thunk[pair.new as usize]
        && old.features.loose_of(of) == new.features.loose_of(nf)
}

/// A pair classified identical whose data is not proven the same (see
/// [`Graphs`]) is the same code only.
fn unprove_pair(old: &Side<'_>, new: &Side<'_>, graphs: &Graphs, pair: &mut Pair) {
    let (of, nf) = (
        &old.features.functions[pair.old as usize],
        &new.features.functions[pair.new as usize],
    );
    let (own, theirs) = (
        old.features.references_of(of),
        new.features.references_of(nf),
    );
    if pair.identical
        && !same_thunk(old, new, pair)
        && own.len() == theirs.len()
        && graphs
            .apart((&old.resolver, own), (&new.resolver, theirs))
            .next()
            .is_some()
    {
        pair.identical = false;
        pair.same_code = true;
        pair.unproven |= unproven::DATA;
    }
}

/// The tokens of one function combined with the keys of each
/// instruction's references (see [`reference_keys`]).
pub(crate) fn combined_tokens(
    strict: &[u32],
    references: &[super::features::Reference],
    keys: &[(u8, u64)],
) -> Vec<u32> {
    let mut tokens = Vec::with_capacity(strict.len());
    let mut at = 0;
    for (index, token) in strict.iter().enumerate() {
        let mut hash = Hash::new(b'C');
        hash.u32(*token);
        while at < references.len() && references[at].instruction as usize <= index {
            if references[at].instruction as usize == index {
                hash.byte(references[at].kind as u8);
                hash.byte(keys[at].0);
                hash.u64(keys[at].1);
            }
            at += 1;
        }
        tokens.push(hash.finish32());
    }
    tokens
}

/// Per number, a row of numbers.
struct Rows {
    /// Where each row starts in `values`, and where the last ends.
    starts: Vec<u32>,
    values: Vec<u32>,
}

impl Rows {
    /// The values that `entries` gives, each with its row, the same each time.
    fn new(rows: usize, entries: impl Fn(&mut dyn FnMut(u32, u32))) -> Self {
        let mut ends = vec![0u32; rows + 1];
        entries(&mut |row, _| ends[row as usize] += 1);
        let mut total = 0;
        for end in &mut ends {
            total += *end;
            *end = total;
        }
        // From each row's end down to its start, which ends the row before.
        let mut values = vec![0; total as usize];
        entries(&mut |row, value| {
            let at = &mut ends[row as usize];
            *at -= 1;
            values[*at as usize] = value;
        });
        Self {
            starts: ends,
            values,
        }
    }

    fn of(&self, row: usize) -> &[u32] {
        &self.values[self.starts[row] as usize..self.starts[row + 1] as usize]
    }
}

/// Which places hold a pointer: their pointers are ranges of one list that
/// overlap where a table is read from several of its entries on. Each place
/// is given once (see [`Self::take`]).
#[derive(Clone)]
struct Holders {
    /// The places that hold pointers and where these start, by that.
    places: Vec<(u32, u32)>,
    /// Where they end, zero once given, as the leaves of a binary tree of
    /// their maxima: those of node `n` are `2n` and `2n + 1`.
    ends: Vec<u32>,
}

impl Holders {
    fn new(places: &[Place]) -> Self {
        let mut rows: Vec<(u32, u32)> = places
            .iter()
            .enumerate()
            .filter(|(_, place)| place.pointer_count != 0)
            .map(|(at, place)| (place.pointer_start, at as u32))
            .collect();
        rows.sort_unstable();
        let leaves = rows.len().next_power_of_two();
        let mut ends = vec![0; 2 * leaves];
        for (at, (start, place)) in rows.iter().enumerate() {
            ends[leaves + at] = start + places[*place as usize].pointer_count;
        }
        for node in (1..leaves).rev() {
            ends[node] = ends[2 * node].max(ends[2 * node + 1]);
        }
        Self { places: rows, ends }
    }

    /// A place that holds the pointer at `pointer` of the list and was not
    /// given before.
    fn take(&mut self, pointer: u32) -> Option<u32> {
        if self.ends[1] <= pointer {
            return None;
        }
        let leaves = self.ends.len() / 2;
        // The first place that ends past the pointer, if it starts there or
        // before it: the others start later.
        let mut node = 1;
        while node < leaves {
            node = 2 * node + usize::from(self.ends[2 * node] <= pointer);
        }
        let (start, place) = *self.places.get(node - leaves)?;
        if start > pointer {
            return None;
        }
        self.ends[node] = 0;
        while node > 1 {
            node /= 2;
            self.ends[node] = self.ends[2 * node].max(self.ends[2 * node + 1]);
        }
        Some(place)
    }
}

/// Who refers to the functions and the places of one build: a function or
/// place (by its index past the functions) and what is one step from it. The
/// functions whose keys can name a function are found back from it through
/// the data, whose keys are those of what it points to, to the end.
struct Referrers {
    functions: usize,
    /// The functions that call or jump to a function or into it (or into a
    /// piece of code that does), or that refer to a place.
    code: Rows,
    /// The pointers that name it, by their index in `Features::pointers`.
    pointers: Rows,
    holders: Holders,
}

/// The pairs whose comparison keys can name one of the pairs `newly`: a
/// pair one of whose functions calls, jumps into, or reads a place that
/// points at a function of a newly marked pair, directly or through
/// functions with no pair (whose keys are their own references, see
/// [`KeyContext::function`]). Only those can classify otherwise once the
/// newly marked pairs key as unproven.
fn referring_pairs(
    pairs: &[Pair],
    newly: &[usize],
    referrers: (&Referrers, &Referrers),
    pair_of: (&[Option<u32>], &[Option<u32>]),
) -> Vec<usize> {
    // A newly marked pair's own keys name it where its code calls itself
    // or another newly marked pair.
    let mut found: BTreeSet<usize> = newly.iter().copied().collect();
    for (side, referrers, pair_of) in [
        (true, referrers.0, pair_of.0),
        (false, referrers.1, pair_of.1),
    ] {
        // Functions and places; each once, whatever leads to it.
        let mut seen = vec![false; referrers.functions];
        let mut holders = referrers.holders.clone();
        let mut stack: Vec<u32> = newly
            .iter()
            .map(|at| if side { pairs[*at].old } else { pairs[*at].new })
            .collect();
        for ordinal in &stack {
            seen[*ordinal as usize] = true;
        }
        while let Some(node) = stack.pop() {
            for referrer in referrers.code.of(node as usize) {
                if std::mem::replace(&mut seen[*referrer as usize], true) {
                    continue;
                }
                match pair_of[*referrer as usize] {
                    Some(at) => {
                        found.insert(at as usize);
                    }
                    None => stack.push(*referrer),
                }
            }
            for pointer in referrers.pointers.of(node as usize) {
                while let Some(place) = holders.take(*pointer) {
                    stack.push(referrers.functions as u32 + place);
                }
            }
        }
    }
    found.into_iter().collect()
}

/// A function's own code includes its parts: an owner pair is identical
/// or the same code only when the parts of the old function and those of
/// the new one match one to one, each the same code as the part it
/// matches. The parts are compared with each other directly (`judge`
/// compares two of them as classify compares a pair), not through the
/// pairs the matching gave them: a part left ambiguous, removed or added
/// there is still the function's code. A part that matches none, or
/// another number of parts, makes the owner changed (`cold_part`), and
/// what differs between the parts in the same place of the two lists is
/// its change too (instructions, operands, calls). A part that is only
/// the same code makes an identical owner the same code; a part whose
/// extent no table gives (its end guessed, or the code not read whole)
/// is not proven the same, so its owner is not identical either
/// (`unproven` names `part_extent`).
///
/// A part one side ties to its function and the other side leaves a row
/// of its own (its owner not proven there) is still the function's code:
/// its pair says whether it differs.
///
/// Code the function runs as its own that is no part of it
/// (`Side::jumps_back`) counts by its pair too. Where it has none, that alone
/// says nothing: parts of a few instructions are often alike, and left
/// unpaired in both builds. It is compared directly with the code the
/// same jump of the paired function enters: the same code leaves the pair
/// as it is, other code is a change, and where the comparison leaves a
/// reference unproven, or that jump enters no function to compare with,
/// the pair is not identical. The parts of code compared so have no pair
/// of owners that covers them, so they count the same way.
///
/// Code that may be the function's own or a function it tail-calls
/// (`Side::may_run`) is judged alike, but what differs there is no change
/// of this function: the pair is not proven to run the same code.
fn compare_parts(
    old: &Side<'_>,
    new: &Side<'_>,
    old_pair: &[Option<u32>],
    new_pair: &[Option<u32>],
    judge: &dyn Fn(u32, u32) -> Pair,
    pairs: &mut [Pair],
) {
    // A part's extent is proven when the index gives its end and the
    // decode read all of it.
    let extent_unproven = |side: &Side<'_>, part: u32| {
        side.features.functions[part as usize].flags
            & (flag::EXTENT_GUESSED | flag::TRUNCATED | flag::UNREADABLE | flag::SKIPPED)
            != 0
    };
    let mut judged: HashMap<(u32, u32), Pair> = HashMap::new();
    loop {
        let mut moved = false;
        for at in 0..pairs.len() {
            let (o, n) = (pairs[at].old, pairs[at].new);
            if old.parts[o as usize].is_empty()
                && new.parts[n as usize].is_empty()
                && old.within[o as usize].is_empty()
                && old.lands_in[o as usize].is_empty()
                && new.lands_in[n as usize].is_empty()
                && old.jumps_back[o as usize].is_empty()
                && new.jumps_back[n as usize].is_empty()
                && old.may_run[o as usize].is_empty()
                && new.may_run[n as usize].is_empty()
            {
                continue;
            }
            let mut differs = false;
            let mut kinds = 0;
            // The pair, the parts it matched, and the code with no pair it
            // enters, compared directly.
            let mut runs: Vec<Run> = vec![Run::own(o, n)];
            let mut unproven_bits = 0;
            // A part or code held elsewhere the same on the assumption of
            // `Pair::assumes`: so is this pair.
            let mut assumes = 0;
            // A part whose counterpart is a row of its own: by its pair.
            let mut by_pair = |pair: &Pair, differs: &mut bool, kinds: &mut u16| {
                if !(pair.identical || pair.same_code) {
                    *differs = true;
                    *kinds |= pair.changes;
                } else if pair.same_code {
                    unproven_bits |= pair.unproven | unproven::CALLS;
                }
                assumes |= pair.assumes;
            };
            let mut olds: Vec<u32> = Vec::new();
            for part in &old.parts[o as usize] {
                match old_pair[*part as usize].map(|index| &pairs[index as usize]) {
                    Some(part_pair) if new.part_of[part_pair.new as usize].is_none() => {
                        by_pair(part_pair, &mut differs, &mut kinds);
                    }
                    _ => olds.push(*part),
                }
            }
            let mut news: Vec<u32> = Vec::new();
            for part in &new.parts[n as usize] {
                match new_pair[*part as usize].map(|index| &pairs[index as usize]) {
                    Some(part_pair) if old.part_of[part_pair.old as usize].is_none() => {
                        by_pair(part_pair, &mut differs, &mut kinds);
                    }
                    _ => news.push(*part),
                }
            }
            if olds.iter().any(|part| extent_unproven(old, *part))
                || news.iter().any(|part| extent_unproven(new, *part))
            {
                unproven_bits |= unproven::EXTENT;
            }
            // Two parts compared: by their pair when the matching paired
            // them with each other (what compare_parts found for that pair
            // included), else as classify compares a pair.
            let mut compare = |old_part: u32, new_part: u32| -> Pair {
                if let Some(index) = old_pair[old_part as usize]
                    && pairs[index as usize].new == new_part
                {
                    return pairs[index as usize];
                }
                *judged
                    .entry((old_part, new_part))
                    .or_insert_with(|| judge(old_part, new_part))
            };
            let same = |pair: &Pair| pair.identical || pair.same_code;
            if olds.len() != news.len() {
                differs = true;
            } else if !olds.is_empty() {
                // In place first, as the two builds lay the parts out; else
                // each old part takes the first free new part that is the
                // same code, an identical one first.
                let in_place: Vec<Pair> = olds
                    .iter()
                    .zip(&news)
                    .map(|(old_part, new_part)| compare(*old_part, *new_part))
                    .collect();
                let mut matched: Vec<Pair> = Vec::new();
                if in_place.iter().all(same) {
                    matched = in_place;
                } else {
                    let mut free = vec![true; news.len()];
                    for old_part in &olds {
                        let mut found: Option<(usize, Pair)> = None;
                        for (index, new_part) in news.iter().enumerate() {
                            if !free[index] {
                                continue;
                            }
                            let pair = compare(*old_part, *new_part);
                            if pair.identical {
                                found = Some((index, pair));
                                break;
                            }
                            if pair.same_code && found.is_none() {
                                found = Some((index, pair));
                            }
                        }
                        match found {
                            Some((index, pair)) => {
                                free[index] = false;
                                matched.push(pair);
                            }
                            None => {
                                differs = true;
                                break;
                            }
                        }
                    }
                    if differs {
                        for pair in in_place.iter().filter(|pair| !same(pair)) {
                            kinds |= pair.changes;
                        }
                    }
                }
                if !differs {
                    for pair in &matched {
                        if pair.same_code {
                            unproven_bits |= pair.unproven | unproven::CALLS;
                        }
                        if pair.enters_changed {
                            differs = true;
                        }
                        assumes |= pair.assumes;
                        runs.push(Run::own(pair.old, pair.new));
                    }
                }
            }
            // Code it or its parts run in the middle of another function:
            // the keys put it at the same offset of the paired function;
            // that pair must not differ, or this one may run changed code.
            let mut enters_changed = false;
            let mut next = 0;
            while let Some(&run) = runs.get(next) {
                next += 1;
                let (run_old, run_new) = (run.old, run.new);
                let mut differs_here = false;
                for holder in &old.within[run_old as usize] {
                    if let Some(index) = old_pair[*holder as usize] {
                        let holder_pair = &pairs[index as usize];
                        if !(holder_pair.identical || holder_pair.same_code) {
                            differs_here = true;
                        } else if holder_pair.same_code {
                            unproven_bits |= holder_pair.unproven | unproven::CALLS;
                        }
                        assumes |= holder_pair.assumes;
                    }
                }
                // Code a jump table with no proven extent lands in, in the
                // middle of another function: the pair is already not
                // proven the same for its table, and may run changed code
                // if that function's pair differs.
                let differs_at = |pair: Option<u32>| {
                    pair.is_some_and(|index| {
                        let holder_pair = &pairs[index as usize];
                        !(holder_pair.identical || holder_pair.same_code)
                    })
                };
                if old.lands_in[run_old as usize]
                    .iter()
                    .any(|holder| differs_at(old_pair[*holder as usize]))
                    || new.lands_in[run_new as usize]
                        .iter()
                        .any(|holder| differs_at(new_pair[*holder as usize]))
                {
                    differs_here = true;
                }
                // Code it jumps to that jumps back into it, that was split
                // off it or that only conditional jumps enter, which nothing
                // ties to it as a part: it runs that code as its own, so a
                // pair of it that differs is a change in what this pair
                // runs, and one the same only on unproven references leaves
                // this pair so too. Where the code may be a function of its
                // own instead, a pair that differs leaves this one unproven.
                // Such code with no pair is compared directly with what the
                // same jump of the other function enters; so is code whose
                // pair differs where the other function does not enter the
                // other half of it (equal code folded into one function has
                // several names, and the pair may go by another one).
                for may in [false, true] {
                    let entered = |side: &Side<'_>, ordinal: u32| -> Vec<u32> {
                        if may {
                            return side.may_run[ordinal as usize].clone();
                        }
                        let mut entered = side.jumps_back[ordinal as usize].clone();
                        if run.direct {
                            entered.extend(&side.parts[ordinal as usize]);
                        }
                        entered
                    };
                    let mut unpaired = [Vec::new(), Vec::new()];
                    for (at, (side, ordinal, pair_of)) in
                        [(old, run_old, old_pair), (new, run_new, new_pair)]
                            .into_iter()
                            .enumerate()
                    {
                        let (other, other_ordinal) = [(new, run_new), (old, run_old)][at];
                        for target in entered(side, ordinal) {
                            let facing = pair_of[target as usize].filter(|index| {
                                let pair = &pairs[*index as usize];
                                let counterpart = [pair.new, pair.old][at];
                                same(pair) || other.jumps_to(other_ordinal, counterpart)
                            });
                            let Some(index) = facing else {
                                unpaired[at].push(target);
                                continue;
                            };
                            let target_pair = &pairs[index as usize];
                            if !same(target_pair) {
                                if may {
                                    unproven_bits |= unproven::CALLS;
                                } else {
                                    differs_here = true;
                                }
                            } else if target_pair.same_code {
                                unproven_bits |= target_pair.unproven | unproven::CALLS;
                            }
                            assumes |= target_pair.assumes;
                        }
                    }
                    let Some(entries) = unpaired_entries(old, new, (run_old, run_new), &unpaired)
                    else {
                        // The two functions' references do not line up, so
                        // the pair differs already; and what it enters may.
                        if may {
                            unproven_bits |= unproven::CALLS;
                        } else {
                            differs_here = true;
                        }
                        continue;
                    };
                    // A part no jump enters (a table or a landing pad may):
                    // nothing here says what it corresponds to.
                    let faced = |target: u32, of: fn(&Entry) -> Option<u32>| {
                        entries.iter().any(|entry| of(entry) == Some(target))
                    };
                    if !unpaired[0].iter().all(|part| faced(*part, |entry| entry.0))
                        || !unpaired[1].iter().all(|part| faced(*part, |entry| entry.1))
                    {
                        unproven_bits |= unproven::CALLS;
                    }
                    for entry in entries {
                        let (Some(old_target), Some(new_target)) = entry else {
                            unproven_bits |= unproven::CALLS;
                            continue;
                        };
                        let entered = Run {
                            old: old_target,
                            new: new_target,
                            direct: true,
                            may: run.may || may,
                        };
                        if runs.iter().any(|other| other.covers(&entered)) {
                            continue;
                        }
                        let found = compare(old_target, new_target);
                        if !same(&found) {
                            if may {
                                unproven_bits |= unproven::CALLS;
                            } else {
                                differs_here = true;
                            }
                            continue;
                        }
                        if found.same_code {
                            unproven_bits |= found.unproven | unproven::CALLS;
                        }
                        if extent_unproven(old, old_target) || extent_unproven(new, new_target) {
                            unproven_bits |= unproven::EXTENT;
                        }
                        assumes |= found.assumes;
                        runs.push(entered);
                    }
                }
                if differs_here && run.may {
                    unproven_bits |= unproven::CALLS;
                } else if differs_here {
                    enters_changed = true;
                }
            }
            let pair = &mut pairs[at];
            if differs && (pair.changes & change::PART == 0 || pair.changes & kinds != kinds) {
                pair.changes |= change::PART | kinds;
                pair.identical = false;
                pair.same_code = false;
                pair.unproven = 0;
                pair.similarity = pair.similarity.min(999);
                moved = true;
            } else if !differs && enters_changed && !pair.enters_changed {
                pair.enters_changed = true;
                pair.identical = false;
                pair.same_code = false;
                pair.unproven = 0;
                pair.similarity = pair.similarity.min(999);
                moved = true;
            } else if !differs && !enters_changed && pair.identical && unproven_bits != 0 {
                pair.identical = false;
                pair.same_code = true;
                pair.unproven = unproven_bits;
                moved = true;
            } else if !differs
                && !enters_changed
                && pair.same_code
                && unproven_bits & unproven::EXTENT & !pair.unproven != 0
            {
                pair.unproven |= unproven::EXTENT;
                moved = true;
            }
            if !differs && assumes & !pair.assumes != 0 && (pair.identical || pair.same_code) {
                pair.assumes |= assumes;
                moved = true;
            }
        }
        if !moved {
            break;
        }
    }
}

/// The functions that the exception tables of a pair name in the same place
/// (a handler, a cleanup, a filter): where they are not paired with each
/// other, only code that compares the same is the same handler. A part of
/// both functions is compared by [`compare_parts`].
fn compare_handlers(
    old: &Side<'_>,
    new: &Side<'_>,
    old_pair: &[Option<u32>],
    judge: &dyn Fn(u32, u32) -> Pair,
    pairs: &mut [Pair],
) {
    let mut judged: HashMap<(u32, u32), Pair> = HashMap::new();
    for at in 0..pairs.len() {
        let pair = pairs[at];
        if !(pair.identical || pair.same_code) {
            continue;
        }
        let targets = old.features.exception_targets_of(pair.old).iter();
        for (one, other) in targets.zip(new.features.exception_targets_of(pair.new)) {
            let paired = |index: u32| pairs[index as usize].new == *other;
            if old_pair[*one as usize].is_some_and(paired)
                || old.parts[pair.old as usize].contains(one)
                    && new.parts[pair.new as usize].contains(other)
            {
                continue;
            }
            let found = *judged
                .entry((*one, *other))
                .or_insert_with(|| judge(*one, *other));
            let pair = &mut pairs[at];
            if found.identical {
                pair.assumes |= found.assumes;
            } else if found.same_code {
                pair.identical = false;
                pair.same_code = true;
                pair.unproven |= found.unproven | unproven::EXCEPTIONS;
                pair.assumes |= found.assumes;
            } else {
                pair.identical = false;
                pair.same_code = false;
                pair.unproven = 0;
                pair.similarity = 999;
                pair.changes = change::EXCEPTION_TABLE;
                break;
            }
        }
    }
}

/// Two pieces of code a pair of functions runs, compared with each other.
#[derive(Clone, Copy)]
struct Run {
    old: u32,
    new: u32,
    /// Compared directly, having no pair.
    direct: bool,
    /// It may be a function of its own, or is entered from code that may be
    /// (see [`Side::may_run`]).
    may: bool,
}

impl Run {
    fn own(old: u32, new: u32) -> Self {
        Self {
            old,
            new,
            direct: false,
            may: false,
        }
    }

    /// Whether what `self` enters answers for `other` too.
    fn covers(&self, other: &Self) -> bool {
        (self.old, self.new) == (other.old, other.new) && (!self.may || other.may)
    }
}

/// The function a jump enters in the old build and in the new one.
type Entry = (Option<u32>, Option<u32>);

/// What the jumps of two functions compared with each other enter where
/// either one enters one of its `unpaired` functions (old, new), which no
/// pair answers for: the function each side's jump goes to, none where it goes to no
/// function's start. Jumps correspond by their place among the references,
/// so None when the two functions' references do not line up (then their
/// instructions differ) and there is such code.
fn unpaired_entries(
    old: &Side<'_>,
    new: &Side<'_>,
    (old_run, new_run): (u32, u32),
    [olds, news]: &[Vec<u32>; 2],
) -> Option<BTreeSet<Entry>> {
    let mut entered = BTreeSet::new();
    if olds.is_empty() && news.is_empty() {
        return Some(entered);
    }
    let left = old
        .features
        .references_of(&old.features.functions[old_run as usize]);
    let right = new
        .features
        .references_of(&new.features.functions[new_run as usize]);
    if left.len() != right.len()
        || left
            .iter()
            .zip(right)
            .any(|(l, r)| (l.instruction, l.kind as u8) != (r.instruction, r.kind as u8))
    {
        return None;
    }
    let function = |identity: &Identity| match identity {
        Identity::Function(target) => Some(*target),
        _ => None,
    };
    let unpaired = |entry: &Entry| {
        entry.0.is_some_and(|target| olds.contains(&target))
            || entry.1.is_some_and(|target| news.contains(&target))
    };
    for (((left, right), l), r) in left
        .iter()
        .zip(right)
        .zip(old.identities(old_run))
        .zip(new.identities(new_run))
    {
        if matches!(left.kind, RefKind::Jump) {
            entered.extend(Some((function(l), function(r))).filter(unpaired));
            continue;
        }
        // The entries of a jump table correspond by their place in it.
        let (mut olds, mut news) = (old.table_entries(left), new.table_entries(right));
        loop {
            let entry = match (olds.next(), news.next()) {
                (None, None) => break,
                (l, r) => (l.flatten(), r.flatten()),
            };
            entered.extend(Some(entry).filter(unpaired));
        }
    }
    Some(entered)
}

#[allow(clippy::too_many_arguments)]
fn classify(
    old: &Side<'_>,
    new: &Side<'_>,
    old_pair: &[Option<u32>],
    new_pair: &[Option<u32>],
    slot_pairs: &[bool],
    dependent_pairs: &[bool],
    use_names: bool,
    map: &DataMap,
    deep: (&DeepKeys, &DeepKeys),
    groups: (&HashMap<u32, u64>, &HashMap<u32, u64>),
    graphs: &RefCell<Graphs>,
    pair: &mut Pair,
) {
    let old_group = |ordinal: u32| groups.0.get(&ordinal).copied();
    let new_group = |ordinal: u32| groups.1.get(&ordinal).copied();
    let old_of = |ordinal: u32| old_pair.get(ordinal as usize).copied().flatten();
    let new_of = |ordinal: u32| new_pair.get(ordinal as usize).copied().flatten();
    let slot_only = |pair: u32| slot_pairs.get(pair as usize).copied().unwrap_or(false);
    let dependent = |pair: u32| dependent_pairs.get(pair as usize).copied().unwrap_or(false);
    let (of, nf) = (
        &old.features.functions[pair.old as usize],
        &new.features.functions[pair.new as usize],
    );
    let mut changes = 0;
    if of.token_count != nf.token_count || of.end - of.address != nf.end - nf.address {
        changes |= change::SIZE;
    }
    if same_thunk(old, new, pair) {
        // Where one build imports the name at a version and the other at
        // none, nothing says they reach one function.
        let unproven =
            old.resolver.binds_unproven(pair.old) || new.resolver.binds_unproven(pair.new);
        pair.identical = !unproven;
        pair.same_code = unproven;
        pair.unproven = if unproven { unproven::CALLS } else { 0 };
        pair.similarity = 1000;
        pair.changes = 0;
        return;
    }
    let old_context = KeyContext {
        group_key: &old_group,
        resolver: &old.resolver,
        pair_of: &old_of,
        name_of: &|callee| old.name_key(callee, use_names),
        use_names,
        map,
        is_old: true,
        deep: deep.0,
        slot_only: &slot_only,
        dependent: &dependent,
    };
    let new_context = KeyContext {
        group_key: &new_group,
        resolver: &new.resolver,
        pair_of: &new_of,
        name_of: &|callee| new.name_key(callee, use_names),
        is_old: false,
        deep: deep.1,
        ..old_context
    };
    let mut old_keys = old.keys_in(pair.old, &old_context);
    let mut new_keys = new.keys_in(pair.new, &new_context);
    align_copies(
        (&old.resolver, old.features.references_of(of), &mut old_keys),
        (&new.resolver, new.features.references_of(nf), &mut new_keys),
    );
    let keyed: (Keyed<'_, '_, '_>, Keyed<'_, '_, '_>) = (
        (&old_context, old.features.references_of(of), &mut old_keys),
        (&new_context, new.features.references_of(nf), &mut new_keys),
    );
    let cut = may_be_cut(&keyed.0, &keyed.1);
    let follows = match compare_references(keyed.0, keyed.1) {
        Verdict::Same => true,
        Verdict::Unproven => cut,
        Verdict::Different => false,
    };
    let left = combined_tokens(
        old.features.strict_of(of),
        old.features.references_of(of),
        &old_keys,
    );
    let right = combined_tokens(
        new.features.strict_of(nf),
        new.features.references_of(nf),
        &new_keys,
    );
    if old.features.loose_of(of) != new.features.loose_of(nf) {
        changes |= change::INSTRUCTIONS;
    } else if old.features.strict_of(of) != new.features.strict_of(nf) {
        changes |= change::OPERANDS;
    }
    // The parts of either side's function, by pair: a transfer to one is
    // to the function's own code on both sides, though one side may leave
    // the part a row of its own (its owner not proven there).
    let own_parts: Vec<u32> = old.parts[pair.old as usize]
        .iter()
        .filter_map(|part| old_of(*part))
        .chain(
            new.parts[pair.new as usize]
                .iter()
                .filter_map(|part| new_of(*part)),
        )
        .collect();
    let to_part = |side: &Side<'_>, ordinal: u32, reference: &Reference, identity: Identity| {
        let pair_of = |callee: u32| {
            if std::ptr::eq(side, old) {
                old_of(callee)
            } else {
                new_of(callee)
            }
        };
        side.goes_to_part(ordinal, reference, identity)
            || matches!(identity, Identity::Function(callee)
                if pair_of(callee).is_some_and(|at| own_parts.contains(&at)))
    };
    // Calls and strings compare as sets; other data and parts of the
    // function's own code in reference order.
    let select = |side: &Side<'_>, ordinal: u32, keys: &[(u8, u64)], kind: u16| {
        let function = &side.features.functions[ordinal as usize];
        let mut selected: Vec<(u8, u64)> = side
            .features
            .references_of(function)
            .iter()
            .zip(keys)
            .zip(side.identities(ordinal))
            .filter(|((reference, key), identity)| {
                let part = || to_part(side, ordinal, reference, **identity);
                match kind {
                    change::CALL_TARGETS => reference.kind.is_transfer() && !part(),
                    change::PART => reference.kind.is_transfer() && part(),
                    change::STRINGS => !reference.kind.is_transfer() && key.0 & !QUALIFIERS == 4,
                    change::CONSTANTS => {
                        !reference.kind.is_transfer() && key.0 & !QUALIFIERS == READ_ONLY_VALUE
                    }
                    _ => {
                        !reference.kind.is_transfer()
                            && key.0 & !QUALIFIERS != 4
                            && key.0 & !QUALIFIERS != READ_ONLY_VALUE
                    }
                }
            })
            .map(|((_, key), _)| *key)
            .collect();
        if !matches!(kind, change::DATA | change::PART | change::CONSTANTS) {
            selected.sort_unstable();
        }
        selected
    };
    // Read-only values (a float or mask the code loads) compare in
    // reference order with the constants.
    for kind in [
        change::CALL_TARGETS,
        change::STRINGS,
        change::DATA,
        change::PART,
        change::CONSTANTS,
    ] {
        if select(old, pair.old, &old_keys, kind) != select(new, pair.new, &new_keys, kind) {
            changes |= kind;
        }
    }
    // The same calls or strings in another order.
    let ordered = |side: &Side<'_>, ordinal: u32, keys: &[(u8, u64)], kind: u16| {
        let function = &side.features.functions[ordinal as usize];
        side.features
            .references_of(function)
            .iter()
            .zip(keys)
            .zip(side.identities(ordinal))
            .filter(|((reference, key), identity)| match kind {
                change::CALL_TARGETS => {
                    reference.kind.is_transfer() && !to_part(side, ordinal, reference, **identity)
                }
                _ => !reference.kind.is_transfer() && key.0 & !QUALIFIERS == 4,
            })
            .map(|((_, key), _)| *key)
            .collect::<Vec<_>>()
    };
    for kind in [change::CALL_TARGETS, change::STRINGS] {
        if ordered(old, pair.old, &old_keys, kind) != ordered(new, pair.new, &new_keys, kind) {
            changes |= kind;
        }
    }
    if old.constants[pair.old as usize] != new.constants[pair.new as usize] {
        changes |= change::CONSTANTS;
    }
    let (handled, unread) = super::exceptions::compare(old.features, new.features, pair);
    changes |= handled;
    pair.identical = left == right && changes & !change::SIZE == 0;
    if follows && pair.identical {
        graphs.borrow_mut().follow(
            (&old.resolver, old.features.references_of(of)),
            (&new.resolver, new.features.references_of(nf)),
            usize::MAX,
        );
    }
    pair.assumes = 0;
    if pair.identical {
        // The same code, but a reference names what the mapping does not
        // place: the references are not proven to correspond.
        let rows = old.features.references_of(of).iter().zip(&old_keys);
        let rows = rows.zip(new.features.references_of(nf).iter().zip(&new_keys));
        let mut bits = unread;
        let mut writable = false;
        for ((left, left_key), (right, right_key)) in rows {
            writable |= old.resolver.reaches_writable(left) || new.resolver.reaches_writable(right);
            if (left_key.0 | right_key.0) & UNPROVEN == 0 {
                continue;
            }
            // The other text may be whole.
            let is_text = left_key.0 & right_key.0 & !QUALIFIERS == 4
                && (old.resolver.is_open_text(left) || new.resolver.is_open_text(right));
            bits |= if left.kind.is_transfer() || right.kind.is_transfer() {
                unproven::CALLS
            } else if is_text {
                unproven::TEXT_END
            } else {
                unproven::DATA
            };
        }
        if old.resolver.holds_far_address(of) || new.resolver.holds_far_address(nf) {
            bits |= unproven::DATA;
        }
        pair.assumes = old_keys
            .iter()
            .chain(&new_keys)
            .fold(if writable { WRITABLE } else { 0 }, |bits, key| {
                bits | key.0 & ASSUMPTIONS
            });
        if bits != 0 {
            pair.identical = false;
            pair.same_code = true;
            pair.unproven = bits;
        }
    }
    if pair.same_code {
        pair.similarity = 1000;
        pair.changes = changes;
        return;
    }
    if !pair.identical && changes & !change::SIZE == 0 {
        // The tokens differ where no kind above looks: say so.
        changes |= change::INSTRUCTIONS;
    }
    if pair.identical {
        // Equal tokens and references with another byte size: padding or
        // encoding length only, which is no change.
        pair.similarity = 1000;
        pair.changes = 0;
    } else {
        let mut l = left;
        let mut r = right;
        l.sort_unstable();
        r.sort_unstable();
        pair.similarity = dice(&l, &r).unwrap_or(0).min(999) as u16;
        pair.changes = changes;
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::{DataMap, Holders, Place, Rows, data_place_key, defined_function_key, name_hash};

    #[test]
    fn a_defined_function_key_tells_every_name_and_version_apart() {
        // One concatenation, split two ways.
        assert_ne!(
            defined_function_key("fn_ab", "V1"),
            defined_function_key("fn_a", "bV1")
        );
        assert_ne!(
            defined_function_key("fn_a", ""),
            defined_function_key("fn_", "a")
        );
        // Nor does it read as a data place's key: a version of eight
        // bytes is as long as the offset that key holds.
        let version = "VERS_1.0";
        let offset = u64::from_le_bytes(version.as_bytes().try_into().unwrap());
        assert_ne!(
            defined_function_key("fn_a", version),
            data_place_key(name_hash("fn_a"), offset)
        );
    }

    fn map(votes: &[(u64, u64, u32)]) -> DataMap {
        let mut list: HashMap<u64, Vec<(u64, u32)>> = HashMap::new();
        for (old, new, pair) in votes {
            list.entry(*old).or_default().push((*new, *pair));
        }
        DataMap::from_votes(list, &Default::default(), &Default::default())
    }

    #[test]
    fn a_place_maps_only_where_every_vote_puts_it() {
        let map = map(&[
            (0x5000, 0x9000, 1),
            (0x5000, 0x9000, 2),
            (0x5000, 0x9000, 4),
        ]);
        assert_eq!(map.mapped(0x5000), Some(0x9000));
        assert!(map.covering(0x9000).is_some());
        // One vote against three: no majority decides.
        let split = self::map(&[
            (0x5000, 0x9000, 1),
            (0x5000, 0x9000, 2),
            (0x5000, 0x9000, 4),
            (0x5000, 0x9100, 3),
        ]);
        assert_eq!(split.mapped(0x5000), None);
        assert!(split.covering(0x9000).is_none() && split.covering(0x9100).is_none());
        // A pair's own vote alone is no evidence.
        let alone = self::map(&[(0x6000, 0x9200, 4)]);
        assert_eq!(alone.mapped(0x6000), None);
    }

    /// A pair whose body took another place is told by the others' votes;
    /// its own do not speak for it.
    #[test]
    fn the_other_pairs_votes_say_where_a_disputed_place_is_not() {
        let map = map(&[
            (0x5000, 0x9000, 1),
            (0x5000, 0x9000, 2),
            (0x5000, 0x9100, 3),
            (0x5100, 0x9100, 1),
            (0x5100, 0x9000, 3),
            (0x5200, 0x9200, 4),
        ]);
        assert_eq!(map.elsewhere(false, 0x5000, Some(3)), Some(Some(0x9000)));
        assert_eq!(map.elsewhere(true, 0x9100, Some(3)), Some(Some(0x5100)));
        assert_eq!(map.elsewhere(true, 0x9000, Some(3)), Some(Some(0x5000)));
        assert_eq!(map.elsewhere(false, 0x5100, Some(9)), Some(None));
        assert_eq!(map.elsewhere(false, 0x5200, Some(4)), Some(Some(0x9200)));
        assert_eq!(map.elsewhere(false, 0x5300, None), None);
    }

    /// An edited pair and an unedited one name a place, once each: the
    /// places around it, which both builds keep in order, say which of the
    /// two changed. Where those disagree, the other pair's vote stands.
    #[test]
    fn the_places_around_it_decide_between_two_votes() {
        let around = |above: u64| {
            let mut votes = vec![(0x5000, 0x9000, 1), (0x5000, 0x9100, 3)];
            for pair in 5..8 {
                votes.extend([(0x4f00, 0x8f00, pair), (0x5200, above, pair)]);
            }
            map(&votes)
        };
        let agree = around(0x9200);
        assert_eq!(agree.elsewhere(false, 0x5000, Some(1)), Some(Some(0x9000)));
        assert_eq!(agree.elsewhere(false, 0x5000, Some(3)), Some(Some(0x9000)));
        let differ = around(0x9240);
        assert_eq!(differ.elsewhere(false, 0x5000, Some(1)), Some(Some(0x9100)));
    }

    #[test]
    fn two_places_voted_onto_one_place_are_both_unmapped() {
        let map = map(&[
            (0x5000, 0x9000, 1),
            (0x5000, 0x9000, 2),
            (0x5100, 0x9000, 3),
            (0x5100, 0x9000, 4),
        ]);
        assert_eq!(map.mapped(0x5000), None);
        assert_eq!(map.mapped(0x5100), None);
        assert!(map.covering(0x9000).is_none());
    }

    #[test]
    fn a_place_no_other_pair_reads_keeps_its_distance_from_its_neighbour() {
        // 0x5000 is placed by two pairs; 0x5008 is read only by pair 9,
        // which puts it where the neighbour does not.
        let map = map(&[
            (0x5000, 0x9000, 1),
            (0x5000, 0x9000, 2),
            (0x5008, 0x900c, 9),
            (0x5010, 0x9010, 8),
        ]);
        assert_eq!(map.mapped(0x5008), None);
        assert!(map.covering(0x9008).is_none());
        // 0x900c is where the layout puts 0x500c, which no pair reads, but
        // pair 9 names it for 0x5008: the layout and the vote disagree, so
        // neither old place is placed there, and a reader of either is not
        // proven to read another place than its counterpart.
        assert_eq!(map.mapped(0x500c), None);
        assert!(map.covering(0x900c).is_none());
        assert_eq!(map.mapped(0x5010), Some(0x9010));
        assert!(map.covering(0x9010).is_some());
        assert_eq!(map.mapped(0x4ff0), Some(0x8ff0));
        assert!(map.covering(0x8ff0).is_some());
        // Too far from every anchor: unplaced.
        assert_eq!(map.mapped(0x5000 + 0x20000), None);
        // Anchors on both sides that disagree place nothing between them.
        let apart = self::map(&[
            (0x5000, 0x9000, 1),
            (0x5000, 0x9000, 2),
            (0x5020, 0x9030, 3),
            (0x5020, 0x9030, 4),
        ]);
        assert_eq!(apart.mapped(0x5010), None);
    }

    #[test]
    fn two_places_that_map_onto_each_other_are_unmapped() {
        let map = map(&[
            (0x5000, 0x5004, 1),
            (0x5000, 0x5004, 2),
            (0x5004, 0x5000, 3),
            (0x5004, 0x5000, 4),
            (0x5010, 0x5010, 9),
        ]);
        assert_eq!(map.mapped(0x5000), None);
        assert_eq!(map.mapped(0x5004), None);
        assert_eq!(map.mapped(0x5010), None);
    }

    #[test]
    fn each_holder_of_a_pointer_is_given_once() {
        // Ranges of one list of pointers: places that share the end of a
        // table, places apart, and one around others.
        let ranges = [
            (0u32, 8u32),
            (3, 8),
            (5, 8),
            (8, 9),
            (9, 20),
            (12, 13),
            (12, 15),
            (15, 15),
            (19, 20),
        ];
        let places: Vec<Place> = ranges
            .iter()
            .map(|(start, end)| Place {
                pointer_start: *start,
                pointer_count: end - start,
                ..Place::default()
            })
            .collect();
        let holders = Holders::new(&places);
        for pointer in 0..22 {
            let mut left = holders.clone();
            let mut given: Vec<u32> = std::iter::from_fn(|| left.take(pointer)).collect();
            given.sort_unstable();
            let expected: Vec<u32> = (0..ranges.len() as u32)
                .filter(|at| {
                    let (start, end) = ranges[*at as usize];
                    (start..end).contains(&pointer)
                })
                .collect();
            assert_eq!(given, expected, "{pointer}");
            // The rest is still there for the pointers after it.
            let mut rest: Vec<u32> = (0..22)
                .flat_map(|pointer| std::iter::from_fn(|| left.take(pointer)).collect::<Vec<_>>())
                .collect();
            rest.extend(&given);
            rest.sort_unstable();
            assert_eq!(rest, [0, 1, 2, 3, 4, 5, 6, 8], "{pointer}");
        }
        assert_eq!(Holders::new(&[]).take(0), None);
    }

    #[test]
    fn rows_hold_the_values_of_their_entries() {
        let entries = [(2, 7), (0, 1), (2, 5), (4, 9), (0, 3)];
        let rows = Rows::new(5, |entry| {
            entries.iter().for_each(|(row, value)| entry(*row, *value))
        });
        let sorted = |row: usize| {
            let mut values = rows.of(row).to_vec();
            values.sort_unstable();
            values
        };
        assert_eq!(
            [0, 1, 2, 3, 4].map(sorted),
            [vec![1, 3], vec![], vec![5, 7], vec![], vec![9]]
        );
    }
}
