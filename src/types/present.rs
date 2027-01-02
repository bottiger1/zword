//! Read-time application of types to `decompile` answers.
//!
//! Stored pseudocode is never rewritten. When the binary's annotation set
//! holds types, each returned line is scanned with its tokens and gets a
//! list of edits (byte ranges of the stored text and their replacement),
//! which the annotation layer (`annotations::present`) merges with its own
//! token renames. Lines are never added or removed, so paging keeps its
//! meaning.
//!
//! What is applied, only on an exact match (anything else prints as before):
//!
//! - `*(T*)(p + 0xN)` and `*(T*)p`, where `p` has a known pointer type
//!   (an applied signature's parameter, an applied variable type, or an
//!   earlier access of this kind), becomes `p->field` (`p->a.b[2]`,
//!   `p[1].x`) when a member starts exactly at `N` with exactly
//!   `sizeof(T)` bytes;
//! - `*(T*)(rsp - 0xN)` (a stack slot relative to the stack pointer at
//!   entry) becomes the name of a local or parameter that debug info or an
//!   applied variable type places there with that size;
//! - `*(T*)0xADDR` and `*(T*)(0xADDR + 0xN)` inside a typed global becomes
//!   `g`, `g.field` or `g[i]`;
//! - a signature names the function's parameters (by the ABI's argument
//!   registers, as the pseudocode prints them) and replaces the header
//!   line with the declared prototype when the counts agree; an integer
//!   parameter the prototype declares with another signedness or width
//!   than the stored header is then converted to the stored type where
//!   the text computes with it (`(uint64_t)x < (uint64_t)y`), as a member
//!   of another signedness is, and a frame slot that debug information
//!   names like a parameter keeps its own name (`local_10 = n;`), read
//!   through as the pointer type that reaches it
//!   (`((struct holder *)local_10)->flags`), as is a value the text
//!   declares as an integer (`((struct holder *)v1)->flags`); a `float` or
//!   `double` parameter is its XMM register (System V: the next one;
//!   Microsoft x64: the one of its position) or its stack slot, shown by
//!   its name where the text reads the scalar as the value and as its bits
//!   where it reads bits within the scalar's width
//!   (`(uint32_t)((uint128_t)__float_bits(f)) >> 0x17`); a read of more
//!   than the scalar keeps the register, whose other lanes are the
//!   caller's; a `return` of a `float` or `double` prototype returns the
//!   value, by what the returned expression is in C
//!   ([`Context::float_return`]), and the text is partial where that is
//!   not shown; a narrow integer parameter read beyond the bytes its
//!   convention defines keeps its register (Microsoft x64 defines the
//!   type's bytes; System V callers are taken to extend it to 32 bits,
//!   the `// assumes:` clause [`EXTENDED_ARGUMENTS`] where a name rests
//!   on it); a `return` of a `bool` prototype returns the byte the code
//!   leaves in AL (`(uint8_t)(...)`);
//! - a debug-info signature's name is shown for function tokens that have
//!   no annotated name;
//! - `p->field_N`, a field of a structure the struct-types layer inferred
//!   (`decompile::struct_types`), where `p` has a known pointer type, is
//!   shown as the known member at `N` on the same rule as `*(T*)(p + N)`,
//!   with the field's width from the definition the text prints above the
//!   function (`uint32_t field_10;`): known types come before inferred
//!   ones.
//!
//! What is shown has the value the stored text computes, by C's own
//! conversions of the types it then has ([`Context::exact`]): a member of
//! another signedness is converted to the stored type wherever more than its
//! low bits matter, a `char *` whose address the text computes with unsigned
//! is converted where the difference of two pointers, which is signed, would
//! be ordered, shifted or divided, and a `_Bool` stored to with a byte that
//! is not known to be 0 or 1 is written, and then read, through its address
//! ([`Context::settle_bools`]), as is one other bytes are stored over. A
//! pointer whose address the text adds bytes to is converted to an integer
//! wherever it stands on the way there (an arm of a conditional, a call's
//! result), and so is one C has no sum or difference for.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

use serde_json::{Value, json};

use super::{
    builtin::Platform,
    c::{self, Resolver},
    flow,
    layout::{self, PathStep},
    model::{Abi, Before, DefKind, Encoding, Signature, Ty, TypeDef},
    operand, ranges,
    store::{self, Resolvers},
    value::{self, Kind},
};
use crate::{
    annotations::{self, AnnotationSet},
    classes::fields,
    decompile::{
        SourceLine, argument_losses,
        callees::c_identifier,
        guesses,
        scan::{in_name, name_end, name_start},
        tokens::{EntityRef, Token, TokenKind},
    },
};

mod bases;
mod bits;
mod bytes;
pub(crate) mod calls;
pub(crate) use calls::BEYOND;
pub(crate) use mirrors::READ_IN_PLACE;
pub(crate) use own::{GIVES_NOTHING, STATED_VOID, caller_reads, float_literal};
mod declared_widths;
mod elements;
mod formats;
mod globals;
mod groups;
mod members;
mod mirrors;
pub(crate) use globals::places_of;
pub(crate) mod noted;
mod numberless;
mod once;
pub(crate) mod one_of;
mod overlaps;
mod own;
mod parked;
mod references;
mod results;
mod signed;
mod stack;
mod steps;
mod strings;
pub(super) use {own::moves, own::stored_through, strings::literal_length};
mod sums;
mod virtuals;

pub(crate) use members::UNCHECKED;
pub(crate) mod wide;

/// One replacement of a byte range of a stored line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LineEdit {
    pub start: usize,
    pub end: usize,
    pub text: String,
    pub kind: &'static str,
    /// The stored text replaced (for the reply's substitution list).
    pub was: String,
}

/// Substitutions listed one by one in a reply.
const MAX_LISTED: usize = 64;
/// The source of a type [`flow`] carried to a variable.
pub const PROPAGATED: &str = "propagated";

const PROPAGATED_NOTE: &str = "Variables with source propagated were not typed by anyone: \
    the type of a value the set states (a parameter, a result, a member, a global) was carried \
    to the variables that hold the same value, inside this function and through direct calls \
    (chain lists each step, the first being the stated type). A variable written with \
    different values, or offered two types, gets none (conflicts lists those). Only pointers \
    to structures and unions are carried.";
/// Nested dereferences parsed in one expression.
/// The `// assumes:` clause of a function that shows a narrow System V
/// integer parameter by its name where the code reads it up to 32 bits:
/// callers extend it (GCC and clang callers do, and clang's code relies on
/// it), which the psABI does not require.
pub const EXTENDED_ARGUMENTS: &str =
    "callers extend integer arguments narrower than 32 bits to 32 bits";
/// The `// assumes:` clause of a function that shows a `_Bool` as one where
/// a call before the read may have stored another byte in it.
pub const BOOL_KEPT: &str = "a `bool` read after a call still holds 0 or 1";
/// The same of one the function itself may have stored another byte in.
pub const BOOL_COVERED: &str =
    "a `bool` read after a call or a store through another pointer still holds 0 or 1";

/// The `// assumes:` clause of a function some of whose calls do not show
/// the arguments after the parameters of the callee's prototype.
pub const PROTOTYPE_ARGUMENTS: &str = "a callee's prototype lists every parameter it reads";

/// The `// assumes:` clause of a function where a type rests on
/// [`flow::BELOW`].
pub const NOTHING_BELOW: &str =
    "what is given an address in a frame writes no pointer kept there below it";

const MAX_EXPR_DEPTH: usize = 16;
/// Globals indexed per set.
const MAX_GLOBALS: usize = 1_000_000;

const NOTE: &str = "Types were applied at read time: field names, parameter and local names \
                    and prototypes come from types and signatures a user or an agent declared \
                    or from a debug file the caller loaded (each listed with its source); zword \
                    did not infer them. Only exact matches are rewritten. Pass types false for \
                    the text without types.";

/// Added to the reply only when something shown has source `imported`, so
/// answers without imported types keep their bytes.
const IMPORTED_NOTE: &str = "Entries with source imported were stated by another tool's export (a Ghidra or IDA interchange file; origin names the format and the file's SHA-256) and read by interop_import. The export does not say whether a person typed a prototype or the other tool's analysis produced it. zword neither observed nor inferred these entries and did not check them against the code.";

/// Does the set hold anything this layer applies?
pub fn has_types(set: &AnnotationSet) -> bool {
    [
        store::SIGNATURE,
        store::VARIABLE,
        store::GLOBAL,
        store::STRUCT,
        store::UNION,
    ]
    .iter()
    .any(|kind| set.kind(kind).next().is_some())
}

/// Function names of saved signatures that match a query, as
/// `(entry, name, source)` in address order, at most `limit`.
pub fn signature_names(
    set: &AnnotationSet,
    text: &str,
    contains: bool,
    ignore_case: bool,
    limit: usize,
) -> Vec<(u64, String, String)> {
    let needle = if ignore_case {
        text.to_lowercase()
    } else {
        text.to_owned()
    };
    let mut found = Vec::new();
    for (key, entry) in set.kind(store::SIGNATURE) {
        let Some(name) = entry.value["name"].as_str() else {
            continue;
        };
        let matched = |candidate: &str| {
            let folded;
            let candidate = if ignore_case {
                folded = candidate.to_lowercase();
                folded.as_str()
            } else {
                candidate
            };
            if contains {
                candidate.contains(&needle)
            } else {
                candidate == needle
            }
        };
        if (matched(name) || entry.value["linkage_name"].as_str().is_some_and(matched))
            && let Some(address) = annotations::parse_address_key(key)
        {
            found.push((
                address,
                name.to_owned(),
                store::provenance(set, &entry.value).to_owned(),
            ));
        }
    }
    found.sort();
    found.truncate(limit);
    found
}

/// A place the types name: its address, name, the kind of entry and where
/// the entry comes from.
pub(crate) type NamedPlace = (u64, String, &'static str, String);

/// The functions and globals the types call `name`, as the debug information
/// spells it or as pseudocode prints it. A compiler's copy of a function is
/// one only where nothing else is.
pub(crate) fn places_named(set: &AnnotationSet, name: &str) -> Vec<NamedPlace> {
    let functions = names_by_entry(set);
    let mut found: Vec<NamedPlace> = Vec::new();
    let mut copies: Vec<NamedPlace> = Vec::new();
    for kind in [store::SIGNATURE, store::PUBLIC, store::GLOBAL] {
        for (key, entry) in set.kind(kind) {
            let stated = entry.value["name"].as_str();
            let linkage = entry.value["linkage_name"].as_str();
            if ![stated, linkage]
                .into_iter()
                .flatten()
                .any(|stated| stated == name || store::in_text::shown(set, stated) == name)
            {
                continue;
            }
            let Some(address) = annotations::parse_address_key(key) else {
                continue;
            };
            let place = (
                address,
                stated.unwrap_or(name).to_owned(),
                kind,
                store::provenance(set, &entry.value).to_owned(),
            );
            let copy =
                kind == store::SIGNATURE && functions.get(&address).is_some_and(|(_, copy)| *copy);
            if copy { &mut copies } else { &mut found }.push(place);
        }
    }
    if found.is_empty() {
        found = copies;
    }
    found.sort();
    found.dedup_by_key(|place| place.0);
    found
}

#[derive(Debug, Clone)]
struct Var {
    name: Option<String>,
    ty: Ty,
    source: String,
}

#[derive(Debug, Clone)]
struct GlobalEntry {
    name: Option<String>,
    ty: Ty,
    /// The bytes that are its own: those of its type, but none behind the
    /// next symbol.
    size: u64,
    /// The bytes of its type.
    whole: u64,
}

type GlobalIndex = BTreeMap<u64, GlobalEntry>;

/// The name of each saved signature by the function's entry, and whether the
/// function is a compiler's copy ([`Context::function_name`]); kept with the
/// set.
fn names_by_entry(set: &AnnotationSet) -> Arc<HashMap<u64, (String, bool)>> {
    set.memo("types.signature_names", || {
        set.kind(store::SIGNATURE)
            .filter_map(|(key, entry)| {
                let address = annotations::parse_address_key(key)?;
                if annotations::address_key(address) != key {
                    return None;
                }
                let name = entry.value["name"].as_str()?;
                // Without unpacking every function's entry.
                let copy = entry.value["clone"] == true
                    || entry.value["packed"]
                        .as_str()
                        .is_some_and(|packed| packed.contains("\"clone\":true"));
                let name = match entry.value["linkage_name"].as_str() {
                    _ if !copy || store::clone_symbol(name) => name.to_owned(),
                    Some(symbol) if store::clone_symbol(symbol) => symbol.to_owned(),
                    _ => format!("{name}_copy_{address:x}"),
                };
                Some((address, (name, copy)))
            })
            .collect::<HashMap<u64, (String, bool)>>()
    })
}

/// Index of typed globals, kept with the (immutable) set it is built from.
fn globals(set: &AnnotationSet, abi: &Abi, resolver: &dyn Resolver) -> Arc<GlobalIndex> {
    set.memo("types.globals", || build_globals(set, abi, resolver))
}

fn build_globals(set: &AnnotationSet, abi: &Abi, resolver: &dyn Resolver) -> GlobalIndex {
    let mut index = GlobalIndex::new();
    // Whatever has a name begins where another object ends.
    let starts = sums::global_starts(set);
    for (key, entry) in set.kind(store::GLOBAL).take(MAX_GLOBALS) {
        let value = store::unpack(&entry.value);
        let (Some(address), Ok(ty)) = (
            annotations::parse_address_key(key),
            store::in_text::ty_from_json(set, &value["type"]),
        ) else {
            continue;
        };
        let Some((size, _)) = layout::size_align(&ty, abi, resolver) else {
            continue;
        };
        if size == 0 {
            continue;
        }
        let whole = size;
        // The type of a vtable counts more slots than it has.
        let slots = value["name"]
            .as_str()
            .filter(|name| name.contains("`vftable'"));
        let size = [
            value["extent"].as_u64(),
            slots.and_then(|_| {
                value["extent"]
                    .as_u64()
                    .is_none()
                    .then_some(abi.pointer_size.into())
            }),
            (starts
                .range((
                    std::ops::Bound::Excluded(address),
                    std::ops::Bound::Unbounded,
                ))
                .next())
            .map(|next| next - address),
        ]
        .into_iter()
        .flatten()
        .fold(size, u64::min);
        if size == 0 {
            continue;
        }
        index.insert(
            address,
            GlobalEntry {
                // A name of the debug file or of a caller: printed as code.
                name: entry.value["name"]
                    .as_str()
                    .map(|name| store::in_text::shown(set, name)),
                ty,
                size,
                whole,
            },
        );
    }
    index
}

/// A function's signature and typed variables as [`apply`] reads them
/// from the set.
struct Loaded {
    signature: Option<(Option<String>, Signature, String)>,
    vars: HashMap<String, Var>,
    slots: BTreeMap<i64, Var>,
    shared_slots: HashSet<i64>,
    value_slots: HashSet<i64>,
    stated_result: bool,
}

/// What a page of one function shows of the types.
pub struct Applied {
    /// One list of edits per line, sorted, not overlapping.
    pub edits: Vec<Vec<LineEdit>>,
    /// The reply's `types` object.
    pub summary: Value,
    /// Why the text under the types is not proven to compute what the code
    /// does, where the stored text is.
    pub unproven: Option<&'static str>,
    /// The functions called directly whose prototype declares every stack
    /// argument each of their printed calls shows, none wider than the
    /// caller wrote it, and the number of those calls: what the stored text
    /// says of their width is settled
    /// (`decompile::listing::STACK_ARGUMENT_WIDTH`).
    pub settled: BTreeMap<u64, usize>,
    /// The same of the functions each printed call of which shows one
    /// argument for each parameter of the prototype, all numbers, enums and
    /// pointers: a call takes no stack argument it does not show
    /// (`decompile::listing::STACK_ARGUMENT_COUNT`).
    pub counted: BTreeMap<u64, usize>,
    /// The header shown declares every parameter the text names, or the
    /// stored header would not either.
    declares: bool,
    /// The header shows the prototype; the return type of it.
    prototype: (bool, bool),
    /// How the whole function names globals and functions.
    naming: globals::Naming,
    /// The pointer types the variables of the text are declared with.
    declared: BTreeMap<String, String>,
    /// The variables offered a type.
    offered: BTreeSet<String>,
    /// What the types the values of variables give them rest on.
    rests: BTreeMap<String, flow::Rests>,
    /// See [`Context::void_values`].
    void_values: BTreeSet<usize>,
    /// See [`Context::register_calls`], by the index of the line.
    register_calls: BTreeSet<(usize, usize)>,
    /// The functions the text names, for the marks at one of several.
    pub one_of: one_of::Shown,
}

/// A callee, the positions of the extra arguments, and whether all of its
/// code is read.
type ReadKey = (u64, std::ops::Range<usize>, bool);

struct Context<'a> {
    set: &'a AnnotationSet,
    abi: Abi,
    resolvers: Resolvers<'a>,
    entry: u64,
    artifact: &'a str,
    stack_pointer: &'static str,
    vars: HashMap<String, Var>,
    slots: BTreeMap<i64, Var>,
    globals: Arc<GlobalIndex>,
    used_types: BTreeMap<String, String>,
    /// The set names a variable of this function.
    variable_names: bool,
    /// Member lookups given up at the layout step budget on this page.
    member_lookups_cut: usize,
    /// What the access at hand takes its bytes as, which says the member of
    /// a union ([`Context::read_as`]).
    read_as: Option<layout::ReadAs>,
    /// Whether another member was taken because that is an integer.
    by_integer: bool,
    /// The image's own definitions the page's calls through a PLT stub or
    /// GOT slot reach, by the address the call names.
    bound_callees: HashMap<u64, u64>,
    /// The functions the page names by a symbol of a compiler's copy of a
    /// function (`f.isra.0`): their prototype is the source function's.
    clones: HashSet<u64>,
    /// What says how many parameters a callee takes in its own code.
    neighbours: Option<&'a dyn flow::World>,
    /// The parameters each callee's code reads, as asked
    /// ([`Context::callee_reads`]).
    callee_reads: std::cell::RefCell<HashMap<ReadKey, Option<flow::ParametersRead>>>,
    /// The callees an argument or result enumerator was named from whose
    /// prototype a PDB gives (one name per address, folds not seen).
    unseen_folds: std::cell::RefCell<BTreeSet<u64>>,
    /// The bytes of each field the struct-types layer's definitions name
    /// (`field_10`); `None` when two structures give one name two widths.
    struct_fields: StructFields,
    /// The bytes of the frame slots and globals the inferred-types layer
    /// names, from the function's declarations (`named_widths`).
    named_widths: HashMap<String, (u64, Read)>,
    /// The globals the page names by a symbol, and where each is.
    global_names: HashMap<String, u64>,
    /// The globals of the text by the name it gives them, also a name of two.
    globals_shown: HashSet<String>,
    /// How the function's text declares each variable.
    decls: HashMap<String, flow::Decl>,
    /// The variables that get what is kept in the frame
    /// ([`flow::Solved::kept`]).
    kept: BTreeSet<String>,
    /// The parameters a value of another type is put into, with their own
    /// type ([`flow::Solved::replaced`]).
    replaced: BTreeMap<String, Ty>,
    /// The parameters the function's text declares, by register.
    header_params: Vec<String>,
    /// The header is that of the prototype, with every parameter it has.
    whole_header: bool,
    /// The struct-types layer's structures of the function, by name.
    structs: fields::LocalStructs,
    /// What the set states of the function's variables (`vars` before
    /// propagated types join it).
    stated: HashMap<String, Ty>,
    /// The variables that have the type the debug information has for them as
    /// locals ([`Context::type_locals`]).
    record_typed: HashSet<String>,
    /// The parameter registers the function's signature types: the
    /// rewritten header declares them with those types.
    typed_params: Vec<&'static str>,
    /// The header shown.
    header: Header,
    /// The bytes of the integer the stored header returns.
    return_bytes: Option<u64>,
    /// The types the stored header declares the parameters with, by
    /// register, once the header shows the prototype instead.
    stored_params: HashMap<String, String>,
    /// The bytes of the `float` or `double` the signature returns in XMM0,
    /// once the header shows the prototype.
    float_result: Option<u64>,
    /// `float` or `double` where the stored header returns one: what the
    /// text returns is that lane of XMM0, whatever the signature says.
    stored_float: Option<&'static str>,
    /// How many low bytes of what the text returns in RAX XMM0 holds too, as
    /// the text says; 0 where it says nothing.
    bits_in_both: u64,
    /// Whether the prototype returns a `bool` in AL under an x86-64
    /// convention.
    bool_result: bool,
    /// The bytes of the integer, `bool` or enum the prototype returns in
    /// RAX under an x86-64 convention, once the header shows it: a
    /// `return` converts its value to that width.
    integer_result: Option<u64>,
    /// The structure the shown header returns in one register
    /// ([`Self::struct_result`]).
    struct_result: Option<bytes::StructResult>,
    /// The same of a pointer too.
    register_result: Option<u64>,
    /// Every line of the function, as stored, or those of the page.
    function: &'a [SourceLine],
    /// Whether a narrow System V integer parameter is shown by its name
    /// where the code reads it up to 32 bits ([`EXTENDED_ARGUMENTS`]).
    extension_assumed: std::cell::Cell<bool>,
    /// Whether a `_Bool` is shown as one where a call before it may have
    /// left another byte ([`BOOL_KEPT`]), or a store ([`BOOL_COVERED`]).
    bool_kept: Option<&'static str>,
    /// The `_Bool`s met that share their byte with something else
    /// ([`Context::shares_byte`]).
    shared_bools: HashSet<Option<String>>,
    /// The variables the text declares with an integer type only.
    integer_vars: HashSet<String>,
    /// The bytes of each variable's integer declaration ([`integer_widths`]).
    integer_widths: HashMap<String, u64>,
    /// The variables the text declares `bool` or `uint8_t`.
    byte_vars: HashSet<String>,
    /// The function has a prototype from a PDB, whose result the code
    /// returns ([`Context::stated_result`]).
    stated_result: bool,
    /// The XMM registers of `float` or `double` parameters the stored
    /// header does not declare (the text reads them as the caller left
    /// them), once the header shows the prototype; true where a read
    /// still shows the register.
    caller_left_floats: HashMap<String, bool>,
    /// For each register or stack slot the body reads as a parameter,
    /// whether every read passes it on whole as an argument of a direct
    /// call ([`whole_argument`]).
    forwarded_only: HashMap<String, bool>,
    /// The body's reads of values the caller left that no parameter of
    /// the stored header carries, by name.
    caller_left_reads: HashSet<String>,
    /// The parameters of the stored header the prototype does not have,
    /// once the header shows it: read as the caller left them.
    dropped_params: Vec<String>,
    /// A call's arguments no parameter of its callee's prototype takes
    /// are not shown.
    extra_arguments_dropped: bool,
    /// The arguments left out by a guess, by where they start in the line,
    /// with the comment that names their registers ([`calls::BEYOND`]).
    beyond_prototype: std::cell::RefCell<HashMap<usize, String>>,
    /// The names the text gives a value.
    written: HashSet<String>,
    /// The lines that only give a value to a variable nothing reads once
    /// the arguments edited away are gone ([`calls::unread_lines`]).
    unread_lines: BTreeSet<usize>,
    /// The parameters of the stored header the text names nowhere once
    /// those arguments are gone ([`calls::unnamed_params`]).
    unnamed_params: BTreeSet<String>,
    /// The frame slots the text also reaches by their address
    /// ([`Self::plan_slots`]): their name would stand beside it.
    aliased_slots: HashSet<i64>,
    /// The frame slots the text shows by name, with their declarations.
    shown_slots: BTreeMap<String, String>,
    /// The objects whose table pointer a variable holds
    /// ([`flow::Body::tables`]).
    tables: HashMap<String, flow::Write>,
    /// The variables that hold a pointer loaded through others ([`flow::Body::loads`]).
    pointer_loads: HashMap<String, (String, Vec<i64>)>,
    /// The calls through members of the line shown last.
    member_calls: Vec<members::MemberCall>,
    /// The place of that line in the function, where all of it is shown.
    line_index: Option<usize>,
    /// The indirect calls on each line, for lines that do not say so
    /// ([`flow::World::printed_calls`]); None until asked for.
    printed_calls: Option<HashMap<usize, Vec<u64>>>,
    /// What the text says of its variables at each line.
    ranges: ranges::Ranges,
    /// The address of the line at hand.
    source: Option<u64>,
    /// Whether a class and its bases have one member of a name
    /// ([`Self::one_member`]).
    one_member: std::cell::RefCell<HashMap<(String, String), bool>>,
    /// The names shown for the parameters whose own name the text gives
    /// something else ([`Self::plan_names`]), by register.
    parameter_names: HashMap<String, String>,
    /// The same for the frame slots, by offset.
    slot_names: HashMap<i64, String>,
    /// The variables that hold what the code keeps in a named frame slot
    /// ([`Self::plan_parked`]).
    parked: Vec<parked::Parked>,
    /// The frame slots the debug information gives to several variables.
    shared_slots: HashSet<i64>,
    /// The frame slots that hold their variable alone only where nothing
    /// takes its address (`model::Sharing`).
    value_slots: HashSet<i64>,
    /// By line, the `v1 = ` before a call that returns nothing, where
    /// nothing reads the variable ([`Self::plan_void_results`]).
    void_calls: HashMap<usize, (usize, usize)>,
    /// The lines that declare a variable with such a call and are kept, as
    /// others name the variable.
    void_values: BTreeSet<usize>,
    /// By line, a call that gives the number the next line reads out of
    /// XMM0 ([`Self::plan_float_results`]): the range before it, and what
    /// stands there instead.
    float_calls: HashMap<usize, (usize, usize, String)>,
    /// The `void *` parameters the text declares pointers to an element,
    /// through which it reaches others as well at constant offsets
    /// ([`Self::plan_byte_pointers`]).
    byte_pointers: HashSet<String>,
    /// The variables whose one value is the result of a direct call, by
    /// the callee.
    result_vars: HashMap<String, u64>,
    /// The `_Bool`s shown on the line at hand, in the order found.
    bools: std::cell::RefCell<Vec<BoolAccess>>,
    /// What tells the members, globals and locals shown that are no `_Bool`
    /// from others ([`bool_keys`](crate::decompile::bool_keys)).
    no_bools: std::cell::RefCell<BTreeSet<String>>,
    /// The virtual functions the text calls, and whether each returns `bool`.
    virtual_bools: BTreeMap<String, bool>,
    /// The pointers that step by one byte shown as such on the line at
    /// hand, where the text computes with their addresses.
    plain: std::cell::RefCell<Vec<value::Pointer>>,
    /// The floats and doubles whose bits the line at hand loads.
    float_reads: std::cell::RefCell<Vec<FloatRead>>,
    /// The places the types name on the line at hand.
    places: std::cell::RefCell<Vec<own::Place>>,
    /// The arguments on the line at hand a callee's prototype gives an enum,
    /// and the callee.
    enum_arguments: std::cell::RefCell<Vec<own::EnumArgument>>,
    /// The constants of the function given to a `const char *`
    /// ([`Context::compared_strings`]).
    given_strings: std::cell::RefCell<Vec<strings::Given>>,
    /// See [`Context::meant_strings`].
    noted_strings: std::cell::RefCell<Vec<strings::Noted>>,
    /// The function's own variables declared with the type of what they
    /// hold ([`Context::plan_locals`]).
    retyped: HashMap<String, own::Retyped>,
    /// The `float` and `double` members of the stack objects the readable
    /// view declares: their offsets from the entry stack pointer and bytes
    /// ([`Context::read_frame`]).
    frame_numbers: BTreeMap<i64, u64>,
    /// The members of them that are an enum of 4 bytes, by offset, and that
    /// enum.
    frame_enums: BTreeMap<i64, String>,
    /// The variables of these typed as pointers to numbers by what is
    /// written to them ([`flow::Solved::numbers`]): one that holds a sum is
    /// still the place that sum reaches ([`Context::plan_sums`]).
    number_pointers: HashSet<String>,
    /// See [`Passes::no_texts`].
    no_texts: bool,
    /// The variables whose type in `vars` is one shown for the line only
    /// ([`flow::Solved::lines`]), not what the text declares.
    placed: std::collections::BTreeSet<String>,
    /// The variables declared with the one type shown for single lines of
    /// them ([`Context::settle_by_line`]).
    by_line: std::collections::BTreeSet<String>,
    /// The variables that hold a sum of others ([`Context::plan_sums`]).
    held: HashMap<String, sums::Held>,
    /// What the text reads and writes through the variables that hold an
    /// address given once, and whether that is all it does with them.
    touched: HashMap<String, (Vec<layout::Touched>, bool)>,
    /// A line is read for the names in it alone ([`Context::plan_sums`]).
    planning: bool,
    /// The names the text has for globals and functions
    /// ([`Context::plan_global_names`]).
    labels: std::cell::RefCell<globals::Labels>,
    /// Where the globals start that the text has a place in.
    used: BTreeSet<u64>,
    /// The addresses the text has as values where a global it does not have
    /// ends, and the name of that.
    ends: std::cell::RefCell<BTreeMap<u64, String>>,
    /// See [`globals::Naming::unsized_data`].
    unsized_data: std::cell::Cell<bool>,
    /// The code of the function's lines, for what is done with an address
    /// ([`Context::address_stands`]), and the variables that step.
    codes: Vec<String>,
    stepped: HashSet<String>,
    /// The functions whose address is named as a value.
    function_values: std::cell::RefCell<BTreeSet<u64>>,
    /// The callees whose prototype's enum result named a constant.
    result_enums: std::cell::RefCell<BTreeSet<u64>>,
    /// The type the text declares each name with ([`spellings`]).
    spellings: HashMap<String, String>,
    /// The first reason the text shown is not proven ([`Applied::unproven`]).
    unproven: std::cell::Cell<Option<&'static str>>,
    /// The calls through pointers whose prototype has all its parameters in
    /// registers: where the text of the line lies, and which call of it it is
    /// ([`noted::nth`]).
    register_calls: std::cell::RefCell<BTreeSet<(usize, usize)>>,
    /// The prototypes of the functions the text calls through a pointer or a
    /// table, by the address of the line's text and where the callee ends.
    pointed_results: std::cell::RefCell<HashMap<(usize, usize), Signature>>,
    /// See [`Passes::whole_results`].
    whole_results: BTreeSet<String>,
    /// The calls judged for [`Applied::settled`].
    widths_declared: std::cell::RefCell<declared_widths::Judged>,
    /// See [`Applied::counted`].
    counts_declared: std::cell::RefCell<declared_widths::Judged>,
}

/// The bytes of the integer the stored header of a function returns
/// (`uint32_t f(uint64_t rdi) {`, `/*?*/ uint64_t f(...) {`).
fn return_bytes<'l>(mut lines: impl Iterator<Item = &'l str>) -> Option<u64> {
    let header = lines.find(|line| {
        !line.starts_with([' ', '/', '}'])
            && !line.starts_with("struct ")
            && line.contains('(')
            && line.ends_with(" {")
    })?;
    let header = header.strip_prefix("/*?*/ ").unwrap_or(header);
    let (spelling, _) = header.split_once(' ')?;
    cast_size(spelling).filter(|_| spelling.contains("int"))
}

/// The fields of the structures the struct-types layer defines above a
/// function (`struct s_<entry>_<n> {` ... `uint32_t field_10;` ... `};`),
/// with their bytes and what the declared type reads them as.
#[derive(Default)]
struct StructFields {
    /// Under the name of the structure and of the field.
    own: HashMap<(String, String), (u64, Read)>,
    /// Under the name of the field alone; one two definitions declare
    /// otherwise is `None`.
    any: HashMap<String, Option<(u64, Read)>>,
}

impl StructFields {
    fn is_empty(&self) -> bool {
        self.any.is_empty()
    }

    /// The field `name` of what a pointer declared `spelling`
    /// (`struct s_1000_1 *`) points to; without a declaration, of every
    /// structure that has one of that name, where they agree.
    fn get(&self, spelling: Option<&str>, name: &str) -> Option<(u64, Read)> {
        spelling
            .and_then(|spelling| spelling.strip_prefix("struct ")?.strip_suffix('*'))
            .and_then(|structure| {
                self.own
                    .get(&(structure.trim_end().to_owned(), name.to_owned()))
                    .copied()
            })
            .or_else(|| *self.any.get(name)?)
    }
}

/// The definitions among `lines`.
fn struct_fields<'l>(lines: impl Iterator<Item = &'l str>) -> StructFields {
    let mut fields = StructFields::default();
    let mut structure = String::new();
    let mut inside = false;
    for line in lines {
        if line.starts_with("struct s_")
            && let Some(head) = line.strip_suffix(" {")
        {
            structure = head["struct ".len()..].to_owned();
            inside = true;
            continue;
        }
        if !inside {
            continue;
        }
        if line == "};" {
            inside = false;
            continue;
        }
        let Some(rest) = line.trim().strip_suffix(';') else {
            continue;
        };
        let Some((ty, name)) = rest.rsplit_once(' ') else {
            continue;
        };
        // A pointer to another structure (`struct s_1000_2 *field_8`).
        let (ty, name) = match name.strip_prefix('*') {
            Some(name) => ("pointer", name),
            None => (ty, name),
        };
        let bytes = match ty {
            "uint8_t" => 1,
            "uint16_t" => 2,
            "uint32_t" | "float" => 4,
            "uint64_t" | "double" | "pointer" => 8,
            _ => continue,
        };
        if !name.starts_with("field_") {
            continue;
        }
        let read = match ty {
            "pointer" => Read::Pointer { step: None },
            "float" | "double" => Read::Float,
            _ => Read::Integer { signed: false },
        };
        let declared = (bytes, read);
        fields
            .own
            .insert((structure.clone(), name.to_owned()), declared);
        fields
            .any
            .entry(name.to_owned())
            .and_modify(|known| {
                if *known != Some(declared) {
                    *known = None;
                }
            })
            .or_insert(Some(declared));
    }
    fields
}

/// The variables the text declares with an integer type
/// (`uint64_t local_10, local_18;`, `uint128_t v1 = ...;`) and with no
/// other.
/// The bytes of the integer type the text declares each variable with
/// (`uint32_t v1, v2;`, the header's parameters); a name declared twice
/// otherwise has none.
fn integer_widths<'l>(lines: impl Iterator<Item = &'l str>) -> HashMap<String, u64> {
    let mut widths: HashMap<String, Option<u64>> = HashMap::new();
    let mut declare = |spelling: &str, name: &str| {
        let size = cast_size(spelling).filter(|_| spelling.contains("int"));
        let entry = widths.entry(name.to_owned()).or_insert(size);
        if *entry != size {
            *entry = None;
        }
    };
    for line in lines {
        let trimmed = line.trim();
        // The header: `uint64_t f(uint32_t rcx, uint64_t rdx) {`.
        if !line.starts_with([' ', '/']) && trimmed.ends_with(") {") {
            if let Some(open) = trimmed.find('(') {
                for param in trimmed[open + 1..trimmed.len() - 3].split(", ") {
                    if let Some((spelling, name)) = param.trim().rsplit_once(' ')
                        && is_identifier(name)
                    {
                        declare(spelling, name);
                    }
                }
            }
            continue;
        }
        let Some(declaration) = trimmed.strip_suffix(';') else {
            continue;
        };
        let Some((spelling, names)) = declaration.split_once(' ') else {
            continue;
        };
        if spelling.contains(['(', '*']) || names.starts_with(['=', '*']) {
            continue;
        }
        let names: Vec<&str> = match names.split_once(" = ") {
            Some((name, _)) => vec![name],
            None => names.split(", ").collect(),
        };
        if !names.iter().all(|name| is_identifier(name)) || cast_size(spelling).is_none() {
            continue;
        }
        for name in names {
            declare(spelling, name);
        }
    }
    widths
        .into_iter()
        .filter_map(|(name, size)| Some((name, size?)))
        .collect()
}

fn integer_vars<'l>(lines: impl Iterator<Item = &'l str>) -> HashSet<String> {
    let mut integer = HashSet::new();
    let mut other = HashSet::new();
    for line in lines {
        let Some(declaration) = line.trim().strip_suffix(';') else {
            continue;
        };
        let Some((spelling, names)) = declaration.split_once(' ') else {
            continue;
        };
        if spelling.contains(['(', '*']) || names.starts_with(['=', '*']) {
            continue;
        }
        let names: Vec<&str> = match names.split_once(" = ") {
            Some((name, _)) => vec![name],
            None => names.split(", ").collect(),
        };
        if !names.iter().all(|name| is_identifier(name)) {
            continue;
        }
        let integer_type = (spelling.starts_with("uint") || spelling.starts_with("int"))
            && spelling.ends_with("_t");
        for name in names {
            if integer_type {
                integer.insert(name.to_owned());
            } else {
                other.insert(name.to_owned());
            }
        }
    }
    integer.retain(|name| !other.contains(name));
    integer
}

/// A `float` or `double` whose bits the text loads as an integer.
#[derive(Debug, Clone)]
struct FloatRead {
    start: usize,
    end: usize,
    size: u64,
    member: String,
}

/// Where the `return` of a line starts: a statement of its own, under a
/// condition (`if (v1 > 3) return v2;`) or after a call (`f(x); return v1;`).
fn return_keyword(code: &str) -> Option<usize> {
    code.match_indices("return").map(|(at, _)| at).find(|&at| {
        let before = &code[..at];
        (before.trim().is_empty() || before.ends_with([' ', '}']))
            && code[at + "return".len()..].starts_with([' ', ';'])
            && operand::enclosing(code, at, at) == Ok(None)
    })
}

/// Where the number is whose bits, inserted into the low lane of a register
/// or not, are all of `at..end`: `d` in `__double_bits(d)` and in
/// `__insert64_into128_at0(v1, __double_bits(d))`. The register's other
/// lane is not looked at; a call in it would be lost.
fn low_lane(code: &str, at: usize, end: usize, bits: &str, size: u64) -> Option<(usize, usize)> {
    let whole = |from: usize, name: &str| {
        code[from..end].starts_with(name).then_some(())?;
        let inner = from + name.len();
        (operand::enclosing(code, inner, inner) == Ok(Some((inner - 1, end - 1)))).then_some(inner)
    };
    if let Some(inner) = whole(at, bits) {
        return Some((inner, end - 1));
    }
    let inner = whole(at, &format!("__insert{}_into128_at0(", size * 8))?;
    let comma = operand::operators(code, inner, end - 1)
        .into_iter()
        .find(|operator| operator.text == ",")?;
    let calls = code[inner..comma.at].match_indices('(').any(|(open, _)| {
        let name = code[inner..inner + open]
            .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
            .next()
            .unwrap_or_default();
        !name.is_empty() && !name.starts_with("_mm_") && !name.starts_with("__")
            || code[inner..inner + open].ends_with(')') && code[inner + open..].starts_with("()")
    });
    let value = comma.end() + 1;
    if calls || !code[value..end].starts_with(bits) {
        return None;
    }
    let number = value + bits.len();
    (operand::enclosing(code, number, number) == Ok(Some((number - 1, end - 2))))
        .then_some((number, end - 2))
}

/// The type the text declares each name with: the header's parameters,
/// variables, and globals (`extern uint32_t g_2004;`, the element of an
/// array followed by `[]`). A name declared twice otherwise has none.
fn spellings<'l>(lines: impl Iterator<Item = &'l str>) -> HashMap<String, String> {
    let mut found: HashMap<String, Option<String>> = HashMap::new();
    let mut declare = |spelling: &str, name: &str| {
        // `T *p` and `T a[4]`: the declarator holds part of the type.
        let stars = name.len() - name.trim_start_matches('*').len();
        let (name, array) = match name[stars..].split_once('[') {
            Some((name, _)) => (name, "[]"),
            None => (&name[stars..], ""),
        };
        let spelling = spelling.trim();
        if !is_identifier(name)
            || spelling.is_empty()
            // `return a * b;` declares no `b`.
            || matches!(
                spelling.split(' ').next(),
                Some("return" | "goto" | "else" | "case")
            )
            || !spelling
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b' ' | b'*'))
        {
            return;
        }
        let stars = if stars > 0 { " *" } else { "" };
        let spelling = format!("{spelling}{stars}{array}");
        let entry = found
            .entry(name.to_owned())
            .or_insert_with(|| Some(spelling.clone()));
        if entry.as_ref() != Some(&spelling) {
            *entry = None;
        }
    };
    for line in lines {
        let Some(code) = operand::code(line) else {
            continue;
        };
        let header = !line.starts_with(' ');
        let code = code.trim();
        if let Some(head) = code.strip_suffix(") {").filter(|_| header) {
            if let Some((_, params)) = head.split_once('(') {
                for param in params.split(',') {
                    if let Some((spelling, name)) = param.trim().rsplit_once(' ') {
                        declare(spelling, name);
                    }
                }
            }
            continue;
        }
        let Some(declaration) = code.strip_suffix(';').filter(|_| !header) else {
            continue;
        };
        let declaration = declaration.strip_prefix("extern ").unwrap_or(declaration);
        let declarators = match declaration.split_once(" = ") {
            Some((declarator, _)) => declarator,
            None => declaration,
        };
        let mut names = declarators.split(", ");
        let Some((spelling, first)) = names.next().and_then(|first| first.rsplit_once(' ')) else {
            continue;
        };
        declare(spelling, first);
        for name in names {
            declare(spelling, name);
        }
    }
    found
        .into_iter()
        .filter_map(|(name, spelling)| Some((name, spelling?)))
        .collect()
}

/// The address a token names a function by.
fn called(token: &crate::decompile::tokens::Token) -> Option<u64> {
    match (token.kind, token.entity) {
        (TokenKind::Function | TokenKind::Import, Some(EntityRef::Address { address })) => {
            Some(address)
        }
        _ => None,
    }
}

/// The functions `line` calls directly, and where each callee is written: by
/// its name, or as `(*0x1030)(3)`, which is how GCC's large code model calls
/// (through a register that holds the address).
fn direct_calls(line: &SourceLine) -> Vec<(u64, usize)> {
    let named = line.tokens.iter().filter_map(|token| {
        let start = token.start as usize;
        let open = start + usize::from(token.len);
        line.text.get(open..)?.starts_with('(').then_some(())?;
        Some((called(token)?, start))
    });
    let numbered = line.text.match_indices("(*0x").filter_map(|(start, _)| {
        let (address, rest) = line.text[start + "(*0x".len()..].split_once(')')?;
        rest.starts_with('(').then_some(())?;
        Some((u64::from_str_radix(address, 16).ok()?, start))
    });
    named.chain(numbered).collect()
}

/// The note on the register a `return` gives the value of (`/*double*/ `,
/// `/*xmm0*/ `) at the start of `text`, and its bytes; none for RAX.
fn returned_register(text: &str) -> (Option<&str>, usize) {
    let mut at = 0;
    let mut noted = None;
    while let Some(note) = text[at..].strip_prefix("/*")
        && let Some(close) = note.find("*/ ")
        && (matches!(&note[..close], "float" | "double")
            || note[..close]
                .strip_prefix("xmm")
                .is_some_and(|n| n.parse::<u8>().is_ok()))
    {
        noted = Some(&note[..close]);
        at += close + "/**/ ".len();
    }
    (noted, at)
}

/// Whether the stored `line` returns something else than the `size` bytes
/// of a float in XMM0: RAX, a float of another size or nothing.
fn returns_no_float(line: &str, size: u64, stored: Option<&str>) -> bool {
    let Some(keyword) = operand::code(line).as_deref().and_then(return_keyword) else {
        return false;
    };
    let value = line[keyword + "return".len()..].trim_start();
    let value = value.strip_prefix("/*?*/ ").unwrap_or(value);
    match returned_register(value).0.or(stored) {
        Some("float") => size != 4,
        Some("double") => size != 8,
        Some(register) => register != "xmm0",
        None => true,
    }
}

/// The `float` or `double` the header of the stored function `lines` returns
/// in XMM0 (`float f(...) {`).
fn stored_float(lines: &[SourceLine]) -> Option<&'static str> {
    let text = lines.iter().find_map(|line| {
        let text = line.text.strip_prefix("/*?*/ ").unwrap_or(&line.text);
        (!text.starts_with([' ', '/', '}']) && text.trim_end().ends_with(") {")).then_some(text)
    })?;
    ["float", "double"].into_iter().find(|scalar| {
        text.strip_prefix(scalar)
            .is_some_and(|rest| rest.starts_with(' ') && !rest.starts_with(" *"))
    })
}

/// How many low bytes of RAX are those of XMM0 at every return of the stored
/// function `lines`, by the note on its return type.
fn bits_in_both(lines: &[SourceLine]) -> u64 {
    let note = (lines.iter())
        .filter_map(|line| line.text.strip_prefix("// return type: "))
        .find_map(|note| note.split_once(crate::decompile::return_type::BITS_IN_BOTH));
    match note {
        Some((_, register)) if register.starts_with("EAX") => 4,
        Some((_, register)) if register.starts_with("RAX") => 8,
        _ => 0,
    }
}

/// Whether `line` is the header of the function.
fn is_header(line: &SourceLine) -> bool {
    !line.text.starts_with(' ')
        && !line.text.starts_with("//")
        && line.text.trim_end().ends_with(") {")
}

/// Whether a prototype from `source` is one a user declared or the matched
/// debug information gives, not what another tool made out.
fn stated_source(source: &str) -> bool {
    matches!(source, store::DECLARED | store::DEBUG_INFO)
}

/// Whether the header `line` declares a function that returns nothing.
fn returns_nothing(line: &SourceLine) -> bool {
    line.tokens
        .iter()
        .find(|token| token.kind == TokenKind::Function)
        .and_then(|token| line.text.get(..token.start as usize))
        .and_then(operand::code)
        .is_some_and(|head| {
            !head.contains('*') && head.split_whitespace().any(|word| word == "void")
        })
}

/// Whether the header among `lines` is `auto f(...)`: the function returns
/// what the call it ends in does, whatever that is.
fn forwards(lines: &[SourceLine]) -> bool {
    lines
        .iter()
        .find(|line| is_header(line))
        .is_some_and(|line| {
            operand::code(&line.text).is_some_and(|code| code.trim_start().starts_with("auto "))
        })
}

/// A `float` or `double` prototype's result the text does not show.
const NO_FLOAT_SHOWN: &str = "the floating-point result of the prototype is not shown";

/// The upper bits of a `bool` result are shown, of a variable whose value the
/// text no longer has.
const UPPER_BITS_SHOWN: &str = "the bits above a `bool` result are shown without their value";

/// A call returned under a `float` or `double` prototype that is not shown
/// to leave its own result in XMM0.
const KEPT_OVER_CALL: &str = "a returned float is not the result of the call before it: the \
     callee is not shown to set XMM0, and its caller may keep a value there over the call";

/// The page of a text whose other pages could not be read.
pub const NOT_READ_WHOLE: &str = "the whole text could not be read to check its types against the \
     code";

/// The value of a call of a function that returns `void`.
const VOID_RESULT: &str = "a value is taken from a call of a function that returns none: its \
     caller may keep one in RAX over the call";

/// Whether the function named `name` is one MSVC makes of the destructors an
/// exception runs (`` `f'::`1'::dtor$0 ``, `f$dtor$0`) or of a `__finally` block
/// (`f$fin$0`): the runtime calls it for what it does and takes no value. A
/// PDB has no type for it, unlike for a function of the program whose name
/// ends the same.
fn is_cleanup(name: Option<&str>, signature: &Signature) -> bool {
    matches!(signature.ret, Some(Ty::Unknown { .. }))
        && name
            .and_then(|name| name.rsplit_once('$'))
            .is_some_and(|(kind, number)| {
                !number.is_empty()
                    && number.bytes().all(|byte| byte.is_ascii_digit())
                    && ["::dtor", "$dtor", "::fin", "$fin"]
                        .iter()
                        .any(|end| kind.ends_with(end))
            })
}

/// The value of a call of a function of which nothing says that it returns
/// one, as of a copy GCC makes of a function without the result nobody uses
/// (`f.isra.0`).
const UNKNOWN_RESULT: &str = "a value is taken from a call of a function that is not shown to \
     set RAX: its caller may keep one there over the call";

/// What a call of a function that returns a `float` or `double` is not
/// shown to leave in RAX.
const RAX_KEPT: &str = "an integer is taken from a call of a function that returns a float: its \
     caller may keep one in RAX over the call";

/// The second register of a result a call is not shown to return in two.
const SECOND_KEPT: &str = "a value is taken from RDX after a call of a function that is not shown \
     to set it: its caller may keep one there over the call";

/// An integer or pointer the prototype returns where the text returns XMM0.
const XMM0_SHOWN: &str = "the result of the prototype is not shown: the text returns XMM0";

/// An integer or pointer the prototype returns and the text does not.
const NO_RESULT_SHOWN: &str = "the result of the prototype is not shown: the text returns nothing";

/// A structure returned in two registers of which the text returns one.
const HALF_RESULT: &str = "the prototype returns a structure in two registers: the text returns \
     one of them";

/// Where the frame slot the text calls `local_<hex>` or `home_<hex>` lies.
fn slot_offset(name: &str) -> Option<i64> {
    let (hex, above) = match name.strip_prefix("home_") {
        Some(hex) => (hex, true),
        None => (name.strip_prefix("local_")?, false),
    };
    let hex = hex.split_once('_').map_or(hex, |(hex, _)| hex);
    let offset = i64::from_str_radix(hex, 16).ok()?;
    if above {
        Some(offset)
    } else {
        offset.checked_neg()
    }
}

/// Whether `text` is one C identifier.
fn is_identifier(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The bytes of each frame slot and global the inferred-types layer names
/// (`local_<hex>`, `local_<hex>_<bits>`, `home_<hex>`, `g_<hex>`), read from their
/// declarations: `uint32_t local_24, local_c;`, `extern uint64_t g_6b4f0;`,
/// or a pointer on a line of its own (`const char *local_30;`), and
/// what the declared type reads them as. A name two declarations declare
/// otherwise has none.
fn named_widths<'l>(
    lines: impl Iterator<Item = &'l str>,
    pointer_size: u64,
) -> HashMap<String, (u64, Read)> {
    let named = |name: &str| {
        let hex =
            |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit());
        match name
            .strip_prefix("local_")
            .or_else(|| name.strip_prefix("home_"))
        {
            Some(rest) => match rest.split_once('_') {
                Some((offset, bits)) => {
                    hex(offset) && !bits.is_empty() && bits.bytes().all(|b| b.is_ascii_digit())
                }
                None => hex(rest),
            },
            None => name.strip_prefix("g_").is_some_and(hex),
        }
    };
    let mut widths: HashMap<String, Option<(u64, Read)>> = HashMap::new();
    for line in lines {
        let Some(declaration) = line.trim().strip_suffix(';') else {
            continue;
        };
        let declaration = declaration.strip_prefix("extern ").unwrap_or(declaration);
        let integer = Read::Integer { signed: false };
        let pointer = declaration
            .split_once(" *")
            .is_some_and(|(_, name)| name.starts_with("g_"));
        let scalar = declaration.split_once(' ').filter(|_| !pointer);
        let (bytes, read, names): (u64, Read, Vec<&str>) = match scalar {
            Some(("uint8_t", names)) => (1, integer, names.split(", ").collect()),
            Some(("uint16_t", names)) => (2, integer, names.split(", ").collect()),
            Some(("uint32_t", names)) => (4, integer, names.split(", ").collect()),
            Some(("uint64_t", names)) => (8, integer, names.split(", ").collect()),
            Some(("float", names)) => (4, Read::Float, names.split(", ").collect()),
            Some(("double", names)) => (8, Read::Float, names.split(", ").collect()),
            _ => match declaration.rsplit_once(" *") {
                Some((_, name)) if !name.contains([' ', ',', '*']) => {
                    (pointer_size, Read::Pointer { step: None }, vec![name])
                }
                _ => continue,
            },
        };
        for name in names {
            if !named(name) {
                continue;
            }
            widths
                .entry(name.to_owned())
                .and_modify(|known| {
                    if *known != Some((bytes, read)) {
                        *known = None;
                    }
                })
                .or_insert(Some((bytes, read)));
        }
    }
    widths
        .into_iter()
        .filter_map(|(name, bytes)| Some((name, bytes?)))
        .collect()
}

/// The edits for `lines` (stored lines of the function at `entry`, from
/// decompilation `artifact`). None when the set holds no types.
/// `definitions` are the stored lines before `lines` that define the
/// struct-types layer's structures, when the page starts after them.
/// `function` is every stored line of the function (or `lines` when that
/// is all of it, or nothing when it was not read): the types the set
/// states travel through it ([`flow`]), and through the functions
/// `neighbours` reads.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply(
    set: &AnnotationSet,
    binary_id: &str,
    entry: u64,
    artifact: &str,
    lines: &[SourceLine],
    definitions: &[SourceLine],
    function: &[SourceLine],
    neighbours: Option<&dyn flow::World>,
    held: Option<&str>,
) -> Option<Applied> {
    apply_read(
        false,
        set,
        binary_id,
        entry,
        artifact,
        lines,
        definitions,
        function,
        neighbours,
        held,
    )
}

/// [`apply`] where `read` says whether a caller reads what the function
/// leaves in RAX or XMM0 ([`caller_reads`]), which speaks against a
/// prototype that says it returns nothing.
#[allow(clippy::too_many_arguments)]
pub(crate) fn apply_read(
    read: bool,
    set: &AnnotationSet,
    binary_id: &str,
    entry: u64,
    artifact: &str,
    lines: &[SourceLine],
    definitions: &[SourceLine],
    function: &[SourceLine],
    neighbours: Option<&dyn flow::World>,
    held: Option<&str>,
) -> Option<Applied> {
    // The note of the arguments a call may have on the stack is none of the
    // text the types read.
    if let Some(plain) = noted::cut(lines) {
        let whole = noted::cut(function);
        let mut applied = apply_read(
            read,
            set,
            binary_id,
            entry,
            artifact,
            &plain,
            definitions,
            whole.as_deref().unwrap_or(function),
            neighbours,
            held,
        )?;
        for (index, (line, edits)) in lines.iter().zip(&mut applied.edits).enumerate() {
            let known = (applied.register_calls.iter())
                .filter(|(line, _)| *line == index)
                .map(|&(_, call)| call)
                .collect();
            noted::restore(line, edits, &known);
        }
        return Some(applied);
    }
    let without = noted::cut(function);
    let function = without.as_deref().unwrap_or(function);
    let shown = |no_texts: bool, whole_results: BTreeSet<String>| {
        let passes = std::cell::RefCell::new(Passes {
            no_texts,
            whole_results,
            ..Passes::default()
        });
        let applied = apply_passes(
            &passes,
            read,
            set,
            binary_id,
            entry,
            artifact,
            lines,
            definitions,
            function,
            neighbours,
            held,
        );
        (applied, passes.into_inner())
    };
    // Where a variable was to be one of text and is not, the text is the one
    // without any.
    let mut no_texts = false;
    let mut whole_results = BTreeSet::new();
    loop {
        let (applied, passes) = shown(no_texts, whole_results.clone());
        let known = (no_texts, whole_results.len());
        no_texts |= passes.texts_refused || passes.texts && !passes.texts_shown;
        whole_results.extend(passes.numbers_refused);
        // What is refused only grows, and only by variables of the text.
        if (no_texts, whole_results.len()) == known {
            return applied;
        }
    }
}

/// [`apply_read`] of the lines as they are.
#[allow(clippy::too_many_arguments)]
fn apply_passes(
    passes: &std::cell::RefCell<Passes>,
    read: bool,
    set: &AnnotationSet,
    binary_id: &str,
    entry: u64,
    artifact: &str,
    lines: &[SourceLine],
    definitions: &[SourceLine],
    function: &[SourceLine],
    neighbours: Option<&dyn flow::World>,
    held: Option<&str>,
) -> Option<Applied> {
    let shown = |lines: &[SourceLine], function: &[SourceLine]| {
        apply_whole(
            passes,
            read,
            set,
            binary_id,
            entry,
            artifact,
            lines,
            definitions,
            function,
            neighbours,
            held,
        )
    };
    if neighbours.is_some_and(|neighbours| neighbours.readable()) && function.len() == lines.len() {
        let types = |lines: &[SourceLine], whole: &Applied| {
            let header = if whole.declares {
                Header::Prototype
            } else {
                Header::Stored
            };
            apply_under(
                passes,
                set,
                binary_id,
                entry,
                artifact,
                lines,
                definitions,
                lines,
                neighbours,
                (held, read, true),
                header,
                None,
                &Default::default(),
                &Default::default(),
            )
        };
        // Not split though a type was found for the parts: with a variable of
        // text among them that may be why.
        let refused = || {
            let mut passes = passes.borrow_mut();
            passes.texts_refused |= passes.texts;
        };
        return groups::apply(set, entry, lines, held, &types, &refused, &|lines| {
            shown(lines, lines)
        });
    }
    shown(lines, function)
}

/// [`apply_passes`] of one text of the function, whole or a page of it.
#[allow(clippy::too_many_arguments)]
fn apply_whole(
    passes: &std::cell::RefCell<Passes>,
    read: bool,
    set: &AnnotationSet,
    binary_id: &str,
    entry: u64,
    artifact: &str,
    lines: &[SourceLine],
    definitions: &[SourceLine],
    function: &[SourceLine],
    neighbours: Option<&dyn flow::World>,
    held: Option<&str>,
) -> Option<Applied> {
    let shown_with = |lines: &[SourceLine],
                      header: Header,
                      prototype: Option<(bool, bool)>,
                      naming: &globals::Naming,
                      unread: &(BTreeSet<usize>, BTreeSet<String>)| {
        apply_under(
            passes,
            set,
            binary_id,
            entry,
            artifact,
            lines,
            definitions,
            function,
            neighbours,
            (held, read, false),
            header,
            prototype,
            naming,
            unread,
        )
    };
    let shown = |lines: &[SourceLine], header: Header, prototype: Option<(bool, bool)>| {
        shown_with(
            lines,
            header,
            prototype,
            &Default::default(),
            &Default::default(),
        )
    };
    // A page of the function under what the whole of it gave.
    let page = |header: Header, whole: &Applied| {
        shown_with(
            lines,
            header,
            Some(whole.prototype),
            &whole.naming,
            &Default::default(),
        )
    };
    // Every page shows the header, or none does.
    let paged = !function.is_empty() && function.len() != lines.len();
    let whole = shown(
        if paged { function } else { lines },
        Header::Prototype,
        None,
    )?;
    // The readable view leaves out what nothing reads
    // (`decompile::unread_text`): a register only such a line names is none
    // the prototype has to declare. Nor is one that only arguments named
    // whose callee does not read it, and which the text no longer shows.
    if !(whole.declares && whole.prototype.0)
        && !paged
        && set
            .get(store::SIGNATURE, &annotations::address_key(entry))
            .is_some()
    {
        let unread = if neighbours.is_some_and(|neighbours| neighbours.readable()) {
            calls::unread_lines(lines, &whole.edits, &whole.summary)
        } else {
            BTreeSet::new()
        };
        let unnamed = calls::unnamed_params(lines, &whole.edits, &unread, entry);
        if !(unread.is_empty() && unnamed.is_empty())
            && let Some(again) = shown_with(
                lines,
                Header::Prototype,
                None,
                &Default::default(),
                &(unread, unnamed),
            )
            && again.declares
            && again.prototype.0
        {
            return Some(again);
        }
    }
    match (whole.declares, paged) {
        (true, false) => Some(whole),
        (true, true) => page(Header::Prototype, &whole),
        (false, false) => shown(lines, Header::Stored, None),
        (false, true) => {
            let whole = shown(function, Header::Stored, None)?;
            page(Header::Stored, &whole)
        }
    }
}

/// A number for the text of `lines`.
fn text_key(lines: &[SourceLine]) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut key = DefaultHasher::new();
    for line in lines {
        line.text.hash(&mut key);
    }
    key.finish()
}

/// The header the text is shown under.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Header {
    /// The function's prototype, where it fits the stored one.
    Prototype,
    /// The stored one: the prototype does not declare every parameter the
    /// body reads. A parameter keeps the type the stored header gives it.
    Stored,
}

/// [`apply`] under `kept`. With `types` only what the variables are declared
/// with is asked for, and nothing else of the answer is filled in.
#[allow(clippy::too_many_arguments)]
fn apply_under(
    passes: &std::cell::RefCell<Passes>,
    set: &AnnotationSet,
    binary_id: &str,
    entry: u64,
    artifact: &str,
    lines: &[SourceLine],
    definitions: &[SourceLine],
    function: &[SourceLine],
    neighbours: Option<&dyn flow::World>,
    (held, read, types): (Option<&str>, bool, bool),
    kept: Header,
    prototype: Option<(bool, bool)>,
    naming: &globals::Naming,
    (unread, unnamed): &(BTreeSet<usize>, BTreeSet<String>),
) -> Option<Applied> {
    if !has_types(set) {
        return None;
    }
    let (abi, platform) = store::config_of(set).unwrap_or((Abi::SYSV_X86_64, Platform::Posix));
    let resolvers = Resolvers::in_text(set, &abi, platform);
    let _ = binary_id;
    // The declarations of a page's variables may be on another page.
    let declaring = if function.is_empty() { lines } else { function };
    let globals = globals(set, &abi, &resolvers);
    let pointer_size = u64::from(abi.pointer_size);
    let mut context = Context {
        set,
        abi,
        resolvers,
        entry,
        artifact,
        stack_pointer: store::stack_pointer(&abi),
        vars: HashMap::new(),
        slots: BTreeMap::new(),
        globals,
        used_types: BTreeMap::new(),
        variable_names: set
            .prefixed(annotations::VARIABLE_NAME, &format!("0x{entry:x}/"))
            .next()
            .is_some(),
        member_lookups_cut: 0,
        read_as: None,
        by_integer: false,
        bound_callees: HashMap::new(),
        clones: lines
            .iter()
            .flat_map(|line| {
                line.tokens.iter().filter_map(|token| {
                    let at = token.start as usize;
                    match (token.kind, token.entity) {
                        (
                            TokenKind::Function | TokenKind::Import,
                            Some(EntityRef::Address { address }),
                        ) if line
                            .text
                            .get(at..at + usize::from(token.len))
                            .is_some_and(store::clone_symbol) =>
                        {
                            Some(address)
                        }
                        _ => None,
                    }
                })
            })
            .collect(),
        neighbours,
        callee_reads: Default::default(),
        unseen_folds: std::cell::RefCell::new(BTreeSet::new()),
        struct_fields: struct_fields(
            definitions
                .iter()
                .chain(lines)
                .map(|line| line.text.as_str()),
        ),
        named_widths: named_widths(
            declaring.iter().map(|line| line.text.as_str()),
            pointer_size,
        ),
        global_names: HashMap::new(),
        globals_shown: HashSet::new(),
        decls: HashMap::new(),
        kept: BTreeSet::new(),
        replaced: BTreeMap::new(),
        header_params: Vec::new(),
        whole_header: false,
        structs: fields::LocalStructs::new(),
        stated: HashMap::new(),
        typed_params: Vec::new(),
        header: kept,
        stored_params: HashMap::new(),
        extra_arguments_dropped: false,
        beyond_prototype: Default::default(),
        written: HashSet::new(),
        unread_lines: unread.clone(),
        unnamed_params: unnamed.clone(),
        aliased_slots: HashSet::new(),
        shown_slots: BTreeMap::new(),
        tables: HashMap::new(),
        pointer_loads: HashMap::new(),
        member_calls: Vec::new(),
        line_index: None,
        printed_calls: None,
        ranges: Default::default(),
        source: None,
        one_member: Default::default(),
        parked: Vec::new(),
        shared_slots: HashSet::new(),
        value_slots: HashSet::new(),
        parameter_names: HashMap::new(),
        slot_names: HashMap::new(),
        void_calls: HashMap::new(),
        void_values: BTreeSet::new(),
        float_calls: HashMap::new(),
        byte_pointers: HashSet::new(),
        result_vars: HashMap::new(),
        bools: std::cell::RefCell::new(Vec::new()),
        no_bools: std::cell::RefCell::default(),
        virtual_bools: BTreeMap::new(),
        plain: std::cell::RefCell::new(Vec::new()),
        float_reads: std::cell::RefCell::new(Vec::new()),
        places: std::cell::RefCell::new(Vec::new()),
        enum_arguments: std::cell::RefCell::new(Vec::new()),
        given_strings: std::cell::RefCell::new(Vec::new()),
        noted_strings: std::cell::RefCell::new(Vec::new()),
        retyped: HashMap::new(),
        record_typed: HashSet::new(),
        frame_numbers: BTreeMap::new(),
        frame_enums: BTreeMap::new(),
        number_pointers: HashSet::new(),
        no_texts: passes.borrow().no_texts,
        whole_results: passes.borrow().whole_results.clone(),
        placed: std::collections::BTreeSet::new(),
        by_line: std::collections::BTreeSet::new(),
        held: HashMap::new(),
        touched: HashMap::new(),
        planning: false,
        labels: Default::default(),
        used: BTreeSet::new(),
        ends: Default::default(),
        unsized_data: Default::default(),
        codes: Vec::new(),
        stepped: HashSet::new(),
        function_values: Default::default(),
        result_enums: std::cell::RefCell::new(BTreeSet::new()),
        spellings: spellings(
            if function.is_empty() { lines } else { function }
                .iter()
                .map(|line| line.text.as_str()),
        ),
        unproven: std::cell::Cell::new(None),
        register_calls: Default::default(),
        pointed_results: Default::default(),
        widths_declared: Default::default(),
        counts_declared: Default::default(),
        float_result: None,
        stored_float: stored_float(if function.is_empty() { lines } else { function }),
        bits_in_both: bits_in_both(if function.is_empty() { lines } else { function }),
        bool_result: false,
        integer_result: None,
        struct_result: None,
        register_result: None,
        function: declaring,
        extension_assumed: std::cell::Cell::new(false),
        bool_kept: None,
        shared_bools: HashSet::new(),
        integer_vars: integer_vars(declaring.iter().map(|line| line.text.as_str())),
        integer_widths: integer_widths(declaring.iter().map(|line| line.text.as_str())),
        byte_vars: bytes::byte_vars(declaring.iter().map(|line| line.text.as_str())),
        stated_result: false,
        caller_left_floats: HashMap::new(),
        forwarded_only: HashMap::new(),
        caller_left_reads: HashSet::new(),
        dropped_params: Vec::new(),
        return_bytes: return_bytes(
            if function.is_empty() { lines } else { function }
                .iter()
                .map(|line| line.text.as_str()),
        ),
    };
    // The function's signature and typed variables, read once per set
    // revision and decompilation artifact.
    // (The set is immutable: what it says of a function is kept with it.)
    let loaded = set.memo_part(&format!("types.loaded/{entry:x}/{artifact}"), || {
        let signature = context.load_signature();
        context.load_variables();
        Loaded {
            signature,
            vars: std::mem::take(&mut context.vars),
            slots: std::mem::take(&mut context.slots),
            shared_slots: std::mem::take(&mut context.shared_slots),
            value_slots: std::mem::take(&mut context.value_slots),
            stated_result: context.stated_result,
        }
    });
    context.vars = loaded.vars.clone();
    context.slots = loaded.slots.clone();
    context.shared_slots = loaded.shared_slots.clone();
    context.value_slots = loaded.value_slots.clone();
    context.stated_result = loaded.stated_result;
    context.type_locals(neighbours.and_then(|neighbours| neighbours.locals()));
    context.plan_slots(if function.is_empty() { lines } else { function });
    let signature = loaded.signature.clone();
    let result = signature
        .as_ref()
        .map(|(name, sig, _)| match is_cleanup(name.as_deref(), sig) {
            true => Signature {
                ret: None,
                ..sig.clone()
            },
            false => sig.clone(),
        });
    if let Some((_, sig, _)) = &signature {
        context.typed_params = context
            .parameter_registers(sig)
            .into_iter()
            .map(|(register, _)| register)
            .collect();
    }
    context.plan_parked(if function.is_empty() { lines } else { function });
    context.plan_names(if function.is_empty() { lines } else { function });
    context.stated = context
        .vars
        .iter()
        .map(|(name, var)| (name.clone(), var.ty.clone()))
        .collect();
    // A variable another layer types is not typed from elsewhere (nor
    // carries a type).
    if let Some(held) = held {
        context.stated.entry(held.to_owned()).or_insert(Ty::Void);
    }
    // The types the set states, carried to the variables that hold the
    // same values ([`flow`]).
    let body = Arc::new(flow::Body::read(function, entry, pointer_size));
    context.decls = body.decls.clone();
    let globals_shown = global_names(function.iter().chain(lines));
    context.globals_shown = globals_shown.keys().cloned().collect();
    context.global_names = globals_shown
        .into_iter()
        .filter_map(|(name, address)| Some((name, address?)))
        .collect();
    context.header_params = body.params.clone();
    context.plan_global_names(if function.is_empty() { lines } else { function }, naming);
    context.structs = body.structs.clone();
    context.tables = body.tables();
    context.pointer_loads = body.loads();
    let whole = if function.is_empty() { lines } else { function };
    context.ranges = ranges::Ranges::read(whole, &body.params);
    context.written = body
        .vars
        .iter()
        .filter(|(_, evidence)| !evidence.writes.is_empty())
        .map(|(name, _)| name.clone())
        .collect();
    // A variable written once, with the result of a direct call.
    context.result_vars = body
        .vars
        .iter()
        .filter(|(_, evidence)| !evidence.mixed && evidence.param.is_none())
        .filter_map(|(name, evidence)| match evidence.writes.as_slice() {
            [flow::Write::Result(call)] => body
                .calls
                .get(*call)
                .and_then(|call| Some((name.clone(), call.callee.address()?))),
            _ => None,
        })
        .collect();
    // Nothing travels from a set that types no function, variable or
    // global.
    let sources = [store::SIGNATURE, store::VARIABLE, store::GLOBAL]
        .iter()
        .any(|kind| set.kind(kind).next().is_some());
    // A result is kept while every other function's text it read (or
    // found missing) is still the text the store holds for it.
    let key = format!(
        "types.flow/{entry:x}/{artifact}/{}/{}/{}/{}/{}",
        function.len(),
        // One artifact has several texts: with other names for some values
        // (`annotations::value_names`), and with split ones ([`groups`]).
        text_key(function),
        neighbours.is_some(),
        context.no_texts,
        held.unwrap_or("")
    );
    // Another pass of this one may have read the same text.
    let before = passes.borrow().travelled.get(&key).cloned();
    let travelled = before.unwrap_or_else(|| {
        set.memo_while(
            &key,
            |known: &Travelled| {
                known.texts.iter().all(|(other, read)| {
                    neighbours
                        .and_then(|neighbours| neighbours.text(*other))
                        .map(|text| text.artifact)
                        == *read
                })
            },
            || {
                if !sources {
                    return Travelled {
                        solved: flow::Solved::default(),
                        read: 0,
                        cut: 0,
                        texts: Vec::new(),
                    };
                }
                let world = Here {
                    entry,
                    artifact,
                    body: body.clone(),
                    neighbours,
                };
                let mut propagator = flow::Propagator::new(&world, &mut context, pointer_size)
                    .knowing(std::mem::take(&mut passes.borrow_mut().solutions));
                let solved = propagator
                    .solve(entry, flow::Mode::Full, flow::MAX_DEPTH)
                    .map(|solved| (*solved).clone())
                    .unwrap_or_default();
                let (read, cut) = (propagator.read, propagator.cut);
                let texts = propagator.texts_read(entry);
                passes.borrow_mut().solutions = propagator.solutions(entry);
                Travelled {
                    solved,
                    read,
                    cut,
                    texts,
                }
            },
        )
    });
    {
        // What the solves of the other passes noted.
        let mut passes = passes.borrow_mut();
        for (name, source) in &passes.used_types {
            let listed = context.used_types.len();
            if listed < MAX_LISTED && !context.used_types.contains_key(name) {
                (context.used_types).insert(name.clone(), source.clone());
            }
        }
        let cut = context.member_lookups_cut.max(passes.member_lookups_cut);
        context.member_lookups_cut = cut;
        passes.member_lookups_cut = cut;
        passes.used_types = context.used_types.clone();
        passes.travelled.insert(key, travelled.clone());
    }
    for (name, fact) in &travelled.solved.facts {
        context.vars.entry(name.clone()).or_insert_with(|| Var {
            name: None,
            ty: fact.ty.clone(),
            source: PROPAGATED.to_owned(),
        });
    }
    context.kept = travelled.solved.kept.clone();
    if context.header != Header::Stored {
        context.replaced = (travelled.solved.replaced.keys())
            .filter_map(|name| Some((name.clone(), context.vars.get(name)?.ty.clone())))
            .collect();
    }
    context.type_parked();
    if let Some(neighbours) = neighbours {
        for line in lines {
            for token in &line.tokens {
                if let (
                    TokenKind::Function | TokenKind::Import,
                    Some(EntityRef::Address { address }),
                ) = (token.kind, token.entity)
                    && !context.bound_callees.contains_key(&address)
                    && flow::Stated::signature(&context, address).is_none()
                    && let Some(definition) = neighbours.bound(address)
                    && line
                        .text
                        .get(token.start as usize..token.start as usize + usize::from(token.len))
                        .is_some_and(|symbol| context.names_definition(symbol, definition))
                {
                    context.bound_callees.insert(address, definition);
                }
            }
        }
    }
    for (at, line) in lines.iter().enumerate() {
        if line.text.ends_with(") {")
            || line.text.starts_with("//")
            || context.unread_lines.contains(&at)
        {
            continue;
        }
        for (index, token) in line.tokens.iter().enumerate() {
            let at = token.start as usize;
            let Some(name) = line.text.get(at..at + usize::from(token.len)) else {
                continue;
            };
            match token.kind {
                TokenKind::Param => {
                    let whole = whole_argument(line, index);
                    *context
                        .forwarded_only
                        .entry(name.to_owned())
                        .or_insert(true) &= whole;
                }
                TokenKind::Global => {
                    context.caller_left_reads.insert(name.to_owned());
                }
                _ => {}
            }
        }
    }
    // A pointer to numbers says nothing that a cast could: only what is
    // declared as one is.
    let numbers: Vec<&String> = (travelled.solved.numbers.iter())
        .filter(|(name, _)| held != Some(name.as_str()) && !context.vars.contains_key(*name))
        .map(|(name, _)| name)
        .collect();
    for name in &numbers {
        let var = Var {
            name: None,
            ty: travelled.solved.numbers[*name].ty.clone(),
            source: PROPAGATED.to_owned(),
        };
        context.vars.insert((*name).clone(), var);
    }
    // Asked for the types alone, the variables are still to be split by the
    // values they hold.
    let by_line = if !types && function.len() == lines.len() {
        context.one_by_line(&travelled.solved, held)
    } else {
        Vec::new()
    };
    if function.len() == lines.len() && neighbours.is_some_and(|world| world.readable()) {
        context.read_frame(function, &travelled.solved);
    }
    context.plan_locals(function, &body, held);
    let mut shown = false;
    for name in numbers {
        let kept = context.retyped.contains_key(name);
        if flow::of_literal(&travelled.solved.numbers[name]) {
            shown |= kept;
            passes.borrow_mut().texts_refused |= !kept && !types;
        }
        if kept {
            context.number_pointers.insert(name.clone());
        } else {
            context.vars.remove(name);
        }
    }
    {
        let mut passes = passes.borrow_mut();
        passes.texts |= shown;
        passes.texts_shown = shown && !types;
    }
    context.settle_by_line(function, by_line, &travelled.solved);
    if types {
        return Some(Applied {
            edits: Vec::new(),
            summary: Value::Null,
            unproven: None,
            settled: BTreeMap::new(),
            counted: BTreeMap::new(),
            declares: false,
            prototype: (false, false),
            naming: globals::Naming::default(),
            declared: context.declared_pointers(),
            offered: travelled.solved.offered.clone(),
            rests: travelled.solved.rests.clone(),
            void_values: BTreeSet::new(),
            register_calls: BTreeSet::new(),
            one_of: Default::default(),
        });
    }
    let void = kept == Header::Prototype
        && signature
            .as_ref()
            .is_some_and(|(_, sig, _)| context.gives_nothing(sig));
    // Without its header the text under the prototype is not shown.
    context.bool_result = kept == Header::Prototype
        && signature
            .as_ref()
            .is_some_and(|(_, sig, _)| context.bool_result(sig));
    if function.len() == lines.len() {
        context.plan_void_results(function, void);
        context.plan_float_results(function, void);
        if let Some(neighbours) = neighbours.filter(|neighbours| neighbours.readable()) {
            let objects = context.stack_types(function, &travelled.solved);
            let received = match (kept, &signature) {
                (Header::Prototype, Some((_, sig, _))) => context.stack_parameters(sig),
                _ => BTreeMap::new(),
            };
            let taken = context.taken(function);
            let types = crate::onecall::StackTypes {
                objects,
                received,
                taken,
            };
            neighbours.keep_stack_types(entry, types);
        }
    }
    // Planned before the header is shown, with the types it has stored.
    if kept == Header::Prototype
        && let Some(header) = function.iter().find(|line| context.is_header(line))
    {
        context.stored_params.extend(stored_parameters(header));
    }
    context.plan_sums(function);
    context.stored_params.clear();
    let mut places = Vec::with_capacity(lines.len());
    let mut arguments = Vec::with_capacity(lines.len());
    let mut edits = Vec::with_capacity(lines.len());
    let mut bools = Vec::with_capacity(lines.len());
    let mut header_done = false;
    // One of identical functions the linker merged may return something, and
    // what another tool exports may be its guess.
    let contradicted = read
        || context.return_folded()
        || !signature
            .as_ref()
            .is_some_and(|(_, _, source)| stated_source(source));
    // Only the return type of the stored header replaced.
    let mut return_shown = false;
    let whole = if function.is_empty() { lines } else { function };
    let mut header_line = None;
    let readable = neighbours.is_some_and(|neighbours| neighbours.readable());
    let mut wide_stores = Vec::new();
    let mut numberless = BTreeSet::new();
    for (index, line) in lines.iter().enumerate() {
        let mut line_edits = Vec::new();
        if !header_done
            && !return_shown
            && kept == Header::Prototype
            && let Some((name, sig, _)) = &signature
            && let Some(edit) = context.header(line, name.as_deref(), sig)
        {
            header_done = true;
            context.whole_header = true;
            header_line = Some(edits.len());
            context.plan_byte_pointers(function);
            context.float_result = context.float_result(sig);
            context.bool_result = context.bool_result(sig);
            context.integer_result = context.integer_result(sig);
            context.register_result = context.register_result(sig);
            context.struct_result = context.struct_result(sig);
            if context.float_result.is_some() && returns_nothing(line) {
                context.unproven.set(Some(NO_FLOAT_SHOWN));
            }
            line_edits.push(edit);
        } else {
            // The stored parameters stay; the return type the signature
            // gives may still replace the stored one.
            // Only a prototype a user declared or the matched debug
            // information gives: another tool's export is not checked
            // against the code.
            if !header_done
                && !return_shown
                && let Some((_, sig, source)) = &signature
                && stated_source(source)
                && let Some(edit) = context.return_type(line, sig, whole)
            {
                return_shown = true;
                context.bool_result = context.bool_result(sig);
                context.integer_result = context.integer_result(sig);
                context.register_result = context.register_result(sig);
                line_edits.push(edit);
            }
            let before = context.place_types(
                &travelled.solved,
                (function.len() == lines.len()).then_some(index),
            );
            context.line_index = (function.len() == lines.len()).then_some(index);
            context.line(line, &mut line_edits);
            // The readable view alone writes a store as several.
            if readable && let Some(wide) = context.wide_store(line) {
                wide_stores.push((edits.len(), wide));
            }
            context.leave_types(before);
            if !header_done
                && let Some((_, sig, source)) = &signature
                && stated_source(source)
            {
                context.ignored_floats(line, sig, &mut line_edits);
                context.stated_floats(line, sig, &mut line_edits);
            }
            context.float_return(line, &mut line_edits);
            context.float_argument_values(line, &mut line_edits);
            context.placed_floats(line, &mut line_edits);
            context.left_over_integers(line, &mut line_edits);
            context.float_tail(line, &mut line_edits);
            if context.float_call(line, edits.len(), &mut line_edits) {
                // The call gives its number, and nothing reads RAX after it,
                // also of a routine in assembly, which the PDB calls `void`.
            } else if context.void_calls.contains_key(&edits.len()) {
                context.void_call(line, edits.len(), &mut line_edits);
            } else {
                context.void_result(
                    line,
                    result.as_ref(),
                    (function.len() == lines.len()).then_some((lines, index)),
                );
            }
            let members = std::mem::take(&mut context.member_calls);
            if context.any_numberless(line, &members) {
                numberless.insert(index);
            }
            context.member_results(
                line,
                &members,
                (function.len() == lines.len()).then_some((lines, index)),
                void,
                &mut line_edits,
            );
            context.bool_return(&line.text, &mut line_edits);
            if !(context.void_calls.is_empty() && context.float_calls.is_empty())
                && !context.byte_returned(&line.text, &line_edits)
            {
                context.unproven.set(Some(UPPER_BITS_SHOWN));
            }
            if (header_done || return_shown)
                && let Some((_, sig, _)) = &signature
            {
                context.proven_return(line, sig, &mut line_edits);
            }
            context.own_types(line, &mut line_edits);
            context.carried_params(line, &mut line_edits);
            if header_done && let Some((_, sig, _)) = &signature {
                context.returned_pointer(line, sig, &mut line_edits);
            }
            if (header_done || return_shown)
                && let Some((_, sig, _)) = &signature
                && matches!(sig.ret, None | Some(Ty::Void))
            {
                let last = lines.get(index + 1).is_some_and(|next| next.text == "}");
                let known = !contradicted && context.gives_nothing(sig);
                context.no_result(line, last, known, &mut line_edits);
            }
            context.returned_members(&line.text, &members, &mut line_edits);
            context.system_v_arguments(&line.text, &members, &mut line_edits);
            context.struct_return(line, &mut line_edits);
        }
        context.apart(&line.text, &mut line_edits);
        places.push(context.places.take());
        arguments.push(context.enum_arguments.take());
        edits.push(line_edits);
        bools.push(context.bools.take());
    }
    context.settle_bools(lines, function, &bools, &mut edits);
    if (signature.as_ref()).is_some_and(|(_, sig, source)| {
        stated_source(source) && context.float_result(sig).is_some()
    }) {
        context.mark_numberless(lines, &numberless, &mut edits);
    }
    // Under a `float` or `double` prototype that is not shown, the text
    // still has to return XMM0.
    if context.float_result.is_none()
        && let Some((_, sig, _)) = &signature
        && let Some(size) = context.float_result(sig)
    {
        let whole = if function.is_empty() { lines } else { function };
        let header = whole.iter().find(|line| is_header(line));
        let forwards = forwards(whole);
        if header.is_some_and(returns_nothing)
            || whole.iter().any(|line| {
                returns_no_float(&line.text, size, context.stored_float)
                    && !(forwards && context.returns_float_call(line, size))
            })
        {
            context.unproven.set(Some(NO_FLOAT_SHOWN));
        }
    }
    if context.unproven.get().is_none() {
        let whole = if function.is_empty() { lines } else { function };
        let missing = match &result {
            Some(signature) => context.result_missing(signature, whole),
            // The stored text returns a value elsewhere.
            None => (!whole
                .iter()
                .find(|line| is_header(line))
                .is_some_and(returns_nothing)
                && context.leaves_kept_result(None, whole))
            .then_some(NO_RESULT_SHOWN),
        };
        context
            .unproven
            .set(missing.or_else(|| context.second_kept(whole).then_some(SECOND_KEPT)));
    }
    // Constants compared with, switched on or returned as a value of an
    // enum the function states: the enumerator of exactly that value.
    let returned = signature
        .as_ref()
        .filter(|_| header_done || return_shown)
        .and_then(|(_, sig, _)| sig.ret.as_ref())
        .and_then(|ret| context.enum_of_type(ret));
    let own = signature.as_ref().map(|(_, signature, _)| signature);
    context.default_strings(lines, own, &mut edits);
    context.compared_strings(lines, &places, &mut edits);
    context.meant_strings(lines, function, &mut edits);
    context.enumerators(lines, &places, &mut edits, returned.as_ref());
    context.enum_variables(lines, function, &arguments, &mut edits, returned.as_ref());
    for (line, edits) in lines.iter().zip(&mut edits) {
        context.enum_return(line, returned.as_ref(), edits);
    }
    if (header_done || return_shown)
        && let Some((_, sig, _)) = &signature
        && matches!(sig.ret, None | Some(Ty::Void))
    {
        let known = context.gives_nothing(sig);
        for (index, (line, edits)) in lines.iter().zip(&mut edits).enumerate() {
            let nothing = known
                || line.tokens.iter().filter_map(called).any(|callee| {
                    context
                        .callee_signature(callee)
                        .is_some_and(|signature| context.gives_nothing(&signature))
                });
            if !nothing {
                continue;
            }
            let last = lines.get(index + 1).is_some_and(|next| next.text == "}");
            calls::void_return(line, last, edits);
        }
        if known && !contradicted {
            for (line, edits) in lines.iter().zip(&mut edits) {
                own::stated_void(line, edits);
            }
        }
        if known
            && function.len() == lines.len()
            && context
                .neighbours
                .is_some_and(|neighbours| neighbours.readable())
        {
            calls::unread_upper_bits(lines, &mut edits);
        }
    }
    let labels = function.len() == lines.len() && calls::plain_labels(lines, &edits);
    for (line, edits) in lines.iter().zip(&mut edits) {
        context.enum_conversions(line, labels, edits);
        context.byte_conversions(line, edits);
    }
    context.split_other_numbers(lines, &mut edits, readable);
    if readable {
        let refused = context.keep_results_apart(lines, &mut edits);
        passes.borrow_mut().numbers_refused.extend(refused);
    }
    if !wide_stores.is_empty() {
        let taken = context.taken_names(lines);
        for (index, wide) in &wide_stores {
            wide::show(wide, &lines[*index].text, &taken, &mut edits[*index]);
        }
    }
    // A `float` or `double` parameter every read of which shows it is no
    // register the caller left: the `// assumes:` line no longer says so,
    // nor of a register read only in arguments the text leaves out.
    let unread = if function.len() == lines.len() {
        unread_registers(lines, &edits, &context.dropped_params)
    } else {
        Vec::new()
    };
    let mut bound: Vec<&str> = context
        .caller_left_floats
        .iter()
        .filter(|(_, kept)| !**kept)
        .map(|(register, _)| register.as_str())
        .collect();
    bound.extend(unread.iter().map(String::as_str));
    // A parameter of the stored header the prototype does not have is a
    // value the caller left, which the prototype from where the signature
    // comes says.
    let mut dropped = context.dropped_params.clone();
    dropped.retain(|name| context.forwarded_only.contains_key(name) && !unread.contains(name));
    let assumes = lines
        .iter()
        .position(|line| line.text.starts_with("// assumes: "));
    // Whether the header line now ends with an `// assumes:` comment.
    let mut header_assumes = false;
    if let Some((_, _, source)) = signature.as_ref().filter(|_| !dropped.is_empty()) {
        let from = if source == store::DEBUG_INFO {
            "debug information"
        } else {
            "the declaration"
        };
        let says = format!("the prototype {from} gives lists every parameter");
        match assumes {
            Some(index) => {
                if let Some(edit) = reassume(&lines[index].text, &bound, &dropped) {
                    edits[index].push(edit);
                }
                let end = lines[index].text.trim_end().len();
                edits[index].push(LineEdit {
                    start: end,
                    end,
                    text: format!("; {says}"),
                    kind: "assumption",
                    was: String::new(),
                });
            }
            None => {
                if let Some(index) = header_line {
                    let names: Vec<&str> = dropped.iter().map(String::as_str).collect();
                    let them = if names.len() > 1 { "them" } else { "it" };
                    let end = lines[index].text.trim_end().len();
                    edits[index].push(LineEdit {
                        start: end,
                        end,
                        text: format!(
                            " // assumes: {} read as the caller left {them}; no parameter carries {them}; {says}",
                            names.join(", ")
                        ),
                        kind: "assumption",
                        was: String::new(),
                    });
                    header_assumes = true;
                }
            }
        }
    } else if !bound.is_empty()
        && let Some(index) = assumes
        && let Some(edit) = reassume(&lines[index].text, &bound, &[])
    {
        edits[index].push(edit);
    }
    // A page has the names the whole function gave.
    let whole_text = function.is_empty() || function.len() == lines.len();
    if whole_text {
        context.settle_names(&mut edits);
    }
    // The assumptions the text now rests on, on the `// assumes:` line,
    // or after the header where there is none: a narrow parameter's name,
    // the arguments a callee's prototype leaves out, the enum a callee's
    // prototype gives its result.
    let mut clauses = Vec::new();
    if context.extension_assumed.get() {
        clauses.push(EXTENDED_ARGUMENTS.to_owned());
    }
    if context.extra_arguments_dropped {
        clauses.push(PROTOTYPE_ARGUMENTS.to_owned());
    }
    if let Some(kept) = context.bool_kept {
        clauses.push(kept.to_owned());
    }
    if travelled.solved.below() {
        clauses.push(NOTHING_BELOW.to_owned());
    }
    let results: Vec<String> = context
        .result_enums
        .borrow()
        .iter()
        .map(|&callee| {
            context
                .function_label(callee)
                .unwrap_or_else(|| format!("sub_{callee:x}"))
        })
        .collect();
    if !results.is_empty() {
        clauses.push(format!(
            "{} returns the enum its prototype gives",
            results.join(", ")
        ));
    }
    clauses.extend(context.register_clause(&edits));
    clauses.extend(context.merged_names(lines, &edits));
    if naming.unsized_data || whole_text && context.unsized_data.get() {
        clauses.push(globals::UNSIZED_DATA.to_owned());
    }
    for callee in context.unseen_folds.borrow().iter() {
        clauses.push(format!(
            "the callee at 0x{callee:x} is the function its PDB names \
             (identical-code folding may merge others)"
        ));
    }
    let prototype_line = header_line;
    let header_line = header_line.or_else(|| lines.iter().position(|line| own_header(line, entry)));
    let mut assume = |edits: &mut [Vec<LineEdit>], clause: String| {
        let assumes = lines
            .iter()
            .position(|line| line.text.starts_with("// assumes: "));
        // The line lost its only clause: it is not left out after all.
        if let Some(index) = assumes
            && let Some(emptied) = edits[index].iter_mut().find(|edit| {
                edit.start == 0 && edit.end == lines[index].text.len() && edit.text.is_empty()
            })
        {
            emptied.text = format!("// assumes: {clause}");
            return;
        }
        let place = assumes
            .map(|index| (index, format!("; {clause}")))
            .or_else(|| {
                header_line.map(|index| {
                    let opening = if header_assumes {
                        "; "
                    } else {
                        " // assumes: "
                    };
                    (index, format!("{opening}{clause}"))
                })
            });
        if let Some((index, text)) = place {
            header_assumes |= assumes.is_none();
            let end = lines[index].text.trim_end().len();
            edits[index].push(LineEdit {
                start: end,
                end,
                text,
                kind: "assumption",
                was: String::new(),
            });
        }
    };
    for clause in clauses {
        assume(&mut edits, clause);
    }
    // What the header shown declares as references, by the whole function
    // where the lines are a page of it.
    let prototype = prototype.unwrap_or((header_done, header_done || return_shown));
    let mut referred = true;
    let one_of = context.settle_callees(lines, &mut edits, function.len() == lines.len());
    let sig = signature.as_ref().map(|(_, sig, _)| sig);
    let names = match sig {
        Some(sig) if prototype.0 => context.reference_names(sig),
        _ => Vec::new(),
    };
    {
        let result = sig.and_then(|sig| sig.ret.as_ref()).filter(|_| prototype.1);
        for (index, line) in lines.iter().enumerate() {
            if Some(index) != header_line {
                referred &= context.references(line, &mut edits[index], &names, result);
                context.keep_addresses(line, &mut edits[index], result);
                context.name_elements(line, &mut edits[index]);
            }
        }
    }
    // The globals the text now names, declared with their types.
    let mut naming = match whole_text {
        true => context.naming(lines, &edits),
        false => naming.clone(),
    };
    naming.apply(lines, &mut edits);
    let mut settled = None;
    // The readable view alone converts no more than the numbers need.
    if neighbours.is_some_and(|neighbours| neighbours.readable()) {
        if whole_text {
            let signature = signature.as_ref().map(|(_, signature, _)| signature);
            naming.signs = context.settle_signs(lines, &mut edits, signature, prototype.1);
        } else {
            context.write_signs(&naming.signs, lines, &mut edits);
        }
    }
    // After the signs: an argument has the width the text gives it then.
    if whole_text {
        naming.formats = context.settle_formats(lines, &mut edits);
    } else {
        context.write_signs(&naming.formats, lines, &mut edits);
    }
    if neighbours.is_some_and(|neighbours| neighbours.readable()) {
        // After the signs: a variable now has its member's type.
        if function.len() == lines.len() {
            settled = (!context.parked.is_empty()).then(|| edits.clone());
            let twice = mirrors::read_in_place(&context, lines, &mut edits, &names);
            if let Some(clause) = mirrors::unchanged_between(&twice) {
                assume(&mut edits, clause);
            }
        }
    }
    // The other edits of a list are made now.
    for (line, edits) in lines.iter().zip(&mut edits) {
        context.recount_shown(&line.text, edits);
        context.apart(&line.text, edits);
    }
    let mut substitutions = Vec::new();
    let mut count = 0;
    let mut seen = std::collections::BTreeSet::new();
    // A register kept as itself (a read of more than a parameter's
    // scalar) changes nothing.
    for edit in edits.iter().flatten().filter(|edit| edit.text != edit.was) {
        count += 1;
        if substitutions.len() < MAX_LISTED && seen.insert((edit.text.clone(), edit.was.clone())) {
            substitutions.push(json!({"shown": edit.text, "was": edit.was, "kind": edit.kind}));
        }
    }
    let mut summary = json!({
        "applied": true,
        "revision": set.revision(),
        "abi": abi.name,
        "substitution_count": count,
        "substitutions": substitutions,
        "note": NOTE,
    });
    let mut imported = false;
    if let Some((name, sig, source)) = &signature {
        // As it is stated, not as the convention lowers it.
        let stated = flow::Stated::signature(&context, entry);
        let sig = stated.as_ref().unwrap_or(sig);
        summary["signature"] = json!({
            "decl": c::render_signature(name.as_deref().unwrap_or("f"), sig),
            "source": source,
        });
        if source == store::IMPORTED {
            imported = true;
            // The header is rewritten only when the pseudocode has the
            // signature's parameter count.
            summary["signature"]["header_rewritten"] = json!(header_done);
            if let Some(entry) = set.get(store::SIGNATURE, &annotations::address_key(entry)) {
                for key in ["from", "origin"] {
                    if !entry.value[key].is_null() {
                        summary["signature"][key] = entry.value[key].clone();
                    }
                }
            }
        }
    }
    // One is known, though its parameters are not the registers' (a compiler's
    // copy of the function): nobody has to guess what it returns.
    if signature.is_none()
        && [store::SIGNATURE, store::PUBLIC]
            .iter()
            .any(|kind| set.get(kind, &annotations::address_key(entry)).is_some())
    {
        summary[crate::decompile::guesses::SIGNATURE_NOT_APPLIED] = json!(true);
    }
    imported |= context
        .used_types
        .values()
        .any(|source| source == store::IMPORTED);
    if !context.shown_slots.is_empty() {
        summary["frame_variables"] = json!(context.shown_slots);
    }
    if !names.is_empty() {
        summary[crate::decompile::guesses::REFERENCES] = json!(names);
    }
    if whole_text && neighbours.is_some_and(|neighbours| neighbours.readable()) {
        let known = context.shown_bools(lines, &edits, &bools);
        if !known.is_empty() {
            summary[crate::decompile::BOOLS] = known.to_json();
        }
        let results = context.shown_results(lines, &edits);
        if !results.0.is_empty() {
            summary[crate::decompile::RESULTS] = results.to_json();
        }
    }
    if !context.used_types.is_empty() {
        summary["types_used"] = json!(
            context
                .used_types
                .iter()
                .map(|(name, source)| json!({"name": name, "source": source}))
                .collect::<Vec<_>>()
        );
    }
    let sources: std::collections::BTreeSet<&str> = context
        .vars
        .values()
        .chain(context.slots.values())
        .map(|var| var.source.as_str())
        .collect();
    imported |= sources.contains(store::IMPORTED);
    if !sources.is_empty() {
        summary["variable_sources"] = json!(sources);
    }
    if imported {
        summary["imported_note"] = json!(IMPORTED_NOTE);
    }
    if let Some(propagated) = travelled_summary(&travelled) {
        summary["propagated"] = propagated;
    }
    // Present only when it happened, so replies for ordinary types are
    // unchanged.
    if context.member_lookups_cut > 0 {
        summary["member_lookups_unresolved"] = json!({
            "count": context.member_lookups_cut,
            "reason": format!(
                "a type's members overlap too much to search within {} members a lookup; \
                 those accesses are printed as offsets, which does not mean no member is there",
                layout::MAX_MEMBER_STEPS
            ),
        });
    }
    let unproven = context.unproven.get();
    if let Some(reason) = unproven {
        summary["partial"] = json!(reason);
    }
    let declares = kept == Header::Stored
        || signature.is_none()
        || match prototype_line {
            Some(index) => {
                let stated = signature
                    .as_ref()
                    .is_some_and(|(_, _, source)| source == store::DEBUG_INFO);
                context.declares_parameters(lines, &edits, index, stated)
            }
            None => !lines.iter().any(|line| own_header(line, entry)),
        } && referred;
    let parked = context.name_parked(
        if function.is_empty() { lines } else { function },
        definitions,
        lines,
        (!whole_text).then_some(&naming.parked),
        settled.as_deref(),
        &mut edits,
    );
    naming.parked = parked;
    Some(Applied {
        edits,
        summary,
        unproven,
        settled: context.widths_declared.take().settled(lines),
        counted: context.counts_declared.take().settled(lines),
        declares,
        prototype,
        naming,
        declared: context.declared_pointers(),
        offered: travelled.solved.offered.clone(),
        rests: travelled.solved.rests.clone(),
        void_values: context.void_values,
        register_calls: (lines.iter().enumerate())
            .flat_map(|(index, line)| {
                let place = line.text.as_ptr() as usize;
                (context
                    .register_calls
                    .borrow()
                    .range((place, 0)..(place + 1, 0)))
                .map(|&(_, call)| (index, call))
                .collect::<Vec<_>>()
            })
            .collect(),
        one_of,
    })
}

/// Whether `line` is the header of the function at `entry`.
fn own_header(line: &SourceLine, entry: u64) -> bool {
    // `/*?*/ auto f(` is one, a comment line is not.
    !line.text.starts_with([' ', '}'])
        && !line.text.starts_with("//")
        && line.text.trim_end().ends_with(") {")
        && line.tokens.iter().any(|token| {
            token.kind == TokenKind::Function
                && token.entity == Some(EntityRef::Address { address: entry })
        })
}

/// `line` with `edits` made.
fn edited_line(line: &SourceLine, edits: &[LineEdit]) -> String {
    references::shown(line, edits).text
}

/// The names `code` has, but for members.
fn names_of(code: &str) -> HashSet<&str> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut names = HashSet::new();
    let mut at = 0;
    while let Some(start) = code[at..].find(word).map(|found| at + found) {
        let end = code[start..]
            .find(|c| !word(c))
            .map_or(code.len(), |length| start + length);
        if !code[..start].ends_with("->") && !code[..start].ends_with('.') {
            names.insert(&code[start..end]);
        }
        at = end;
    }
    names
}

/// Puts what opens and closes a value among the other edits of its line:
/// what closes it stands after an insertion at its end, what opens it
/// before one at its start. False, and nothing put, where another edit
/// covers part of the same text.
fn surround(edits: &mut Vec<LineEdit>, added: Vec<LineEdit>) -> bool {
    let overlaps = |a: &LineEdit, b: &LineEdit| {
        if a.start == a.end {
            b.start < a.start && a.start < b.end
        } else if b.start == b.end {
            a.start < b.start && b.start < a.end
        } else {
            a.start < b.end && b.start < a.end
        }
    };
    if added
        .iter()
        .any(|new| edits.iter().any(|old| overlaps(new, old)))
    {
        return false;
    }
    let mut added = added.into_iter();
    if let Some(first) = added.next() {
        let place = edits
            .iter()
            .position(|other| other.start >= first.start)
            .unwrap_or(edits.len());
        edits.insert(place, first);
    }
    for last in added {
        let place = edits
            .iter()
            .rposition(|other| other.end <= last.start)
            .map_or(0, |place| place + 1);
        edits.insert(place, last);
    }
    true
}

/// The arguments at the top level of the call whose callee's name ends at
/// `after` in `text`, as spans of `text`; None where no complete argument
/// list follows. The note of the registers that may pass more arguments
/// (`/* rdx=v1? */`) is none of them.
pub(crate) fn call_arguments(text: &str, after: usize) -> Option<Vec<(usize, usize)>> {
    argument_list(text, after).map(|(spans, _)| spans)
}

/// [`call_arguments`], and where the parenthesis that closes the list is.
pub(crate) fn argument_list(text: &str, after: usize) -> Option<(Vec<(usize, usize)>, usize)> {
    if !text[after..].starts_with('(') {
        return None;
    }
    let mut spans = Vec::new();
    let mut depth = 0usize;
    let mut from = after + 1;
    let mut noted = after;
    for (offset, c) in text[after..].char_indices() {
        let at = after + offset;
        // A note's commas and brackets are none of the list's.
        if at < noted {
            continue;
        }
        if text[at..].starts_with("/*") {
            noted = at + text[at..].find("*/")? + 2;
            continue;
        }
        // Nor are a literal's: `f("a) b, c", 1)`.
        if let Some(end) = guesses::literal_end(text, at) {
            noted = end;
            continue;
        }
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    // The registers that may pass more (`/* rdx=v1? */`) are
                    // none of the last argument.
                    let to = match text[from..at].rfind("/*") {
                        Some(note) if text[from..at].ends_with("? */") => {
                            from + text[from..from + note].trim_end().len()
                        }
                        _ => at,
                    };
                    spans.push((from, to));
                    return Some((spans, at));
                }
            }
            ',' if depth == 1 => {
                spans.push((from, at));
                from = at + 1;
            }
            _ => {}
        }
    }
    None
}

/// The number of registers in the note `/* r8, r9=v1? */` of those that may
/// pass more arguments, 0 where `text` is no such note.
fn noted_registers(text: &str) -> usize {
    text.trim()
        .strip_prefix("/* ")
        .and_then(|note| note.strip_suffix("? */"))
        .map_or(0, |note| note.split(", ").count())
}

/// How many places the call whose list starts at `after` may pass arguments
/// in: those it lists, with the registers a note after them names
/// ([`noted_registers`]), and whether it may take more (`?`), which is not
/// counted. How many arguments it shows is [`guesses::shown_arguments`].
fn listed_arguments(text: &str, after: usize) -> Option<(usize, bool)> {
    let (spans, close) = argument_list(text, after)?;
    let &(from, to) = spans.last()?;
    let open = more(&text[from..to]);
    let blank = text[from..to].trim().is_empty();
    let noted = noted_registers(&text[to..close]);
    Some((spans.len() - usize::from(open || blank) + noted, open))
}

/// Whether the token at `index` of `line` is a whole argument of a
/// direct call (`f(a, /*r8*/ r9)`): between the call's parentheses or
/// commas at its top level, after at most one note.
fn whole_argument(line: &SourceLine, index: usize) -> bool {
    let text = line.text.as_str();
    let token = &line.tokens[index];
    let mut start = token.start as usize;
    let end = start + usize::from(token.len);
    let mut before = text[..start].trim_end();
    if let Some(open) = before.strip_suffix("*/").and_then(|rest| rest.rfind("/*")) {
        before = text[..open].trim_end();
    }
    // The registers that may pass more arguments (`/* r9=rcx? */`).
    let noted = |rest: &str| {
        let end = rest.find("*/")?;
        rest[..end].ends_with("? ").then_some(end + 2)
    };
    let Some(mut rest) = text.get(end..).map(str::trim_start) else {
        return false;
    };
    let in_note = text[..start]
        .rfind("/*")
        .filter(|&open| !text[open..start].contains("*/"))
        .filter(|_| noted(rest).is_some());
    if let Some(open) = in_note {
        before = "(";
        rest = ")";
        start = open;
    } else if rest.starts_with("/*")
        && let Some(end) = noted(rest)
    {
        rest = rest[end..].trim_start();
    }
    if !(before.ends_with('(') || before.ends_with(',')) || !rest.starts_with([',', ')']) {
        return false;
    }
    // The parenthesis the argument list opens with.
    let mut depth = 0usize;
    let mut open = None;
    let code = guesses::code_ranges(text);
    for (at, c) in text[..start].char_indices().rev() {
        match c {
            _ if !guesses::in_code(&code, at) => {}
            ')' | ']' => depth += 1,
            '(' | '[' if depth > 0 => depth -= 1,
            '(' => {
                open = Some(at);
                break;
            }
            '[' => return false,
            _ => {}
        }
    }
    let Some(open) = open else {
        return false;
    };
    line.tokens.iter().any(|callee| {
        matches!(callee.kind, TokenKind::Function | TokenKind::Import)
            && callee.start as usize + usize::from(callee.len) == open
    })
}

const ASSUMES: &str = "// assumes: ";
const CALLER_LEFT: &str = " read as the caller left ";

/// The registers the header or the `// assumes:` line of the whole text
/// `lines` says the caller left (`dropped`, and those the line lists) that
/// it reads only in arguments `edits` leave out of a call: the text shown
/// reads them nowhere.
fn unread_registers(
    lines: &[SourceLine],
    edits: &[Vec<LineEdit>],
    dropped: &[String],
) -> Vec<String> {
    let listed = lines
        .iter()
        .filter_map(|line| line.text.strip_prefix(ASSUMES))
        .filter_map(|clauses| clauses.split("; ").find_map(|c| c.split_once(CALLER_LEFT)))
        .flat_map(|(names, _)| names.split(", "))
        .map(str::to_owned);
    let mut out: Vec<String> = Vec::new();
    for name in dropped.iter().cloned().chain(listed) {
        if out.contains(&name) {
            continue;
        }
        let mut gone = false;
        let read = lines.iter().zip(edits).any(|(line, edits)| {
            let text = line.text.as_str();
            // The function's own comments and header read nothing.
            if text.starts_with("//") || !text.starts_with(' ') && text.ends_with(") {") {
                return false;
            }
            let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
            let bytes = text.as_bytes();
            text.match_indices(name.as_str()).any(|(at, _)| {
                let end = at + name.len();
                if at > 0 && word(bytes[at - 1]) || bytes.get(end).is_some_and(|&b| word(b)) {
                    return false;
                }
                let left_out = edits.iter().any(|edit| {
                    (edit.text.is_empty() || edit.text.trim_start().starts_with(BEYOND))
                        && edit.kind == "argument"
                        && edit.start <= at
                        && end <= edit.end
                });
                gone |= left_out;
                !left_out
            })
        });
        if gone && !read {
            out.push(name);
        }
    }
    out
}

/// The edit of the clause of the `// assumes:` line `text` that lists the
/// registers read as the caller left them (`xmm2, rbx read as the caller
/// left them; no parameter carries them`): without the registers `bound`,
/// with `added`; the whole clause where none is left, the line's text
/// where it was the only one; a clause added at the end where there is
/// none. None where nothing changes.
fn reassume(text: &str, bound: &[&str], added: &[String]) -> Option<LineEdit> {
    const PREFIX: &str = ASSUMES;
    const READ: &str = CALLER_LEFT;
    let edit = |start: usize, end: usize, new: String| LineEdit {
        start,
        end,
        text: new,
        kind: "assumption",
        was: text[start..end].to_owned(),
    };
    let clause = |names: &[&str]| {
        let them = if names.len() > 1 || ["flags", "nzcv"].contains(&names[0]) {
            "them"
        } else {
            "it"
        };
        format!(
            "{}{READ}{them}; no parameter carries {them}",
            names.join(", ")
        )
    };
    let Some(read) = text.find(READ) else {
        let added: Vec<&str> = added.iter().map(String::as_str).collect();
        if added.is_empty() {
            return None;
        }
        let end = text.trim_end().len();
        return Some(edit(end, end, format!("; {}", clause(&added))));
    };
    let start = text[..read]
        .rfind("; ")
        .map_or(PREFIX.len(), |at| at + 2)
        .max(PREFIX.len());
    let end = [
        "them; no parameter carries them",
        "it; no parameter carries it",
    ]
    .iter()
    .find_map(|tail| {
        let from = read + READ.len();
        text[from..].starts_with(tail).then(|| from + tail.len())
    })?;
    let names: Vec<&str> = text[start..read].split(", ").collect();
    let mut kept: Vec<&str> = names
        .iter()
        .copied()
        .filter(|name| !bound.contains(name))
        .collect();
    for name in added {
        if !kept.contains(&name.as_str()) {
            kept.push(name);
        }
    }
    if kept == names {
        return None;
    }
    if kept.is_empty() {
        // With the separator after the clause, or else the one before it.
        return Some(if text[end..].starts_with("; ") {
            edit(start, end + 2, String::new())
        } else if start > PREFIX.len() {
            edit(start - 2, end, String::new())
        } else {
            edit(0, text.len(), String::new())
        });
    }
    Some(edit(start, end, clause(&kept)))
}

/// Functions [`propagation_report`] looks at.
pub const MAX_REPORTED: usize = 64;

/// What the types of `after` carry that those of `before` did not (or no
/// longer), in the functions within [`flow::MAX_DEPTH`] direct calls of
/// the function at `entry`, either way, as their read-time text shows
/// them: each variable typed or untyped, each new conflict, and a one-line
/// summary. At most [`MAX_REPORTED`] functions are looked at, nearest
/// first; a function whose stored text is not found is not.
pub(crate) fn propagation_report(
    session: &crate::onecall::Session<'_>,
    before: &AnnotationSet,
    after: &AnnotationSet,
    entry: u64,
) -> Value {
    use flow::World;
    use std::collections::{BTreeSet, VecDeque};
    let pointer_bytes = store::config_of(after).map_or(8, |(abi, _)| u64::from(abi.pointer_size));
    let stored = flow::Stored::new(session, pointer_bytes);
    // Without a finished sweep only the function itself is looked at.
    let pin = |function: u64| {
        (function == entry || fields::sweep_texts(session).is_some())
            .then(|| fields::shown_pin(session, function))
            .flatten()
    };
    // The functions near `entry`, nearest first.
    let mut queue = VecDeque::from([(entry, 0usize)]);
    let mut seen = BTreeSet::from([entry]);
    let mut order = Vec::new();
    let mut cut = false;
    while let Some((function, depth)) = queue.pop_front() {
        if order.len() >= MAX_REPORTED {
            cut = true;
            break;
        }
        if pin(function).is_none() {
            continue;
        }
        order.push(function);
        if depth >= flow::MAX_DEPTH {
            continue;
        }
        let Some(text) = stored.text(function) else {
            continue;
        };
        let callers = stored.callers(function).unwrap_or_default();
        let near = text
            .body
            .calls
            .iter()
            .filter_map(|call| call.callee.address())
            .chain(callers.into_iter().map(|(_, caller)| caller));
        for next in near {
            if seen.insert(next) {
                queue.push_back((next, depth + 1));
            }
        }
    }
    // (function, variable) -> type, and the conflicts, under one set.
    type Shown = (BTreeMap<(u64, String), Value>, BTreeSet<(u64, String)>);
    let shown = |set: &AnnotationSet| -> Shown {
        let mut typed = BTreeMap::new();
        let mut conflicts = BTreeSet::new();
        for &function in &order {
            let Some((artifact, graph)) = pin(function) else {
                continue;
            };
            let Some((_, lines)) = fields::pinned_lines(session, function, &artifact, &graph)
            else {
                continue;
            };
            let held = fields::class_register(session, function, &lines);
            let Some(applied) = apply(
                set,
                session.binary_id,
                function,
                &artifact,
                &lines,
                &[],
                &lines,
                Some(&stored),
                held,
            ) else {
                continue;
            };
            let propagated = &applied.summary["propagated"];
            for row in propagated["variables"].as_array().into_iter().flatten() {
                if let Some(variable) = row["variable"].as_str() {
                    typed.insert((function, variable.to_owned()), row.clone());
                }
            }
            for row in propagated["conflicts"].as_array().into_iter().flatten() {
                if let Some(variable) = row["variable"].as_str() {
                    conflicts.insert((function, variable.to_owned()));
                }
            }
        }
        (typed, conflicts)
    };
    let (old, old_conflicts) = shown(before);
    let (new, new_conflicts) = shown(after);
    let mut typed = Vec::new();
    let mut functions = BTreeSet::new();
    for ((function, variable), row) in &new {
        if old
            .get(&(*function, variable.clone()))
            .map(|old| &old["type"])
            != Some(&row["type"])
        {
            functions.insert(*function);
            if typed.len() < MAX_LISTED {
                typed.push(json!({
                    "function": crate::onecall::hex(*function),
                    "variable": variable,
                    "type": row["type"],
                    "chain": row["chain"],
                }));
            }
        }
    }
    let untyped: Vec<Value> = old
        .keys()
        .filter(|key| !new.contains_key(key))
        .take(MAX_LISTED)
        .map(|(function, variable)| {
            json!({"function": crate::onecall::hex(*function), "variable": variable})
        })
        .collect();
    let conflicts: Vec<Value> = new_conflicts
        .difference(&old_conflicts)
        .take(MAX_LISTED)
        .map(|(function, variable)| {
            json!({"function": crate::onecall::hex(*function), "variable": variable})
        })
        .collect();
    let count = new
        .iter()
        .filter(|(key, row)| old.get(key).map(|old| &old["type"]) != Some(&row["type"]))
        .count();
    let conflict_count = new_conflicts.difference(&old_conflicts).count();
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let mut out = json!({
        "summary": format!(
            "typed {} in {}; {}",
            plural(count, "variable", "variables"),
            plural(functions.len(), "function", "functions"),
            plural(conflict_count, "conflict", "conflicts"),
        ),
        "functions_examined": order.len(),
        "typed": typed,
        "note": "Read-time only: nothing else was stored. Each listed variable now shows the \
                 type its chain carries (source propagated), in the functions within a few \
                 direct calls of this one that the newest finished sweep holds.",
        "other_functions": fields::other_functions(session),
    });
    if !untyped.is_empty() {
        out["untyped"] = json!(untyped);
    }
    if !conflicts.is_empty() {
        out["conflicts"] = json!(conflicts);
    }
    if cut {
        out["functions_not_examined"] = json!(format!(
            "at most {MAX_REPORTED} functions are looked at, nearest first"
        ));
    }
    out
}

/// What the passes over one function share: they read other lines of it, or
/// other names in them, and the same of every other function.
#[derive(Default)]
struct Passes {
    solutions: flow::Solutions,
    /// By the key it is kept with the set under.
    travelled: HashMap<String, Arc<Travelled>>,
    /// See [`Context::used_types`] and [`Context::member_lookups_cut`], as
    /// solving noted them.
    used_types: BTreeMap<String, String>,
    member_lookups_cut: usize,
    /// No variable is one of text ([`flow::of_literal`]).
    no_texts: bool,
    /// One is, in some pass, and in the last.
    texts: bool,
    texts_shown: bool,
    /// One was to be declared as such and is not, or the text rests on one
    /// that is not: what a refused one changed elsewhere may be left.
    texts_refused: bool,
    /// The variables that hold the whole XMM0 a call left, though all that
    /// reads them takes a number: the call is not known to return it
    /// ([`calls::Gives`]).
    whole_results: BTreeSet<String>,
    /// Those found in this pass over the text.
    numbers_refused: BTreeSet<String>,
}

/// What [`flow`] found for the function shown.
struct Travelled {
    solved: flow::Solved,
    /// Other functions whose text was read.
    read: usize,
    /// Reads refused at the budget.
    cut: usize,
    /// The other functions whose text the solve asked for, with the
    /// artifact read (none: not stored).
    texts: Vec<(u64, Option<String>)>,
}

/// The reply's `propagated` object, when anything travelled.
fn travelled_summary(travelled: &Travelled) -> Option<Value> {
    let solved = &travelled.solved;
    if solved.facts.is_empty() && solved.conflicts.is_empty() {
        return None;
    }
    let variables: Vec<Value> = solved
        .facts
        .iter()
        .take(MAX_LISTED)
        .map(|(name, fact)| {
            json!({
                "variable": name,
                "type": c::render(&fact.ty, ""),
                "source": PROPAGATED,
                "chain": fact.chain,
            })
        })
        .collect();
    let conflicts: Vec<Value> = solved
        .conflicts
        .iter()
        .take(MAX_LISTED)
        .map(|(name, types)| {
            json!({
                "variable": name,
                "types": types.iter().map(|ty| c::render(ty, "")).collect::<Vec<_>>(),
            })
        })
        .collect();
    let mut out = json!({
        "count": solved.facts.len(),
        "variables": variables,
        "functions_read": travelled.read,
        "note": PROPAGATED_NOTE,
    });
    if !conflicts.is_empty() {
        out["conflicts"] = json!(conflicts);
    }
    if travelled.cut > 0 {
        out["functions_not_read"] = json!({
            "count": travelled.cut,
            "reason": format!(
                "at most {} other functions are read for one answer; types that would \
                 travel through the rest are not shown",
                flow::MAX_BODIES
            ),
        });
    }
    Some(out)
}

/// The function shown, from the lines the caller read, and the others
/// from `neighbours`.
struct Here<'h> {
    entry: u64,
    artifact: &'h str,
    body: Arc<flow::Body>,
    neighbours: Option<&'h dyn flow::World>,
}

impl flow::World for Here<'_> {
    fn text(&self, entry: u64) -> Option<flow::Text> {
        if entry == self.entry {
            return Some(flow::Text {
                artifact: self.artifact.to_owned(),
                body: self.body.clone(),
            });
        }
        self.neighbours?.text(entry)
    }

    fn callers(&self, entry: u64) -> Option<Vec<(u64, u64)>> {
        self.neighbours?.callers(entry)
    }

    fn table_class(&self, address: u64) -> Option<String> {
        self.neighbours?.table_class(address)
    }

    fn converted_class(&self, globals: &[Option<u64>]) -> Option<String> {
        self.neighbours?.converted_class(globals)
    }
}

/// Integer, pointer or enum: passed in an integer argument register.
fn integer_class(ty: &Ty, abi: &Abi, resolver: &dyn Resolver, depth: usize) -> bool {
    if depth > 16 {
        return false;
    }
    match ty {
        // Complex, decimal and other encodings are no INTEGER class
        // (System V passes complex and decimal floats in SSE registers).
        Ty::Base { encoding, size, .. } => {
            !matches!(encoding, Encoding::Float | Encoding::Other) && *size <= 8
        }
        Ty::Pointer { .. } => true,
        Ty::Qualified { ty, .. } => integer_class(ty, abi, resolver, depth + 1),
        Ty::Named {
            kind: DefKind::Enum,
            ..
        } => true,
        Ty::Named {
            kind: DefKind::Typedef,
            name,
        } => resolver
            .lookup(DefKind::Typedef, name)
            .and_then(|def| def.target)
            .is_some_and(|target| integer_class(&target, abi, resolver, depth + 1)),
        _ => false,
    }
}

/// The 64-bit register an x86-64 general-purpose register name is part of
/// (`edx`, `dx`, `dl`: `rdx`; `r8d`: `r8`); any other name as it is.
fn register64(name: &str) -> String {
    let name = name.to_ascii_lowercase();
    if let Some(rest) = name.strip_prefix('r')
        && let Some(digits) = rest.strip_suffix(['d', 'w', 'b']).or(Some(rest))
        && let Ok(n) = digits.parse::<u8>()
        && (8..=15).contains(&n)
    {
        return format!("r{n}");
    }
    let family = match name.as_str() {
        "eax" | "ax" | "al" | "ah" => "rax",
        "ecx" | "cx" | "cl" | "ch" => "rcx",
        "edx" | "dx" | "dl" | "dh" => "rdx",
        "ebx" | "bx" | "bl" | "bh" => "rbx",
        "esi" | "si" | "sil" => "rsi",
        "edi" | "di" | "dil" => "rdi",
        "ebp" | "bp" | "bpl" => "rbp",
        "esp" | "sp" | "spl" => "rsp",
        _ => return name,
    };
    family.to_owned()
}

impl Context<'_> {
    fn load_signature(&mut self) -> Option<(Option<String>, Signature, String)> {
        let entry = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(self.entry));
        // Its decorated name may be all a PDB has.
        let public = || {
            self.set
                .get(store::PUBLIC, &annotations::address_key(self.entry))
                .filter(|_| self.public_prototype(self.entry).is_some())
        };
        let stated = entry.is_some();
        let entry = entry.or_else(public)?;
        let mut value = store::unpack(&entry.value);
        if !stated && let Some(signature) = value["signature"].as_object().cloned() {
            for (key, part) in signature {
                value.to_mut()[key.as_str()] = part;
            }
        }
        // A compiler's copy of a function takes its values otherwise than
        // the source function's prototype (its debug entry may list one
        // parameter once for each piece the copy takes).
        if value["clone"] == true || self.clones.contains(&self.entry) {
            return None;
        }
        let signature = store::in_text::signature_from_json(self.set, &value).ok()?;
        // Parameter records the reader could not pair with the prototype's
        // positions: its names and types are not known to be the
        // registers'.
        if value["params_unpaired"] == true {
            return None;
        }
        // A PDB lists the parameters' names and types in its prototype's
        // order, and where each lives. Where it places one in a register
        // other than the one its position gives (link-time code generation
        // pairs the names with other slots), the PDB's parameters are not
        // known to be the registers they would name: the header keeps
        // register names.
        if store::folds_unseen(self.set, &value) {
            let listed = value["params"].as_array();
            for (register, index) in self.parameter_registers(&signature) {
                if let Some(at) = listed
                    .and_then(|params| params.get(index))
                    .and_then(|param| param["location"]["register"].as_str())
                    && register64(at) != register
                {
                    return None;
                }
            }
        }
        let source = store::provenance(self.set, &entry.value).to_owned();
        let name = entry.value["name"].as_str().map(str::to_owned);
        self.stated_result =
            store::from_pdb(self.set, &value) && value["folded_return_differs"] != true;
        let folded =
            value["folded_return_differs"] == true || value["folded_passing_differs"] == true;
        let signature = match self.lowered(&signature) {
            Some(lowered) if !folded => lowered,
            _ => signature,
        };
        let signature = if folded {
            signature
        } else {
            self.by_address(signature)
        };
        for (register, index) in self.parameter_registers(&signature) {
            let (param, ty) = &signature.params[index];
            self.vars.insert(
                register.to_owned(),
                Var {
                    name: (!param.is_empty()).then(|| param.clone()),
                    ty: ty.clone(),
                    source: source.clone(),
                },
            );
        }
        // Frame slots a debug file names.
        for slot in value["slots"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
            let (Some(offset), Some(name), Ok(ty)) = (
                slot["offset"].as_i64(),
                (slot["name"].as_str()).map(|name| store::in_text::spelled(self.set, name)),
                store::in_text::ty_from_json(self.set, &slot["type"]),
            ) else {
                continue;
            };
            let name = name.as_ref();
            // `v4` or `obj_38` in the text is a value or a slot of its own.
            let made = ["obj_", "slot_", "pad_"].iter().any(|prefix| {
                name.strip_prefix(prefix)
                    .is_some_and(|rest| u64::from_str_radix(rest, 16).is_ok())
            });
            let var = Var {
                name: (!made && !crate::decompile::literals::generated_name(name))
                    .then(|| name.to_owned()),
                ty,
                source: source.clone(),
            };
            if slot["value"] == true {
                self.value_slots.insert(offset);
            }
            if let Some(other) = self.slots.insert(offset, var)
                && other.name.as_deref() != Some(name)
            {
                self.shared_slots.insert(offset);
            }
        }
        Some((name, signature, source))
    }

    /// The argument register of each parameter of `signature` passed in
    /// one, with the parameter's index: a `float` or `double` in its XMM
    /// register on x86-64 (System V: the next one; Microsoft x64: the one
    /// of its position). On x86-64 a scalar passed on the stack is named
    /// as the text names its entry slot (`stack_8`; Microsoft x64:
    /// `stack_28` for the fifth), up to a parameter whose slot size is not
    /// known.
    fn parameter_registers(&self, signature: &Signature) -> Vec<(&'static str, usize)> {
        use crate::decompile::calls::MAX_STACK_ARGUMENTS;
        const XMM: [&str; 8] = [
            "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5", "xmm6", "xmm7",
        ];
        // The entry slots of the stack arguments, eight bytes apart.
        const SYSV_STACK: [&str; MAX_STACK_ARGUMENTS] = [
            "stack_8", "stack_10", "stack_18", "stack_20", "stack_28", "stack_30", "stack_38",
            "stack_40", "stack_48", "stack_50", "stack_58", "stack_60", "stack_68", "stack_70",
            "stack_78", "stack_80",
        ];
        const WIN64_STACK: [&str; MAX_STACK_ARGUMENTS] = [
            "stack_28", "stack_30", "stack_38", "stack_40", "stack_48", "stack_50", "stack_58",
            "stack_60", "stack_68", "stack_70", "stack_78", "stack_80", "stack_88", "stack_90",
            "stack_98", "stack_a0",
        ];
        let registers = store::argument_registers(&self.abi);
        let positional = self.abi.name.starts_with("win64") && !self.abi.name.contains("arm");
        let x86 = matches!(self.abi.name, "sysv-x86_64" | "win64");
        // A result returned through a hidden pointer takes an argument
        // register before the parameters at and after its position.
        let Ok(hidden) = self.hidden_return(signature) else {
            return Vec::new();
        };
        let mut next = usize::from(!positional && hidden.is_some());
        let mut next_float = 0;
        // The next stack slot of a System V argument; None once a slot's
        // size is not known.
        let mut next_stack = Some(0usize);
        let mut out = Vec::new();
        for (index, (_, ty)) in signature.params.iter().enumerate() {
            let integer = integer_class(ty, &self.abi, &self.resolvers, 0);
            // The argument position: Microsoft x64 counts every parameter.
            let position = index + usize::from(hidden.is_some_and(|at| index >= at));
            let slot = if positional { position } else { next };
            let stripped = self.strip(ty);
            let float_scalar = matches!(
                stripped,
                Ty::Base {
                    encoding: Encoding::Float,
                    size: 4 | 8,
                    ..
                }
            );
            let integer_scalar = integer
                && matches!(
                    stripped,
                    Ty::Base { .. }
                        | Ty::Pointer { .. }
                        | Ty::Named {
                            kind: DefKind::Enum,
                            ..
                        }
                )
                && self
                    .size_of(&stripped)
                    .is_some_and(|size| (1..=8).contains(&size));
            // The stack slot of a scalar passed there.
            let mut stack = |scalar: bool| -> Option<&'static str> {
                if !x86 {
                    return None;
                }
                if positional {
                    return scalar
                        .then(|| position.checked_sub(4).and_then(|k| WIN64_STACK.get(k)))
                        .flatten()
                        .copied();
                }
                let at = next_stack?;
                if !scalar {
                    next_stack = None;
                    return None;
                }
                next_stack = Some(at + 1);
                SYSV_STACK.get(at).copied()
            };
            if !integer {
                if x86 && float_scalar {
                    let register = if positional {
                        XMM[..4].get(position).copied()
                    } else {
                        next_float += 1;
                        XMM.get(next_float - 1).copied()
                    };
                    if let Some(register) = register.or_else(|| stack(true)) {
                        out.push((register, index));
                    }
                    continue;
                }
                if positional {
                    continue;
                }
                // System V classes of the other floating-point scalars.
                match &stripped {
                    // `_Float16`, `__bf16` (SSE) and `__float128` (SSE and
                    // SSEUP): the next XMM register, shown by no name; past
                    // the registers, a stack slot whose size here is known
                    // only for the 2-byte ones.
                    Ty::Base {
                        encoding: Encoding::Float,
                        size,
                        name,
                    } if *size == 2
                        || (*size == 16 && matches!(name.as_str(), "_Float128" | "__float128")) =>
                    {
                        if x86 && next_float < XMM.len() {
                            next_float += 1;
                        } else {
                            let _ = stack(*size == 2);
                        }
                        continue;
                    }
                    // A long double (x87): on the stack, of a size the
                    // slots here do not step by.
                    Ty::Base {
                        encoding: Encoding::Float,
                        size: 16,
                        name,
                    } if name == "long double" => {
                        let _ = stack(false);
                        continue;
                    }
                    _ => {}
                }
                // A struct passed by value, a complex or decimal float, or
                // anything else not classified with certainty: later
                // positions are unknown.
                break;
            }
            next += 1;
            // An integer past the registers is on the stack; the floats
            // after it still take the next XMM registers.
            let Some(register) = registers
                .get(slot)
                .copied()
                .or_else(|| stack(integer_scalar))
            else {
                continue;
            };
            out.push((register, index));
        }
        out
    }

    /// What the text `whole` of the function leaves out of the result
    /// `signature` states, where it says that it does not know the
    /// function's return type: all of it, for code that keeps the value in
    /// RAX over its last call, or the second of two registers.
    fn result_missing(&self, signature: &Signature, whole: &[SourceLine]) -> Option<&'static str> {
        const UNKNOWN: &str = "// return type: unknown";
        let ret = signature.ret.as_ref()?;
        if self.leaves_kept_result(Some(signature), whole) {
            return Some(NO_RESULT_SHOWN);
        }
        if self.returns_in_rax(signature) == Some(true)
            && whole.iter().any(|line| {
                operand::code(&line.text).is_some_and(|code| {
                    code.match_indices("return ").any(|(at, _)| {
                        // The code has blanks for the comments.
                        let value = line.text.get(at + "return ".len()..).unwrap_or_default();
                        let value = value.strip_prefix("/*?*/ ").unwrap_or(value);
                        // Under `double f(...) {` the value has no note.
                        returned_register(value).0.or(self.stored_float).is_some()
                    })
                })
            })
        {
            return Some(XMM0_SHOWN);
        }
        let note = whole
            .iter()
            .find(|line| line.text.starts_with(UNKNOWN) && !line.text.contains("never returns"))?
            .text
            .as_str();
        if matches!(self.strip(ret), Ty::Void) || self.hidden_return(signature) != Ok(None) {
            return None;
        }
        let returns = whole
            .iter()
            .filter_map(|line| operand::code(&line.text))
            .any(|code| {
                code.match_indices("return ").any(|(at, _)| {
                    !code[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                })
            });
        if !returns {
            return Some(NO_RESULT_SHOWN);
        }
        let two = self.aggregate(ret).is_some()
            && self.size_of(ret).is_some_and(|size| size > 8)
            && note.contains("may hold a two-register result");
        two.then_some(HALF_RESULT)
    }

    /// Whether the text `whole` takes the second register of a result
    /// (`f(3); v1 = __result_rdx();`) after a call of a function that has no
    /// such result and may leave RDX alone: GCC keeps a value of the
    /// caller's in it over the call.
    fn second_kept(&self, whole: &[SourceLine]) -> bool {
        let registers = match self.abi.name {
            "sysv-x86_64" => 1 << 2,
            "win64" => 1 << 1,
            _ => return false,
        };
        let kept = |callee: u64| {
            let pair = self.callee_signature(callee).is_some_and(|signature| {
                self.hidden_return(&signature) == Ok(None)
                    && signature
                        .ret
                        .as_ref()
                        .and_then(|ret| self.size_of(ret))
                        .is_some_and(|size| size > 8)
            });
            !pair && !self.loses(callee, registers)
        };
        let shows = |line: &SourceLine| line.text.contains("__result_rdx()");
        whole.iter().enumerate().any(|(index, line)| {
            if !shows(line) {
                return false;
            }
            // The call stands right before, or it is not looked for.
            let before = whole[..index]
                .iter()
                .rev()
                .find(|line| !line.text.contains("__result_"))
                .map(direct_calls)
                .unwrap_or_default();
            if before.is_empty() {
                whole
                    .iter()
                    .flat_map(direct_calls)
                    .any(|(callee, _)| kept(callee))
            } else {
                before.iter().any(|(callee, _)| kept(*callee))
            }
        })
    }

    /// Whether the function, which `signature`, or without one the stored
    /// text, has return a value, leaves somewhere without one, though it may
    /// have one: `int f(...) { int t = p->n; note(3); return t; }` ends in
    /// `jmp note` under MSVC, or in a call under GCC, with `t` in RAX where
    /// `note` leaves RAX alone, and the decompiler has the call overwrite it.
    /// GCC also keeps `t` in another register that `note` leaves alone, to
    /// move it to RAX after the call.
    /// Where every function the text calls may overwrite any of them
    /// ([`Self::loses`]) there is no such value: the source ends without one,
    /// and RAX holds what a callee left. A call through a pointer overwrites
    /// them as well.
    fn leaves_kept_result(&self, signature: Option<&Signature>, whole: &[SourceLine]) -> bool {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64")
            || signature.is_some_and(|signature| {
                signature
                    .ret
                    .as_ref()
                    .is_none_or(|ret| matches!(self.strip(ret), Ty::Void))
                    || matches!(self.hidden_return(signature), Ok(Some(_)))
            })
            || whole.iter().any(|line| {
                line.text.starts_with("// return type:") && line.text.contains("never returns")
            })
        {
            return false;
        }
        let header = whole.iter().find(|line| is_header(line));
        let bare = |line: &SourceLine| match operand::code(&line.text) {
            Some(code) => code.match_indices("return;").any(|(at, _)| {
                !code[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            }),
            None => line.text.contains("return;"),
        };
        if !header.is_some_and(returns_nothing) && !whole.iter().any(bare) {
            return false;
        }
        let in_rax = signature.is_none_or(|signature| self.returns_in_rax(signature) == Some(true));
        whole
            .iter()
            .filter(|line| !header.is_some_and(|header| std::ptr::eq(header, *line)))
            .flat_map(|line| {
                let named = line.tokens.iter().filter_map(called);
                named.chain(direct_calls(line).into_iter().map(|(callee, _)| callee))
            })
            .any(|callee| !in_rax || !self.loses(callee, argument_losses::ALL))
    }

    /// Whether RAX has the value a function with `signature` returns, or
    /// the address of it; `None` where that is not decided.
    fn returns_in_rax(&self, signature: &Signature) -> Option<bool> {
        let Some(ret) = &signature.ret else {
            return Some(false);
        };
        match self.strip(ret) {
            Ty::Void
            | Ty::Base {
                encoding: Encoding::Float,
                ..
            } => Some(false),
            Ty::Base { encoding, .. } if encoding != Encoding::Other => Some(true),
            Ty::Pointer { .. }
            | Ty::Named {
                kind: DefKind::Enum,
                ..
            } => Some(true),
            // Under System V a structure's floats are in XMM0, its other
            // members in RAX; `__vectorcall` has some in XMM0.
            _ if self.homogeneous(ret, 0).is_some() => (self.abi.name != "win64").then_some(false),
            Ty::Named { name, .. } if self.abi.name == "win64" && !name.starts_with("__m") => {
                Some(true)
            }
            _ => None,
        }
    }

    /// The argument position of the hidden pointer a caller passes for a
    /// result returned in memory, None for a result returned in registers
    /// (or none), Err where the signature does not say which. Microsoft
    /// x64 returns a class from a member function (one whose first
    /// parameter is `this`) always in memory, its pointer after `this`; a
    /// free function's one of other than 1, 2, 4 or 8 bytes, its pointer
    /// first, and so one of those sizes where the debug information says
    /// so of the class ([`TypeDef::returned_in_memory`]); elsewhere the rules
    /// (user-declared constructors, private members, bases) are not stated; under __vectorcall a homogeneous float or vector
    /// aggregate of up to four elements is returned in XMM0 to XMM3, and
    /// which other classes are is not decided. System V returns one of
    /// more than 16 bytes in memory, its pointer first (before `this`),
    /// unless it is one 32- or 64-byte vector (YMM0 or ZMM0 with AVX), and a smaller C++
    /// class in memory when it is not trivial for the purpose of calls,
    /// which a class reaching member functions may not be.
    fn hidden_return(&self, signature: &Signature) -> Result<Option<usize>, ()> {
        let Some(ret) = &signature.ret else {
            return Ok(None);
        };
        let stripped = self.strip(ret);
        let record = match &stripped {
            Ty::Named {
                kind: DefKind::Struct | DefKind::Union,
                name,
            } => name,
            Ty::Unknown { .. } | Ty::Array { .. } | Ty::Function(_) => {
                return if matches!(self.abi.name, "win64" | "sysv-x86_64") {
                    Err(())
                } else {
                    Ok(None)
                };
            }
            _ => return Ok(None),
        };
        let member = signature
            .params
            .first()
            .is_some_and(|(name, _)| name == "this");
        match self.abi.name {
            "win64" => {
                // The vector types are returned in XMM0.
                if record.starts_with("__m") {
                    return Err(());
                }
                // __vectorcall returns a homogeneous aggregate of up to
                // four floats, doubles or vectors (an HFA or HVA) in XMM0
                // to XMM3. Which other classes it returns in memory is not
                // decided here.
                if signature.calling_convention.as_deref() == Some("vectorcall") {
                    return match self.homogeneous(&stripped, 0) {
                        Some((element, _, count))
                            if (1..=4).contains(&count)
                                && self.size_of(&stripped) == Some(element * count) =>
                        {
                            Ok(None)
                        }
                        _ => Err(()),
                    };
                }
                if member {
                    return Ok(Some(1));
                }
                match self.size_of(&stripped) {
                    Some(1 | 2 | 4 | 8) => match self.aggregate(&stripped) {
                        Some(def) if def.returned_in_memory => Ok(Some(0)),
                        _ => Err(()),
                    },
                    None => Err(()),
                    Some(_) => Ok(Some(0)),
                }
            }
            "sysv-x86_64" => {
                let kind = match &stripped {
                    Ty::Named { kind, .. } => *kind,
                    _ => DefKind::Struct,
                };
                match self.size_of(&stripped) {
                    // A record whose content is one 32- or 64-byte vector
                    // comes back in YMM0 or ZMM0 with AVX or AVX-512 (which
                    // the signature does not say), in memory without.
                    Some(size @ (32 | 64)) if self.single_vector(&stripped, size, 0) => Err(()),
                    Some(size) if size > 16 => Ok(Some(0)),
                    // The Itanium C++ ABI returns a class that is not
                    // trivial for the purpose of calls (a non-trivial copy
                    // or move constructor or destructor, its own or one a
                    // member, base or array element brings) in memory
                    // whatever its size.
                    Some(_) if self.may_be_nontrivial(kind, record, 0) => Err(()),
                    Some(_) => Ok(None),
                    None => Err(()),
                }
            }
            _ => Ok(None),
        }
    }

    /// Whether the class `name` may not be trivial for the purpose of
    /// calls: it, or a class it holds as a member, base or array element,
    /// declares member functions in the debug information, or a definition
    /// that is missing or only declared. Where the producer states how the
    /// class is passed (`DW_AT_calling_convention`), that decides instead. (The DWARF reader names each different
    /// definition of one name apart, `Name#2`, and a unit's references the
    /// one it defines, so a name here is one definition.)
    fn may_be_nontrivial(&self, kind: DefKind, name: &str, depth: usize) -> bool {
        if depth > 16 {
            return true;
        }
        let Some(def) = self.resolvers.lookup(kind, name) else {
            return true;
        };
        // Where the producer says how the class is passed, that decides.
        if let Some(by_reference) = def.pass_by_reference {
            return by_reference;
        }
        if def.declaration_only
            || def.member_functions
            || def.member_linkage.is_some()
            || !def.member_addresses.is_empty()
        {
            return true;
        }
        def.fields
            .iter()
            .any(|field| self.holds_nontrivial(&field.ty, depth + 1))
    }

    fn holds_nontrivial(&self, ty: &Ty, depth: usize) -> bool {
        if depth > 16 {
            return true;
        }
        match self.strip(ty) {
            Ty::Named {
                kind: kind @ (DefKind::Struct | DefKind::Union),
                name,
            } => self.may_be_nontrivial(kind, &name, depth),
            Ty::Array { of, .. } => self.holds_nontrivial(&of, depth + 1),
            Ty::Unknown { .. } => true,
            _ => false,
        }
    }

    /// Whether a type of `size` bytes may be one vector, as the System V
    /// classification sees it (SSE then SSEUP throughout): a `__m*` type or
    /// an array of scalars filling it, or a record whose only content is
    /// such a type. Anything not known to be otherwise counts as one.
    fn single_vector(&self, ty: &Ty, size: u64, depth: usize) -> bool {
        if depth > 16 {
            return true;
        }
        if let Ty::Named { name, .. } = ty
            && name.starts_with("__m")
        {
            return true;
        }
        let stripped = self.strip(ty);
        if self.size_of(&stripped).is_some_and(|own| own != size) {
            return false;
        }
        match &stripped {
            Ty::Named { name, .. } if name.starts_with("__m") => true,
            Ty::Named {
                kind: kind @ (DefKind::Struct | DefKind::Union),
                name,
            } => match self.resolvers.lookup(*kind, name) {
                None => true,
                Some(def) if def.declaration_only => true,
                Some(def) => def
                    .fields
                    .iter()
                    .any(|field| self.single_vector(&field.ty, size, depth + 1)),
            },
            Ty::Array { of, .. } => matches!(self.strip(of), Ty::Base { .. } | Ty::Unknown { .. }),
            Ty::Unknown { .. } => true,
            _ => false,
        }
    }

    /// The element of a homogeneous float or vector aggregate: its size,
    /// whether it is a vector, and how many the aggregate holds. None for
    /// any other type, a union, a class with a base, or a bitfield.
    fn homogeneous(&self, ty: &Ty, depth: usize) -> Option<(u64, bool, u64)> {
        if depth > 8 {
            return None;
        }
        match self.strip(ty) {
            Ty::Base {
                encoding: Encoding::Float,
                size: size @ (4 | 8),
                ..
            } => Some((u64::from(size), false, 1)),
            Ty::Array {
                of,
                count: Some(count),
            } => {
                let (size, vector, inner) = self.homogeneous(&of, depth + 1)?;
                Some((size, vector, inner.checked_mul(count)?))
            }
            named @ Ty::Named {
                kind: DefKind::Struct | DefKind::Union,
                ..
            } if matches!(&named, Ty::Named { name, .. } if name.starts_with("__m")) => {
                let size = self.size_of(&named)?;
                matches!(size, 16 | 32).then_some((size, true, 1))
            }
            Ty::Named {
                kind: DefKind::Struct,
                name,
            } => {
                let def = self.resolvers.lookup(DefKind::Struct, &name)?;
                let mut out: Option<(u64, bool, u64)> = None;
                for field in &def.fields {
                    if field.bits.is_some()
                        || field.name.is_empty()
                        || field.name.starts_with("__base")
                    {
                        return None;
                    }
                    let (size, vector, count) = self.homogeneous(&field.ty, depth + 1)?;
                    out = match out {
                        None => Some((size, vector, count)),
                        Some((s, v, c)) if (s, v) == (size, vector) => Some((s, v, c + count)),
                        Some(_) => return None,
                    };
                }
                out
            }
            _ => None,
        }
    }

    fn load_variables(&mut self) {
        let prefix = format!("0x{:x}/", self.entry);
        for (key, entry) in self.set.prefixed(store::VARIABLE, &prefix) {
            if !(self.set).pin_holds(self.entry, &entry.value["pin"], self.artifact) {
                continue;
            }
            let Ok(ty) = store::in_text::ty_from_json(self.set, &entry.value["type"]) else {
                continue;
            };
            let variable = &key[prefix.len()..];
            let var = Var {
                // Printed as code in place of an identifier: see crate::ident.
                name: entry.value["name"]
                    .as_str()
                    .map(|name| store::in_text::shown(self.set, name)),
                ty,
                source: store::provenance(self.set, &entry.value).to_owned(),
            };
            if let Some(offset) = store::stack_slot(variable, self.stack_pointer) {
                self.slots.insert(offset, var);
            } else {
                self.vars.insert(variable.to_owned(), var);
            }
        }
    }

    /// The variables that are `locals` of the debug information have their
    /// types, but for those a user typed, where that is a pointer to a
    /// structure it defines. One to a `const` structure stays as it was: where
    /// the source casts that away, the text would write to what it may not.
    fn type_locals(&mut self, locals: Option<&BTreeMap<String, Value>>) {
        for (name, ty) in locals.into_iter().flatten() {
            let Ok(ty) = store::in_text::ty_from_json(self.set, ty) else {
                continue;
            };
            let known = match self.strip(&ty) {
                Ty::Pointer { to, .. } => {
                    self.aggregate(&to).is_some()
                        && self.size_of(&to).is_some()
                        && self.qualifiers(&to) == Some((false, false))
                }
                _ => false,
            };
            if known && !self.vars.contains_key(name) {
                let var = Var {
                    name: None,
                    ty,
                    source: store::DEBUG_INFO.to_owned(),
                };
                self.vars.insert(name.clone(), var);
                self.record_typed.insert(name.clone());
            }
        }
    }

    /// Gives the variables the types `solved` shows for line `at` only.
    /// Returns what [`Context::leave_types`] puts back.
    fn place_types(
        &mut self,
        solved: &flow::Solved,
        at: Option<usize>,
    ) -> Vec<(String, Option<Var>)> {
        let Some(at) = at else {
            return Vec::new();
        };
        let mut before = Vec::new();
        for (name, lines) in &solved.replaced {
            let Some(fact) = lines.get(&at) else {
                continue;
            };
            let Some(own) = self.vars.remove(name) else {
                continue;
            };
            // The number it is where no one type is shown.
            let bytes = self.abi.pointer_size;
            let number = || Ty::Base {
                name: format!("uint{}_t", bytes * 8),
                size: bytes,
                encoding: Encoding::Unsigned,
            };
            let var = Var {
                name: own.name.clone(),
                ty: fact.as_ref().map_or_else(number, |fact| fact.ty.clone()),
                source: PROPAGATED.to_owned(),
            };
            self.vars.insert(name.clone(), var);
            self.placed.insert(name.clone());
            before.push((name.clone(), Some(own)));
        }
        for (name, lines) in &solved.lines {
            let Some(fact) = lines.get(&at) else {
                continue;
            };
            // Another source types it.
            if self.vars.contains_key(name) && !solved.facts.contains_key(name) {
                continue;
            }
            let var = Var {
                name: None,
                ty: fact.ty.clone(),
                source: PROPAGATED.to_owned(),
            };
            before.push((name.clone(), self.vars.insert(name.clone(), var)));
            if !self.by_line.contains(name) {
                self.placed.insert(name.clone());
            }
        }
        // A pointer, but nothing says to what: the text converts it back to
        // what it reads through.
        for name in &self.by_line {
            if !self.vars.contains_key(name) {
                let var = Var {
                    name: None,
                    ty: Ty::Pointer {
                        to: Box::new(Ty::Void),
                        size: self.abi.pointer_size,
                        reference: false,
                    },
                    source: PROPAGATED.to_owned(),
                };
                before.push((name.clone(), self.vars.insert(name.clone(), var)));
            }
        }
        before
    }

    fn leave_types(&mut self, before: Vec<(String, Option<Var>)>) {
        for (name, var) in before {
            self.placed.remove(&name);
            match var {
                Some(var) => self.vars.insert(name, var),
                None => self.vars.remove(&name),
            };
        }
    }

    /// `ident` shown as a pointer of its type `ty`: a frame slot or a
    /// value the text declares otherwise (`uint64_t local_10;`, where
    /// unoptimized code keeps a pointer argument; `uint64_t v1;` holding a
    /// copy of one; `struct s_1000_1 *v1;`) is converted to it, `((struct holder *)local_10)`,
    /// `((struct holder *)v1)->flags`. So is a parameter where the stored
    /// header stays.
    fn typed_base(&self, ident: &str, ty: Option<&Ty>) -> String {
        if self.placed.contains(ident)
            && let Some(Ty::Pointer { to, size, .. }) = ty.map(|ty| self.strip(ty))
        {
            let pointer = Ty::Pointer {
                to,
                size,
                reference: false,
            };
            return format!("(({}){})", c::render(&pointer, ""), self.display(ident));
        }
        if self.placed.contains(ident)
            && let Some(number @ Ty::Base { .. }) = ty
        {
            return format!("(({}){})", c::render(number, ""), self.display(ident));
        }
        if self.retyped.contains_key(ident) {
            return self.display(ident);
        }
        let named = self.slot_name(ident);
        let shown = named.clone().unwrap_or_else(|| self.display(ident));
        let value = ident
            .strip_prefix('v')
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()));
        let slot =
            named.is_some() || ident.starts_with("local_") || ident.starts_with("home_") || value;
        // A value counts only as the text declares it: an integer, or a
        // pointer to another element or to an inferred structure.
        let declared = self
            .decls
            .get(ident)
            .is_some_and(|decl| decl.declared.is_some());
        match ty.map(|ty| self.strip(ty)) {
            Some(Ty::Pointer { to, size, .. })
                if slot && (declared || !value)
                    || declared && self.untyped_param(ident)
                    || self.header == Header::Stored && self.typed_params.contains(&ident) =>
            {
                let pointer = Ty::Pointer {
                    to,
                    size,
                    reference: false,
                };
                format!("(({}){shown})", c::render(&pointer, ""))
            }
            _ => shown,
        }
    }

    /// The name [`Context::named_place`] shows the frame slot `ident` by,
    /// where a type of its own (what a call returned into it) has none.
    fn slot_name(&self, ident: &str) -> Option<String> {
        let size = self.named_widths.get(ident)?.0;
        if self.display(ident) != ident {
            return None;
        }
        let offset = slot_offset(ident)?;
        let var = self.slots.get(&offset)?;
        (self.size_of(&var.ty) == Some(size) && !self.names_a_parameter(var))
            .then(|| self.shown_slot(offset, var))
            .flatten()
    }

    /// Whether the frame slot `var` has the name the prototype gives a
    /// parameter: the slot unoptimized code spills the argument to. The
    /// text shows the argument by that name and the slot as it was, so
    /// the spill reads `local_10 = n;`.
    fn names_a_parameter(&self, var: &Var) -> bool {
        var.name.as_deref().is_some_and(|name| {
            self.typed_params
                .iter()
                .any(|register| self.stated_name(register) == name)
        })
    }

    /// Notes that the text shows the frame slot `var` by its name, which it
    /// has to declare.
    fn note_slot(&mut self, offset: i64, var: &Var) {
        if let Some(name) = self.shown_slot(offset, var) {
            let declaration = c::render(&var.ty, &name);
            self.shown_slots.insert(name, declaration);
        }
    }

    /// The name shown for the frame slot `var` at `offset`.
    fn shown_slot(&self, offset: i64, var: &Var) -> Option<String> {
        self.slot_names
            .get(&offset)
            .cloned()
            .or_else(|| var.name.clone())
    }

    /// The name shown for an identifier: an annotated variable name, else
    /// a typed variable's name, else the identifier.
    fn display(&self, ident: &str) -> String {
        match self.parameter_names.get(ident) {
            Some(name) => name.clone(),
            None => self.stated_name(ident),
        }
    }

    /// [`Self::display`] before [`Self::plan_names`]: the name the types or
    /// an annotation give.
    fn stated_name(&self, ident: &str) -> String {
        if self.variable_names
            && let Some(name) = self
                .set
                .get(
                    annotations::VARIABLE_NAME,
                    &annotations::variable_key(self.entry, ident),
                )
                .filter(|entry| {
                    (self.set).pin_holds(self.entry, &entry.value["pin"], self.artifact)
                })
                .and_then(|entry| entry.value["name"].as_str())
        {
            return store::in_text::shown(self.set, name);
        }
        self.vars
            .get(ident)
            .and_then(|var| var.name.clone())
            .unwrap_or_else(|| ident.to_owned())
    }

    /// Whether the debug information of the definition at `definition`
    /// names the function `symbol` (the symbol a call through the PLT
    /// names, `@` and a version after it allowed). A linker that folds
    /// identical code binds the symbols of every function it merged to
    /// one definition, whose debug information names one of them.
    fn names_definition(&self, symbol: &str, definition: u64) -> bool {
        let symbol = symbol.split('@').next().unwrap_or(symbol);
        self.set
            .get(store::SIGNATURE, &annotations::address_key(definition))
            .is_some_and(|entry| {
                let value = &entry.value;
                [&value["name"], &value["linkage_name"]]
                    .iter()
                    .filter_map(|name| name.as_str())
                    .any(|name| name == symbol || store::in_text::shown(self.set, name) == symbol)
                    // `read_as_Tag`, `cach_u00e9`: as the stored text spells it.
                    || value["name"]
                        .as_str()
                        .is_some_and(|name| c_identifier(name) == symbol)
            })
    }

    /// The name the types give the function at `address`, where no
    /// annotation names it. A compiler's copy of a function (GCC's
    /// `.constprop.N`, `.isra.N`) has the source function's name in the
    /// debug information, but not its parameters, and the image may hold
    /// both: it gets a name of its own (`f_constprop_0`, `f_copy_401230`).
    fn function_name(&self, address: u64) -> Option<String> {
        self.typed_name(address).map(|(name, _)| name)
    }

    /// [`Self::function_name`], and whether the function is such a copy.
    fn typed_name(&self, address: u64) -> Option<(String, bool)> {
        if self.set.function_name(address).is_some() {
            return None;
        }
        let names = names_by_entry(self.set);
        // Replaces a call-site token: one identifier, never other code.
        match names.get(&address) {
            Some((name, copy)) => Some((store::in_text::shown(self.set, name), *copy)),
            None => Some((globals::public_function(self.set, address)?, false)),
        }
    }

    fn note_type(&mut self, ty: &Ty) {
        let mut ty = ty;
        for _ in 0..8 {
            match ty {
                Ty::Pointer { to, .. } => ty = to,
                Ty::Qualified { ty: inner, .. } => ty = inner,
                Ty::Array { of, .. } => ty = of,
                _ => break,
            }
        }
        if let Ty::Named { kind, name } = ty
            && self.used_types.len() < MAX_LISTED
        {
            let source = self
                .resolvers
                .source(*kind, name)
                .unwrap_or_else(|| "undefined".to_owned());
            self.used_types
                .insert(format!("{} {name}", kind.keyword()), source);
        }
    }

    /// Whether the prototype shown on `lines[header]` declares every
    /// parameter the text under it names: a register the stored header
    /// declared and the prototype has no parameter for (an argument passed
    /// by reference, a wider read of one than its type) would be declared
    /// nowhere, its element size or structure with it.
    ///
    /// `stated`: the prototype is debug information's, which lists every
    /// parameter the function has. A register it has none for is no
    /// parameter because calls may pass it on ([`Self::only_guessed`]): the
    /// `// assumes:` line says that it is read as the caller left it.
    fn declares_parameters(
        &self,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
        header: usize,
        stated: bool,
    ) -> bool {
        let code = |index: usize| {
            let text = edited_line(&lines[index], &edits[index]);
            operand::code(&text).unwrap_or(text)
        };
        let prototype = code(header);
        let declared = names_of(&prototype);
        let stored: Vec<&str> = lines[header]
            .tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Param)
            .filter_map(|token| {
                let at = token.start as usize;
                lines[header].text.get(at..at + usize::from(token.len))
            })
            .collect();
        (header + 1..lines.len())
            .filter(|index| {
                !lines[*index].text.starts_with("//") && !self.unread_lines.contains(index)
            })
            .all(|index| {
                let body = code(index);
                let used = names_of(&body);
                stored
                    .iter()
                    .chain(&self.typed_params)
                    .copied()
                    .all(|name| {
                        let shown = self.display(name);
                        let was = stored.contains(&name);
                        // A register the stored header does not declare
                        // either is one the caller left.
                        !(was && shown != name && used.contains(name))
                            && (!used.contains(shown.as_str())
                                || declared.contains(shown.as_str())
                                || !was && shown == name
                                || stated && shown == name && self.only_guessed(lines, name))
                    })
            })
    }

    /// Where `line` names the function.
    fn named_on<'line>(
        &self,
        line: &'line SourceLine,
    ) -> Option<&'line crate::decompile::tokens::Token> {
        line.tokens.iter().find(|token| {
            token.kind == TokenKind::Function
                && token.entity
                    == Some(EntityRef::Address {
                        address: self.entry,
                    })
        })
    }

    /// Whether `line` is the stored header.
    fn is_header(&self, line: &SourceLine) -> bool {
        !line.text.trim_start().starts_with("//")
            && (line.text.rfind(") {"))
                .is_some_and(|end| (self.named_on(line)).is_some_and(|at| at.start as usize <= end))
    }

    /// The prototype in place of the header line, when its parameter count
    /// agrees with the signature's.
    fn header(
        &mut self,
        line: &SourceLine,
        name: Option<&str>,
        sig: &Signature,
    ) -> Option<LineEdit> {
        let function = self.named_on(line)?;
        let params = line
            .tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Param)
            .count();
        let end = line.text.rfind(") {").map(|at| at + 1)?;
        if line.text.trim_start().starts_with("//") || (function.start as usize) > end {
            return None;
        }
        // The stored header lists a hidden result pointer as one of its
        // parameters: the counts agreeing would pair the wrong ones.
        if self.hidden_return(sig) != Ok(None) {
            return None;
        }
        let stored: Vec<&str> = line
            .tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Param)
            .filter_map(|token| {
                let at = token.start as usize;
                line.text.get(at..at + usize::from(token.len))
            })
            .collect();
        let dropped = self.dropped(&stored, sig);
        if params != sig.params.len()
            && !(params == 0 && sig.params.is_empty())
            && dropped.is_none()
        {
            return None;
        }
        self.dropped_params = dropped.unwrap_or_default();
        let original = line
            .text
            .get(function.start as usize..function.start as usize + usize::from(function.len))?;
        let shown = self
            .set
            .function_name(self.entry)
            .or(name)
            .map(|name| store::in_text::shown(self.set, name))
            .unwrap_or_else(|| original.to_owned());
        // Parameter names as the body shows them.
        let mut shown_sig = sig.clone();
        let registers = store::argument_registers(&self.abi);
        for (index, (param, _)) in shown_sig.params.iter_mut().enumerate() {
            if let Some(register) = registers.get(index)
                && self
                    .vars
                    .get(*register)
                    .is_some_and(|var| var.name.as_deref() == Some(param.as_str()))
            {
                *param = self.display(register);
            }
        }
        for (register, index) in self.parameter_registers(sig) {
            if let Some(name) = self.parameter_names.get(register) {
                shown_sig.params[index].0.clone_from(name);
            }
        }
        for (_, ty) in &sig.params {
            self.note_type(ty);
        }
        // Text that returns nothing is not said to return the address of
        // the result.
        if shown_sig
            .params
            .iter()
            .any(|(param, _)| param == "__return_storage_ptr")
            && returns_nothing(line)
        {
            shown_sig.ret = Some(Ty::Void);
        }
        // Every name in the prototype is printed as code.
        let shown_sig = safe_signature(&shown_sig);
        let start = line.text.len() - line.text.trim_start().len();
        self.stored_params.extend(stored_parameters(line));
        // A `float` or `double` parameter the stored header does not
        // declare: the text reads its register as the caller left it, all
        // 128 bits.
        let undeclared: Vec<&'static str> = self
            .typed_params
            .iter()
            .copied()
            .filter(|register| {
                register.starts_with("xmm")
                    && !self.stored_params.contains_key(*register)
                    && self.vars.get(*register).is_some_and(|var| {
                        matches!(
                            self.strip(&var.ty),
                            Ty::Base {
                                encoding: Encoding::Float,
                                size: 4 | 8,
                                ..
                            }
                        )
                    })
            })
            .collect();
        for register in undeclared {
            self.caller_left_floats.insert(register.to_owned(), false);
            self.stored_params
                .insert(register.to_owned(), "uint128_t".to_owned());
        }
        Some(LineEdit {
            start,
            end,
            text: c::render_signature(&shown, &shown_sig),
            kind: "signature",
            was: line.text[start..end].to_owned(),
        })
    }

    fn line(&mut self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let text = line.text.as_str();
        self.source = line.source.as_ref().map(|source| source.address);
        self.beyond_prototype.borrow_mut().clear();
        self.float_reads.borrow_mut().clear();
        self.places.borrow_mut().clear();
        self.enum_arguments.borrow_mut().clear();
        let mut tokens: Vec<_> = line.tokens.iter().collect();
        tokens.sort_by_key(|token| token.start);
        let mut covered = 0usize;
        let mut arguments = Vec::new();
        // The `float` or `double` parameters passed on whole as an argument
        // of the same type, by their place in the text.
        let mut forwarded = HashSet::new();
        // What callees' prototypes change of their calls' arguments, and
        // the arguments of the line no parameter takes.
        let mut prototyped: Vec<LineEdit> = Vec::new();
        let mut removed: Vec<(usize, usize)> = Vec::new();
        // The parts of arguments a parameter's type leaves out or respells.
        let mut cut: Vec<LineEdit> = Vec::new();
        // The callee stands before its arguments, a member of any kind.
        let members = self.member_calls(line);
        for call in &members {
            self.bool_arguments(text, call.end, &call.signature, &mut arguments, &mut cut);
            self.string_arguments(text, call.end, &call.signature, &mut prototyped);
            self.number_arguments(text, call.end, &call.signature, &mut prototyped);
            self.float_arguments(
                text,
                call.end,
                &call.signature,
                &mut forwarded,
                &mut prototyped,
            );
            // An argument no parameter takes stays: what is called is not
            // known.
            self.prototyped_call(
                text,
                call.end,
                None,
                &call.signature,
                &mut prototyped,
                &mut Vec::new(),
            );
        }
        for (index, token) in tokens.iter().enumerate() {
            let start = token.start as usize;
            if start < covered {
                continue;
            }
            let Some(original) = text.get(start..start + usize::from(token.len)) else {
                continue;
            };
            // A field of an inferred structure through a typed pointer.
            if matches!(token.kind, TokenKind::Param | TokenKind::Local)
                && let Some(edit) = self.inferred_field(text, &tokens, index)
                && edits.last().is_none_or(|last| last.end <= edit.start)
            {
                covered = edit.end;
                edits.push(edit);
                continue;
            }
            if let (TokenKind::Global, Some(EntityRef::Address { address })) =
                (token.kind, token.entity)
                && !self.retyped.contains_key(original)
                && let Some(edit) = {
                    // `(uint64_t)&g_5000` is one token.
                    let cast = match original.starts_with('(') {
                        true => original.find(')').map_or(0, |close| close + 1),
                        false => 0,
                    };
                    let (at, name) = (start + cast, &original[cast..]);
                    self.function_value(name, at, address)
                        .or_else(|| self.global_address(text, name, at, address))
                        .or_else(|| self.global_element(text, name, at, address))
                }
            {
                covered = edit.end;
                edits.push(edit);
                continue;
            }
            // A frame slot or a global the inferred-types layer names.
            if matches!(token.kind, TokenKind::Local | TokenKind::Global)
                && let Some(edit) = self.named_place(text, original, start, token.kind)
            {
                covered = edit.end;
                edits.push(edit);
                continue;
            }
            // A parameter, a variable, or a global declared with its type.
            let own = matches!(token.kind, TokenKind::Param | TokenKind::Local)
                || token.kind == TokenKind::Global && self.retyped.contains_key(original);
            // An access through a typed variable in another form the
            // printer writes (`p[k]`, `*p`, `*(T*)(p + k /* N bytes */)`).
            if own
                && self.vars.contains_key(original)
                && let Some(edit) = self.access(text, start, original)
                && edits.last().is_none_or(|last| last.end <= edit.start)
            {
                covered = edit.end;
                edits.push(edit);
                continue;
            }
            if own
                && self.vars.contains_key(original)
                && let Some(edit) = self.member_address(text, start, original)
                && edits.last().is_none_or(|last| last.end <= edit.start)
            {
                covered = edit.end;
                edits.push(edit);
                continue;
            }
            if token.kind == TokenKind::Operator && original.starts_with("*(") {
                // Nothing typed: no access can be rewritten.
                if self.vars.is_empty() && self.slots.is_empty() && self.globals.is_empty() {
                    continue;
                }
                if let Some((end, node)) = Parser::new(text, start, self.abi.pointer_size).deref(0)
                    && let Some(value) = {
                        let read =
                            access_spelling(text, start).and_then(|spelled| self.read_of(spelled));
                        self.reading(text, (start, end), read, |context| context.eval(&node, 0))
                    }
                    .or_else(|| {
                        self.float_read(start, end, node);
                        None
                    })
                    && value.rewritten
                    && let Some(ty) = value.ty.clone()
                    && let Some(spelled) = access_spelling(text, start)
                    && let Some(read) = self.read_of(spelled)
                    && let Some(shown) =
                        self.exact(text, start, end, value.text, &ty, read, spelled)
                {
                    edits.push(LineEdit {
                        start,
                        end,
                        text: shown,
                        kind: value.kind,
                        was: text[start..end].to_owned(),
                    });
                    covered = end;
                }
                continue;
            }
            if matches!(token.kind, TokenKind::Param | TokenKind::Global)
                && forwarded.contains(&start)
            {
                if token.kind == TokenKind::Global
                    && edits.last().is_some_and(|last| last.end > start)
                {
                    self.caller_left_floats.insert(original.to_owned(), true);
                    continue;
                }
                let end = start + original.len();
                covered = end;
                edits.push(LineEdit {
                    start,
                    end,
                    text: self.display(original),
                    kind: "parameter",
                    was: original.to_owned(),
                });
                continue;
            }
            // A `float` or `double` parameter the stored header does not
            // declare, once the header shows the prototype: by its name
            // where the code reads the scalar alone.
            if token.kind == TokenKind::Global && self.caller_left_floats.contains_key(original) {
                let shown = self.display(original);
                let edit = self
                    .float_use(text, start, original, &shown)
                    .filter(|edit| edits.last().is_none_or(|last| last.end <= edit.start));
                match edit {
                    Some(edit) if edit.kind == "parameter" => {
                        covered = edit.end;
                        edits.push(edit);
                    }
                    _ => {
                        self.caller_left_floats.insert(original.to_owned(), true);
                    }
                }
                continue;
            }
            match (token.kind, token.entity) {
                // Only a typed variable gets a name here.
                _ if own && self.vars.contains_key(original) => {
                    let shown = self.display(original);
                    // A pointer the text declares as a number narrower than
                    // an address stands for those bits alone, wherever it
                    // is read.
                    if let Some(edit) = self.part_use(text, start, original, &shown) {
                        edits.push(edit);
                        continue;
                    }
                    // A pointer the text computes with (`p + k`, `p[k]`,
                    // `*p`, `p++`): the type it is shown with would step
                    // by its own element, so it is cast back to the type
                    // the text declares it with (an integer, or a pointer
                    // of the element it steps by), parenthesised; as the
                    // target of an update, through its address.
                    if let Some(edit) = self.pointer_use(text, start, original, &shown) {
                        edits.push(edit);
                        continue;
                    }
                    // An integer the prototype declares with another
                    // signedness or width than the text computes with is
                    // converted where the value it holds would differ.
                    // A `float` or `double` the text reads as the bits of
                    // its register (`uint128_t xmm0`) is shown as its bits.
                    if let Some(edit) = self.float_use(text, start, original, &shown)
                        && edits.last().is_none_or(|last| last.end <= edit.start)
                    {
                        covered = edit.end;
                        edits.push(edit);
                        continue;
                    }
                    let same = token.reads_low_register()
                        && !text[..start].ends_with(')')
                        && self.keeps_low_word(original);
                    if !same && let Some(edit) = self.integer_use(text, start, original, &shown) {
                        edits.push(edit);
                        continue;
                    }
                    if shown != original
                        && self
                            .vars
                            .get(original)
                            .is_some_and(|var| var.name.is_some())
                        && self
                            .set
                            .get(
                                annotations::VARIABLE_NAME,
                                &annotations::variable_key(self.entry, original),
                            )
                            .is_none()
                    {
                        edits.push(LineEdit {
                            start,
                            end: start + original.len(),
                            text: shown,
                            kind: "parameter",
                            was: original.to_owned(),
                        });
                    }
                }
                (TokenKind::Function | TokenKind::Import, Some(EntityRef::Address { address })) => {
                    if let Some((_, copy)) = self.typed_name(address)
                        && let Some(name) = self.function_label(address)
                        && name != original
                        // The copy's own symbol says more.
                        && (!copy || original.starts_with("sub_"))
                    {
                        edits.push(LineEdit {
                            start,
                            end: start + original.len(),
                            text: name,
                            kind: "function_name",
                            was: original.to_owned(),
                        });
                    }
                    // The function's own header names it too: not a call.
                    let header = address == self.entry
                        && !text[..start].contains(['(', '='])
                        && text.trim_end().ends_with('{');
                    let callee = if flow::Stated::signature(self, address).is_some() {
                        Some(address)
                    } else {
                        self.bound_callees.get(&address).copied()
                    };
                    let signature = callee.and_then(|callee| flow::Stated::signature(self, callee));
                    if !header && let Some(signature) = signature {
                        arguments.extend(self.pointer_result(
                            text,
                            (start, start + original.len()),
                            &signature,
                        ));
                        self.bool_arguments(
                            text,
                            start + original.len(),
                            &signature,
                            &mut arguments,
                            &mut cut,
                        );
                        self.float_arguments(
                            text,
                            start + original.len(),
                            &signature,
                            &mut forwarded,
                            &mut prototyped,
                        );
                        if callee.is_some_and(|callee| !self.folded(callee)) {
                            self.string_arguments(
                                text,
                                start + original.len(),
                                &signature,
                                &mut prototyped,
                            );
                            self.number_arguments(
                                text,
                                start + original.len(),
                                &signature,
                                &mut prototyped,
                            );
                        }
                        if let Some(callee) = callee {
                            let routine = self.assembly_prototype(callee);
                            let kept = removed.len();
                            self.call_prototype(
                                text,
                                start + original.len(),
                                (callee, line),
                                routine.as_ref().unwrap_or(&signature),
                                &mut prototyped,
                                &mut removed,
                            );
                            let after = start + original.len();
                            if removed.len() == kept
                                && !self.beyond_prototype.borrow().keys().any(|at| *at >= after)
                            {
                                removed.extend(self.surplus_mark(text, after, callee));
                            }
                        }
                    } else if !header {
                        self.constructor_enumerators(
                            text,
                            start + original.len(),
                            address,
                            &mut prototyped,
                        );
                    }
                }
                _ => {}
            }
        }
        self.insert_conversions(arguments, edits);
        // An argument no parameter takes goes with every edit inside it.
        // An edit inside a removed range goes with it; an insertion at
        // either end of the range belongs to the text kept beside it (the
        // `)` closing a cast of the last kept argument).
        let inside = |from: usize, to: usize, edit: &LineEdit| {
            from <= edit.start
                && edit.end <= to
                && !(edit.start == edit.end && (edit.start == from || edit.end == to))
        };
        for &(from, to) in &removed {
            edits.retain(|edit| !inside(from, to, edit));
            prototyped.retain(|edit| !inside(from, to, edit));
        }
        // Each change stays clear of every other edit.
        prototyped.retain(|change: &LineEdit| {
            !edits.iter().any(|edit| {
                if change.start == change.end {
                    edit.start < change.start && change.start < edit.end
                } else {
                    edit.start < change.end && change.start < edit.end
                }
            })
        });
        for &(from, to) in &removed {
            if edits.iter().any(|edit| {
                edit.start < from && from < edit.end || edit.start < to && to < edit.end
            }) {
                continue;
            }
            let beyond = self.beyond_prototype.borrow_mut().remove(&from);
            self.extra_arguments_dropped |= beyond.is_none();
            prototyped.push(LineEdit {
                start: from,
                end: to,
                was: text[from..to].to_owned(),
                text: beyond.unwrap_or_default(),
                kind: "argument",
            });
        }
        if !prototyped.is_empty() {
            edits.extend(prototyped);
            edits.sort_by_key(|edit| (edit.start, edit.end));
        }
        self.result_places(line, edits);
        self.computed_places(text, edits);
        self.virtual_calls(line, edits);
        self.show_members(text, &members, edits);
        self.member_calls = members;
        for change in cut {
            own::replace(
                edits,
                text,
                change.start,
                change.end,
                change.text,
                change.kind,
            );
        }
        self.settle_sums(text, edits);
        self.fitting_members(line, edits);
    }

    /// Adds the `insertions` that convert arguments ([`Self::bool_arguments`])
    /// to `edits`, each outside every other edit.
    fn insert_conversions(&self, mut insertions: Vec<LineEdit>, edits: &mut Vec<LineEdit>) {
        insertions.retain(|insertion: &LineEdit| {
            !edits
                .iter()
                .any(|edit| edit.start < insertion.start && insertion.start < edit.end)
        });
        // The byte a parameter of a byte holds, passed as that byte
        // (`f((uint8_t)rcx)`): nothing of the register above it is read.
        for insertion in insertions
            .iter()
            .filter(|edit| edit.text.ends_with("(uint8_t)"))
        {
            if let Some(edit) = edits
                .iter_mut()
                .find(|edit| edit.start == insertion.start && edit.kind == "register")
                && edit.text == edit.was
                && let Some(var) = self.vars.get(&edit.was)
                && self.size_of(&var.ty) == Some(1)
            {
                edit.text = self.display(&edit.was);
                edit.kind = "parameter";
            }
        }
        if !insertions.is_empty() {
            edits.extend(insertions);
            edits.sort_by_key(|edit| (edit.start, edit.end));
        }
    }

    /// Whether C converts a number to `ty` with `!= 0`: a `bool`, or an enum
    /// whose underlying type is one.
    fn truth_type(&self, ty: &Ty) -> bool {
        match self.strip(ty) {
            Ty::Base { encoding, .. } => encoding == Encoding::Bool,
            Ty::Named {
                kind: DefKind::Enum,
                name,
            } => (self.resolvers.lookup(DefKind::Enum, &name))
                .and_then(|def| def.target)
                .is_some_and(|target| {
                    matches!(
                        self.strip(&target),
                        Ty::Base {
                            encoding: Encoding::Bool,
                            ..
                        }
                    )
                }),
            _ => false,
        }
    }

    /// The conversion of a number to `ty`, where that is an enum.
    fn enum_cast(&self, ty: &Ty) -> String {
        match self.strip(ty) {
            Ty::Named { .. } => format!("({})", c::render(ty, "")),
            _ => String::new(),
        }
    }

    /// The insertions that pass a call's argument to a `bool` parameter of
    /// the callee's prototype as the byte the callee reads (x86-64: the low
    /// byte of the register), `f((uint8_t)rcx)`: C converts the argument
    /// with `!= 0`, which differs wherever the bytes above are not zero.
    /// `after` is the end of the callee's name in `text`. An argument is
    /// matched to its parameter by the convention's places, also where the
    /// text's inferred argument list is longer or shorter than the
    /// prototype: Microsoft x64 by position (a float takes its position's
    /// slot); System V by counting the integer parameters, whose arguments
    /// the text lists before the floating-point ones.
    fn bool_arguments(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        out: &mut Vec<LineEdit>,
        cut: &mut Vec<LineEdit>,
    ) {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return;
        }
        let positional = self.abi.name == "win64";
        // The argument (by its index in the text) of each bool parameter.
        let mut bools = Vec::new();
        let mut integers = 0usize;
        for (index, (_, ty)) in signature.params.iter().enumerate() {
            let stripped = self.strip(ty);
            let boolean = matches!(
                stripped,
                Ty::Base {
                    encoding: Encoding::Bool,
                    ..
                }
            );
            if positional {
                if boolean {
                    bools.push(index);
                }
            } else if integer_class(ty, &self.abi, &self.resolvers, 0) {
                if boolean {
                    bools.push(integers);
                }
                integers += 1;
            } else if !matches!(
                stripped,
                Ty::Base {
                    encoding: Encoding::Float,
                    ..
                }
            ) {
                // An aggregate's places are its classification's.
                break;
            }
        }
        if bools.is_empty() {
            return;
        }
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        // System V: the integer arguments come first; one after a
        // floating-point argument is no integer parameter's.
        let floats =
            |(from, to): &(usize, usize)| calls::in_number_register(text[*from..*to].trim_start());
        let integer_arguments = if positional {
            spans.len()
        } else {
            spans.iter().position(floats).unwrap_or(spans.len())
        };
        for index in bools {
            if index >= integer_arguments {
                continue;
            }
            let Some(&(from, to)) = spans.get(index) else {
                continue;
            };
            if floats(&(from, to)) {
                continue;
            }
            let argument = text[from..to].trim();
            // `?` is the mark of a list that may go on, not a value.
            if matches!(argument, "" | "?")
                || ["(uint8_t)", "(int8_t)", "(bool)", "(_Bool)"]
                    .iter()
                    .any(|cast| argument.starts_with(cast))
            {
                continue;
            }
            let start = from + (text[from..to].len() - text[from..to].trim_start().len());
            let end = start + argument.len();
            self.bool_argument(text, (start, end), None, out, cut);
        }
    }
}

/// An enum a value of the text has: what its constants print as.
struct EnumValues {
    ty: Ty,
    /// The type as C spells it (`enum mode`).
    spelled: String,
    size: u64,
    /// In declaration order.
    enumerators: Vec<(String, i64)>,
    /// The callee whose result has the enum, where its prototype says so
    /// rather than the function itself.
    from: Option<u64>,
}

impl EnumValues {
    /// What the literal `value` prints as where the value it is compared
    /// with or converted to has `width` bytes (None: not known): the
    /// enumerator whose value it is, or the literal cast to the enum (a
    /// value no enumerator has, flag combinations included). None where
    /// either would change the value: an enumerator equal only modulo a
    /// width below `int`'s, to which C promotes it, or a cast to an enum
    /// too narrow for the value.
    fn name(&self, value: u64, width: Option<u64>) -> Option<String> {
        let matches = |enumerator: i64| {
            enumerator >= 0 && enumerator as u64 == value
                || width.is_some_and(|width| {
                    (4..=8).contains(&width) && {
                        let bits = width * 8;
                        let mask = if bits == 64 {
                            u64::MAX
                        } else {
                            (1u64 << bits) - 1
                        };
                        value <= mask && enumerator as u64 & mask == value
                    }
                })
        };
        if let Some((name, _)) = self
            .enumerators
            .iter()
            .find(|(_, enumerator)| matches(*enumerator))
        {
            return Some(crate::ident::display(name).into_owned());
        }
        if let Some(names) = self.flags(value) {
            return Some(format!("({names})"));
        }
        let fits = self.size.clamp(1, 8) * 8 - 1;
        (value < 1u64 << fits.min(31)).then(|| format!("({}){value}", self.spelled))
    }
}

/// The enum a switch selects on and the bytes it reads of the value.
type Selector = (EnumValues, Option<u64>);

/// Whether `argument`, the last of a call's list, says that the callee may
/// take more than the list shows.
fn more(argument: &str) -> bool {
    // `? /* stack argument not shown */`
    argument.trim().strip_prefix('?').is_some_and(|rest| {
        rest.is_empty() || rest.starts_with(" /*") && rest.ends_with(" not shown */")
    })
}

/// Whether `argument` is the address of a member of what a variable points
/// to, `&v1->field_50`, which takes no load.
fn member_address(argument: &str) -> bool {
    argument
        .strip_prefix('&')
        .and_then(|place| place.split_once("->"))
        .is_some_and(|(name, path)| {
            is_identifier(name) && !name.starts_with("g_") && path.split('.').all(is_identifier)
        })
}

/// Whether an argument's text computes its value without a load, a call
/// or an assignment: variables, literals, casts and operators only (no
/// dereference, member, index, call, global, increment or `=`). A global by
/// the name of its symbol looks like a variable here:
/// [`Context::reads_nothing`].
fn pure_argument(argument: &str) -> bool {
    // Notes on the argument (`/*?*/ `, `/*r9*/ `) say nothing it does.
    let mut text = String::new();
    let mut rest = argument;
    while let Some(open) = rest.find("/*") {
        text.push_str(&rest[..open]);
        match rest[open..].find("*/") {
            Some(close) => rest = &rest[open + close + 2..],
            None => return false,
        }
    }
    text.push_str(rest);
    let text = text.trim();
    if text.is_empty() || text == "?" {
        return false;
    }
    let bytes = text.as_bytes();
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut previous: Option<u8> = None;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        if word(byte) {
            let start = at;
            while at < bytes.len() && word(bytes[at]) {
                at += 1;
            }
            let ident = &text[start..at];
            // A global is read from memory.
            if ident.starts_with("g_") {
                return false;
            }
            let next = text[at..].trim_start();
            if next.starts_with('(') && !bytes[start].is_ascii_digit() {
                return false;
            }
            previous = Some(b'a');
            continue;
        }
        match byte {
            b' ' => {}
            b'[' | b'.' | b'{' | b'}' | b';' | b'"' | b'\'' => return false,
            b'-' if bytes.get(at + 1) == Some(&b'>') => return false,
            b'+' | b'-' if bytes.get(at + 1) == Some(&byte) => return false,
            b'=' => {
                let before = previous.unwrap_or(b' ');
                let compares =
                    bytes.get(at + 1) == Some(&b'=') || matches!(before, b'=' | b'!' | b'<' | b'>');
                if !compares {
                    return false;
                }
            }
            // `v1 * 3` multiplies and `(uint32_t*)v1` converts; anywhere
            // else a `*` loads, also after a conversion: `(uint32_t)*v1`.
            b'*' if !matches!(previous, Some(b'a' | b')'))
                || !matches!(bytes.get(at + 1), Some(b' ' | b')')) =>
            {
                return false;
            }
            _ => {}
        }
        if byte != b' ' {
            previous = Some(byte);
        }
        at += 1;
    }
    true
}

impl Context<'_> {
    /// Whether `value`, a part of the stored text, is computed without a load,
    /// a call or an assignment: [`pure_argument`], and it reads no global by
    /// the name of a symbol. The address of one (`&table`) is no load.
    fn reads_nothing(&self, value: &str) -> bool {
        pure_argument(value) && !names_read(value, |name| self.globals_shown.contains(name))
    }
}

/// Whether `value` names one of `globals` other than for its address.
fn names_read(value: &str, globals: impl Fn(&str) -> bool) -> bool {
    let word = |b: char| b.is_ascii_alphanumeric() || b == '_';
    let mut at = 0;
    value.split(|b| !word(b)).any(|name| {
        let before = &value[..at];
        at += name.len() + 1;
        globals(name) && (!before.ends_with('&') || before.ends_with("&&"))
    })
}

/// The integer literals `code` returns as the whole value: `return 3;`,
/// through integer casts (`return (uint64_t)(uint32_t)7;`), or as either
/// operand of a conditional that is the whole value
/// (`return (uint32_t)(c ? 7 : 9);`), with the bytes of the narrowest
/// cast on the way (None: none).
fn returned_literals(code: &str) -> Vec<(usize, usize, Option<u64>)> {
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let mut search = 0;
    while let Some(found) = code[search..].find("return ") {
        let keyword = search + found;
        search = keyword + "return ".len();
        if keyword > 0 && word(bytes[keyword - 1]) {
            continue;
        }
        let Some(semi) = code[search..].find(';').map(|at| search + at) else {
            break;
        };
        let mut at = search + code[search..].len() - code[search..].trim_start().len();
        let mut width: Option<u64> = None;
        // Integer casts.
        while let Some(close) = code[at..semi]
            .strip_prefix('(')
            .and_then(|rest| rest.find(')'))
        {
            let spelled = &code[at + 1..at + 1 + close];
            let Some(size) = cast_size(spelled).filter(|_| spelled.contains("int")) else {
                break;
            };
            width = Some(width.map_or(size, |width: u64| width.min(size)));
            at += close + 2;
        }
        let (mut from, mut to) = (at, semi);
        // Parentheses around the whole value.
        if bytes.get(from) == Some(&b'(') && bytes.get(to - 1) == Some(&b')') {
            let mut depth = 0usize;
            let mut whole = true;
            for (index, &byte) in bytes[from..to].iter().enumerate() {
                match byte {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 && from + index + 1 != to {
                            whole = false;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if whole {
                from += 1;
                to -= 1;
            }
        }
        let trimmed = |from: usize, to: usize| {
            let text = &code[from..to];
            let lead = text.len() - text.trim_start().len();
            (from + lead, from + text.trim_end().len())
        };
        let mut operands = Vec::new();
        // A conditional: one `?` and one `:` outside parentheses.
        let mut depth = 0usize;
        let mut question = None;
        let mut colon = None;
        let mut nested = false;
        for (index, &byte) in bytes[from..to].iter().enumerate() {
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth = depth.saturating_sub(1),
                b'?' if depth == 0 => {
                    nested |= question.is_some();
                    question = Some(from + index);
                }
                b':' if depth == 0 => {
                    nested |= colon.is_some();
                    colon = Some(from + index);
                }
                _ => {}
            }
        }
        match (question, colon) {
            (None, None) => operands.push(trimmed(from, to)),
            (Some(question), Some(colon)) if !nested && question < colon => {
                operands.push(trimmed(question + 1, colon));
                operands.push(trimmed(colon + 1, to));
            }
            _ => {}
        }
        for (start, end) in operands {
            if start < end && literal_value(&code[start..end]).is_some() {
                out.push((start, end, width));
            }
        }
        search = semi;
    }
    out
}

/// The bits of the `float` constant `text` is: `0.5f`, `-1e+10f`.
fn literal_bits(text: &str) -> Option<u64> {
    let digits = text.strip_suffix('f')?;
    let first = digits.strip_prefix('-').unwrap_or(digits);
    if !first.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let value: f32 = digits.parse().ok()?;
    value.is_finite().then_some(value.to_bits().into())
}

/// `value` as the text writes a constant.
fn c_literal(value: u64) -> String {
    if value < 10 {
        value.to_string()
    } else {
        format!("{value:#x}")
    }
}

/// The value of an integer literal as the text prints it (`7`, `0x1f`).
fn literal_value(text: &str) -> Option<u64> {
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None if text.bytes().all(|b| b.is_ascii_digit()) => text.parse().ok(),
        None => None,
    }
}

/// Bytes of an integer cast the text spells (`(uint32_t)`) right before
/// `at`, and where it starts.
fn cast_before(text: &str, at: usize) -> Option<(u64, usize)> {
    let before = text[..at].strip_suffix(')')?;
    let open = before.rfind('(')?;
    let spelled = &before[open + 1..];
    let size = match spelled {
        "uint8_t" | "int8_t" => 1,
        "uint16_t" | "int16_t" => 2,
        "uint32_t" | "int32_t" => 4,
        "uint64_t" | "int64_t" => 8,
        _ => return None,
    };
    Some((size, open))
}

impl Context<'_> {
    /// The enum `ty` is, with its constants.
    fn enum_of_type(&self, ty: &Ty) -> Option<EnumValues> {
        let stripped = self.strip(ty);
        let Ty::Named {
            kind: DefKind::Enum,
            name,
        } = &stripped
        else {
            return None;
        };
        let def = self.resolvers.lookup(DefKind::Enum, name)?;
        if def.enumerators.is_empty() {
            return None;
        }
        Some(EnumValues {
            spelled: c::render(&stripped, ""),
            ty: stripped.clone(),
            size: self.size_of(&stripped)?,
            enumerators: def.enumerators,
            from: None,
        })
    }

    /// The enum of the value `ident` names, where the function states its
    /// type (its signature or its debug information, not a type carried
    /// from elsewhere), and the bytes the text reads of it (None: not
    /// known).
    fn enum_of(&self, ident: &str) -> Option<(EnumValues, Option<u64>)> {
        if let Some(ty) = self.stated.get(ident) {
            let values = self.enum_of_type(ty)?;
            let width = self
                .stored_params
                .get(ident)
                .and_then(|spelled| cast_size(spelled));
            return Some((values, width));
        }
        if let Some(own::Retyped {
            ty,
            own: own::Own::Enum(spelled),
        }) = self.retyped.get(ident)
        {
            return Some((self.enum_of_type(ty)?, cast_size(spelled)));
        }
        // The one value of a variable is a call's result: the enum the
        // callee's prototype returns, where the text declares the
        // variable no wider (every use reads within the result).
        let values = self.result_enum(*self.result_vars.get(ident)?)?;
        let width = *self.integer_widths.get(ident)?;
        (width <= values.size).then_some((values, Some(width)))
    }

    /// The enum the prototype of the function called at `called` returns.
    fn result_enum(&self, called: u64) -> Option<EnumValues> {
        let callee = if flow::Stated::signature(self, called).is_some() {
            called
        } else {
            *self.bound_callees.get(&called)?
        };
        let signature = flow::Stated::signature(self, callee)?;
        let folded = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(callee))
            .is_some_and(|entry| store::unpack(&entry.value)["folded_return_differs"] == true);
        if folded || self.hidden_return(&signature) != Ok(None) {
            return None;
        }
        Some(EnumValues {
            from: Some(callee),
            ..self.enum_of_type(signature.ret.as_ref()?)?
        })
    }

    /// The enum of the value `x` a switch selects on by `selector`,
    /// `start..end` of line `index`, as `x - 2` or as a variable whose one
    /// value that is, with what added to a label is the constant: a compiler
    /// counts the rows of its table from the lowest case. The readable view
    /// shows the switch on `x` (`crate::decompile::switch_text`).
    fn moved_enum(
        &self,
        lines: &[SourceLine],
        places: &[Vec<own::Place>],
        index: usize,
        (start, end): (usize, usize),
    ) -> Option<(EnumValues, u64)> {
        if !self.neighbours.is_some_and(|world| world.readable()) {
            return None;
        }
        let selector = lines[index].text.get(start..end)?;
        let (index, start, end) = if is_identifier(selector) {
            // At most as wide as the enum.
            if self.integer_widths.get(selector) != Some(&4) {
                return None;
            }
            let given = format!("{selector} = ");
            let mut found = lines.iter().enumerate().filter_map(|(index, line)| {
                let at = line.text.find(&given)?;
                let whole = at == 0 || line.text[..at].ends_with(' ');
                whole.then_some((index, at + given.len(), line.text.rfind(';')?))
            });
            let one = found.next()?;
            if found.next().is_some() || one.2 < one.1 {
                return None;
            }
            one
        } else {
            (index, start, end)
        };
        let line = &lines[index];
        let (length, operator, constant) =
            crate::decompile::switch_text::split_sum(&line.text[start..end])?;
        if operator != b'-' {
            return None;
        }
        let end = start + length;
        if let Some((values, width, at)) = self.enum_operand(line, &places[index], end)
            && at == start
            && values.size == 4
            && width.is_none_or(|width| width == 4)
        {
            return Some((values, constant));
        }
        // The result of a call.
        let token = line.tokens.iter().find(|token| {
            let at = token.start as usize;
            matches!(token.entity, Some(EntityRef::Address { .. }))
                && (at == start || cast_before(&line.text, at) == Some((4, start)))
                && argument_list(&line.text, at + usize::from(token.len))
                    .is_some_and(|(_, close)| close + 1 == end)
        })?;
        let Some(EntityRef::Address { address }) = token.entity else {
            return None;
        };
        let values = self.result_enum(address)?;
        (values.size == 4).then_some((values, constant))
    }

    /// The enum of the operand that ends at `end` of `text` (`dir`,
    /// `(uint32_t)dir`), the bytes compared, and where it starts; None
    /// unless it is all of one side of the comparison or the selector.
    fn enum_operand(
        &self,
        line: &SourceLine,
        places: &[own::Place],
        end: usize,
    ) -> Option<(EnumValues, Option<u64>, usize)> {
        // A place of the enum: `p->mode`, `(uint32_t)p->mode`.
        if let Some(place) = places.iter().find(|place| {
            place.end == end
                && matches!(place.read, Read::Integer { .. })
                && !is_identifier(line.text.get(place.start..place.end).unwrap_or(""))
        }) {
            let values = self
                .enum_of_type(&place.ty)
                .filter(|values| values.size == place.bytes)?;
            return Some(match cast_before(&line.text, place.start) {
                Some((size, open)) => (values, Some(size), open),
                None => (values, Some(place.bytes), place.start),
            });
        }
        let token = line.tokens.iter().find(|token| {
            matches!(token.kind, TokenKind::Param | TokenKind::Local)
                && token.start as usize + usize::from(token.len) == end
        })?;
        let start = token.start as usize;
        let ident = line.text.get(start..end)?;
        let (values, width) = self.enum_of(ident)?;
        Some(match cast_before(&line.text, start) {
            Some((size, open)) => (values, Some(size), open),
            None => (values, width, start),
        })
    }

    /// Edits naming the enum constants of `lines` (see [`EnumValues`]):
    /// the case labels of a switch on a value of a stated enum, the
    /// constant a `==` or `!=` compares one with, and a constant the
    /// function returns where its header shows that it returns `returned`.
    fn enumerators(
        &self,
        lines: &[SourceLine],
        places: &[Vec<own::Place>],
        edits: &mut [Vec<LineEdit>],
        returned: Option<&EnumValues>,
    ) {
        // Open switches on an enum: the selector and the brace depth of
        // their case labels.
        let mut switches: Vec<(Option<Selector>, usize)> = Vec::new();
        // The enum of a switch the readable view shows on another value.
        let mut moved: Vec<Option<(EnumValues, u64)>> = Vec::new();
        let mut depth = 0usize;
        let taken = self.taken_names(lines);
        for (index, line) in lines.iter().enumerate() {
            let text = line.text.as_str();
            let code = text.find("//").map_or(text, |at| &text[..at]);
            let trimmed = code.trim();
            let mut found: Vec<(usize, usize, String)> = Vec::new();
            let mut notes: Vec<(usize, String)> = Vec::new();
            // The integer literals of the line's code: digits that start a
            // word, outside its strings.
            let strings: Vec<(usize, usize)> = line
                .tokens
                .iter()
                .filter(|token| token.kind == TokenKind::String)
                .map(|token| {
                    let start = token.start as usize;
                    (start, start + usize::from(token.len))
                })
                .collect();
            // `return /*?*/ 3;`: the note stays in front of the name.
            let returned_spans = if returned.is_some() {
                returned_literals(operand::code(code).as_deref().unwrap_or(code))
            } else {
                Vec::new()
            };
            let stored = self.enum_stores(code, &places[index]);
            let bytes = code.as_bytes();
            let mut literals = Vec::new();
            let mut at = 0;
            while at < bytes.len() {
                let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
                if bytes[at].is_ascii_digit() && (at == 0 || !word(bytes[at - 1])) {
                    let start = at;
                    while at < bytes.len() && word(bytes[at]) {
                        at += 1;
                    }
                    if !strings
                        .iter()
                        .any(|&(from, to)| from <= start && start < to)
                    {
                        literals.push((start, at));
                    }
                } else {
                    at += 1;
                }
            }
            for (start, end) in literals {
                let Some(value) = text.get(start..end).and_then(literal_value) else {
                    continue;
                };
                let before = text[..start].trim_end();
                let after = text[end..].trim_start();
                let name = if trimmed.starts_with("case ") {
                    // A label: `case 3:`, `case 1 ... 4:`.
                    let label = before.ends_with("case") || before.ends_with("...");
                    let ends = after.starts_with(':') || after.starts_with("...");
                    match switches.last() {
                        Some((Some((values, width)), at_depth))
                            if label && ends && *at_depth == depth =>
                        {
                            values.name(value, *width).map(|name| (name, values.from))
                        }
                        Some((None, at_depth)) if label && ends && *at_depth == depth => {
                            if let Some(Some((values, by))) = moved.last()
                                && let Some(value) = value.checked_add(*by)
                                && let Some(name) = values
                                    .name(value, Some(4))
                                    .filter(|name| !name.starts_with('('))
                                && !taken.contains(&name)
                            {
                                if let Some(callee) = values.from {
                                    self.result_enums.borrow_mut().insert(callee);
                                    self.note_unseen_fold(callee);
                                }
                                let note = crate::decompile::switch_text::label_note(&name, value);
                                notes.push((end, note));
                            }
                            None
                        }
                        _ => None,
                    }
                } else if let Some(operator) = before
                    .strip_suffix("==")
                    .or_else(|| before.strip_suffix("!="))
                {
                    let operand_end = operator.trim_end().len();
                    let closes = [")", ";", ",", "&&", "||", "?"]
                        .iter()
                        .any(|next| after.starts_with(next));
                    self.enum_operand(line, &places[index], operand_end)
                        .filter(|(_, _, operand_start)| {
                            let left = text[..*operand_start].trim_end();
                            closes
                                && (["(", ",", "&&", "||", "=", "?", ":"]
                                    .iter()
                                    .any(|open| left.ends_with(open))
                                    || left.trim_start() == "return")
                                && !left.ends_with("==")
                                && !left.ends_with("!=")
                                && !left.ends_with("<=")
                                && !left.ends_with(">=")
                        })
                        .and_then(|(values, width, _)| {
                            values.name(value, width).map(|name| (name, values.from))
                        })
                } else if let Some(values) = returned
                    && let Some(&(_, _, width)) = returned_spans
                        .iter()
                        .find(|(from, to, _)| *from == start && *to == end)
                {
                    let width = width.map_or(values.size, |width| width.min(values.size));
                    values
                        .name(value, Some(width))
                        .map(|name| (name, values.from))
                } else if let Some((_, _, width, values)) = stored
                    .iter()
                    .find(|(from, to, _, _)| *from == start && *to == end)
                {
                    values.name(value, Some(*width)).map(|name| (name, None))
                } else {
                    self.flag_operand(line, &places[index], (start, end), value)
                        .map(|name| (name, None))
                };
                if let Some((name, from)) = name.filter(|(name, _)| !taken.contains(name)) {
                    if let Some(callee) = from {
                        self.result_enums.borrow_mut().insert(callee);
                        self.note_unseen_fold(callee);
                    }
                    found.push((start, end, name));
                }
            }
            for (start, end, name) in found {
                let line_edits = &mut edits[index];
                if line_edits
                    .iter()
                    .any(|edit| edit.start < end && start < edit.end)
                {
                    continue;
                }
                line_edits.push(LineEdit {
                    start,
                    end,
                    was: text[start..end].to_owned(),
                    text: name,
                    kind: "enumerator",
                });
                line_edits.sort_by_key(|edit| (edit.start, edit.end));
            }
            for (at, text) in notes {
                if (edits[index].iter()).any(|edit| edit.start < at && at < edit.end) {
                    continue;
                }
                edits[index].push(LineEdit {
                    start: at,
                    end: at,
                    was: String::new(),
                    text,
                    kind: "enumerator",
                });
                edits[index].sort_by_key(|edit| (edit.start, edit.end));
            }
            // A switch opens here: its labels are one level in.
            let opens = code.matches('{').count();
            let closes = code.matches('}').count();
            if let Some(selector) = trimmed
                .strip_prefix("switch (")
                .and_then(|rest| rest.strip_suffix(") {"))
            {
                let start = code.len() - code.trim_start().len() + "switch (".len();
                let end = start + selector.len();
                let operand = self
                    .enum_operand(line, &places[index], end)
                    .filter(|(_, _, operand_start)| *operand_start == start)
                    .map(|(values, width, _)| (values, width));
                moved.push(match operand {
                    None => self.moved_enum(lines, places, index, (start, end)),
                    Some(_) => None,
                });
                switches.push((operand, depth + 1));
            }
            depth = (depth + opens).saturating_sub(closes);
            while switches
                .last()
                .is_some_and(|(_, at_depth)| *at_depth > depth)
            {
                switches.pop();
                moved.pop();
            }
        }
    }
}

impl Context<'_> {
    /// Whether the function stands for several whose parameters differ.
    fn folded_differ(&self) -> bool {
        (self.set)
            .get(store::SIGNATURE, &annotations::address_key(self.entry))
            .is_some_and(|entry| {
                let value = store::unpack(&entry.value);
                value["folded_passing_differs"] == true || value["folded_params_differ"] == true
            })
    }

    /// Takes the mark of a guess off each `float` of the stored header `line`
    /// that `sig` declares one. For a header the prototype does not replace.
    fn stated_floats(&self, line: &SourceLine, sig: &Signature, edits: &mut Vec<LineEdit>) {
        if !own_header(line, self.entry) || self.folded_differ() {
            return;
        }
        let placed = self.parameter_registers(sig);
        for token in (line.tokens.iter()).filter(|token| token.kind == TokenKind::Param) {
            let start = token.start as usize;
            let end = start + usize::from(token.len);
            let mark = format!(" {}", crate::decompile::guesses::MARKER);
            if !line.text[end..].starts_with(&mark) {
                continue;
            }
            let float = (placed.iter())
                .find(|(register, _)| line.text.get(start..end) == Some(*register))
                .and_then(|&(_, index)| sig.params.get(index))
                .is_some_and(|(_, ty)| {
                    matches!(
                        self.strip(ty),
                        Ty::Base {
                            encoding: Encoding::Float,
                            size: 4,
                            ..
                        }
                    )
                });
            if float {
                let place = edits.partition_point(|other| other.end <= end);
                let edit = LineEdit {
                    start: end,
                    end: end + mark.len(),
                    text: String::new(),
                    kind: "parameter",
                    was: mark,
                };
                edits.insert(place, edit);
            }
        }
    }

    /// The parameters of the stored header `line` that stand for a position
    /// nothing in the body reads, in the integer register of that position,
    /// where `sig` passes a `float` or `double` there: Microsoft x64 passes
    /// it in the XMM register, so it is declared as the prototype has it.
    /// For a header the prototype does not replace.
    fn ignored_floats(&self, line: &SourceLine, sig: &Signature, edits: &mut Vec<LineEdit>) {
        if self.abi.name != "win64" || !own_header(line, self.entry) || self.folded_differ() {
            return;
        }
        let placed = self.parameter_registers(sig);
        let parameters = line
            .tokens
            .iter()
            .filter(|token| token.kind == TokenKind::Param);
        for (position, (token, integer)) in parameters
            .zip(store::argument_registers(&self.abi))
            .enumerate()
        {
            let start = token.start as usize;
            let end = start + usize::from(token.len);
            let number = format!("xmm{position}");
            if line.text.get(start..end) != Some(*integer)
                || self.forwarded_only.contains_key(*integer)
                || self.vars.contains_key(*integer)
                || self.caller_left_reads.contains(&number)
            {
                continue;
            }
            let Some((name, ty)) = placed
                .iter()
                .find(|(register, _)| *register == number)
                .and_then(|&(_, index)| sig.params.get(index))
            else {
                continue;
            };
            let Some(open) = line.text[..start].rfind(['(', ',']) else {
                continue;
            };
            let from = open + 1 + usize::from(line.text[open + 1..].starts_with(' '));
            if edits.iter().any(|edit| edit.start < end && from < edit.end) {
                continue;
            }
            let name = if name.is_empty() {
                number
            } else {
                crate::ident::display(name).into_owned()
            };
            let edit = LineEdit {
                start: from,
                end,
                text: c::render(ty, &name),
                kind: "parameter",
                was: line.text[from..end].to_owned(),
            };
            let place = edits.partition_point(|other| other.end <= from);
            edits.insert(place, edit);
        }
    }

    /// The parameters of the stored header (`stored`, by register or
    /// stack slot) the prototype `sig` does not have, where the header may
    /// show the prototype though the counts differ: every parameter of the
    /// prototype has its place; the body passes each dropped one on whole
    /// as an argument of a direct call and reads it nowhere else (the
    /// stored text's arity of a call takes what the registers hold); a
    /// place of the prototype the stored header does not declare is a
    /// `float` or `double` register, or the body never reads it; and no
    /// other function identical code folding left at the address passes
    /// its values otherwise. None where it may not.
    /// The edit that shows the return type `sig` gives in place of the
    /// stored header's, where the stored parameters stay ([`Self::header`]
    /// declined): an integer, `bool`, enum or pointer the function returns
    /// in RAX under an x86-64 convention, where the stored header returns
    /// an integer at least as wide (what the code is seen to leave in RAX)
    /// and no function identical code folding merged with this one returns
    /// another type. Where the stored header does not know whether anything
    /// is returned (`/*?*/ uint64_t`), a PDB does ([`Self::proven_return`]):
    /// its type is shown unless `whole`, the function's text, leaves the
    /// result out ([`Self::result_missing`]) or returns more than the byte
    /// of a `bool` ([`Self::returns_low_byte`]). `void` also stands for a
    /// vector the stored header does not know to be returned. The parameters are another
    /// question: which registers the function reads.
    fn return_type(
        &mut self,
        line: &SourceLine,
        sig: &Signature,
        whole: &[SourceLine],
    ) -> Option<LineEdit> {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64")
            || line.text.trim_start().starts_with("//")
            || !line.text.trim_end().ends_with(") {")
            || self.hidden_return(sig) != Ok(None)
        {
            return None;
        }
        let function = line.tokens.iter().find(|token| {
            token.kind == TokenKind::Function
                && token.entity
                    == Some(EntityRef::Address {
                        address: self.entry,
                    })
        })?;
        let name_at = function.start as usize;
        if line.text[..name_at].contains('(') {
            return None;
        }
        if self.return_folded() {
            return None;
        }
        // Without parameters a PDB says it of any routine in assembly.
        let nothing = matches!(sig.ret, None | Some(Ty::Void)) && !sig.params.is_empty();
        let ret = sig.ret.as_ref().or(nothing.then_some(&Ty::Void))?;
        let stripped = self.strip(ret);
        let bytes = match &stripped {
            Ty::Void if nothing => 0,
            Ty::Base {
                encoding: Encoding::Float | Encoding::Other,
                ..
            } => return None,
            Ty::Base { .. }
            | Ty::Pointer { .. }
            | Ty::Named {
                kind: DefKind::Enum,
                ..
            } => self.size_of(&stripped)?,
            _ => return None,
        };
        let start = line.text.len() - line.text.trim_start().len();
        // A member function's name may follow its class (`Cls::`, of
        // plain identifiers only): the return type ends before it.
        let head = &line.text[start..name_at];
        let name_at = match head.strip_suffix("::") {
            Some(qualified) => {
                let from = qualified.rfind(' ')? + 1;
                let qualifier = &qualified[from..];
                if qualifier.is_empty()
                    || !qualifier
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ':')
                {
                    return None;
                }
                start + from
            }
            None => name_at,
        };
        // `uint64_t `, `uint32_t /*~*/ ` (inferred, not contradicted).
        let stored = line.text[start..name_at].trim_end();
        let stored = stored.strip_suffix(" /*~*/").unwrap_or(stored);
        if nothing {
            // What XMM0 is left with may be a vector: `/*?*/ /*xmm0*/ __m128`.
            let left = stored.strip_prefix("/*?*/ ");
            let vector = left.is_some_and(|left| left.starts_with("/*xmm0*/ __m128"));
            let stored = left.unwrap_or(stored);
            if !matches!(stored, "auto" | "void") && !stored.contains("int") && !vector {
                return None;
            }
        } else {
            let stored = match stored.strip_prefix("/*?*/ ") {
                Some(stored)
                    if self.stated_result
                        && self.returns_in_rax(sig) == Some(true)
                        && self.result_missing(sig, whole).is_none()
                        && (!self.bool_result(sig)
                            || whole.iter().all(|line| self.returns_low_byte(line))) =>
                {
                    stored
                }
                _ => stored,
            };
            let stored_bytes = cast_size(stored).filter(|_| stored.contains("int"))?;
            if bytes == 0 || bytes > stored_bytes {
                return None;
            }
        }
        let rendered = c::render(ret, "");
        if rendered.contains(['(', '[']) {
            return None;
        }
        self.note_type(ret);
        let text = if rendered.ends_with('*') {
            rendered
        } else {
            format!("{rendered} ")
        };
        Some(LineEdit {
            start,
            end: name_at,
            was: line.text[start..name_at].to_owned(),
            text,
            kind: "return_type",
        })
    }

    /// Whether the function's prototype is one of several functions folded
    /// to its code that take their values otherwise, and whether another
    /// tool's export gives it. The number of parameters an export gives may
    /// be that tool's guess: one the code does not read is not taken from it.
    fn doubted_signature(&self) -> (bool, bool) {
        let entry = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(self.entry));
        let folded = entry
            .is_some_and(|entry| store::unpack(&entry.value)["folded_passing_differs"] == true);
        let imported =
            entry.is_some_and(|entry| store::provenance(self.set, &entry.value) == store::IMPORTED);
        (folded, imported)
    }

    /// Notes that an enumerator was named from the prototype of `callee`
    /// that a PDB gives, which keeps one function's name for code identical
    /// code folding may have merged.
    fn note_unseen_fold(&self, callee: u64) {
        if self
            .set
            .get(store::SIGNATURE, &annotations::address_key(callee))
            .or_else(|| {
                self.set
                    .get(store::PUBLIC, &annotations::address_key(callee))
            })
            .is_some_and(|entry| store::folds_unseen(self.set, &store::unpack(&entry.value)))
        {
            self.unseen_folds.borrow_mut().insert(callee);
        }
    }

    fn dropped(&self, stored: &[&str], sig: &Signature) -> Option<Vec<String>> {
        let placed = self.parameter_registers(sig);
        if placed.len() != sig.params.len() {
            return None;
        }
        let (folded, imported) = self.doubted_signature();
        let dropped: Vec<String> = stored
            .iter()
            .filter(|name| !placed.iter().any(|(register, _)| register == *name))
            .map(|name| (*name).to_owned())
            .collect();
        if folded || imported && dropped.is_empty() {
            return None;
        }
        let forwarded = dropped.iter().all(|name| {
            self.unnamed_params.contains(name)
                || self.forwarded_only.get(name).is_none_or(|whole| *whole)
        });
        let undeclared = placed.iter().all(|(register, index)| {
            stored.contains(register)
                || !self.caller_left_reads.contains(*register)
                || (register.starts_with("xmm")
                    && matches!(
                        self.strip(&sig.params[*index].1),
                        Ty::Base {
                            encoding: Encoding::Float,
                            size: 4 | 8,
                            ..
                        }
                    ))
        });
        (forwarded && undeclared).then_some(dropped)
    }

    /// The places in `text` of the `float` or `double` parameters a call
    /// passes on whole (`f(/*xmm3*/ xmm2)`, the register itself) as an
    /// argument the callee's prototype declares with the same type, which
    /// the callee reads for that scalar alone: the parameter's name says
    /// all the callee reads of it. `after` is the end of the callee's name.
    /// The register an argument arrives in is the one its note names
    /// (`/*xmm3*/`), else its own. A `double` of which the callee's code reads
    /// the low half as a `float` (`/*float*/ xmm1`) is such an argument too:
    /// the call passes the `double`, and `edits` corrects the note.
    fn float_arguments(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        out: &mut HashSet<usize>,
        edits: &mut Vec<LineEdit>,
    ) {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return;
        }
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        let scalar = |ty: &Ty| match self.strip(ty) {
            Ty::Base {
                encoding: Encoding::Float,
                size: size @ (4 | 8),
                ..
            } => Some(size),
            _ => None,
        };
        let received = self.parameter_registers(signature);
        let win64 = self.abi.name == "win64";
        // The registers a note says may pass more (`/* xmm1=xmm0? */`).
        let listed = spans.len();
        let noted = calls::note_entries(text, after);
        let mut numbers = Some(0);
        for (position, (from, to)) in spans.into_iter().chain(noted).enumerate() {
            let argument = text[from..to].trim();
            // System V counts the numbers apart from the other arguments.
            let place = if win64 { Some(position) } else { numbers };
            if argument.starts_with("/*xmm")
                || argument.starts_with("/*float*/ ")
                || argument.starts_with("/*double*/ ")
            {
                numbers = numbers.map(|numbers| numbers + 1);
            } else if argument.starts_with("xmm") || argument.starts_with('?') {
                numbers = None;
            }
            let note = argument.split_once('=').filter(|_| position >= listed);
            let (arrives, value) = match argument.strip_prefix("/*") {
                None if position >= listed => match note {
                    Some(entry) => entry,
                    None => continue,
                },
                Some(rest) => match rest.split_once("*/ ") {
                    Some((note, value)) => (note, value),
                    None => continue,
                },
                None => (argument, argument),
            };
            let half = arrives == "float"
                && position < listed
                && self
                    .stored_params
                    .get(value)
                    .is_some_and(|kind| kind == "float");
            let passed = (place.filter(|_| half)).map(|place| format!("xmm{place}"));
            let arrives = passed.as_deref().unwrap_or(arrives);
            if !arrives.starts_with("xmm")
                || !self.typed_params.contains(&value)
                || !value.starts_with("xmm")
                || !(self.stored_params.contains_key(value)
                    || self.caller_left_floats.contains_key(value))
            {
                continue;
            }
            let Some(own) = self.vars.get(value).and_then(|var| scalar(&var.ty)) else {
                continue;
            };
            // Microsoft x64: an argument on the stack is the parameter of its
            // position, whichever register the text reads it from.
            let slot = format!("stack_{:x}", 8 + 8 * position);
            let arrives = if win64 && position >= 4 && position < listed && arrives == value {
                slot.as_str()
            } else {
                arrives
            };
            let Some(&(_, index)) = received.iter().find(|(register, _)| *register == arrives)
            else {
                continue;
            };
            if signature.params.get(index).and_then(|(_, ty)| scalar(ty)) == Some(own) {
                let at =
                    to - (text[from..to].len() - text[from..to].trim_end().len()) - value.len();
                out.insert(at);
                let note = at - "/*float*/ ".len().min(at);
                if half && own == 8 {
                    own::replace(edits, text, note, at, "/*double*/ ".to_owned(), "argument");
                }
            }
        }
    }

    /// Shows the XMM register a call passes to a `float` or `double` parameter
    /// as the number the parameter is, in the readable view: a zeroed one,
    /// `/*xmm2*/ 0`, as `/*float*/ 0.0f`, and a variable that holds the whole
    /// register, `/*xmm2*/ v1`, by its low lane,
    /// `/*float*/ _mm_cvtss_f32((__m128)v1)`. The other arguments of a
    /// floating-point register have to stand where the convention has them:
    /// then the note names the register of the argument's place and nothing
    /// else.
    fn number_arguments(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        out: &mut Vec<LineEdit>,
    ) {
        let win64 = self.abi.name == "win64";
        if !win64 && self.abi.name != "sysv-x86_64"
            || !self.neighbours.is_some_and(|world| world.readable())
            || !text[after..].contains("/*xmm")
        {
            return;
        }
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        let received = self.parameter_registers(signature);
        let mut numbers = 0;
        for (position, (from, to)) in spans.into_iter().enumerate() {
            let argument = text[from..to].trim();
            let place = if win64 { position } else { numbers };
            let in_xmm = argument.starts_with("/*xmm");
            if in_xmm || argument.starts_with("/*float*/ ") || argument.starts_with("/*double*/ ") {
                numbers += 1;
            } else if argument.starts_with("xmm") || argument == "?" || argument.starts_with("? ") {
                // A register without a note, and an unknown number of arguments.
                if !win64 {
                    return;
                }
            }
            let register = format!("xmm{place}");
            let Some(value) = argument
                .strip_prefix(format!("/*{register}*/ ").as_str())
                .filter(|&value| {
                    // A parameter has its own type under the whole header.
                    value == "0"
                        || !(self.whole_header && value.starts_with("xmm"))
                            // One shown as a number itself is the argument.
                            && !self.retyped.contains_key(value)
                            && self.spellings.get(value).is_some_and(|spelling| {
                                matches!(spelling.as_str(), "uint128_t" | "__m128" | "__m128d")
                            })
                })
            else {
                continue;
            };
            let number = received
                .iter()
                .find(|(name, _)| *name == register)
                .and_then(|&(_, index)| signature.params.get(index))
                .and_then(|(_, ty)| match self.strip(ty) {
                    Ty::Base {
                        encoding: Encoding::Float,
                        size: 4,
                        ..
                    } => Some(("/*float*/ 0.0f", "/*float*/ _mm_cvtss_f32((__m128)")),
                    Ty::Base {
                        encoding: Encoding::Float,
                        size: 8,
                        ..
                    } => Some(("/*double*/ 0.0", "/*double*/ _mm_cvtsd_f64((__m128d)")),
                    _ => None,
                });
            let Some((zero, lane)) = number else {
                continue;
            };
            let start = from + text[from..to].len() - text[from..to].trim_start().len();
            let end = start + argument.len();
            if value == "0" {
                own::replace(out, text, start, end, zero.to_owned(), "argument");
                continue;
            }
            // The variable itself may get another name.
            let at = end - value.len();
            if own::replace(out, text, start, at, lane.to_owned(), "argument") {
                out.push(LineEdit {
                    start: end,
                    end,
                    text: ")".to_owned(),
                    kind: "argument",
                    was: String::new(),
                });
            }
        }
    }

    /// The parameters the code of `callee` reads, all of it with `all`, and
    /// whether it takes none of the arguments at positions `extra`.
    fn callee_reads(
        &self,
        callee: u64,
        extra: std::ops::Range<usize>,
        all: bool,
    ) -> Option<flow::ParametersRead> {
        *self
            .callee_reads
            .borrow_mut()
            .entry((callee, extra.clone(), all))
            .or_insert_with(|| {
                self.neighbours?
                    .parameters_read(callee, self.abi.name, extra, all)
            })
    }

    /// Whether no caller of `callee` can keep a value of its own in
    /// `registers` ([`argument_losses`]) over the call, so that what it finds
    /// there is what the callee left.
    fn loses(&self, callee: u64, registers: u32) -> bool {
        self.neighbours.is_some_and(|world| {
            world.lost_over_call(callee, self.abi.name) & registers == registers
        })
    }

    /// What the prototype of `callee` (the definition a direct call or a
    /// bound import reaches) changes of the call whose callee's name ends
    /// at `after` in `text`, under an x86-64 convention, where its
    /// parameters are integers, enums, pointers or plain `float` and
    /// `double`, it returns nothing through a hidden pointer, no function
    /// identical code folding merged with it passes its values otherwise,
    /// and each argument's register class is its parameter's
    /// (Microsoft x64 by position; System V only where nothing is
    /// floating-point):
    ///
    /// A callee whose code reads more registers than its prototype has
    /// parameters says the prototype is not how the code takes its values (a
    /// compiler's copy, an attribute the prototype omits): its calls stay as
    /// printed.
    ///
    /// - arguments after the parameters of a prototype without `...` go
    ///   (into `removed`), where each is a value computed without a load,
    ///   a call or an assignment; otherwise the call stays as printed;
    ///   So does the note of what is only possible after as many arguments
    ///   as there are parameters;
    /// - fewer arguments than parameters: those the text names as only
    ///   possible (`/* rdx=v1? */`) in the registers of the parameters that
    ///   follow are passed ([`Self::possible_arguments`]). No other is made
    ///   up, a note says both counts;
    /// - an argument the caller wrote the low bits of (`/*low 32*/`) to a
    ///   parameter of no more bits: the note goes, the value is converted
    ///   to the parameter's type (a literal that fits needs no cast); to a
    ///   wider parameter it stays;
    /// - a variable declared wider than its integer parameter: converted
    ///   to the parameter's type, as C converts it;
    /// - a literal to an enum parameter: its enumerator, or the literal
    ///   cast to the enum ([`EnumValues::name`]).
    fn call_prototype(
        &self,
        text: &str,
        after: usize,
        (callee, line): (u64, &SourceLine),
        signature: &Signature,
        out: &mut Vec<LineEdit>,
        removed: &mut Vec<(usize, usize)>,
    ) {
        let settle = |widths: bool, count: bool| {
            for (judged, declared) in [
                (&self.widths_declared, widths),
                (&self.counts_declared, count),
            ] {
                (judged.borrow_mut()).note(text, after, callee, declared);
            }
        };
        let (kept, kept_removed) = (out.len(), removed.len());
        let kept_enums = self.enum_arguments.borrow().len();
        let folds = self.unseen_folds.borrow().clone();
        self.prototyped_call(text, after, Some(callee), signature, out, removed);
        if let Some((start, stop, list)) =
            self.handed_arguments(text, after, (callee, line), signature)
            && self.whole(start, stop, out)
        {
            // The list is as long as the prototype: whether each of it is
            // known, the last count says.
            for edit in out.iter_mut() {
                if members::says_fewer(edit, stop.max(start))
                    && edit.text.contains("; the call shows ")
                {
                    edit.kind = members::FILLED;
                }
            }
            own::replace(out, text, start, stop, list, "argument");
        }
        // A note after as many arguments as the prototype has parameters
        // goes, where the callee's own code, all of it, reads none of the
        // registers it names, or, in the readable view, as the guess that
        // [`Self::beyond`] says.
        let noted = calls::note_entries(text, after).len();
        let parameters = signature.params.len();
        if noted != 0
            && !signature.variadic
            && removed.len() > kept_removed
            && call_arguments(text, after).is_some_and(|spans| {
                let listed = |&&(from, to): &&(usize, usize)| !text[from..to].trim().is_empty();
                spans.iter().filter(listed).count() == parameters
            })
            && !self
                .callee_reads(callee, parameters..parameters + noted, true)
                .is_some_and(|reads| {
                    reads.count <= parameters
                        && (reads.whole || self.beyond((callee, line), after, signature).is_some())
                })
        {
            removed.truncate(kept_removed);
        }
        // The callee's code is read only where the prototype changes the
        // call.
        if signature.variadic
            || out.len() == kept
                && removed.len() == kept_removed
                && self.enum_arguments.borrow().len() == kept_enums
        {
            settle(false, false);
            return;
        }
        let passed =
            if removed.len() == kept_removed {
                parameters
            } else {
                listed_arguments(text, after).map_or(usize::MAX, |(listed, open)| {
                    if open { usize::MAX } else { listed }
                })
            };
        // A `?` after the low bits of a slot stands for the bits above
        // them, which the prototype says are no part of the argument.
        let widths = self.widths_declared(text, after, signature);
        let extra = parameters..passed;
        let mut reads = self.callee_reads(callee, extra.clone(), false);
        let fits = |reads: &flow::ParametersRead| reads.count <= parameters;
        let applies = if removed.len() == kept_removed {
            reads.is_none_or(|reads| fits(&reads))
        } else {
            // An argument goes only where the callee's own code, all of it,
            // shows that it does not read it.
            if reads.is_none_or(|reads| fits(&reads) && !reads.whole) {
                reads = self.callee_reads(callee, extra, true);
            }
            reads.is_some_and(|reads| fits(&reads) && reads.whole)
                || widths
                    && reads.is_none_or(|reads| fits(&reads))
                    && removed[kept_removed..]
                        .iter()
                        .all(|&(from, to)| text[from..to].trim() == ", ?")
        };
        // Nothing reads the callee's code for the XMM registers.
        let applies = applies
            && !removed[kept_removed..]
                .iter()
                .any(|&(from, to)| text[from..to].split(',').any(calls::numeric));
        let goes = applies && removed.len() > kept_removed;
        // An argument for each parameter, and a `?` behind them that goes, with
        // a last word that is only possible (`/*?*/`) before it or not.
        let counted = || {
            call_arguments(text, after).is_some_and(|spans| {
                let behind = spans.get(parameters..).unwrap_or_default();
                let argument = |&(from, to): &(usize, usize)| text[from..to].trim();
                match behind {
                    [open] => more(argument(open)),
                    [word, open] => argument(word).starts_with("/*?*/") && more(argument(open)),
                    _ => false,
                }
            })
        };
        settle(goes && widths, goes && counted());
        if !applies
            && removed.len() > kept_removed
            && reads.is_some_and(|reads| fits(&reads))
            && let Some(beyond) = self.beyond((callee, line), after, signature)
        {
            for (from, _) in &removed[kept_removed..] {
                self.beyond_prototype
                    .borrow_mut()
                    .insert(*from, beyond.clone());
            }
            return;
        }
        if !applies {
            out.truncate(kept);
            removed.truncate(kept_removed);
            self.unseen_folds.replace(folds);
            // Microsoft x64 numbers an argument by its position: those the
            // prototype has are where it says, whatever comes after them.
            let placed = self.abi.name == "win64" && reads.is_none_or(|reads| fits(&reads));
            let mut index = 0;
            self.enum_arguments.borrow_mut().retain(|argument| {
                index += 1;
                index <= kept_enums
                    || placed
                        && !text[argument.start..argument.end].contains("/*")
                        && !text[..argument.start].trim_end().ends_with("*/")
            });
        }
    }

    /// The `float` and `double` parameters a Microsoft x64 call passes in
    /// stack slots, of a prototype that also has structures: one of any size
    /// takes one place (its bytes or its address), as the pointer to a
    /// result in memory does (`hidden`).
    fn stack_numbers(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        hidden: Option<usize>,
        out: &mut Vec<LineEdit>,
    ) {
        if signature.calling_convention.as_deref() == Some("vectorcall") {
            return;
        }
        let Some((spans, _)) = argument_list(text, after) else {
            return;
        };
        for (index, (_, ty)) in signature.params.iter().enumerate() {
            let place = index + usize::from(hidden.is_some_and(|at| at <= index));
            let Ty::Base {
                encoding: Encoding::Float,
                size: size @ (4 | 8),
                ..
            } = self.strip(ty)
            else {
                continue;
            };
            let Some(&(from, to)) = spans.get(place).filter(|_| place >= 4) else {
                continue;
            };
            let argument = &text[from..to];
            let from = from + argument.len() - argument.trim_start().len();
            self.stack_number(text, (from, from + argument.trim().len()), size.into(), out);
        }
    }

    /// The enumerator `value` is, of an argument with `width` bytes. A name
    /// the text gives something else would read as that.
    fn enumerator(
        &self,
        values: &EnumValues,
        value: u64,
        width: u64,
        text: &str,
    ) -> Option<String> {
        values.name(value, Some(width)).filter(|name| {
            !self.vars.contains_key(name)
                && !self
                    .vars
                    .values()
                    .any(|var| var.name.as_ref() == Some(name))
                && !self.parameter_names.values().any(|shown| shown == name)
                && !text.match_indices(name.as_str()).any(|(at, _)| {
                    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
                    let bytes = text.as_bytes();
                    !(at > 0 && word(bytes[at - 1]))
                        && !bytes.get(at + name.len()).is_some_and(|&b| word(b))
                })
        })
    }

    /// The changes of [`Self::call_prototype`], but for what the callee's
    /// code says. `callee` is None for a call through a pointer.
    fn prototyped_call(
        &self,
        text: &str,
        after: usize,
        callee: Option<u64>,
        signature: &Signature,
        out: &mut Vec<LineEdit>,
        removed: &mut Vec<(usize, usize)>,
    ) {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64")
            || callee.is_some_and(|callee| self.folded(callee))
        {
            return;
        }
        let Ok(hidden) = self.hidden_return(signature) else {
            return;
        };
        let record = |ty: &Ty| {
            matches!(
                self.strip(ty),
                Ty::Named {
                    kind: DefKind::Struct | DefKind::Union,
                    ..
                }
            )
        };
        if self.abi.name == "win64"
            && (hidden.is_some() || signature.params.iter().any(|(_, ty)| record(ty)))
        {
            self.stack_numbers(text, after, signature, hidden, out);
            return;
        }
        if hidden.is_some() {
            return;
        }
        // Each parameter: its bytes, whether floating-point, its enum.
        let mut params = Vec::new();
        for (_, ty) in &signature.params {
            let stripped = self.strip(ty);
            let float = match &stripped {
                Ty::Base {
                    encoding: Encoding::Float,
                    size: 4 | 8,
                    ..
                } => true,
                Ty::Base {
                    encoding: Encoding::Float | Encoding::Other,
                    ..
                } => return,
                Ty::Base { .. }
                | Ty::Pointer { .. }
                | Ty::Named {
                    kind: DefKind::Enum,
                    ..
                } => false,
                _ => return,
            };
            let Some(size) = self
                .size_of(&stripped)
                .filter(|size| (1..=8).contains(size))
            else {
                return;
            };
            let pointer = matches!(stripped, Ty::Pointer { .. });
            params.push((size, float, pointer, ty.clone()));
        }
        let Some((mut spans, close)) = argument_list(text, after) else {
            return;
        };
        // The readable view leaves out what the text says the callee may take,
        // where the callee's code reads none of it or as a guess
        // ([`Self::beyond`]).
        let readable = self
            .neighbours
            .is_some_and(|neighbours| neighbours.readable());
        if spans.len() == 1 && text[spans[0].0..spans[0].1].trim().is_empty() {
            spans.clear();
        }
        let floats =
            |(from, to): &(usize, usize)| calls::in_number_register(text[*from..*to].trim_start());
        let numbers = spans.iter().filter(|span| floats(span)).count();
        let passed =
            self.possible_arguments(text, after, (&spans, close), numbers, signature, false);
        let listed = spans.len();
        let count = listed + passed.len();
        // The integers among them take the conversions below.
        if self.abi.name == "win64" || numbers == 0 {
            spans.extend(passed.iter().map_while(|argument| argument.integer));
        }
        for argument in passed {
            out.extend(argument.edits);
        }
        // `f(s, ?)` through a pointer: how many the code sets is not said.
        let open = callee.is_none() && listed_arguments(text, after).is_some_and(|(_, open)| open);
        // The note that the text shows fewer values than the prototype lists,
        // whatever else can be said of those it shows.
        // A `?` is no argument either: `f(a, ?)` for two parameters.
        let shown = self.shown_with(text, (after, close), out);
        let fewer = match callee {
            Some(_) => shown.unwrap_or(count) < params.len(),
            None => count < params.len() && !open,
        };
        let missing = fewer.then(|| LineEdit {
            start: close + 1,
            end: close + 1,
            // What the code sets is not known from that: a number in
            // an XMM register or a value in a stack slot may be missing
            // in the text, and a `?` stands for any count.
            text: if callee.is_some() {
                let parameters = format!("{} parameters", params.len());
                format!(" {}", guesses::shows_fewer(&parameters, shown))
            } else {
                format!(" /* {} */", members::UNCHECKED)
            },
            kind: "argument",
            was: String::new(),
        });
        if self.abi.name == "win64" {
            if spans[..listed].iter().zip(&params).enumerate().any(
                |(index, (span, (_, float, _, _)))| {
                    // A stack slot holds the number's bits, or is shown as
                    // a number the prototype does not declare.
                    floats(span) != *float
                        && !(index >= 4
                            && (*float
                                || text[span.0..span.1].trim_start().starts_with("/*float*/ ")))
                },
            ) {
                // A stack slot has its own place whatever the registers hold.
                for (&(from, to), (size, float, ..)) in spans[..listed].iter().zip(&params).skip(4)
                {
                    let argument = &text[from..to];
                    if *float && !floats(&(from, to)) {
                        let lead = argument.len() - argument.trim_start().len();
                        let end = from + argument.trim_end().len();
                        self.stack_number(text, (from + lead, end), *size, out);
                    }
                }
                out.extend(missing);
                return;
            }
        } else if spans.iter().any(floats) || params.iter().any(|(_, float, _, _)| *float) {
            return;
        }
        if spans.len() > params.len() && !signature.variadic {
            // A note of registers that may pass more goes with the arguments
            // before it, or keeps them.
            if let Some(last) = spans.last_mut() {
                last.1 = close;
            }
            let extra = &spans[params.len()..];
            // Unread code is not asked about an XMM register
            // (`flow::World::parameters_read`).
            let passed = |argument: &str| {
                // The mark of a doubtful argument says nothing it does.
                let plain = argument.trim();
                let argument = plain.strip_prefix("/*?*/ ").unwrap_or(plain);
                // `? /* xmm2=v1? */`: the note names more of what may pass.
                let listed = argument.split("/*").next().unwrap_or_default();
                self.reads_nothing(argument)
                    || readable && (more(listed) || member_address(argument))
                    // The bits above those written, which the prototype has
                    // no use for.
                    || more(argument) && self.widths_declared(text, after, signature)
            };
            // Numbers go only as such a guess.
            if !readable && extra.iter().any(floats)
                || !extra.iter().all(|&(from, to)| passed(&text[from..to]))
            {
                if self.abi.name == "win64" {
                    for (&(from, to), (_, float, _, ty)) in spans.iter().zip(&params) {
                        let argument = &text[from..to];
                        if !*float && !argument.contains("/*") && self.enum_of_type(ty).is_some() {
                            let lead = argument.len() - argument.trim_start().len();
                            self.enum_arguments.borrow_mut().push(own::EnumArgument {
                                start: from + lead,
                                end: from + argument.trim_end().len(),
                                ty: ty.clone(),
                                callee,
                            });
                        }
                    }
                }
                return;
            }
            let from = match params.len() {
                0 => spans[0].0,
                kept => spans[kept - 1].1,
            };
            removed.push((from, close));
        } else if count < params.len() && !open {
            // The text shows fewer values than the prototype lists: which
            // parameter each one is cannot be told by position, so none
            // takes the prototype's type or an enumerator name.
            out.extend(missing);
            return;
        } else if count == listed
            && !signature.variadic
            && !calls::note_entries(text, after).is_empty()
        {
            removed.push((spans.last().map_or(after + 1, |span| span.1), close));
        }
        out.extend(missing);
        for (&(from, to), (size, float, pointer, ty)) in spans.iter().zip(&params) {
            let lead = text[from..to].len() - text[from..to].trim_start().len();
            let mut at = from + lead;
            let end = from + text[from..to].trim_end().len();
            if *float && !floats(&(from, to)) {
                self.stack_number(text, (at, end), *size, out);
            }
            if *float || *pointer {
                continue;
            }
            // A stack slot the prototype has a parameter for.
            const LIKELY: &str = "/*?*/ ";
            if text[at..end].starts_with(LIKELY) {
                if callee.is_none() {
                    out.push(LineEdit {
                        start: at,
                        end: at + LIKELY.len(),
                        text: String::new(),
                        kind: "argument",
                        was: LIKELY.to_owned(),
                    });
                }
                at += LIKELY.len();
            }
            // `/*low 32*/ `: the bits the caller wrote.
            let mut written = None;
            if let Some(rest) = text[at..end].strip_prefix("/*low ")
                && let Some((bits, _)) = rest.split_once("*/ ")
                && let Ok(bits) = bits.parse::<u64>()
            {
                if size * 8 > bits {
                    continue;
                }
                written = Some(bits / 8);
                let note = "/*low */ ".len() + bits.to_string().len();
                out.push(LineEdit {
                    start: at,
                    end: at + note,
                    text: String::new(),
                    kind: "argument",
                    was: text[at..at + note].to_owned(),
                });
                at += note;
            } else if text[at..end].starts_with("/*") {
                continue;
            }
            let argument = &text[at..end];
            let values = self.enum_of_type(ty);
            if values.is_some() {
                self.enum_arguments.borrow_mut().push(own::EnumArgument {
                    start: at,
                    end,
                    ty: ty.clone(),
                    callee,
                });
            }
            if let Some(value) = literal_value(argument) {
                if let Some(values) = values {
                    let width = written.map_or(values.size, |bytes| bytes.min(values.size));
                    if let Some(name) = self.enumerator(&values, value, width, text) {
                        if let Some(callee) = callee {
                            self.note_unseen_fold(callee);
                        }
                        out.push(LineEdit {
                            start: at,
                            end,
                            text: name,
                            kind: "enumerator",
                            was: argument.to_owned(),
                        });
                    }
                    continue;
                }
                // A literal that fits converts to the same value.
                if value < 1u64 << (size * 8 - 1).min(63) {
                    continue;
                }
            }
            // How many bytes the argument has where the text says.
            let wide = written.or_else(|| {
                if is_identifier(argument) {
                    self.integer_widths.get(argument).copied()
                } else {
                    None
                }
            });
            if wide.is_none_or(|wide| wide <= *size) && written.is_none() {
                continue;
            }
            // `bool_arguments` passes the byte a `bool` takes.
            if matches!(
                self.strip(ty),
                Ty::Base {
                    encoding: Encoding::Bool,
                    ..
                }
            ) {
                continue;
            }
            let cast = format!("({})", c::render(ty, ""));
            if is_identifier(argument) || literal_value(argument).is_some() {
                out.push(LineEdit {
                    start: at,
                    end: at,
                    text: cast,
                    kind: "argument",
                    was: String::new(),
                });
            } else {
                out.push(LineEdit {
                    start: at,
                    end: at,
                    text: format!("{cast}("),
                    kind: "argument",
                    was: String::new(),
                });
                out.push(LineEdit {
                    start: end,
                    end,
                    text: ")".to_owned(),
                    kind: "argument",
                    was: String::new(),
                });
            }
        }
    }

    /// The edit that shows the typed pointer parameter `ident` at `start`
    /// of `text` as `shown` cast back to the type the stored text declares
    /// it with, where the text computes with it ([`pointer_use`]) and that
    /// type steps otherwise than the variable's: `(uint64_t)r + 0x18`,
    /// `((uint32_t *)r)[-3]`, `*(uint32_t *)r`, or `(*(uint64_t *)&r)` as
    /// the target of an update.
    fn pointer_use(&self, text: &str, start: usize, ident: &str, shown: &str) -> Option<LineEdit> {
        // Other variables keep the declarations the text gives them.
        if !self.own_declaration(ident) {
            return None;
        }
        // An element [`fields::Declared::parse`] does not know (`float *`).
        let other = self.stored_params.get(ident).and_then(|spelled| {
            let element = spelled.strip_suffix('*')?.trim_end();
            Some(fields::Declared::Pointer {
                element: element.to_owned(),
                bytes: fields::spelling_bytes(element)?,
            })
        });
        let declared = self
            .decls
            .get(ident)
            .and_then(|decl| decl.declared.as_ref())
            .or(other.as_ref());
        let pointer = matches!(
            declared,
            Some(fields::Declared::Pointer { .. } | fields::Declared::Struct(_))
        );
        let ty = self.strip(&self.vars.get(ident)?.ty);
        let to = match &ty {
            Ty::Pointer { to, .. } => Some(to),
            // An address the type calls a number (`uint64_t handle`).
            _ if pointer => None,
            _ => return None,
        };
        let end = start + ident.len();
        let form = pointer_use(text, start, end)?;
        // Anything but an integer as wide as the address holds no more than
        // part of it: the register itself, which only the stored header
        // declares ([`Context::declares_parameters`]).
        let whole = matches!(
            &ty,
            Ty::Pointer { .. }
                | Ty::Base {
                    encoding: Encoding::Signed | Encoding::Unsigned,
                    ..
                }
        ) && self.size_of(&ty) == Some(self.abi.pointer_size.into());
        let shown = if whole || to.is_some() { shown } else { ident };
        // `p->f` names a field of the structure the text declares `p` to
        // point to; without that declaration there is nothing to cast to.
        if text[end..].starts_with("->") && !matches!(declared, Some(fields::Declared::Struct(_))) {
            return None;
        }
        let step = declared.map_or(Some(1), |declared| declared.step());
        if self.byte_pointers.contains(ident)
            && let Some(edit) = byte_pointer_use(text, (start, end), shown, declared)
        {
            return Some(edit);
        }
        // The same element: the text steps as the type does.
        if let Some(to) = to
            && matches!(self.strip(to), Ty::Base { .. })
            && step.is_some()
            && self.size_of(to) == step
            && (pointer || self.byte_pointer_stands(text, start, end))
            && !self.element_differs(text, start, end, to, declared)
        {
            if step == Some(1) {
                self.plain.borrow_mut().push(value::Pointer {
                    start,
                    end,
                    to: self.pointee_name(to),
                    converted: Some(format!("(uint64_t){shown}")),
                });
            }
            return None;
        }
        let spelled = declared.map_or_else(
            || {
                if self.abi.pointer_size == 4 {
                    "uint32_t".to_owned()
                } else {
                    "uint64_t".to_owned()
                }
            },
            |declared| declared.spelled().replace("* *", "**"),
        );
        let text = match form {
            PointerUse::Value => format!("({spelled}){shown}"),
            PointerUse::Indexed => format!("(({spelled}){shown})"),
            PointerUse::Updated => {
                let star = if spelled.ends_with('*') { "*" } else { " *" };
                format!("(*({spelled}{star})&{shown})")
            }
        };
        Some(LineEdit {
            start,
            end,
            text,
            kind: "parameter",
            was: ident.to_owned(),
        })
    }

    /// The edit that shows the parameter `ident` at `start` of `text`, which
    /// the stored text declares as a number narrower than an address
    /// (`int32_t`) and the header shown as something that is no number, as
    /// that number: `(int32_t)(uint64_t)p`. Every number is [`Self::integer_use`]'s.
    fn part_use(&self, text: &str, start: usize, ident: &str, shown: &str) -> Option<LineEdit> {
        if !self.own_declaration(ident) {
            return None;
        }
        let spelled = self.stored_params.get(ident)?;
        if !matches!(self.read_of(spelled), Some(Read::Integer { .. }))
            || cast_size(spelled)? >= self.abi.pointer_size.into()
        {
            return None;
        }
        let pointer = match self.strip(&self.vars.get(ident)?.ty) {
            Ty::Base { .. }
            | Ty::Named {
                kind: DefKind::Enum,
                ..
            } => return None,
            Ty::Pointer { .. } => true,
            _ => false,
        };
        let end = start + ident.len();
        let before = &text[..start];
        // The operand of `&` is the object: its low bytes are the number.
        let object = before.ends_with('&') && !before.ends_with("&&");
        let assigned = text[end..]
            .strip_prefix(" = ")
            .is_some_and(|_| before.trim().is_empty());
        if object {
            return None;
        }
        let shown = if pointer_use(text, start, end) == Some(PointerUse::Updated) {
            format!("(*({spelled} *)&{shown})")
        } else if assigned || !pointer {
            format!("*({spelled} *)&{shown}")
        } else {
            // A conversion to no more bits stands in front already.
            let cut = before.strip_suffix(')').is_some_and(|before| {
                before.rsplit_once('(').is_some_and(|(_, cast)| {
                    cast != "bool"
                        && matches!(self.read_of(cast), Some(Read::Integer { .. }))
                        && cast_size(cast) <= cast_size(spelled)
                })
            });
            let part = if cut {
                String::new()
            } else {
                format!("({spelled})")
            };
            let address = 8 * self.abi.pointer_size;
            format!("{part}(uint{address}_t){shown}")
        };
        Some(LineEdit {
            start,
            end,
            text: shown,
            kind: "parameter",
            was: ident.to_owned(),
        })
    }

    /// Whether the element the text reads or writes through the pointer
    /// `start..end` (`p[k]`, `*(p + k)`) has another value or store as the
    /// `to` its type points to than as the integer the text declares it: a
    /// `float`, whose bits C would convert, a `_Bool`, or an integer of the
    /// other signedness where that matters.
    fn element_differs(
        &self,
        text: &str,
        start: usize,
        end: usize,
        to: &Ty,
        declared: Option<&fields::Declared>,
    ) -> bool {
        let Some(fields::Declared::Pointer { element, .. }) = declared else {
            return false;
        };
        let Ty::Base { encoding, .. } = &self.strip(to) else {
            return false;
        };
        let signed = match self.read_of(element) {
            Some(Read::Integer { signed }) => signed,
            // The same size: a number the type calls an integer, or an
            // address it calls a number, is read as another kind.
            Some(Read::Float) => return *encoding != Encoding::Float,
            Some(Read::Pointer { .. }) => return true,
            None => return false,
        };
        let indexed = text[end..].starts_with('[');
        if !indexed && !text[..start].ends_with(['(', '*']) {
            return false;
        }
        match encoding {
            Encoding::Float | Encoding::Bool => true,
            Encoding::Signed | Encoding::SignedChar if signed => false,
            Encoding::Unsigned | Encoding::UnsignedChar if !signed => false,
            _ if !indexed => true,
            _ => {
                let Ok(Some((_, close))) = operand::enclosing(text, end + 1, end + 1) else {
                    return true;
                };
                let member = text[start..=close].to_owned();
                let noted = self.places.borrow().len();
                let shown = self.exact(
                    text,
                    start,
                    close + 1,
                    member.clone(),
                    to,
                    Read::Integer { signed },
                    element,
                );
                self.places.borrow_mut().truncate(noted);
                shown != Some(member)
            }
        }
    }

    /// The bytes of the `float` or `double` `sig` returns in XMM0 under
    /// an x86-64 convention.
    fn float_result(&self, sig: &Signature) -> Option<u64> {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return None;
        }
        match self.strip(sig.ret.as_ref()?) {
            Ty::Base {
                encoding: Encoding::Float,
                size: size @ (4 | 8),
                ..
            } => Some(u64::from(size)),
            _ => None,
        }
    }

    /// Whether `sig` returns a `bool` (in AL) under an x86-64 convention.
    fn bool_result(&self, sig: &Signature) -> bool {
        matches!(self.abi.name, "sysv-x86_64" | "win64")
            && sig.ret.as_ref().is_some_and(|ret| {
                matches!(
                    self.strip(ret),
                    Ty::Base {
                        encoding: Encoding::Bool,
                        size: 1,
                        ..
                    }
                )
            })
    }

    /// Whether each value `line` returns can be shown as the byte in AL that
    /// a function returning `bool` leaves: [`Self::bool_return`] narrows
    /// it, or it is what a function that returns `bool` itself gives.
    fn returns_low_byte(&self, line: &SourceLine) -> bool {
        if line.text.trim_start().starts_with("//") {
            return true;
        }
        let Some(code) = operand::code(&line.text) else {
            return !line.text.contains("return");
        };
        let returns = code
            .match_indices("return ")
            .filter(|(at, _)| {
                !code[..*at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
            .count();
        if returns == 0 {
            return true;
        }
        let Some(at) = returned(&line.text).filter(|_| returns == 1) else {
            return false;
        };
        let value = &line.text[at..];
        let at = at + (value.len() - value.strip_prefix("/*?*/ ").unwrap_or(value).len());
        line.text.trim_end().ends_with(';')
            || line.tokens.iter().any(|token| {
                token.start as usize == at
                    && called(token)
                        .and_then(|callee| self.callee_signature(callee))
                        .is_some_and(|signature| self.bool_result(&signature))
            })
    }

    /// The bytes `sig` returns in RAX as one integer or pointer, 0 for none.
    fn register_result(&self, sig: &Signature) -> Option<u64> {
        let Some(ty) = &sig.ret else {
            return Some(0);
        };
        self.integer_result(sig).or_else(|| match self.strip(ty) {
            Ty::Pointer { .. } => Some(8),
            Ty::Void => Some(0),
            _ => None,
        })
    }

    /// The bytes of the integer, `bool` or enum `sig` returns in RAX under
    /// an x86-64 convention.
    fn integer_result(&self, sig: &Signature) -> Option<u64> {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return None;
        }
        let ty = self.strip(sig.ret.as_ref()?);
        match ty {
            Ty::Base {
                encoding: Encoding::Float | Encoding::Other,
                ..
            } => None,
            Ty::Base { .. }
            | Ty::Named {
                kind: DefKind::Enum,
                ..
            } => self.size_of(&ty).filter(|&size| size <= 8),
            _ => None,
        }
    }

    /// The edits that make `return` in a function whose prototype returns
    /// a `bool` return the byte the code leaves in AL, where the stored
    /// text returns all of RAX: `return (uint8_t)(v1 & ~0xff | v2);`, not
    /// the whole value converted to `bool` (nonzero wherever any byte is).
    /// Of another result narrower than the register, `narrow_return`.
    fn bool_return(&self, text: &str, edits: &mut Vec<LineEdit>) {
        if !self.bool_result {
            self.narrow_return(text, edits);
            return;
        }
        let Some(mut at) = returned(text) else {
            return;
        };
        if text[at..].starts_with("/*?*/ ") {
            at += "/*?*/ ".len();
        }
        let Some(semi) = text.trim_end().strip_suffix(';').map(str::len) else {
            return;
        };
        if semi <= at {
            return;
        }
        if self.bool_byte(text, (at, semi), edits) {
            return;
        }
        let at = at + self.above_low_byte(text, (at, semi), edits);
        let expression = &text[at..semi];
        if self.is_byte(expression) {
            return;
        }
        if ["(uint8_t)", "(int8_t)", "(bool)", "(_Bool)"]
            .iter()
            .any(|cast| expression.starts_with(cast))
            || edits.iter().any(|edit| edit.start < at && at < edit.end)
            || edits
                .iter()
                .any(|edit| edit.start < semi && semi < edit.end)
        {
            return;
        }
        let insert = |at: usize, new: &str| LineEdit {
            start: at,
            end: at,
            text: new.to_owned(),
            kind: "return",
            was: String::new(),
        };
        if is_identifier(expression) {
            edits.push(insert(at, "(uint8_t)"));
        } else {
            edits.push(insert(at, "(uint8_t)("));
            edits.push(insert(semi, ")"));
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// The edits that make `return` in a function whose prototype returns
    /// a `float` or `double` return that value, where the stored text
    /// returns the bits of XMM0 as an integer or a vector. What the returned
    /// expression is in C decides ([`value::kind`]):
    ///
    /// - a number of the prototype's type stays;
    /// - the bits of a number in XMM0 are the number (`__double_bits(d + 0.5)` is
    ///   `d + 0.5`, also inserted into the low lane of a register), and those in
    ///   RAX where the text says that XMM0 holds the same;
    /// - a load is one of that type: the member's name (`s->d`), or
    ///   `*(double*)p` for `*(uint64_t*)p`;
    /// - the register of a parameter is the parameter;
    /// - any other integer XMM0 is noted to hold is the bits
    ///   (`/*double*/ local_28` is `__double_from_bits(local_28)`), a
    ///   vector its low lane (`_mm_cvtsd_f64((__m128d)v1)`);
    /// - a value without that note (RAX) is not the result: `return /*?*/;`,
    ///   not proven;
    /// - a call whose own result is another type that XMM0 holds (a
    ///   structure of floats), and one that nothing in the image says more
    ///   of ([`Self::sets_xmm0`]), leaves the value in XMM0:
    ///   `f(x); return __double_from_bits((uint64_t)__result_xmm0());`;
    /// - after any other call XMM0 may still hold what the function had
    ///   there: `f(x); return /*?*/; /* XMM0 after the call */`, not proven.
    ///
    /// Where the text returns another register or fewer bytes than the
    /// prototype, or the type is not known, the text is not proven
    /// ([`Applied::unproven`]).
    fn float_return(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let Some(size) = self.float_result else {
            return;
        };
        let text = line.text.as_str();
        let unproven = |reason: &'static str| {
            if self.unproven.get().is_none() {
                self.unproven.set(Some(reason));
            }
        };
        let Some(code) = operand::code(text) else {
            return;
        };
        let Some(keyword) = return_keyword(&code) else {
            return;
        };
        let Some(semi) = code[keyword..].find(';').map(|semi| keyword + semi) else {
            return;
        };
        let mut at = keyword + "return".len();
        let Some(rest) = text[at..semi].strip_prefix(' ') else {
            // `return;`: nothing shown sets XMM0.
            unproven(NO_FLOAT_SHOWN);
            return;
        };
        at += 1;
        if rest.starts_with("/*?*/ ") {
            at += "/*?*/ ".len();
        }
        let notes = at;
        let (noted, length) = returned_register(&text[at..]);
        let noted = noted.or(self.stored_float);
        at += length;
        let end = at + code[at.min(semi)..semi].trim_end().len();
        if end <= at {
            unproven(NO_FLOAT_SHOWN);
            return;
        }
        let expression = &text[at..end];
        // `f(x); return /*double*/ (uint64_t)__result_xmm0(); /* tail call */`
        if code[at..end].contains("__result_xmm0()")
            && let Some(address) = line
                .tokens
                .iter()
                .filter(|token| (token.start as usize) < keyword)
                .filter_map(called)
                .next_back()
            && self
                .callee_signature(address)
                .is_some_and(|signature| !self.returned_in_xmm0(&signature, size))
        {
            unproven(KEPT_OVER_CALL);
        }
        let edit = |start: usize, end: usize, new: String| LineEdit {
            start,
            end,
            text: new,
            kind: "return",
            was: text[start..end].to_owned(),
        };
        let (bits, from_bits, scalar, vector, register) = if size == 4 {
            (
                "__float_bits(",
                "__float_from_bits(",
                "float",
                "_mm_cvtss_f32((__m128)",
                "(uint32_t)",
            )
        } else {
            (
                "__double_bits(",
                "__double_from_bits(",
                "double",
                "_mm_cvtsd_f64((__m128d)",
                "(uint64_t)",
            )
        };
        let kind = self.printed_kind(line, &code, at, end);
        // `f(x)` whose result C has as something else than the number.
        let call =
            noted.is_none() && kind != Kind::Float(size) && self.is_call(line, &code, at, end);
        let float_param = self.typed_params.contains(&expression)
            && (expression.starts_with("xmm") || expression.starts_with("stack_"))
            && self.vars.get(expression).is_some_and(|var| {
                matches!(
                    self.strip(&var.ty),
                    Ty::Base { encoding: Encoding::Float, size: param, .. } if u64::from(param) == size
                )
            });
        // After a note shown over with the value.
        let past = edits
            .iter()
            .filter(|other| other.start < end && code[end..other.end.max(end)].trim().is_empty())
            .map(|other| other.end)
            .fold(end, usize::max);
        let wrap = |open: &str, close: &str| {
            vec![
                edit(notes, at, open.to_owned()),
                edit(past, past, close.to_owned()),
            ]
        };
        let bare = operand::operators(&code, at, end).is_empty();
        let member = self.float_member(&code, expression, at, size);
        let added = if call {
            // One statement under a condition becomes two.
            let braces = !code[..keyword].trim().is_empty();
            let uncertain = if self.calls_numberless(line, (at, end)) {
                numberless::MARK
            } else {
                &text[keyword + "return ".len()..notes]
            };
            let value = if self.sets_xmm0(line, (at, end), size) {
                format!("{uncertain}{from_bits}{register}__result_xmm0());")
            } else {
                unproven(KEPT_OVER_CALL);
                "/*?*/; /* XMM0 after the call */".to_owned()
            };
            vec![
                edit(keyword, notes, if braces { "{ " } else { "" }.to_owned()),
                edit(
                    semi + 1,
                    semi + 1,
                    format!(" return {value}{}", if braces { " }" } else { "" }),
                ),
            ]
        } else if (noted.is_some() || size <= self.bits_in_both)
            && let Some(inner) = low_lane(&code, at, end, bits, size)
        {
            vec![
                edit(notes, inner.0, String::new()),
                edit(inner.1, end, String::new()),
            ]
        } else if float_param {
            // The parameter replaces the stored register and its edit.
            edits.retain(|other| other.end <= at || other.start >= end);
            vec![edit(notes, end, self.display(expression))]
        } else if kind == Kind::Float(size) {
            return;
        } else if noted.is_none() {
            // Not from XMM0: the result is not known, and what else the
            // text returns is not it.
            unproven(NO_FLOAT_SHOWN);
            let value = &code[at..end];
            let acts = value.contains(")(")
                || ["++", "--", " = "]
                    .iter()
                    .any(|update| value.contains(update))
                || line.tokens.iter().any(|token| {
                    called(token).is_some() && (at..end).contains(&(token.start as usize))
                });
            if !acts {
                own::replace(
                    edits,
                    text,
                    keyword + "return".len(),
                    semi,
                    " /*?*/".to_owned(),
                    "return",
                );
                return;
            }
            let braces = !code[..keyword].trim().is_empty();
            vec![
                edit(keyword, notes, if braces { "{ " } else { "" }.to_owned()),
                edit(
                    semi + 1,
                    semi + 1,
                    format!(" return /*?*/;{}", if braces { " }" } else { "" }),
                ),
            ]
        } else if operand::number(expression) == Some(0) {
            // 0 is 0.0.
            return;
        } else if size == 8 && (noted == Some("float") || kind == Kind::Float(4)) {
            unproven("the code sets a float where the prototype returns a double");
            return;
        } else {
            match kind {
                Kind::Integer => {
                    let load = format!("*(uint{}_t*)", size * 8);
                    if let Some(member) = member {
                        edits.retain(|other| other.end <= at || other.start >= end);
                        vec![edit(notes, end, member)]
                    } else if bare
                        && expression.starts_with(&load)
                        && !edits
                            .iter()
                            .any(|other| other.start < at + load.len() && at < other.end)
                    {
                        vec![edit(notes, at + load.len(), format!("*({scalar}*)"))]
                    } else {
                        wrap(from_bits, ")")
                    }
                }
                Kind::Vector if bare => wrap(vector, ")"),
                Kind::Vector => wrap(&format!("{vector}("), "))"),
                Kind::Float(_) => wrap(&format!("{from_bits}{register}__double_bits("), "))"),
                Kind::Unknown => {
                    unproven("the type of a returned value is not known");
                    return;
                }
            }
        };
        if !surround(edits, added) {
            unproven("the type of a returned value is not known");
        }
    }

    /// What C has the value printed at `at..end` of `line` as: a number, the
    /// bits of one or a vector. `code` is the line without its comments.
    fn printed_kind(&self, line: &SourceLine, code: &str, at: usize, end: usize) -> Kind {
        let text = line.text.as_str();
        let returns_scalar = |signature: &Signature| self.float_result(signature);
        let callee = |name: &str| {
            line.tokens.iter().find_map(|token| {
                let start = token.start as usize;
                let named = matches!(token.kind, TokenKind::Function | TokenKind::Import)
                    && text.get(start..start + usize::from(token.len)) == Some(name);
                self.callee_signature(called(token).filter(|_| named)?)
            })
        };
        let spelled = |name: &str| self.spellings.get(name).map(|spelling| spelling.as_str());
        value::kind(
            code,
            at,
            end,
            &value::Names {
                variable: &|name| match spelled(name) {
                    Some(spelling) => value::spelled(spelling),
                    // A register the text reads as the caller left it.
                    None if self.typed_params.contains(&name)
                        || self.caller_left_reads.contains(name) =>
                    {
                        Kind::Integer
                    }
                    None => Kind::Unknown,
                },
                element: &|name| match spelled(name) {
                    // A lane of a vector.
                    Some("__m128") => Kind::Float(4),
                    Some("__m128d") => Kind::Float(8),
                    spelling => spelling
                        .and_then(|spelling| {
                            spelling
                                .strip_suffix("[]")
                                .or_else(|| spelling.strip_suffix('*'))
                        })
                        .map_or(Kind::Unknown, value::spelled),
                },
                field: &|base, name| match self.struct_fields.get(spelled(base), name) {
                    Some((_, Read::Integer { .. })) => Kind::Integer,
                    Some((bytes, Read::Float)) => Kind::Float(bytes),
                    _ => Kind::Unknown,
                },
                result: &|name| {
                    callee(name)
                        .as_ref()
                        .and_then(returns_scalar)
                        .map_or(Kind::Unknown, Kind::Float)
                },
            },
            0,
        )
    }

    /// The `float` or `double` member the load `expression` at `at` of the
    /// line reads whole.
    fn float_member(&self, code: &str, expression: &str, at: usize, size: u64) -> Option<String> {
        let end = at + expression.len();
        self.float_reads
            .borrow()
            .iter()
            .find(|read| {
                (read.start, read.size) == (at, size)
                    && end <= read.end
                    && code[end..read.end].trim().is_empty()
            })
            // A variable of the text is what the text declares, whatever
            // its type is known to be (`local_18`, `*(uint64_t*)&local_18`).
            .filter(|_| {
                let name = expression
                    .split_once('&')
                    .map_or(expression, |(_, name)| name.trim_end_matches(')'));
                name.starts_with("g_") || !self.spellings.contains_key(name)
            })
            .map(|read| read.member.clone())
    }

    /// The arguments an XMM register passes, noted `/*double*/ ` or
    /// `/*float*/ `, as numbers of that type: C converts the bits of one,
    /// an integer to it, to the nearest number (`f(/*double*/
    /// *(uint64_t*)p)`). They are shown as [`Self::float_return`] shows a
    /// returned value, behind their note: System V numbers integers and
    /// floats apart, and where the text cannot place one among the other it
    /// is the note that says which register it is in.
    fn float_argument_values(&self, line: &SourceLine, edits: &mut Vec<LineEdit>) {
        let text = line.text.as_str();
        if !text.contains("(/*") && !text.contains(", /*") {
            return;
        }
        let Some(code) = operand::code(text) else {
            return;
        };
        let integers = self.stack_integers(line);
        for (note, size) in [("/*float*/ ", 4), ("/*double*/ ", 8)] {
            for (notes, _) in text.match_indices(note) {
                if !code[..notes].trim_end().ends_with(['(', ',']) {
                    continue;
                }
                let at = notes + note.len();
                let mut depth = 0usize;
                let Some(close) = code[at..].find(|c| {
                    match c {
                        '(' | '[' => depth += 1,
                        ')' | ',' if depth == 0 => return true,
                        ')' | ']' => depth = depth.saturating_sub(1),
                        _ => {}
                    }
                    false
                }) else {
                    continue;
                };
                let end = at + code[at..at + close].trim_end().len();
                let expression = &text[at..end];
                if let Some(slot) = integers.get(&notes) {
                    self.slot_bits(line, &code, (notes, at, end), slot, edits);
                    continue;
                }
                // The name of a parameter of the type stands for the bits.
                let named = edits.iter().any(|edit| {
                    (edit.start, edit.end) == (at, end)
                        && edit.kind == "parameter"
                        && is_identifier(&edit.text)
                });
                if end <= at || named || operand::number(expression) == Some(0) {
                    continue;
                }
                let kind = self.printed_kind(line, &code, at, end);
                let edit = |start: usize, end: usize, new: String| LineEdit {
                    start,
                    end,
                    text: new,
                    kind: "argument",
                    was: text[start..end].to_owned(),
                };
                let bare = operand::operators(&code, at, end).is_empty();
                let scalar = if size == 4 { "float" } else { "double" };
                let load = format!("*(uint{}_t*)", size * 8);
                let wrap = |open: &str, close: &str| {
                    vec![
                        edit(at, at, open.to_owned()),
                        edit(end, end, close.to_owned()),
                    ]
                };
                let bits = format!("__{scalar}_bits(");
                if let Some(inner) = low_lane(&code, at, end, &bits, size) {
                    surround(
                        edits,
                        vec![
                            edit(at, inner.0, String::new()),
                            edit(inner.1, end, String::new()),
                        ],
                    );
                    continue;
                }
                let added = match kind {
                    Kind::Integer => {
                        if let Some(member) = self.float_member(&code, expression, at, size) {
                            edits.retain(|other| other.end <= at || other.start >= end);
                            vec![edit(at, end, member)]
                        } else if bare
                            && expression.starts_with(&load)
                            && !edits
                                .iter()
                                .any(|other| other.start < at + load.len() && at < other.end)
                        {
                            vec![edit(at, at + load.len(), format!("*({scalar}*)"))]
                        } else {
                            wrap(&format!("__{scalar}_from_bits("), ")")
                        }
                    }
                    Kind::Vector => {
                        let open = if size == 4 {
                            "_mm_cvtss_f32((__m128)("
                        } else {
                            "_mm_cvtsd_f64((__m128d)("
                        };
                        wrap(open, "))")
                    }
                    Kind::Float(_) | Kind::Unknown => continue,
                };
                surround(edits, added);
            }
        }
    }

    /// The argument at `at..end` of `line`, noted at `notes` as a `float`
    /// whose parameter is something else ([`Self::stack_integers`]): the
    /// bits of the number.
    fn slot_bits(
        &self,
        line: &SourceLine,
        code: &str,
        (notes, at, end): (usize, usize, usize),
        slot: &calls::SlotBits,
        edits: &mut Vec<LineEdit>,
    ) {
        let text = line.text.as_str();
        let edit = |start: usize, end: usize, new: &str| LineEdit {
            start,
            end,
            text: new.to_owned(),
            kind: "argument",
            was: text[start..end].to_owned(),
        };
        let unsure = |edits: &mut Vec<LineEdit>| {
            surround(edits, vec![edit(notes, notes, "/*?*/ ")]);
        };
        let calls::SlotBits::Known(ty) = slot else {
            unsure(edits);
            return;
        };
        let boolean = |ty: &Ty| {
            matches!(
                self.strip(ty),
                Ty::Base {
                    encoding: Encoding::Bool,
                    ..
                }
            )
        };
        let ty = ty
            .as_ref()
            .filter(|ty| self.size_of(ty).is_some_and(|size| size <= 4) && !boolean(ty));
        // More than 32 bits, not known, or a byte of them: what the caller
        // wrote.
        let note = if ty.is_some() { "" } else { "/*low 32*/ " };
        let expression = &text[at..end];
        let from_bits = "__float_from_bits(";
        let inner = (expression.starts_with(from_bits)
            && operand::enclosing(code, end - 1, end - 1)
                == Ok(Some((at + from_bits.len() - 1, end - 1))))
        .then(|| (at + from_bits.len(), end - 1));
        let constant = match inner {
            Some((from, to)) => literal_value(&text[from..to]),
            None => literal_bits(expression),
        };
        let values = ty.and_then(|ty| self.enum_of_type(ty));
        if let Some(value) = constant
            && let Some(values) = values
            && let Some(name) = self.enumerator(&values, value, values.size.min(4), text)
        {
            let mut named = edit(notes, end, &name);
            named.kind = "enumerator";
            if !surround(edits, vec![named]) {
                unsure(edits);
            }
            return;
        }
        // The type states what the bits are converted to, as for any other
        // argument ([`Self::prototyped_call`]).
        let cast = ty
            .filter(|_| constant.is_none())
            .filter(|ty| match self.strip(ty) {
                Ty::Base { encoding, .. } => !matches!(encoding, Encoding::Float | Encoding::Other),
                Ty::Named { kind, .. } => kind == DefKind::Enum,
                _ => false,
            })
            .map(|ty| format!("({})(", c::render(ty, "")));
        let (cast, closed) = match &cast {
            Some(cast) => (cast.as_str(), ")"),
            None => ("", ""),
        };
        let added = if let Some((from, to)) = inner {
            vec![
                edit(notes, from, &format!("{note}{cast}")),
                edit(to, end, closed),
            ]
        } else if let Some(value) = constant {
            vec![edit(notes, end, &format!("{note}{}", c_literal(value)))]
        } else {
            let (open, close) = match self.printed_kind(line, code, at, end) {
                Kind::Float(_) => ("__float_bits(", ")"),
                Kind::Vector => ("__float_bits(_mm_cvtss_f32((__m128)(", ")))"),
                Kind::Integer => ("", ""),
                Kind::Unknown => {
                    unsure(edits);
                    return;
                }
            };
            vec![
                edit(notes, at, &format!("{note}{cast}{open}")),
                edit(end, end, &format!("{close}{closed}")),
            ]
        };
        if !surround(edits, added) {
            unsure(edits);
        }
    }

    /// The prototype of the function called at `address`.
    fn callee_signature(&self, address: u64) -> Option<Signature> {
        flow::Stated::signature(self, address)
            .or_else(|| flow::Stated::signature(self, *self.bound_callees.get(&address)?))
    }

    /// Whether a function with `signature` returns a value whose first
    /// `size` bytes are the low lane of XMM0: a `float` or `double` of that
    /// size, and, under System V, a structure of such or a vector.
    fn returned_in_xmm0(&self, signature: &Signature, size: u64) -> bool {
        if self.float_result(signature) == Some(size) {
            return true;
        }
        self.abi.name == "sysv-x86_64"
            && signature.ret.as_ref().is_some_and(|ret| {
                self.size_of(ret).is_some_and(|all| all <= 16)
                    && self.hidden_return(signature) == Ok(None)
                    && self
                        .homogeneous(ret, 0)
                        .is_some_and(|(element, vector, _)| vector || element == size)
            })
    }

    /// Whether `line` returns a call that gives a float of `size` bytes in
    /// XMM0 as its whole value.
    fn returns_float_call(&self, line: &SourceLine, size: u64) -> bool {
        let Some(code) = operand::code(&line.text) else {
            return false;
        };
        let Some(at) = return_keyword(&code).map(|keyword| keyword + "return ".len()) else {
            return false;
        };
        let Some(semi) = code[at.min(code.len())..].find(';').map(|semi| at + semi) else {
            return false;
        };
        let at = at + (code[at..semi].len() - code[at..semi].trim_start().len());
        let end = at + code[at..semi].trim_end().len();
        at < end && self.is_call(line, &code, at, end) && self.sets_xmm0(line, (at, end), size)
    }

    /// Whether XMM0 after the call that is all of `at..end` of `line` holds
    /// what the callee returned in its low `size` bytes. A compiler that
    /// knows its callee keeps values in registers the callee leaves alone
    /// (GCC's `-fipa-ra`, MSVC with link-time code generation), and then
    /// XMM0 is what the caller put there before the call. So: the callee's
    /// prototype says it, or the callee is one the compiler cannot have seen
    /// (another image's, or called through a pointer), or the function's
    /// last act is to jump to it, so that its result is the function's.
    fn sets_xmm0(&self, line: &SourceLine, (at, end): (usize, usize), size: u64) -> bool {
        let Some(token) = line
            .tokens
            .iter()
            .filter(|token| (at..end).contains(&(token.start as usize)))
            .find(|token| called(token).is_some())
        else {
            return true;
        };
        let Some(address) = called(token) else {
            return false;
        };
        match self.callee_signature(address) {
            Some(signature) => self.returned_in_xmm0(&signature, size),
            None => {
                line.text.trim_end().ends_with("/* tail call */")
                    || token.kind == TokenKind::Import && !self.bound_callees.contains_key(&address)
            }
        }
    }

    /// Note where `line` uses what a call of a function that returns `void`,
    /// or a float in XMM0, left in RAX ([`Applied::unproven`]): GCC and MSVC
    /// keep a value there over a call they know leaves RAX alone, as
    /// [`Self::sets_xmm0`] says of XMM0. Over one of a `void` function that
    /// overwrites RAX nothing is kept ([`Self::loses`]), and the text is
    /// right: the value is what the callee left there, as `this` from a
    /// constructor of MSVC, whose PDB says `void`. In a function that
    /// returns nothing the text is right too where it takes a number, from
    /// XMM0, of a callee without a prototype that overwrites XMM0. A call of
    /// a function whose prototype returns a float never is: C converts the
    /// number. `own`: the prototype of the function shown.
    /// `whole`: every line of the function, and which one `line` is.
    fn void_result(
        &self,
        line: &SourceLine,
        own: Option<&Signature>,
        whole: Option<(&[SourceLine], usize)>,
    ) {
        let returns = own.map(|own| own.ret.is_some());
        for (address, start) in direct_calls(line) {
            let signature = self.callee_signature(address);
            let float = signature
                .as_ref()
                .is_some_and(|signature| self.float_result(signature).is_some());
            if signature.as_ref().is_some_and(|signature| {
                signature.ret.is_some() && !float || self.is_library_copy(address, signature)
            }) {
                continue;
            }
            let Some(code) = operand::code(&line.text) else {
                continue;
            };
            let before = code[..start].trim_end();
            // `float v1 = f(p);` takes XMM0.
            let taken = before
                .strip_suffix('=')
                .and_then(|target| target.split_whitespace().next_back())
                .and_then(|name| self.spellings.get(name))
                .is_some_and(|spelling| matches!(value::spelled(spelling), Kind::Float(_)));
            let number = taken
                && signature.is_none()
                && returns == Some(false)
                && self.loses(address, argument_losses::FLOAT_RESULT);
            let used = if float {
                before.ends_with("_t)")
                    || before.ends_with("_t*)")
                    || before.ends_with("return")
                        && own.is_some_and(|own| self.returns_in_rax(own) != Some(false))
                    || before
                        .strip_suffix('=')
                        .and_then(|target| target.split_whitespace().next_back())
                        .and_then(|name| self.spellings.get(name.trim_start_matches('*')))
                        .is_some_and(|spelling| {
                            // `auto`: what the call leaves in RAX, beside
                            // `__result_xmm0()`.
                            spelling == "auto" || value::spelled(spelling) == Kind::Integer
                        })
            } else if before.ends_with("return") {
                // Without a prototype of its own the text says that the
                // function returns what this one, known to return nothing,
                // leaves; under `auto`, only that it ends in the call.
                returns.unwrap_or_else(|| {
                    signature.is_some() && !whole.is_some_and(|(lines, _)| forwards(lines))
                }) && (signature.is_some()
                    || own.is_none_or(|own| self.returns_in_rax(own) != Some(false)))
            } else {
                before.ends_with([
                    '=', '+', '-', '*', '/', '%', '&', '|', '^', '<', '>', '?', ',',
                ]) || before.ends_with('(')
                    || before.ends_with("*)")
                    || before.ends_with("_t)")
            };
            if used
                && self.unproven.get().is_none()
                && !whole.is_some_and(|(lines, index)| {
                    never_read(lines, index, start, returns == Some(false))
                })
                && !number
                && (float || !self.loses(address, argument_losses::RESULT))
            {
                self.unproven.set(Some(match signature {
                    None => UNKNOWN_RESULT,
                    Some(_) if float => RAX_KEPT,
                    Some(_) => VOID_RESULT,
                }));
            }
        }
    }

    /// Whether identical code folding merged the function shown with one of
    /// another return type, so that its name's prototype may not be its own.
    fn return_folded(&self) -> bool {
        self.set
            .get(store::SIGNATURE, &annotations::address_key(self.entry))
            .is_some_and(|entry| store::unpack(&entry.value)["folded_return_differs"] == true)
    }

    /// Whether `address` is a copy or fill function of the C library that a
    /// PDB says no more of than `void memcpy(void)`, its form for a routine
    /// in assembly: C has it return its destination.
    fn is_library_copy(&self, address: u64, signature: &Signature) -> bool {
        signature.ret.is_none()
            && signature.params.is_empty()
            && self
                .set
                .function_name(address)
                .map(str::to_owned)
                .or_else(|| self.function_name(address))
                .is_some_and(|name| ["memcpy", "memmove", "memset"].contains(&name.as_str()))
    }

    /// Whether `at..end` of the line is a call of a function, whose own
    /// result the expression is: a direct one, or one through a pointer
    /// (`((*v1)(x))`).
    fn is_call(&self, line: &SourceLine, code: &str, mut at: usize, mut end: usize) -> bool {
        while code[at..end].starts_with('(')
            && operand::enclosing(code, at + 1, at + 1) == Ok(Some((at, end - 1)))
        {
            (at, end) = (at + 1, end - 1);
            // `((*f)(x)   )`: a comment stood there.
            end -= code[at..end].len() - code[at..end].trim_end().len();
        }
        if !code[at..end].ends_with(')') || !operand::operators(code, at, end).is_empty() {
            return false;
        }
        let Ok(Some((open, _))) = operand::enclosing(code, end - 1, end - 1) else {
            return false;
        };
        if open <= at {
            return false;
        }
        // Through a pointer: what is called is an expression in
        // parentheses, not a conversion.
        if code[at..open].ends_with(')') {
            return code[at..].starts_with("((") || code[at..].starts_with("(*");
        }
        line.tokens.iter().any(|token| {
            matches!(token.kind, TokenKind::Function | TokenKind::Import)
                && token.start as usize + usize::from(token.len) == open
        }) && code[at..open].bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'~' | b'.' | b'$' | b'@')
        })
    }

    /// The edit that shows the typed `float` or `double` parameter `ident`
    /// (an XMM register or a stack slot) at `start`, where the code reads
    /// the scalar alone: by its name where the stored text declares the
    /// register as the value (`float xmm0`) or reads the low lane as one
    /// (`_mm_cvtss_f32(xmm0)`, `*(double*)&stack_28`), as its bits
    /// converted to the integer type the stored text declares the register
    /// with where it reads bits within the scalar's width
    /// (`(uint32_t)((uint128_t)__float_bits(f)) >> 0x17`). Any other read
    /// keeps the register: the lanes or bytes above the scalar are the
    /// caller's data, which the convention leaves unspecified.
    fn float_use(&self, text: &str, start: usize, ident: &str, shown: &str) -> Option<LineEdit> {
        if !self.typed_params.contains(&ident)
            || !(ident.starts_with("xmm") || ident.starts_with("stack_"))
        {
            return None;
        }
        let ty = self.strip(&self.vars.get(ident)?.ty);
        let bits = match ty {
            Ty::Base {
                encoding: Encoding::Float,
                size: 4,
                ..
            } => "__float_bits",
            Ty::Base {
                encoding: Encoding::Float,
                size: 8,
                ..
            } => "__double_bits",
            _ => return None,
        };
        let spelled = self.stored_params.get(ident)?;
        let end = start + ident.len();
        // A stack slot read as the value: `*(double*)&stack_28`.
        let lane = if bits == "__float_bits" {
            "*(float*)&"
        } else {
            "*(double*)&"
        };
        if text[..start].ends_with(lane) {
            return Some(LineEdit {
                start: start - lane.len(),
                end,
                text: shown.to_owned(),
                kind: "parameter",
                was: text[start - lane.len()..end].to_owned(),
            });
        }
        let size = if bits == "__float_bits" { 4 } else { 8 };
        // The low lane read as the scalar through the vector type of its
        // width, from a register the stored text declares otherwise:
        // `_mm_cvtss_f32((__m128)xmm0)`.
        let through = if size == 4 {
            "_mm_cvtss_f32((__m128)"
        } else {
            "_mm_cvtsd_f64((__m128d)"
        };
        if !spelled.starts_with("__m128")
            && text[..start].ends_with(through)
            && text[end..].starts_with(')')
        {
            return Some(LineEdit {
                start: start - through.len(),
                end: end + 1,
                text: shown.to_owned(),
                kind: "parameter",
                was: text[start - through.len()..end + 1].to_owned(),
            });
        }
        // The low half of a `double` read as a `float` of these bits, where a
        // vector takes it for one of its lanes.
        let half = match spelled.as_str() {
            "__m128" => "_mm_cvtss_f32(",
            _ => "_mm_cvtss_f32((__m128)",
        };
        let lane = |at: usize| {
            text[..at].ends_with("_mm_setr_ps(")
                || text[..at].ends_with(", ") && text[..at].contains("_mm_setr_ps(")
        };
        if size == 8
            && text[..start].ends_with(half)
            && text[end..].starts_with(')')
            && lane(start - half.len())
        {
            return Some(LineEdit {
                start: start - half.len(),
                end: end + 1,
                text: format!("__float_from_bits((uint32_t){bits}({shown}))"),
                kind: "parameter",
                was: text[start - half.len()..end + 1].to_owned(),
            });
        }
        // The register itself, where the code reads more than the scalar:
        // the lanes above it are the caller's, which the name would say
        // nothing of. The header no longer declares it, so a register the
        // stored text declares as a vector or a narrower integer than its
        // 128 bits is read as that type (`(__m128)xmm0`).
        let register = LineEdit {
            start,
            end,
            text: if spelled == "uint128_t" || ident.starts_with("stack_") {
                ident.to_owned()
            } else if text[..start].ends_with(['&', '.']) || text[end..].starts_with(['[', '.']) {
                format!("(({spelled}){ident})")
            } else {
                format!("({spelled}){ident}")
            },
            kind: "register",
            was: ident.to_owned(),
        };
        if spelled.starts_with("__m128") {
            // The low lane read as the scalar: `_mm_cvtss_f32(xmm0)`.
            let scalar = if size == 4 {
                "_mm_cvtss_f32("
            } else {
                "_mm_cvtsd_f64("
            };
            if text[..start].ends_with(scalar) && text[end..].starts_with(')') {
                return Some(LineEdit {
                    start: start - scalar.len(),
                    end: end + 1,
                    text: shown.to_owned(),
                    kind: "parameter",
                    was: text[start - scalar.len()..end + 1].to_owned(),
                });
            }
            return Some(register);
        }
        // A number of the other width, which C would convert by its value: the
        // low half of a `double`, or a `float` and what stands above it.
        match (spelled.as_str(), size) {
            ("float", 8) => {
                return Some(LineEdit {
                    start,
                    end,
                    text: format!("*(float*)&{shown}"),
                    kind: "parameter",
                    was: ident.to_owned(),
                });
            }
            ("double", 4) => {
                return Some(LineEdit {
                    text: format!("_mm_cvtsd_f64((__m128d){ident})"),
                    ..register
                });
            }
            _ => {}
        }
        match self.read_of(spelled)? {
            Read::Integer { .. } => {
                // Returned as an integer no wider than it.
                if self.integer_result.is_some_and(|bytes| bytes <= size)
                    && text[..start].ends_with("return ")
                    && text[end..].starts_with(';')
                {
                    return Some(LineEdit {
                        start,
                        end,
                        text: format!("{bits}({shown})"),
                        kind: "parameter",
                        was: text[start..end].to_owned(),
                    });
                }
                // The low lane cut off: `(uint32_t)xmm1` is the bits.
                if let Some((from, whole)) = self.low_bits(text, start, size)
                    && !text[end..].starts_with(['[', '.'])
                {
                    let cast = if whole { "" } else { &text[from..start] };
                    return Some(LineEdit {
                        start: from,
                        end,
                        text: format!("{cast}{bits}({shown})"),
                        kind: "parameter",
                        was: text[from..end].to_owned(),
                    });
                }
                // The bits within the scalar's width: the register spelled
                // no wider, converted to an integer no wider first
                // (`(uint32_t)xmm0`), or an operand of a statement whose
                // place is no wider and whose low bits depend only on its
                // operands' low bits.
                let within = cast_size(spelled).is_some_and(|bytes| bytes <= size)
                    || self.within(text, start, end, size);
                if !within {
                    return Some(register);
                }
                Some(LineEdit {
                    start,
                    end,
                    text: format!("(({spelled}){bits}({shown}))"),
                    kind: "parameter",
                    was: ident.to_owned(),
                })
            }
            _ => None,
        }
    }

    /// Where the conversion before `start` that takes no more than the low
    /// `size` bytes of a register starts, and whether it takes them as they
    /// are (`(uint32_t)xmm1` of a `float`).
    fn low_bits(&self, text: &str, start: usize, size: u64) -> Option<(usize, bool)> {
        let (from, spelling) = operand::conversion(text, start)?;
        let bytes = operand::integer(spelling).filter(|bytes| *bytes <= size)?;
        Some((from, bytes == size && spelling.starts_with("uint")))
    }

    /// The clause that says which `float` or `double` parameter each XMM
    /// register or stack slot holds that `edits` show as itself beside a
    /// header that declares the parameter by its name (`v2 = xmm2;` under
    /// `f(int a, int b, double x)`): the text sets it nowhere, so nothing
    /// else would tie the two. None where there is no such read. A register
    /// the stored header does not declare is in the clause of those the
    /// caller left ([`reassume`]).
    fn register_clause(&self, edits: &[Vec<LineEdit>]) -> Option<String> {
        let mut said: Vec<String> = Vec::new();
        for edit in edits.iter().flatten() {
            if edit.kind != "register" || self.caller_left_floats.contains_key(&edit.was) {
                continue;
            }
            let Some(Ty::Base {
                encoding: Encoding::Float,
                size,
                ..
            }) = self.vars.get(&edit.was).map(|var| self.strip(&var.ty))
            else {
                continue;
            };
            let holds = format!(
                "{} holds {} in its low {} bits",
                edit.was,
                self.display(&edit.was),
                size * 8
            );
            if !said.contains(&holds) {
                said.push(holds);
            }
        }
        (!said.is_empty()).then(|| {
            format!(
                "{}, the bits above as the caller left them",
                said.join(", ")
            )
        })
    }

    /// Whether the token at `start..end` of `text` is read only for its low
    /// `bytes`: converted to an integer no wider first (`(uint32_t)xmm0`),
    /// or an operand of a statement whose place is no wider and whose low
    /// bits depend only on its operands' low bits ([`Self::truncated`]).
    fn within(&self, text: &str, start: usize, end: usize, bytes: u64) -> bool {
        text[..start]
            .strip_suffix(')')
            .and_then(|before| before.rfind('(').map(|open| &before[open + 1..]))
            .is_some_and(|spelling| {
                spelling.contains("int") && cast_size(spelling).is_some_and(|width| width <= bytes)
            })
            || self.truncated(text, start, end, bytes)
    }

    /// The edit that shows the typed integer parameter `ident` at `start`
    /// of `text` as `shown` converted to the integer type the stored text
    /// declares it with, where the prototype's type has the other
    /// signedness or another width and the conversion changes what the
    /// text computes ([`Self::exact`]): `(uint64_t)x < (uint64_t)y` for
    /// an `int64_t` the code compares unsigned, `return (uint32_t)x;` for
    /// an `int32_t` it zero-extends.
    fn integer_use(&self, text: &str, start: usize, ident: &str, shown: &str) -> Option<LineEdit> {
        let loaded = match self.retyped.get(ident) {
            Some(own::Retyped {
                own: own::Own::Enum(spelled),
                ..
            }) => Some(spelled),
            _ => None,
        };
        if loaded.is_none() && !self.typed_params.contains(&ident) {
            return None;
        }
        let ty = self.strip(&self.vars.get(ident)?.ty);
        if !matches!(
            ty,
            Ty::Base { .. }
                | Ty::Named {
                    kind: DefKind::Enum,
                    ..
                }
        ) {
            return None;
        }
        let end = start + ident.len();
        if loaded.is_none() && self.placed.contains(ident) {
            let after = text[end..].trim_start();
            return (!after.starts_with('=') || after.starts_with("==")).then(|| LineEdit {
                start,
                end,
                text: format!("(({}){shown})", c::render(&ty, "")),
                kind: "parameter",
                was: ident.to_owned(),
            });
        }
        let before = crate::decompile::guesses::before_mark(&text[..start]).trim_end();
        let argument = (before.ends_with(',')
            || before.strip_suffix('(').is_some_and(|call| {
                call.ends_with(|last: char| last.is_ascii_alphanumeric() || last == '_')
            }))
            && text[end..].trim_start().starts_with([')', ',']);
        // Under the stored header too: `q(h)` for a `uint64_t h` hands on
        // what the caller made of a `short`.
        if self.header == Header::Stored
            && loaded.is_none()
            && argument
            && self.abi.name == "sysv-x86_64"
            && let Some(size) = self.size_of(&ty)
            && size < 4
            && self
                .spellings
                .get(ident)
                .and_then(|spelled| cast_size(spelled))
                .is_none_or(|read| read > size)
        {
            self.extension_assumed.set(true);
        }
        let spelled = loaded.or_else(|| self.stored_params.get(ident))?;
        let read = self.read_of(spelled)?;
        if !matches!(read, Read::Integer { .. }) {
            return None;
        }
        // A register or stack slot the code reads beyond the bytes the
        // convention defines stays as it is: the bytes above are the
        // caller's. System V callers extend an argument narrower than 32
        // bits to 32 (what the compilers rely on), Microsoft x64 callers
        // nothing.
        if loaded.is_none()
            && matches!(self.abi.name, "sysv-x86_64" | "win64")
            && let Some(size) = self.size_of(&ty)
        {
            let defined = if self.abi.name == "sysv-x86_64" {
                size.max(4)
            } else {
                size
            };
            let beyond = |bytes: u64| {
                cast_size(spelled).is_some_and(|read| read > bytes)
                    && !self.within(text, start, end, bytes)
                    && !self.narrowed(text, start, end, bytes)
                    && !own::shifted_out(text, start, end, 8 * bytes)
                    && !(matches!(spelled.as_str(), "uint64_t" | "int64_t")
                        && own::shifted_up(text, start, end, 8 * bytes))
            };
            // Bytes above the parameter's that the line cuts off again
            // before they reach anything (`(uint8_t)(c ^ 1)`, `c & 0x3f`, a
            // `return` of a `uint8_t` prototype) do not matter: whatever
            // the caller left there, the line computes the same.
            if defined > size
                && !beyond(defined)
                && beyond(size)
                && !self.narrowed(text, start, end, size)
            {
                self.extension_assumed.set(true);
            }
            // The register handed on whole to a call: the callee (of a
            // narrow parameter) reads what the caller extended.
            if defined > size && argument && cast_size(spelled).is_some_and(|read| read > size) {
                self.extension_assumed.set(true);
            }
            if beyond(defined) {
                return Some(LineEdit {
                    start,
                    end,
                    text: if spelled == "uint64_t" || ident.starts_with("stack_") {
                        ident.to_owned()
                    } else if text[..start].ends_with(['&', '.']) {
                        format!("(({spelled}){ident})")
                    } else {
                        format!("({spelled}){ident}")
                    },
                    kind: "register",
                    was: ident.to_owned(),
                });
            }
        }
        let converted = self.exact(text, start, end, shown.to_owned(), &ty, read, spelled)?;
        (converted != shown).then(|| LineEdit {
            start,
            end,
            text: converted,
            kind: "parameter",
            was: ident.to_owned(),
        })
    }

    /// Whether the integer the parameter `ident` is shown as converts to one
    /// with the low 32 bits of its register.
    fn keeps_low_word(&self, ident: &str) -> bool {
        self.typed_params.contains(&ident)
            && self.vars.get(ident).is_some_and(|var| {
                let ty = self.strip(&var.ty);
                let integer = match ty {
                    Ty::Base { encoding, .. } => {
                        matches!(encoding, Encoding::Signed | Encoding::Unsigned)
                    }
                    Ty::Named { kind, .. } => kind == DefKind::Enum,
                    _ => false,
                };
                integer && matches!(self.size_of(&ty), Some(4 | 8))
            })
    }

    /// How the bytes are read when the stored text spells their type
    /// `spelling` (`uint32_t`, `int16_t`, `float`, `uint32_t *`).
    fn read_of(&self, spelling: &str) -> Option<Read> {
        let spelling = spelling.trim();
        if let Some(base) = spelling.strip_suffix('*') {
            let base = base.trim_end();
            let step = if base == "void" {
                1
            } else if base.ends_with('*') {
                u64::from(self.abi.pointer_size)
            } else if base.starts_with("struct s_") {
                return Some(Read::Pointer { step: None });
            } else {
                fields::spelling_bytes(base)?
            };
            return Some(Read::Pointer { step: Some(step) });
        }
        fields::spelling_bytes(spelling)?;
        Some(match spelling {
            "float" | "double" => Read::Float,
            "char" => Read::Integer { signed: true },
            "bool" => Read::Integer { signed: false },
            _ if spelling.starts_with("int") => Read::Integer { signed: true },
            _ if spelling.starts_with("uint") => Read::Integer { signed: false },
            _ => return None,
        })
    }

    /// The name of the type a pointer to `to` points to, typedefs and
    /// qualifiers followed.
    fn pointee_name(&self, to: &Ty) -> String {
        c::render(&self.canonical(to, 0), "").trim().to_owned()
    }

    /// Leaves one of two `edits` of the line `text` that overlap. A pass
    /// that makes such edits is at fault: the text is not proven then.
    fn apart(&self, text: &str, edits: &mut Vec<LineEdit>) {
        if !overlaps::settle(text, edits) && self.unproven.get().is_none() {
            self.unproven.set(Some(overlaps::LOST));
        }
    }

    /// Convert the pointers of the line `text` that step by one byte where
    /// C has no sum or difference for them ([`value::unfit`]):
    /// `field_8 - s->cur` for an integer `field_8` is
    /// `field_8 - (uint64_t)s->cur`.
    fn settle_sums(&self, text: &str, edits: &mut Vec<LineEdit>) {
        let mut pointers = self.plain.take();
        if pointers.is_empty() || !text.contains(" - ") && !text.contains(" + ") {
            return;
        }
        let Some(code) = operand::code(text) else {
            return;
        };
        // The variables the text itself declares as pointers to bytes.
        for (name, decl) in &self.decls {
            if let Some(fields::Declared::Pointer { element, bytes: 1 }) = &decl.declared
                && !self.own_declaration(name)
            {
                for (start, _) in code.match_indices(name.as_str()) {
                    let end = start + name.len();
                    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
                    if !code[..start].ends_with(word) && !code[end..].starts_with(word) {
                        pointers.push(value::Pointer {
                            start,
                            end,
                            to: element.clone(),
                            converted: None,
                        });
                    }
                }
            }
        }
        for index in value::unfit(&code, &pointers) {
            let pointer = &pointers[index];
            let Some(converted) = pointer.converted.clone() else {
                continue;
            };
            // A call's conversion stands before it.
            let (start, end) = if converted == INTEGER_CAST {
                (pointer.start, pointer.start)
            } else {
                (pointer.start, pointer.end)
            };
            // An edit around this place shows no pointer here, as where a
            // callee's prototype leaves the argument out.
            if edits.iter().any(|edit| {
                edit.start < end && start < edit.end && (edit.start, edit.end) != (start, end)
            }) {
                continue;
            }
            match edits
                .iter_mut()
                .find(|edit| start < end && (edit.start, edit.end) == (start, end))
            {
                Some(edit) => edit.text = converted,
                None => edits.push(LineEdit {
                    start,
                    end,
                    text: converted,
                    kind: "parameter",
                    was: text[start..end].to_owned(),
                }),
            }
        }
        edits.sort_by_key(|edit| (edit.start, edit.end));
    }

    /// The conversion before a call of a function whose prototype returns a
    /// pointer, where the text computes with the address it returns:
    /// `(uint64_t)pick(s, n) + 0x40`. `name` is the callee's name in `text`.
    fn pointer_result(
        &self,
        text: &str,
        name: (usize, usize),
        signature: &Signature,
    ) -> Option<LineEdit> {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return None;
        }
        let Ty::Pointer {
            to,
            reference: false,
            ..
        } = self.strip(signature.ret.as_ref()?)
        else {
            return None;
        };
        let (_, close) = argument_list(text, name.1)?;
        // Without the note after the call (`/* arguments inferred */`).
        let text = operand::code(text)?;
        let text = text.as_str();
        let start = call_start(text, name.0);
        let end = close + 1;
        if self.step_of(&to) == Some(1) {
            if self.byte_pointer_stands(text, start, end) {
                self.plain.borrow_mut().push(value::Pointer {
                    start,
                    end,
                    to: self.pointee_name(&to),
                    converted: Some(INTEGER_CAST.to_owned()),
                });
                return None;
            }
        } else {
            value::reaches_arithmetic(text, start, end).then_some(())?;
        }
        Some(LineEdit {
            start,
            end: start,
            text: INTEGER_CAST.to_owned(),
            kind: "call_result",
            was: String::new(),
        })
    }

    /// The bytes C steps a pointer to `pointee` by.
    fn step_of(&self, pointee: &Ty) -> Option<u64> {
        match self.strip(pointee) {
            Ty::Void => Some(1),
            other => self.size_of(&other).filter(|size| *size > 0),
        }
    }

    /// `member`, of type `ty`, shown at `start..end` of `text` where the
    /// stored text reads its bytes as `read` (spelled `spelled`), so the
    /// expression keeps the value and type the stored text gives it: a
    /// member of the other signedness, or an enumeration, is converted to
    /// the spelled type; a pointer the text computes with is converted to
    /// it (C would step by the member's pointee, the text steps by
    /// `read`'s); an array, a structure, a float read as an integer (or
    /// the reverse) or anything else is read through its address. Where the expression is updated, the update goes
    /// through the address in the spelled type. None when the member
    /// cannot stand for the bytes.
    fn exact(
        &self,
        text: &str,
        start: usize,
        end: usize,
        member: String,
        ty: &Ty,
        read: Read,
        spelled: &str,
    ) -> Option<String> {
        // The operand of `&` is the object, no value: a conversion of it
        // would name none (`*(uint8_t*)&s->flags`).
        if matches!(read, Read::Integer { .. } | Read::Float) && text[..start].ends_with('&') {
            // What begins with a table's address is the object that has it.
            if let Some(object) = member.strip_suffix(virtuals::TABLE) {
                return Some(match object.strip_suffix("->") {
                    Some(pointer) => format!("*{pointer}"),
                    None => object.strip_suffix('.').unwrap_or(&member).to_owned(),
                });
            }
            return Some(member);
        }
        enum Fit {
            Same,
            Convert,
            ConvertComputed,
            /// Converted wherever it stands.
            ConvertValue,
            Through,
        }
        let fit = match (read, self.strip(ty)) {
            (Read::Float, Ty::Base { encoding, .. }) if encoding == Encoding::Float => Fit::Same,
            (Read::Float, _)
            | (
                Read::Integer { .. },
                Ty::Base {
                    encoding: Encoding::Float,
                    ..
                },
            ) => Fit::Through,
            (Read::Integer { signed }, Ty::Base { encoding, .. }) => match encoding {
                // Another width converts whatever the signedness.
                _ if cast_size(spelled).is_some_and(|read| self.size_of(ty) != Some(read)) => {
                    match encoding {
                        Encoding::Signed
                        | Encoding::SignedChar
                        | Encoding::Unsigned
                        | Encoding::UnsignedChar
                        | Encoding::Bool => Fit::Convert,
                        _ => Fit::Through,
                    }
                }
                Encoding::Signed | Encoding::SignedChar if signed => Fit::Same,
                Encoding::Unsigned | Encoding::UnsignedChar | Encoding::Bool if !signed => {
                    Fit::Same
                }
                Encoding::Signed
                | Encoding::SignedChar
                | Encoding::Unsigned
                | Encoding::UnsignedChar
                | Encoding::Bool => Fit::Convert,
                _ => Fit::Through,
            },
            (
                Read::Integer { .. },
                Ty::Named {
                    kind: DefKind::Enum,
                    ..
                },
            ) => Fit::Convert,
            (Read::Integer { signed }, Ty::Pointer { to, .. }) => {
                if signed {
                    Fit::Convert
                } else if self.step_of(&to) == Some(1) {
                    if self.byte_pointer_stands(text, start, end) {
                        self.plain.borrow_mut().push(value::Pointer {
                            start,
                            end,
                            to: self.pointee_name(&to),
                            converted: Some(format!("({spelled}){member}")),
                        });
                        Fit::Same
                    } else {
                        Fit::ConvertValue
                    }
                } else {
                    Fit::ConvertComputed
                }
            }
            (Read::Pointer { step }, Ty::Pointer { to, .. }) => {
                if step.is_none() || step == self.step_of(&to) {
                    Fit::Same
                } else {
                    Fit::ConvertComputed
                }
            }
            (Read::Pointer { .. }, _) => return None,
            _ => Fit::Through,
        };
        if matches!(read, Read::Integer { .. })
            && self.floating(ty)
            && let Some(size) = self.size_of(ty)
        {
            self.float_reads.borrow_mut().push(FloatRead {
                start,
                end,
                size,
                member: member.clone(),
            });
        }
        self.places.borrow_mut().push(own::Place {
            start,
            end,
            member: member.clone(),
            ty: ty.clone(),
            read,
            bytes: match read {
                Read::Pointer { .. } => u64::from(self.abi.pointer_size),
                _ => fields::spelling_bytes(spelled).unwrap_or(0),
            },
        });
        // `&*p` is `p`.
        let pointer = member.strip_prefix('*').filter(|name| {
            self.vars.iter().any(|(ident, var)| {
                // A variable given a reference is declared as a pointer.
                matches!(self.strip(&var.ty), Ty::Pointer { reference, .. }
                    if !reference || self.retyped.contains_key(ident))
                    && self.display(ident) == *name
            })
        });
        let through = || match pointer {
            Some(pointer) => format!("*({spelled} *){pointer}"),
            None => format!("*({spelled}*)&{member}"),
        };
        let converted = |indexed: bool| {
            if indexed {
                format!("(({spelled}){member})")
            } else {
                format!("({spelled}){member}")
            }
        };
        // A declaration names the variable; its uses are converted where
        // they stand.
        if declarator(text, start, end) {
            return Some(member);
        }
        let standing = standing(text, start, end);
        if matches!(read, Read::Integer { .. })
            && matches!(
                self.strip(ty),
                Ty::Base {
                    encoding: Encoding::Bool,
                    ..
                }
            )
        {
            let shared = self
                .shared_bools
                .contains(&bool_place(&member).map(str::to_owned));
            self.bools.borrow_mut().push(BoolAccess {
                shared,
                start,
                end,
                through: through(),
                member: member.clone(),
                memory: !self.typed_params.contains(&&text[start..end]),
                standing,
            });
        } else if let Some((one, two)) = crate::decompile::bool_keys(&member) {
            self.no_bools
                .borrow_mut()
                .extend([Some(one), two].into_iter().flatten());
        }
        // An integer cast no wider than the read already gives the bits
        // whatever the member's signedness.
        if matches!(fit, Fit::Convert)
            && let Some(cast) = text[..start]
                .strip_suffix(')')
                .and_then(|rest| rest.rsplit_once('('))
                .and_then(|(_, cast)| cast_size(cast).filter(|_| cast.contains("int")))
            && cast_size(spelled).is_some_and(|read| cast <= read)
        {
            return Some(member);
        }
        // Stored into a place of the read's width through operators whose
        // low bits do not depend on signedness: the same bits either way.
        if matches!(fit, Fit::Convert)
            && cast_size(spelled).is_some_and(|read| {
                // C computes with a narrower type in fewer bits
                // (`c << 32`, `c * d`): only those of the type are right.
                let bytes = self.size_of(ty).map_or(read, |size| size.min(read));
                // A line of its own alone: `T v = s->a * s->b;` keeps the
                // conversion, without which the product is one of `int`s.
                let anywhere =
                    self.settles_signs() && self.typed_params.contains(&&text[start..end]);
                self.cut_off(text, start, end, bytes, anywhere)
            })
        {
            return Some(member);
        }
        // A pointer the text reads through as an integer (`(*p)(...)`)
        // reads at the same address.
        if matches!(fit, Fit::ConvertComputed)
            && matches!(read, Read::Integer { .. })
            && unary_star(&text[..start])
        {
            return Some(member);
        }
        // `uint32_t *v = s->first;` is no C++ for a `struct item *first`.
        if matches!(read, Read::Pointer { .. })
            && standing == Standing::Read
            && self.given_another(text, (start, end), &member, ty, spelled)
        {
            return Some(converted(false));
        }
        Some(match (fit, standing) {
            (Fit::Same, _) => member,
            (Fit::Through, _) => through(),
            (
                Fit::Convert | Fit::ConvertComputed | Fit::ConvertValue,
                Standing::Computed(PointerUse::Updated),
            ) => through(),
            (
                Fit::Convert | Fit::ConvertComputed | Fit::ConvertValue,
                Standing::Computed(PointerUse::Indexed),
            ) => converted(true),
            (Fit::ConvertValue, _) => converted(false),
            (Fit::Convert | Fit::ConvertComputed, Standing::Computed(PointerUse::Value)) => {
                converted(false)
            }
            (Fit::Convert | Fit::ConvertComputed, Standing::Stored) => member,
            (Fit::Convert, Standing::Read) => converted(false),
            (Fit::ConvertComputed, Standing::Read) => member,
        })
    }

    /// Whether the pointer `member` of type `ty` at `place` of `text`, which
    /// the stored text reads as `spelled`, is all that a variable gets that
    /// the text goes on declaring as `spelled`, while it points to something
    /// else. The address of a table shows as `uint64_t *v = p->__vftable;`, but
    /// not through what was kept in the frame: there the stored line had the
    /// right type.
    fn given_another(
        &self,
        text: &str,
        (start, end): (usize, usize),
        member: &str,
        ty: &Ty,
        spelled: &str,
    ) -> bool {
        let (Some(element), Ty::Pointer { to, .. }) = (spelled.strip_suffix('*'), self.strip(ty))
        else {
            return false;
        };
        let element = element.trim_end();
        let Some(name) =
            (text[..start].strip_suffix(" = ")).and_then(|before| before.rsplit([' ', '*']).next())
        else {
            return false;
        };
        let whole = without_comments(&text[end..]).is_some_and(|rest| rest.trim() == ";");
        let stored = (self.decls.get(name)).is_some_and(|decl| {
            matches!(&decl.declared, Some(fields::Declared::Pointer { element: other, .. })
                if other == element)
        });
        if !whole || !stored || self.retyped.contains_key(name) {
            return false;
        }
        if member.ends_with(virtuals::TABLE) {
            let kept: Vec<String> = self.kept.iter().map(|kept| self.display(kept)).collect();
            return (member.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
                .any(|word| kept.iter().any(|kept| kept == word));
        }
        let same = match self.strip(&to) {
            Ty::Base { encoding, .. } => {
                self.size_of(&to) == fields::spelling_bytes(element)
                    && match encoding {
                        Encoding::Float => matches!(element, "float" | "double"),
                        Encoding::Signed | Encoding::SignedChar => element.starts_with("int"),
                        _ => element.starts_with("uint"),
                    }
            }
            _ => false,
        };
        !same
    }

    /// Whether a pointer that steps by one byte may stand at `start..end` of
    /// `text`, where the stored text computes with its address as an unsigned
    /// integer ([`operand::pointer_stands`]).
    fn byte_pointer_stands(&self, text: &str, start: usize, end: usize) -> bool {
        // An update in place: only a step takes a pointer.
        if pointer_use(text, start, end) == Some(PointerUse::Updated) {
            let after = &text[end..];
            return text[..start].ends_with(['+', '-'])
                || ["++", "--", " += ", " -= "]
                    .iter()
                    .any(|update| after.starts_with(update));
        }
        let whole = |term: &str| {
            if operand::number(term).is_some() {
                return true;
            }
            if let Some((spelling, _)) =
                term.strip_prefix('(').and_then(|rest| rest.split_once(')'))
            {
                return operand::integer(spelling).is_some();
            }
            if !is_identifier(term) {
                return false;
            }
            match self.typed_params.iter().find(|param| **param == term) {
                Some(param) => self
                    .vars
                    .get(*param)
                    .is_some_and(|var| matches!(self.strip(&var.ty), Ty::Base { .. })),
                // `v1` is declared by the text and keeps its declaration.
                None => term.starts_with('v') && self.integer_vars.contains(term),
            }
        };
        // `(v2 + (uint64_t)n * 4)`: a sum of integers.
        let shown_as_integer = |term: &str| {
            let sum = |inner: &str| {
                let operators = operand::operators(inner, 0, inner.len());
                let mut from = 0;
                !operators.is_empty()
                    && operators
                        .iter()
                        .map(|operator| (operator.at, operator.end(), operator.text))
                        .chain([(inner.len(), inner.len(), "+")])
                        .all(|(at, end, text)| {
                            let part = inner[from..at].trim();
                            from = end;
                            // A conversion of part of the sum only.
                            matches!(text, "+" | "-" | "*") && whole(part)
                        })
            };
            whole(term)
                || (term.strip_prefix('('))
                    .and_then(|rest| rest.strip_suffix(')'))
                    .is_some_and(sum)
        };
        operand::code(text).is_some_and(|code| {
            operand::pointer_stands(
                &code,
                start,
                end,
                u64::from(self.abi.pointer_size),
                &shown_as_integer,
            )
        })
    }

    /// Whether `start..end` of `text` is an operand of a statement
    /// `place = expression;` whose place is at most `bytes` wide and whose
    /// expression uses only operators whose result's low bits do not
    /// depend on the signedness of their operands (`+ - * & | ^ <<`, and
    /// integer conversions): no comparison, division, right shift, float
    /// conversion or call. A value that goes into an address, an index or a
    /// shift count on the way is used whole ([`operand::used_whole`]).
    fn truncated(&self, text: &str, start: usize, end: usize, bytes: u64) -> bool {
        // Only the readable view settles the sums of an `int` parameter
        // afterwards ([`Self::settle_signs`]).
        self.cut_off(text, start, end, bytes, self.settles_signs())
    }

    /// [`truncated`](Self::truncated); only where `anywhere` also in a
    /// variable's declaration, in a plain variable, behind a condition and
    /// beside a group in parentheses that computes with other operators.
    fn cut_off(&self, text: &str, start: usize, end: usize, bytes: u64, anywhere: bool) -> bool {
        let first = match anywhere {
            true => unconditional(text),
            false => text.len() - text.trim_start().len(),
        };
        let (at, from) = if let Some(value) = text[first..].strip_prefix("return ") {
            let value = value.strip_prefix("/*?*/ ").unwrap_or(value);
            (first, text.len() - value.len())
        } else {
            match text[first..].find(" = ").map(|at| first + at) {
                Some(at) => (at, at + 3),
                None => return false,
            }
        };
        let Some(rest) = text[from..].trim_end().strip_suffix(';') else {
            return false;
        };
        if start < from || end > from + rest.len() {
            return false;
        }
        // An address, an index or a shift count takes the whole value.
        if operand::code(text).is_none_or(|code| operand::used_whole(&code, start, end, bytes)) {
            return false;
        }
        // Without the printer's notes (`/* 0x4010 */`).
        let (Some(place), Some(rest)) =
            (without_comments(&text[first..at]), without_comments(rest))
        else {
            return false;
        };
        let place = place.trim();
        let rest = rest.as_str();
        let width = if from != at + 3 {
            self.return_bytes
        } else if let Some(spelling) = place
            .strip_prefix("*(")
            .and_then(|inner| inner.split_once("*)"))
            .map(|(spelling, _)| spelling)
        {
            operand::integer(spelling)
        } else if place == text[start..end].trim() {
            Some(bytes)
        } else if let Some((spelling, _)) =
            (place.split_once(' ')).filter(|(_, name)| anywhere && is_identifier(name))
        {
            // Declared where it is given its first value.
            operand::integer(spelling)
        } else if let Some((base, field)) = place
            .rsplit_once("->")
            .filter(|(base, _)| is_identifier(base))
        {
            // A field of an inferred structure.
            self.inferred(base, field)
                .filter(|(_, read)| matches!(read, Read::Integer { .. }))
                .map(|(size, _)| size)
        } else {
            self.named_widths
                .get(place)
                .filter(|(_, read)| matches!(read, Read::Integer { .. }))
                .map(|(size, _)| *size)
                .or_else(|| {
                    let spelling = self.spellings.get(place).filter(|_| anywhere)?;
                    operand::integer(spelling)
                })
        };
        if !width.is_some_and(|width| width <= bytes) {
            return false;
        }
        // Widening and narrowing keep the low bits; a call, a float
        // conversion or an operator that reads high bits does not.
        // In parentheses beside the value they make an operand of their own,
        // whose value the type of this one does not change.
        let beside = operand::code(text)
            .filter(|_| anywhere)
            .map(|code| groups_beside(&code[from..], start - from, end - from))
            .unwrap_or_else(|| rest.to_owned());
        let operators = beside.replace("->", "").replace("<<", "");
        !operators.contains(['<', '>', '/', '%', '?', '!', '=', ','])
            && !operators.contains("&&")
            && !operators.contains("||")
            && !rest
                .match_indices('.')
                .any(|(dot, _)| rest[..dot].ends_with(|last: char| last.is_ascii_digit()))
            && !rest.contains("float")
            && !rest.contains("double")
            && !rest.match_indices('(').any(|(open, _)| {
                rest[..open].ends_with(|last: char| last.is_ascii_alphanumeric() || last == '_')
            })
    }

    /// Whether only the low `bytes` bytes of the value at `start..end` of
    /// `text` reach what the line computes. Out from the value, each
    /// pair of parentheses around it holds only operators whose result's
    /// low bits depend on their operands' low bits alone
    /// ([`low_bits_only`]), until one of:
    /// - an integer conversion to at most `bytes` bytes of that group
    ///   (`(uint8_t)(c ^ 1)`);
    /// - a mask, `&` a constant below `1 << (8 * bytes)`, of the whole
    ///   group or statement (`(c & 0x3f)`);
    /// - the statement [`truncated`](Self::truncated) to `bytes`, or a
    ///   `return` that the prototype converts to at most `bytes` bytes.
    ///
    /// A call, a subscript, a dereference or a pointer conversion around
    /// the value on the way out uses it whole: not narrowed.
    fn narrowed(&self, text: &str, mut start: usize, mut end: usize, bytes: u64) -> bool {
        if text.contains('"') || bytes >= 8 {
            return false;
        }
        let limit = 1u64 << (8 * bytes);
        let line = text.as_bytes();
        for _ in 0..64 {
            // The innermost parentheses around `start..end`.
            let mut depth = 0usize;
            let mut open = None;
            for at in (0..start).rev() {
                match line[at] {
                    b')' => depth += 1,
                    b'(' if depth == 0 => {
                        open = Some(at);
                        break;
                    }
                    b'(' => depth -= 1,
                    _ => {}
                }
            }
            let Some(open) = open else {
                return self.truncated(text, start, end, bytes)
                    || statement(text, self.settles_signs()).is_some_and(
                        |(returned, expression)| {
                            low_bits_only(&expression)
                                && (masked(&expression, limit)
                                    || (returned
                                        && self.integer_result.is_some_and(|width| width <= bytes)))
                        },
                    );
            };
            depth = 0;
            let mut close = None;
            for (at, &byte) in line.iter().enumerate().skip(end) {
                match byte {
                    b'(' => depth += 1,
                    b')' if depth == 0 => {
                        close = Some(at);
                        break;
                    }
                    b')' => depth -= 1,
                    _ => {}
                }
            }
            let Some(close) = close else {
                return false;
            };
            // A subscript, member access or call of the group binds before
            // any cast in front of it: the whole value is used, as an
            // address or a function.
            if text[close + 1..].trim_start().starts_with(['[', '.', '('])
                || text[close + 1..].trim_start().starts_with("->")
            {
                return false;
            }
            let Some(group) = without_comments(&text[open + 1..close]) else {
                return false;
            };
            if !low_bits_only(&group) {
                return false;
            }
            if masked(&group, limit) {
                return true;
            }
            let before = text[..open].trim_end();
            if let Some(cast) = before.strip_suffix(')') {
                // A conversion of the group, or a call through a pointer.
                let Some(cast_open) = cast.rfind('(') else {
                    return false;
                };
                let spelling = cast[cast_open + 1..].trim();
                if spelling.contains('*') || !spelling.contains("int") {
                    return false;
                }
                let Some(width) = cast_size(spelling) else {
                    return false;
                };
                if width <= bytes {
                    return true;
                }
                start = cast_open;
            } else {
                // A call's argument list, a subscript, or a dereference or
                // address of the group.
                if before.ends_with(|last: char| {
                    last.is_ascii_alphanumeric() || matches!(last, '_' | ']' | '*' | '&')
                }) {
                    return false;
                }
                start = open;
            }
            end = close + 1;
        }
        false
    }

    /// `local_<hex>`, `&local_<hex>` or `g_<hex>`: a frame slot or a global
    /// the inferred-types layer names in place of `*(T*)(rsp - 0xN)` or
    /// `*(T*)0xADDR`, rewritten on the same rule as that access when its
    /// declaration on the page gives its width: the local or parameter
    /// placed at the slot with that size, the global (or its member)
    /// at the address with that size.
    fn named_place(
        &mut self,
        line_text: &str,
        original: &str,
        start: usize,
        kind: TokenKind,
    ) -> Option<LineEdit> {
        let (taken, name) = match original.strip_prefix('&') {
            Some(name) => (true, name),
            None => (false, original),
        };
        let (size, read) = *self.named_widths.get(name)?;
        let (shown, ty, kind) = match kind {
            TokenKind::Local => {
                let offset = slot_offset(name)?;
                let var = self.slots.get(&offset)?.clone();
                if self.size_of(&var.ty) != Some(size) || self.names_a_parameter(&var) {
                    return None;
                }
                self.note_type(&var.ty);
                self.note_slot(offset, &var);
                (self.shown_slot(offset, &var)?, var.ty, "local")
            }
            TokenKind::Global if !taken => {
                if self.globals.is_empty() {
                    return None;
                }
                let address = u64::from_str_radix(name.strip_prefix("g_")?, 16).ok()?;
                if let Some(label) = self.untyped_global(address) {
                    // By its own name, as the text declares it.
                    return Some(LineEdit {
                        start,
                        end: start + original.len(),
                        text: label,
                        kind: "global",
                        was: original.to_owned(),
                    });
                }
                let place = (start, start + original.len());
                let (shown, ty) = self.reading(line_text, place, Some(read), |context| {
                    context.global(address, size)
                })?;
                if let Some(edit) = self.global_target(line_text, original, start, &shown, &ty) {
                    return Some(edit);
                }
                (shown, ty, "global")
            }
            _ => return None,
        };
        // Its address steps by the same size; its value is read as the
        // declaration spells it.
        let text = if taken {
            format!("&{shown}")
        } else {
            // A pointer steps by the element the text declares it with.
            let pointer = (self.spellings.get(name))
                .filter(|spelled| kind == "global" && spelled.ends_with('*'));
            let (read, spelled) = match (read, pointer) {
                (Read::Pointer { .. }, Some(spelled)) => {
                    let element = spelled.trim_end_matches('*').trim_end();
                    let step = match element.trim_start_matches("const ") {
                        "void" => Some(1),
                        // Read through, it reads what it points to.
                        element if self.reads_through(line_text, start, original.len()) => {
                            Some(self.same_element(element, &ty).unwrap_or(0))
                        }
                        // Of a structure the text lays out itself: no other
                        // pointer reads through it alike.
                        element => Some(fields::spelling_bytes(element).unwrap_or(0)),
                    };
                    (Read::Pointer { step }, spelled.clone())
                }
                _ => (read, declared_spelling(size, read)),
            };
            self.exact(
                line_text,
                start,
                start + original.len(),
                shown,
                &ty,
                read,
                &spelled,
            )?
        };
        (text != original).then(|| LineEdit {
            start,
            end: start + original.len(),
            text,
            kind,
            was: original.to_owned(),
        })
    }

    /// Whether the text reads or writes through the pointer of `length` bytes
    /// at `start`: `*p`, `p[i]`.
    fn reads_through(&self, text: &str, start: usize, length: usize) -> bool {
        unary_star(&text[..start]) || text[start + length..].starts_with('[')
    }

    /// The bytes of `element`, where the pointer `ty` points to a number of
    /// just that kind.
    fn same_element(&self, element: &str, ty: &Ty) -> Option<u64> {
        let Ty::Pointer { to, .. } = self.strip(ty) else {
            return None;
        };
        let Ty::Base { encoding, size, .. } = self.strip(&to) else {
            return None;
        };
        let same = match self.read_of(element)? {
            Read::Float => encoding == Encoding::Float,
            Read::Integer { signed: true } => {
                matches!(encoding, Encoding::Signed | Encoding::SignedChar)
            }
            Read::Integer { signed: false } => {
                matches!(encoding, Encoding::Unsigned | Encoding::UnsignedChar)
            }
            _ => false,
        };
        (same && fields::spelling_bytes(element) == Some(size.into())).then_some(size.into())
    }

    /// `*g_140005000` of a global the text declares as a pointer to numbers
    /// and the set as one to a structure or union: the member the number is,
    /// `gu->f`.
    fn global_target(
        &mut self,
        text: &str,
        original: &str,
        start: usize,
        shown: &str,
        ty: &Ty,
    ) -> Option<LineEdit> {
        let element = (self.spellings.get(original)?.strip_suffix('*')?)
            .trim_end()
            .to_owned();
        let end = start + original.len();
        if !text[..start].ends_with('*')
            || !unary_star(&text[..start])
            || text[..start].ends_with("**")
            || text[end..].starts_with(['[', '(', '.'])
            || text[end..].starts_with("->")
            || declarator(text, start, end)
        {
            return None;
        }
        let Ty::Pointer { to, .. } = self.strip(ty) else {
            return None;
        };
        self.aggregate(&to)?;
        let size = fields::spelling_bytes(&element)?;
        let read = self.read_of(&element)?;
        let start = start - 1;
        let (member, ty) = self.reading(text, (start, end), Some(read), |context| {
            context.member(shown, &to, 0, size)
        })?;
        if self.is_bool(&ty) {
            return None;
        }
        let shown = self.exact(text, start, end, member, &ty, read, &element)?;
        Some(LineEdit {
            start,
            end,
            text: shown,
            kind: "field",
            was: text[start..end].to_owned(),
        })
    }

    /// Note the `float` or `double` the integer load `node` at `start..end`
    /// of the line reads the bits of, where it is one.
    fn float_read(&mut self, start: usize, end: usize, node: Node) {
        let Node::Deref {
            size,
            float: false,
            operand,
        } = node
        else {
            return;
        };
        let load = Node::Deref {
            size,
            float: true,
            operand,
        };
        if let Some(value) = self.eval(&load, 0)
            && value.rewritten
        {
            self.float_reads.borrow_mut().push(FloatRead {
                start,
                end,
                size,
                member: value.text,
            });
        }
    }

    /// The access through the typed variable `ident` at `start` of `text`
    /// in any form the printer writes it ([`fields::occurrence`], with the
    /// element `p + k` steps by as the text declares `p`), as the member
    /// at its offset with its width and kind of value.
    fn access(&mut self, text: &str, start: usize, ident: &str) -> Option<LineEdit> {
        let declared = match self.decls.get(ident) {
            Some(decl) => decl.declared.clone()?,
            None => fields::Declared::Integer("uint64_t".into()),
        };
        let found = fields::occurrence(text, start, ident.len(), &declared, &self.structs);
        // `T *p` declares `p`; it does not read through it.
        if text.get(found.start..start) == Some("*")
            && let Some(lead) = text[..found.start].strip_suffix(' ')
            && let Some(word) = lead.trim_end().rsplit([' ', '(', ',']).next()
            && !word.is_empty()
            && word
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            && !matches!(word, "return" | "case" | "sizeof" | "else" | "do" | "goto")
        {
            return None;
        }
        let fields::Use::Access {
            access,
            address: false,
        } = found.shown
        else {
            return None;
        };
        let spelling = access.spelling.as_str();
        if spelling.starts_with("__m128") || spelling.ends_with("128_t") {
            return None;
        }
        let bytes = fields::spelling_bytes(spelling)?;
        let ty = self.vars.get(ident)?.ty.clone();
        let pointee = match self.strip(&ty) {
            Ty::Pointer { to, .. } => *to,
            _ => return None,
        };
        let shown = self.typed_base(ident, Some(&ty));
        let base_text = if shown.contains(' ') && !shown.starts_with("((") {
            format!("({shown})")
        } else {
            shown
        };
        let read = self.read_of(spelling);
        let place = (found.start, found.end);
        let found_member = self.reading(text, place, read, |context| {
            context.member(&base_text, &pointee, access.offset, bytes)
        });
        let Some((member, member_ty)) = found_member else {
            let bytes = (access.offset, bytes);
            if let Some(edit) = self.bit_field(text, place, &base_text, &pointee, bytes) {
                return Some(edit);
            }
            let shown = self.part_place(text, place, &base_text, &pointee, bytes, spelling)?;
            return Some(part_edit(text, shown));
        };
        if spelling.ends_with('*') && !matches!(self.strip(&member_ty), Ty::Pointer { .. }) {
            return None;
        }
        let read = self.read_of(spelling)?;
        let shown = self.exact(
            text,
            found.start,
            found.end,
            member,
            &member_ty,
            read,
            spelling,
        )?;
        Some(LineEdit {
            start: found.start,
            end: found.end,
            text: shown,
            kind: "field",
            was: text.get(found.start..found.end)?.to_owned(),
        })
    }

    /// The bytes of the field `name` of the inferred structure `base` is
    /// declared to point to, and what its declared type reads them as.
    fn inferred(&self, base: &str, name: &str) -> Option<(u64, Read)> {
        let declared = self.spellings.get(base).map(String::as_str);
        self.struct_fields.get(declared, name)
    }

    /// `p->field_N` from `tokens[index]` on, where `p` has a known pointer
    /// type and `field_N` is a field of the struct-types layer whose width
    /// the definitions give: the known member at `N` of that size.
    fn inferred_field(
        &mut self,
        text: &str,
        tokens: &[&crate::decompile::tokens::Token],
        index: usize,
    ) -> Option<LineEdit> {
        let base = tokens[index];
        let start = base.start as usize;
        let arrow_at = start + usize::from(base.len);
        let ident = text.get(start..arrow_at)?;
        if self.struct_fields.is_empty() || !self.vars.contains_key(ident) {
            return None;
        }
        let (arrow, field) = (tokens.get(index + 1)?, tokens.get(index + 2)?);
        let field_at = arrow_at + 2;
        if arrow.kind != TokenKind::Operator
            || arrow.start as usize != arrow_at
            || text.get(arrow_at..field_at)? != "->"
            || field.kind != TokenKind::Field
            || field.start as usize != field_at
        {
            return None;
        }
        let end = field_at + usize::from(field.len);
        let name = text.get(field_at..end)?;
        let offset = i64::from_str_radix(name.strip_prefix("field_")?, 16).ok()?;
        let (size, read) = self.inferred(ident, name)?;
        // `*(uint32_t*)&p->field_18` of a `float` field: the whole field,
        // read as something else than the text declares it as.
        let cast = text[..start].strip_suffix('&').and_then(|before| {
            let (open, spelled) = operand::conversion(before, before.len())?;
            let pointee = spelled.strip_suffix('*')?.trim_end();
            let read = self.read_of(pointee)?;
            (before[..open].ends_with('*')
                && unary_star(&before[..open])
                && fields::spelling_bytes(pointee) == Some(size)
                && !matches!(read, Read::Pointer { .. }))
            .then_some((open - 1, read))
        });
        let (start, read) = cast.unwrap_or((start, read));
        let ty = self.vars.get(ident)?.ty.clone();
        let pointee = match self.strip(&ty) {
            Ty::Pointer { to, .. } => *to,
            _ => return None,
        };
        let shown = self.typed_base(ident, Some(&ty));
        let base_text = if shown.contains(' ') && !shown.starts_with("((") {
            format!("({shown})")
        } else {
            shown
        };
        let spelled = declared_spelling(size, read);
        let found = self.reading(text, (start, end), Some(read), |context| {
            context.member(&base_text, &pointee, offset, size)
        });
        let Some((member, member_ty)) = found else {
            let (place, bytes) = ((start, end), (offset, size));
            if let Some(edit) = self.bit_field(text, place, &base_text, &pointee, bytes) {
                return Some(edit);
            }
            let shown = self.part_place(text, place, &base_text, &pointee, bytes, &spelled)?;
            return Some(part_edit(text, shown));
        };
        let shown = self.exact(text, start, end, member, &member_ty, read, &spelled)?;
        Some(LineEdit {
            start,
            end,
            text: shown,
            kind: "field",
            was: text[start..end].to_owned(),
        })
    }
}

/// The edit that shows [`Context::part_place`].
fn part_edit(text: &str, (start, end, shown): (usize, usize, String)) -> LineEdit {
    LineEdit {
        start,
        end,
        text: shown,
        kind: "field",
        was: text[start..end].to_owned(),
    }
}

/// A `_Bool` the layer shows on a line.
#[derive(Debug, Clone)]
struct BoolAccess {
    /// Its place in the stored line.
    start: usize,
    end: usize,
    member: String,
    /// The byte itself: `*(uint8_t*)&s->flag`.
    through: String,
    /// In memory, not a parameter's register.
    memory: bool,
    /// A union has something else at its place.
    shared: bool,
    standing: Standing,
}

impl BoolAccess {
    fn written(&self) -> bool {
        matches!(
            self.standing,
            Standing::Stored | Standing::Computed(PointerUse::Updated)
        )
    }

    /// What tells it from other `_Bool`s: the member's own name, whatever
    /// object holds it, or a global's or local's. `None` for one reached
    /// through a pointer to `_Bool`, which may be any.
    fn place(&self) -> Option<&str> {
        bool_place(&self.member)
    }

    fn may_be(&self, raw: &[Option<String>]) -> bool {
        self.memory
            && raw.iter().any(|written| match (written, self.place()) {
                (Some(written), Some(place)) => written == place,
                _ => true,
            })
    }
}

/// [`BoolAccess::place`] of the `_Bool` shown as `member`.
fn bool_place(member: &str) -> Option<&str> {
    let last = member.rsplit_once("->").map_or(member, |(_, last)| last);
    let last = last.rsplit_once('.').map_or(last, |(_, last)| last);
    let plain = last.split_once('[').map_or(last, |(name, _)| name);
    let named = plain.len() == last.len() || last.len() < member.len();
    (named && is_identifier(plain)).then_some(plain)
}

/// A line of the function: its text as code ([`operand::code`]) and the
/// `_Bool`s on it.
struct BoolLine<'l> {
    code: Option<String>,
    accesses: &'l [BoolAccess],
}

/// Where a store goes.
#[derive(Debug, Clone)]
enum Object {
    /// The object a typed pointer points to, the offset in it (`None`: a
    /// variable one) and the bytes.
    Typed(Ty, Option<i64>, u64),
    /// The address of a global, and the bytes.
    Global(u64, u64),
}

/// Where an address points.
#[derive(Debug, Clone, PartialEq)]
enum Place {
    /// Into the object a typed pointer points to: the bytes past its start
    /// (`None`: not known), and whether a variable is added to them.
    Object(Ty, Option<i64>, bool),
    /// To a global, or past its start by a variable.
    Global(u64, bool),
    /// To a `_Bool` of the frame ([`BoolAccess::place`]).
    Local(Option<String>),
}

/// The addresses a value of the text may be ([`Context::addresses`]).
#[derive(Debug, Clone, Default)]
struct Addresses {
    places: Vec<Place>,
    /// It may be a value nothing says more of.
    unknown: bool,
    /// It may be such a value and something added to it.
    stepped: bool,
    /// The text is too deep to follow it.
    cut: bool,
    /// What C adds 1 to it as, where the text makes that known.
    step: Option<i64>,
    /// It depends on itself: a loop's.
    cyclic: bool,
}

impl Addresses {
    /// One of either.
    fn or(mut self, other: Self) -> Self {
        for place in other.places {
            if !self.places.contains(&place) {
                self.places.push(place);
            }
        }
        self.unknown |= other.unknown;
        self.stepped |= other.stepped;
        self.cut |= other.cut;
        self.cyclic |= other.cyclic;
        if self.step != other.step {
            self.step = None;
        }
        self
    }

    /// Something not known added to it.
    fn moved(mut self) -> Self {
        for place in &mut self.places {
            if let Place::Object(_, _, moved) | Place::Global(_, moved) = place {
                *moved = true;
            }
        }
        self.stepped |= self.unknown;
        self
    }
}

/// A value the text gives a variable.
struct Given {
    line: usize,
    value: (usize, usize),
    /// Added to what it holds (`v1 += 8`), or combined with it.
    updates: bool,
}

/// What the variables of a function are given, to follow an address through
/// them.
struct Origins<'l> {
    lines: &'l [SourceLine],
    codes: Vec<Option<String>>,
    given: HashMap<String, Vec<Given>>,
    found: std::cell::RefCell<HashMap<String, Addresses>>,
    /// Expressions looked at.
    steps: std::cell::Cell<usize>,
}

impl<'l> Origins<'l> {
    /// Expressions looked at before every further address may be any.
    const STEPS: usize = 20_000;

    fn new(lines: &'l [SourceLine]) -> Self {
        let codes: Vec<Option<String>> =
            lines.iter().map(|line| operand::code(&line.text)).collect();
        let mut given: HashMap<String, Vec<Given>> = HashMap::new();
        for (line, code) in codes.iter().enumerate() {
            let Some(code) = code.as_deref() else {
                continue;
            };
            for (name, value, updates) in assignments(code) {
                given.entry(name.to_owned()).or_default().push(Given {
                    line,
                    value,
                    updates,
                });
            }
        }
        Self {
            lines,
            codes,
            given,
            found: std::cell::RefCell::default(),
            steps: std::cell::Cell::new(0),
        }
    }
}

impl Origins<'_> {
    /// Whether the text takes the address of the variable `name`.
    fn address_taken(&self, name: &str) -> bool {
        self.codes.iter().flatten().any(|code| {
            code.match_indices(name).any(|(at, _)| {
                code[..at].ends_with('&')
                    && !code[..at].ends_with("&&")
                    && !code[at + name.len()..]
                        .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            })
        })
    }
}

/// Which lines of a text a call on one of them comes before.
struct Order {
    /// The blocks around each line, innermost last: the lines that open and
    /// close them.
    blocks: Vec<(usize, usize)>,
    /// A line that opens or closes a loop, by the block.
    loops: Vec<bool>,
    /// The last statement of the block returns, and nothing in it goes on
    /// after it or after a loop around it.
    leaves: Vec<bool>,
    /// A jump may go anywhere, also an exception and what goes on after it
    /// is caught.
    jumps: bool,
}

impl Order {
    fn new(codes: &[Option<String>]) -> Self {
        let mut order = Self {
            blocks: Vec::new(),
            loops: Vec::new(),
            leaves: Vec::new(),
            jumps: codes.iter().any(|code| {
                code.as_deref().is_none_or(|code| {
                    ["goto ", "catch (", "__except", "__continue_in"]
                        .iter()
                        .any(|jump| code.contains(jump))
                })
            }),
        };
        let mut open = Vec::new();
        for (index, code) in codes.iter().enumerate() {
            let code = code.as_deref().unwrap_or("").trim();
            // `{ a; b; }` on one line opens nothing.
            let (mut closes, mut opens) = (0usize, 0usize);
            for byte in code.bytes() {
                match byte {
                    b'{' => opens += 1,
                    b'}' if opens > 0 => opens -= 1,
                    b'}' => closes += 1,
                    _ => {}
                }
            }
            for _ in 0..closes {
                let Some((from, looped)) = open.pop() else {
                    continue;
                };
                let last = codes[..index].last().and_then(|code| code.as_deref());
                let last = last.unwrap_or("").trim();
                order.blocks.push((from, index));
                order
                    .loops
                    .push(looped || code.starts_with("} while ") || code.starts_with("} while("));
                let stays = (from + 1..index).all(|line| {
                    let code = codes[line].as_deref().unwrap_or("");
                    !["break", "continue"].iter().any(|jump| code.contains(jump))
                });
                order.leaves.push(
                    stays && from + 1 < index && (last.starts_with("return ") || last == "return;"),
                );
            }
            for _ in 0..opens {
                open.push((index, looped(code)));
            }
        }
        while let Some((from, looped)) = open.pop() {
            order.blocks.push((from, codes.len()));
            order.loops.push(looped);
            order.leaves.push(false);
        }
        order
    }

    /// Whether line `to` runs only before line `from`: it stands above it, no
    /// loop is around both, and each jump goes down the text.
    fn only_before(&self, codes: &[Option<String>], from: usize, to: usize) -> bool {
        let looped = (self.blocks.iter().zip(&self.loops)).any(|(&(open, close), &looped)| {
            looped && [from, to].iter().all(|line| (open..=close).contains(line))
        });
        let label = |code: &Option<String>, name: &str| {
            code.as_deref()
                .and_then(|code| code.trim_start().strip_prefix(name))
                .is_some_and(|rest| rest.starts_with(':'))
        };
        to < from
            && !looped
            && codes.iter().enumerate().all(|(at, code)| {
                let Some(code) = code else {
                    return false;
                };
                !["catch (", "__except", "__continue_in"]
                    .iter()
                    .any(|jump| code.contains(jump))
                    && code.match_indices("goto ").all(|(start, jump)| {
                        let name = &code[start + jump.len()..];
                        let name = name.split(';').next().unwrap_or(name).trim();
                        !codes[..=at].iter().any(|code| label(code, name))
                            && codes[at..].iter().any(|code| label(code, name))
                    })
            })
    }

    /// Whether what the statement on line `from` leaves is there on line
    /// `to`, other than by what stands before it on the same line.
    fn reaches(&self, codes: &[Option<String>], from: usize, to: usize) -> bool {
        if self.jumps {
            return true;
        }
        let code = |line: usize| codes[line].as_deref().unwrap_or("").trim();
        if from == to && looped(code(from)) {
            return true;
        }
        // `if (c) return f(x);`
        let leaves = |code: &str| {
            code.starts_with("return ")
                || code.starts_with("if (") && code.contains(") return ") && !code.contains('{')
        };
        if code(from).starts_with("return ") {
            return false;
        }
        // Only the call in the condition goes on: not told apart from the
        // one returned, unless the condition has none.
        if leaves(code(from))
            && let Some((condition, _)) = code(from)["if (".len()..].split_once(") return ")
            && !condition.contains('(')
        {
            return false;
        }
        let mut around: Vec<usize> = (0..self.blocks.len())
            .filter(|&block| {
                let (open, close) = self.blocks[block];
                // The line that closes one block and opens the next is in
                // the next.
                open <= from && from < close
            })
            .collect();
        around.sort_by_key(|&block| std::cmp::Reverse(self.blocks[block].0));
        let mut next = to > from;
        for block in around {
            let (open, close) = self.blocks[block];
            let looped = self.loops[block];
            if (open..close).contains(&to) || looped && to == close {
                return next || looped || {
                    // Before it in this block, and a loop further out.
                    self.in_loop(from, to)
                };
            }
            if from > open && self.leaves[block] {
                return false;
            }
            // The other branches of an `if` are not reached from this one.
            let mut end = close;
            while from > open
                && code(end.min(codes.len() - 1)).starts_with("} else")
                && let Some(&(_, after)) = self.blocks.iter().find(|&&(open, _)| open == end)
            {
                if (end..after).contains(&to) {
                    next = false;
                    break;
                }
                end = after;
            }
        }
        next
    }

    /// Whether a loop has both lines in it.
    fn in_loop(&self, one: usize, other: usize) -> bool {
        self.blocks
            .iter()
            .zip(&self.loops)
            .any(|(&(open, close), &looped)| {
                looped && (open..=close).contains(&one) && (open..=close).contains(&other)
            })
    }
}

/// Whether the call whose callee is named at `callee` on the line `index`
/// gives its value to a variable, and to nothing else, that nothing reads
/// from there on. In a function that returns nothing (`void`) its `return`s
/// may: that reads what the call happened to leave in RAX and shows no value
/// of the program.
fn never_read(lines: &[SourceLine], index: usize, callee: usize, void: bool) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let codes: Vec<Option<String>> = lines.iter().map(|line| operand::code(&line.text)).collect();
    let Some(code) = codes[index].as_deref() else {
        return false;
    };
    // `v1 = f(x);` or `uint64_t v1 = f(x);`, the first also after `if (c) `.
    let Some(target) = code[..callee].trim_end().strip_suffix('=') else {
        return false;
    };
    let lead = code.len() - code.trim_start().len();
    let condition = if code[lead..].starts_with("if (") {
        match operand::enclosing(code, lead + 4, lead + 4) {
            Ok(Some((_, close))) if close < target.len() => close + 1,
            _ => return false,
        }
    } else {
        0
    };
    let target = &target[condition..];
    let target = target.trim();
    let start = crate::ident::after_last(target, |c| !word(c));
    let (declared, name) = target.split_at(start);
    if !name.starts_with('v')
        || name.len() < 2
        || !name[1..].bytes().all(|byte| byte.is_ascii_digit())
        || !declared.is_empty()
            && !(condition == 0
                && declared.starts_with(char::is_alphabetic)
                && declared.chars().all(|c| word(c) || matches!(c, ' ' | '*')))
    {
        return false;
    }
    let Some(open) = code[callee..].find('(').map(|open| callee + open) else {
        return false;
    };
    let Ok(Some((_, close))) = operand::enclosing(code, open + 1, open + 1) else {
        return false;
    };
    if code[close + 1..].trim() != ";" {
        return false;
    }
    let order = Order::new(&codes);
    codes.iter().enumerate().all(|(to, code)| {
        let Some(code) = code.as_deref() else {
            // What this line reads is not known.
            return !lines[to].text.contains(name);
        };
        code.match_indices(name).all(|(at, _)| {
            let (before, after) = (&code[..at], &code[at + name.len()..]);
            if before.ends_with(word) || after.starts_with(word) {
                return true;
            }
            if before.ends_with('&') && !before.ends_with("&&") {
                return false;
            }
            if to == index {
                // The name itself is written, the condition and the
                // arguments read what is there before the call.
                return (condition..callee).contains(&at)
                    || !order.jumps && !order.in_loop(index, index);
            }
            let before = before.trim();
            // `return v1;`, `if (c) return v1;`
            let returned = before.rsplit(|c| !word(c)).next() == Some("return");
            if void && returned && after.trim() == ";" {
                return true;
            }
            // `v1 = x;`, `uint64_t v1;`: writes and declarations.
            let written = after.trim_start().starts_with("= ") || after.trim() == ";";
            if written
                && !returned
                && (before.is_empty()
                    || before.starts_with(char::is_alphabetic)
                        && before.chars().all(|c| word(c) || matches!(c, ' ' | '*')))
            {
                return true;
            }
            !order.reaches(&codes, index, to)
        })
    })
}

/// Whether the line `code` starts a loop.
fn looped(code: &str) -> bool {
    ["while (", "while(", "for (", "for(", "do ", "do{"]
        .iter()
        .any(|start| code.starts_with(start) || code.starts_with(&format!("}} {start}")))
}

/// The names `code` gives a value, with where it is written and whether it
/// is combined with what they hold: `v1 = x`, `uint8_t *v1 = x`, `v1 += x`,
/// `v1++`.
pub(super) fn assignments(code: &str) -> Vec<(&str, (usize, usize), bool)> {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(start) = code[at..].find(word).map(|found| at + found) {
        let end = code[start..]
            .find(|c: char| !word(c))
            .map_or(code.len(), |length| start + length);
        at = end;
        let name = &code[start..end];
        let before = &code[..start];
        if !is_identifier(name) || before.ends_with("->") || before.ends_with('.') {
            continue;
        }
        let after = &code[end..];
        if after.starts_with("++")
            || after.starts_with("--")
            || before.ends_with("++")
            || before.ends_with("--")
        {
            out.push((name, (end, end), true));
            continue;
        }
        let Some((operator, _)) = after
            .strip_prefix(' ')
            .and_then(|rest| rest.split_once(' '))
            .filter(|(operator, _)| {
                operator.ends_with('=') && !matches!(*operator, "==" | "!=" | "<=" | ">=")
            })
        else {
            continue;
        };
        // `*v1 = x` stores through it, `uint8_t *v1 = x` declares it.
        if let Some(rest) = before.strip_suffix('*') {
            let rest = rest.trim_end_matches(['*', ' ']);
            let kind = rest.rsplit(|c: char| !word(c)).next().unwrap_or("");
            if kind.is_empty() || matches!(kind, "else" | "do" | "return") {
                continue;
            }
        }
        let from = end + 1 + operator.len() + 1;
        let mut depth = 0usize;
        let to = code[from..]
            .find(|c: char| match c {
                '(' | '[' => {
                    depth += 1;
                    false
                }
                ')' | ']' if depth > 0 => {
                    depth -= 1;
                    false
                }
                ')' | ']' | ';' | ',' => depth == 0,
                _ => false,
            })
            .map_or(code.len(), |length| from + length);
        out.push((name, (from, to), operator != "="));
    }
    out
}

/// Whether the arguments that open at `open` of `code` are those of a call
/// through a pointer (`((*v1)(x))`), not a conversion's operand.
fn through_pointer(code: &str, open: usize) -> bool {
    let Some(inner) = code[..open].strip_suffix(')') else {
        return false;
    };
    match operand::enclosing(code, inner.len(), inner.len()) {
        Ok(Some((start, _))) => code[start + 1..].starts_with('*'),
        _ => false,
    }
}

/// Whether the group around `at` of `code` is what something is shifted or
/// rotated by: `a >> (v1 & 0x1f)`, `__x86_shift_left8(a, (uint8_t)(v1 & 0x1f))`.
fn shift_count(code: &str, at: usize) -> bool {
    let Ok(Some((mut open, _))) = operand::enclosing(code, at, at) else {
        return false;
    };
    loop {
        if let Some((cast, _)) = operand::conversion(code, open) {
            open = cast;
        } else if code[..open].ends_with(" (") || code[..open].ends_with("((") {
            open -= 1;
        } else {
            break;
        }
    }
    let before = code[..open].trim_end();
    if before.ends_with("<<") || before.ends_with(">>") {
        return true;
    }
    let Ok(Some((call, _))) = operand::enclosing(code, open, open) else {
        return false;
    };
    let head = &code[..call];
    let name =
        &head[crate::ident::after_last(head, |c: char| !(c.is_ascii_alphanumeric() || c == '_'))..];
    before.ends_with(',') && (name.starts_with("__x86_shift") || name.starts_with("__rotate_"))
}

/// Whether the line computes with the integer at `start..end`, compares it or
/// converts its value to a floating-point number.
fn computed_with(text: &str, start: usize, end: usize) -> bool {
    let Some(code) = operand::code(text) else {
        return false;
    };
    let (mut from, mut to) = (start, end);
    // The conversions and parentheses around it.
    while let Some((open, spelled)) = operand::conversion(&code, from)
        && cast_size(spelled).is_some()
    {
        from = open;
    }
    if code[..from].ends_with('(') && code[to..].starts_with(')') {
        (from, to) = (from - 1, to + 1);
    }
    let compared = || {
        operand::enclosing(&code, from, to)
            .ok()
            .is_some_and(|around| {
                let (first, last) =
                    around.map_or((0, code.len()), |(open, close)| (open + 1, close));
                operand::operators(&code, first, last)
                    .iter()
                    .any(|operator| {
                        matches!(operator.precedence(), operand::EQUALITY | operand::RELATION)
                            && (operator.end() <= from || operator.at >= to)
                    })
            })
    };
    matches!(pointer_use(&code, from, to), Some(PointerUse::Value))
        || compared()
        || code[..from].ends_with("(float)")
        || code[..from].ends_with("(double)")
}

/// Whether what `code` does with the byte at `from..to` is nothing a
/// compiler makes of a `_Bool`, which is 0 or 1 to it: comparing it with
/// another number, looking at its other bits, or reading it as signed.
fn read_as_byte(code: &str, mut from: usize, mut to: usize) -> bool {
    loop {
        if code[..from].ends_with('(')
            && code[to..].starts_with(')')
            && !code[..from - 1]
                .ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ')'))
        {
            (from, to) = (from - 1, to + 1);
            continue;
        }
        match operand::conversion(code, from) {
            Some((_, "int8_t" | "signed char")) => return true,
            Some((open, spelling)) if operand::integer(spelling).is_some() => from = open,
            _ => break,
        }
    }
    let before = code[..from].trim_end();
    if before.ends_with("switch") {
        return true;
    }
    // Of more than the byte (`v1 + s->flag == 2`).
    if before.ends_with(['+', '-', '*', '/', '%', '<', '>', '~', '!', '^'])
        || before.ends_with('&') && !before.ends_with("&&")
        || before.ends_with('|') && !before.ends_with("||")
        || before.ends_with("==")
        || before.ends_with("!=")
    {
        return false;
    }
    let Some((operator, rest)) = code[to..]
        .strip_prefix(' ')
        .and_then(|rest| rest.split_once(' '))
    else {
        return false;
    };
    let end = rest
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(rest.len());
    let Some(number) = operand::number(&rest[..end]) else {
        return false;
    };
    match operator {
        "==" | "!=" | "<" | ">=" => number > 1,
        "<=" | ">" => number > 0,
        // The processor's own mask of a shift count is no question for bits.
        "&" if matches!(number, 0x1f | 0x3f) && shift_count(code, from) => false,
        "&" => number & 0xff != 0xff && number & 0xfe != 0,
        ">>" => (1..8).contains(&number),
        _ => false,
    }
}

/// An assignment or update on a line ([`operand::code`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Store<'c> {
    /// What is written.
    place: (usize, usize),
    /// `=`, `+=`, ..., `++` and `--`.
    operator: &'c str,
    /// What is assigned; empty for `++` and `--`.
    value: (usize, usize),
}

/// The assignments and updates on the line `code`, at any depth, as the
/// printer writes them (`p->x = v`, `*p += v`, `v1++`). Not among them: the
/// first value of a variable where it is declared, and the names of
/// registers before arguments (`f(rdi=v1)`).
fn stores(code: &str) -> Vec<Store<'_>> {
    let bytes = code.as_bytes();
    let trimmed = |mut from: usize, to: usize| {
        let to = from + code[from..to].trim_end().len();
        from += code[from..to].len() - code[from..to].trim_start().len();
        (from, to)
    };
    // Back from `end` to where the operand of an assignment starts.
    let start_of = |end: usize| {
        let mut depth = 0usize;
        let mut from = end;
        while from > 0 {
            match bytes[from - 1] {
                b')' | b']' => depth += 1,
                b'(' | b'[' if depth == 0 => break,
                b'(' | b'[' => depth -= 1,
                b';' | b'{' | b'}' | b',' | b'?' if depth == 0 => break,
                b' ' if depth == 0 && code[..from].ends_with([':', '=']) => break,
                b' ' if depth == 0
                    && (code[..from].ends_with(": ") || code[..from].ends_with("= ")) =>
                {
                    break;
                }
                _ => {}
            }
            from -= 1;
        }
        // `if (c) *p = v;`, `else x = v;`
        loop {
            from += code[from..end].len() - code[from..end].trim_start().len();
            let text = &code[from..end];
            if let Some(word) = ["else ", "do "]
                .iter()
                .find(|word| text.starts_with(**word))
            {
                from += word.len();
            } else if let Some(word) = ["if (", "while (", "for (", "switch ("]
                .iter()
                .find(|word| text.starts_with(**word))
            {
                let open = from + word.len();
                match operand::enclosing(code, open, open) {
                    Ok(Some((_, close))) if close + 1 < end => from = close + 1,
                    _ => return from,
                }
            } else {
                return from;
            }
        }
    };
    let mut out = Vec::new();
    for (at, _) in code.match_indices('=') {
        if code[at + 1..].starts_with('=') || code[..at].ends_with(['=', '!']) {
            continue;
        }
        let head = code[..at].trim_end_matches(['+', '-', '*', '/', '%', '&', '|', '^', '<', '>']);
        let operator = &code[head.len()..=at];
        if matches!(operator, "<=" | ">=") || !head.ends_with(' ') {
            continue;
        }
        let place = trimmed(start_of(head.len()), head.len());
        let text = &code[place.0..place.1];
        // `uint32_t v1 = 3;`, `struct s *v1 = p;`
        if !text.contains(['(', '[', '.', '>'])
            && text
                .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_')
                .contains(|c: char| c.is_ascii_alphanumeric())
        {
            continue;
        }
        let from = at + 1;
        let mut to = code.len();
        let mut depth = 0usize;
        for (offset, c) in code[from..].char_indices() {
            match c {
                '(' | '[' => depth += 1,
                ')' | ']' if depth == 0 => {
                    to = from + offset;
                    break;
                }
                ')' | ']' => depth -= 1,
                ';' | ',' if depth == 0 => {
                    to = from + offset;
                    break;
                }
                _ => {}
            }
        }
        out.push(Store {
            place,
            operator,
            value: trimmed(from, to),
        });
    }
    for operator in ["++", "--"] {
        for (at, _) in code.match_indices(operator) {
            let end = at + operator.len();
            let after = code[..at]
                .ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ')' | ']'));
            let place = if after {
                trimmed(start_of(at), at)
            } else {
                // Before it: all that binds as tightly.
                let mut depth = 0usize;
                let stop = code[end..]
                    .find(|c: char| match c {
                        '(' | '[' => {
                            depth += 1;
                            false
                        }
                        ')' | ']' if depth > 0 => {
                            depth -= 1;
                            false
                        }
                        ')' | ']' | ';' | ',' | ' ' => depth == 0,
                        _ => false,
                    })
                    .map_or(code.len(), |length| end + length);
                (end, stop)
            };
            out.push(Store {
                place,
                operator,
                value: (end, end),
            });
        }
    }
    out
}

/// Whether the access `place` names one byte: `*(uint8_t*)(v1 + 3)`.
fn one_byte(place: &str) -> bool {
    ["*(uint8_t*)", "*(int8_t*)", "*(bool*)", "*(_Bool*)"]
        .iter()
        .any(|access| place.starts_with(access))
}

/// A function that writes a block of memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Block {
    /// `memset(to, byte, length)`.
    Set,
    /// `memcpy(to, from, length)`.
    Copy,
    /// Writes zeros only.
    Zero,
    /// Another order of arguments, or a length in elements.
    Other,
}

impl Block {
    /// The function called `name`, also a checked, an internal or a jumped
    /// to one (`__memset_chk`, `__memmove_avx_unaligned_erms`, `j_memcpy`).
    fn named(name: &str) -> Option<Self> {
        let name = name
            .strip_prefix("j_")
            .unwrap_or(name)
            .trim_start_matches('_');
        let name = name.strip_prefix("builtin_").unwrap_or(name);
        let is = |function: &str| {
            name.strip_prefix(function)
                .is_some_and(|rest| rest.is_empty() || rest.starts_with(['_', '@']))
        };
        if [
            "bzero",
            "explicit_bzero",
            "RtlZeroMemory",
            "RtlSecureZeroMemory",
        ]
        .contains(&name)
        {
            Some(Self::Zero)
        } else if name.ends_with("_s") && (is("memcpy") || is("memmove") || is("memset"))
            || [
                "wmemset", "wmemcpy", "wmemmove", "wmempcpy", "memccpy", "bcopy",
            ]
            .contains(&name)
            || ["RtlFillMemory", "RtlCopyMemory", "RtlMoveMemory"].contains(&name)
        {
            Some(Self::Other)
        } else if is("memset") {
            Some(Self::Set)
        } else if is("memcpy") || is("memmove") || is("mempcpy") {
            Some(Self::Copy)
        } else {
            None
        }
    }
}

/// Whether the intrinsic or helper `name` of the printer writes memory.
fn writes_memory(name: &str) -> bool {
    name.starts_with('_')
        && !name.ends_with("_fence")
        && !name.contains("_load")
        && [
            "store",
            "atomic",
            "sync",
            "stream",
            "maskmov",
            "stos",
            "movs",
            "string",
            "exchange",
            "xchg",
            "Interlocked",
        ]
        .iter()
        .any(|part| name.contains(part))
        && !["_mm_movs", "_mm_cvt"]
            .iter()
            .any(|start| name.starts_with(start))
}

/// The values the text computes (`v1`) that are 0 or 1 in every assignment
/// on `lines`, given that the `_Bool`s in memory `raw` does not name are.
fn bit_values(
    lines: &[BoolLine<'_>],
    raw: &[Option<String>],
    calls: &HashSet<String>,
) -> HashSet<String> {
    let mut writes: HashMap<&str, Vec<(usize, usize, usize)>> = HashMap::new();
    let mut other: HashSet<&str> = HashSet::new();
    for (index, line) in lines.iter().enumerate() {
        let Some(code) = line.code.as_deref() else {
            // A line that cannot be read may assign any.
            return HashSet::new();
        };
        let all = operand::operators(code, 0, code.len());
        for (at, _) in code.match_indices('v') {
            let end = code[at..]
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .map_or(code.len(), |end| at + end);
            let name = &code[at..end];
            if code[..at].ends_with(|last: char| last.is_ascii_alphanumeric() || last == '_')
                || name.len() < 2
                || !name[1..].bytes().all(|byte| byte.is_ascii_digit())
            {
                continue;
            }
            let after = &code[end..];
            let updated = after
                .strip_prefix(' ')
                .and_then(|rest| rest.split_once(' '))
                .is_some_and(|(operator, _)| {
                    operator.ends_with('=') && !matches!(operator, "==" | "!=" | "<=" | ">=")
                });
            if let Some(assign) = all
                .iter()
                .position(|operator| operator.at == end + 1 && operator.text == "=")
            {
                let to = all[assign + 1..]
                    .iter()
                    .find(|operator| operator.text == ",")
                    .map(|operator| operator.at)
                    .or_else(|| code[end..].find(';').map(|semi| end + semi));
                match to {
                    Some(to) if !code[..at].ends_with('*') => {
                        writes
                            .entry(name)
                            .or_default()
                            .push((index, all[assign].end(), to));
                    }
                    _ => {
                        other.insert(name);
                    }
                }
            } else if updated
                || after.starts_with("++")
                || after.starts_with("--")
                || code[..at].ends_with("++")
                || code[..at].ends_with("--")
                || code[..at].ends_with('&')
            {
                other.insert(name);
            }
        }
    }
    let mut bits: HashSet<String> = writes
        .keys()
        .filter(|name| !other.contains(*name))
        .map(|name| (*name).to_owned())
        .collect();
    // Assumed of all and withdrawn until it holds of every assignment, so
    // values that only copy each other around a loop count.
    loop {
        let failed: Vec<String> = bits
            .iter()
            .filter(|name| {
                !writes[name.as_str()]
                    .iter()
                    .all(|&(index, from, to)| lines[index].bit(from, to, raw, &bits, calls))
            })
            .cloned()
            .collect();
        if failed.is_empty() {
            return bits;
        }
        for name in failed {
            bits.remove(&name);
        }
    }
}

impl BoolLine<'_> {
    /// Whether a condition (of `if`, `while` or `?:`) asks whether `access`
    /// is 0 and nothing else is done with its value. Where a union has
    /// something else at its place, that may be what is asked.
    fn tested(&self, access: &BoolAccess) -> bool {
        if access.shared {
            return false;
        }
        let Some(code) = self.code.as_deref() else {
            return false;
        };
        let (mut start, mut end) = (access.start, access.end);
        let mut compared = false;
        loop {
            let Ok(group) = operand::enclosing(code, start, end) else {
                return false;
            };
            let (from, to) = group.map_or((0, code.len()), |(open, close)| (open + 1, close));
            let all = operand::operators(code, from, to);
            let mut before: Vec<&operand::Operator<'_>> =
                all.iter().filter(|it| it.at < start).collect();
            let behind = end;
            let mut after = all.iter().filter(move |it| it.at >= behind).peekable();
            // Nothing but `!` between it and the operator before it.
            let first = before.last().map_or(from, |operator| operator.end());
            if !code[first..start].trim_matches([' ', '!']).is_empty()
                || (before.pop())
                    .is_some_and(|it| !matches!(it.text, "&&" | "||" | "=" | "?" | ":"))
            {
                return false;
            }
            if !compared && let Some(equality) = after.next_if(|it| matches!(it.text, "==" | "!="))
            {
                let until = after.peek().map_or(to, |operator| operator.at);
                let other = code[equality.end()..until].trim().trim_end_matches(';');
                if !code[end..equality.at].trim().is_empty() || other != "0" {
                    return false;
                }
                compared = true;
                end = until;
            }
            let next = after.peek().map_or(to, |operator| operator.at);
            if !code[end..next].trim().is_empty()
                || (after.peek()).is_some_and(|it| !matches!(it.text, "&&" | "||" | "?"))
            {
                return false;
            }
            // `a && b ? c : d`: what ends the condition.
            let ends = |it: &&operand::Operator<'_>| matches!(it.text, "?" | ":" | "=" | ",");
            if let Some(ends) = after.find(ends) {
                return ends.text == "?";
            }
            let Some((open, close)) = group else {
                return false;
            };
            if all.iter().any(|it| ends(&it)) || code.as_bytes()[open] != b'(' {
                return false;
            }
            let head = code[..open].trim_end();
            let word = head
                .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .next()
                .unwrap_or("");
            match word {
                "if" | "while" => return true,
                "" if !head.ends_with([')', ']']) => (start, end) = (open, close + 1),
                _ => return false,
            }
        }
    }

    /// Whether the expression at `from..to` is 0 or 1.
    fn bit(
        &self,
        from: usize,
        to: usize,
        raw: &[Option<String>],
        bits: &HashSet<String>,
        calls: &HashSet<String>,
    ) -> bool {
        self.code.as_deref().is_some_and(|code| {
            operand::zero_or_one(
                code,
                from,
                to,
                &operand::Known {
                    place: &|start, end| {
                        self.accesses.iter().any(|access| {
                            (access.start, access.end) == (start, end) && !access.may_be(raw)
                        })
                    },
                    value: &|name| bits.contains(name) || calls.contains(name),
                },
                0,
            )
        })
    }

    /// Whether the write to `access` leaves 0 or 1 in it and C's conversion
    /// to `_Bool` stores the same.
    fn writes_bit(
        &self,
        access: &BoolAccess,
        raw: &[Option<String>],
        bits: &HashSet<String>,
        calls: &HashSet<String>,
    ) -> bool {
        let Some(code) = self.code.as_deref() else {
            return false;
        };
        let all = operand::operators(code, 0, code.len());
        let Some(assign) = all
            .iter()
            .find(|operator| operator.at >= access.end)
            .filter(|operator| code[access.end..operator.at].trim().is_empty())
        else {
            return false;
        };
        let Some(to) = code[assign.end()..]
            .find(';')
            .map(|semi| assign.end() + semi)
        else {
            return false;
        };
        let value = || self.bit(assign.end(), to, raw, bits, calls);
        match assign.text {
            "=" => value(),
            "&=" => !access.may_be(raw),
            "|=" | "^=" => !access.may_be(raw) && value(),
            _ => false,
        }
    }
}

impl Context<'_> {
    /// Show the byte of a `_Bool` where the stored text writes one that is
    /// not known to be 0 or 1: C converts what is assigned to a `_Bool`
    /// with `!= 0`, the code stores the byte. Such a `_Bool` is then read as
    /// its byte in the function too: a compiler takes a `_Bool` it reads to
    /// be 0 or 1. So is one the function reads as no `_Bool`
    /// ([`Self::bools_read_as_bytes`]). Where a condition only asks whether
    /// it is 0 the code tests the byte as C tests the `_Bool`, and it is
    /// shown as one. `bools` are those [`Self::line`] found on each of
    /// `lines`.
    fn settle_bools(
        &mut self,
        lines: &[SourceLine],
        function: &[SourceLine],
        bools: &[Vec<BoolAccess>],
        edits: &mut [Vec<LineEdit>],
    ) {
        if bools.iter().flatten().all(|access| !access.memory) {
            return;
        }
        // A page of the function: the rest of it writes them too.
        let rest = if function.len() > lines.len() {
            self.bools_of(function)
        } else {
            Vec::new()
        };
        let (texts, accesses) = if rest.is_empty() {
            (lines, bools)
        } else {
            (function, rest.as_slice())
        };
        let calls = self.bool_calls(texts);
        // What the function writes over them otherwise; the lines not read
        // may write any.
        let mut covered = Vec::new();
        if function.is_empty() {
            covered.push(None);
        }
        let origins = Origins::new(texts);
        covered.extend(Self::bools_read_as_bytes(&origins, accesses));
        // The line that does so, where one does.
        let mut stores: Vec<(Option<usize>, Option<String>)> =
            covered.iter().map(|place| (None, place.clone())).collect();
        for access in accesses.iter().flatten() {
            if access.memory && access.shared {
                covered.push(access.place().map(str::to_owned));
            }
        }
        // What another write leaves in one matters to a read alone.
        let read = accesses
            .iter()
            .flatten()
            .any(|access| access.standing != Standing::Stored);
        for (index, (line, accesses)) in texts.iter().zip(accesses).enumerate() {
            if !read {
                break;
            }
            for place in self.covered_bools(line, accesses, &calls, &origins) {
                stores.push((Some(index), place.clone()));
                if !covered.contains(&place) {
                    covered.push(place);
                }
            }
        }
        let read = |texts: &[SourceLine]| -> Vec<Option<String>> {
            texts.iter().map(|line| operand::code(&line.text)).collect()
        };
        let all: Vec<BoolLine<'_>> = read(texts)
            .into_iter()
            .zip(accesses)
            .map(|(code, accesses)| BoolLine { code, accesses })
            .collect();
        let mut raw: Vec<Option<String>> = covered;
        let bits = loop {
            // Without the whole function another assignment may be unseen.
            let bits = if function.is_empty() {
                HashSet::new()
            } else {
                bit_values(&all, &raw, &calls)
            };
            let before = raw.len();
            for line in &all {
                for access in line.accesses {
                    let place = access.place().map(str::to_owned);
                    if access.memory
                        && access.written()
                        && !raw.contains(&place)
                        && !line.writes_bit(access, &raw, &bits, &calls)
                    {
                        raw.push(place);
                    }
                }
            }
            if raw.len() == before {
                break bits;
            }
        };
        for (index, line) in all.iter().enumerate() {
            for access in line.accesses {
                if access.memory
                    && access.written()
                    && !line.writes_bit(access, &raw, &bits, &calls)
                {
                    stores.push((Some(index), access.place().map(str::to_owned)));
                }
            }
        }
        self.bool_kept = if Self::tests_after_stores(&all, &origins, &stores) {
            Some(BOOL_COVERED)
        } else {
            self.reads_after_calls(texts, &all, &origins, &raw)
                .then_some(BOOL_KEPT)
        };
        if raw.is_empty() {
            return;
        }
        for ((line, accesses), edits) in read(lines).into_iter().zip(bools).zip(edits) {
            let line = BoolLine {
                code: line,
                accesses,
            };
            for access in accesses {
                let raw = if access.written() {
                    access.memory && !line.writes_bit(access, &raw, &bits, &calls)
                } else {
                    access.may_be(&raw) && !line.tested(access)
                };
                if raw
                    && let Some(edit) = edits
                        .iter_mut()
                        .find(|edit| (edit.start, edit.end) == (access.start, access.end))
                {
                    edit.text.clone_from(&access.through);
                }
            }
        }
    }

    /// Whether a condition has a `_Bool` where one of `stores` may have come
    /// before and left another byte in it. `stores` are the lines, or `None`
    /// for all of the function, and the [`BoolAccess::place`]s.
    fn tests_after_stores(
        lines: &[BoolLine<'_>],
        origins: &Origins<'_>,
        stores: &[(Option<usize>, Option<String>)],
    ) -> bool {
        if stores.is_empty() {
            return false;
        }
        let codes = &origins.codes;
        let order = Order::new(codes);
        lines.iter().enumerate().any(|(index, line)| {
            line.accesses.iter().any(|access| {
                access.memory
                    && !access.written()
                    && line.tested(access)
                    && stores.iter().any(|(store, place)| {
                        access.may_be(std::slice::from_ref(place))
                            && store.is_none_or(|store| {
                                store == index || order.reaches(codes, store, index)
                            })
                    })
            })
        })
    }

    /// Whether a `_Bool` still shown as one is read where a call may have
    /// come before: whatever it is handed, the callee may find the object.
    fn reads_after_calls(
        &self,
        lines: &[SourceLine],
        all: &[BoolLine<'_>],
        origins: &Origins<'_>,
        raw: &[Option<String>],
    ) -> bool {
        let codes = &origins.codes;
        // An address in the frame that names no variable (`f(rsp + 8)`).
        let frame = codes.iter().flatten().any(|code| {
            code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .any(|word| word == self.stack_pointer)
        });
        let reads = |index: usize, access: &BoolAccess| {
            access.memory
                && !access.written()
                && (!access.may_be(raw) || all[index].tested(access))
                // One of the frame whose address nothing is given.
                && (frame
                    || !is_identifier(&access.member)
                    || self.is_global_name(lines, index, access)
                    || origins.address_taken(
                        &codes[index].as_deref().unwrap_or("")[access.start..access.end],
                    ))
        };
        // The routines after the function's own body (a landing pad, what
        // goes on after an exception) are only entered from a call.
        let body = lines
            .iter()
            .position(|line| line.text.trim_end() == "}")
            .unwrap_or(lines.len());
        if (all.iter().enumerate().skip(body))
            .any(|(index, line)| line.accesses.iter().any(|access| reads(index, access)))
        {
            return true;
        }
        // Where the calls of each line end.
        let calls: Vec<(usize, usize)> = lines
            .iter()
            .zip(codes)
            .enumerate()
            .filter_map(|(index, (line, code))| Some((index, line, code.as_deref()?)))
            .filter(|(_, line, _)| line.text.starts_with([' ', '}']))
            .flat_map(|(index, line, code)| {
                code.match_indices('(')
                    .filter(move |&(open, _)| {
                        through_pointer(code, open)
                            || line.tokens.iter().any(|token| {
                                matches!(token.kind, TokenKind::Function | TokenKind::Import)
                                    && token.start as usize + usize::from(token.len) == open
                            })
                    })
                    .map(move |(open, _)| {
                        let close = operand::enclosing(code, open + 1, open + 1);
                        (index, close.ok().flatten().map_or(open, |(_, close)| close))
                    })
            })
            .collect();
        if calls.is_empty() {
            return false;
        }
        let order = Order::new(codes);
        all.iter().enumerate().any(|(index, line)| {
            line.accesses.iter().any(|access| {
                reads(index, access)
                    && calls.iter().any(|&(line, close)| {
                        line == index && close < access.start
                            || (line != index
                                || order.in_loop(index, index)
                                || looped(codes[index].as_deref().unwrap_or("").trim()))
                                && order.reaches(codes, line, index)
                    })
            })
        })
    }

    /// Whether `access` on the line `index` is of a global.
    fn is_global_name(&self, lines: &[SourceLine], index: usize, access: &BoolAccess) -> bool {
        lines[index].tokens.iter().any(|token| {
            token.kind == TokenKind::Global
                && (access.start..access.end).contains(&(token.start as usize))
        }) || lines[index].text[access.start..access.end].contains("/* 0x")
            || lines[index].text[access.start..access.end].starts_with("*(")
    }

    /// The `_Bool`s `line` may leave another byte than 0 or 1 in without
    /// naming them ([`BoolAccess::place`]; `None` for any): by a store of
    /// other bytes (`*(uint64_t*)((uint64_t)s + 0x28) = v`), by a block
    /// function or an atomic operation, or by a callee that takes an address
    /// in a typed object or global as one of something else, or as an
    /// integer ([`Self::covered_by_callee`]). A store to a member of
    /// another type is of that member alone; one whose place is not known
    /// may be to any `_Bool`. Bytes known to be 0 or 1 and the same bytes of
    /// another object of the type leave 0 or 1. `accesses` are the `_Bool`s
    /// shown on the line, `calls` the functions that return one.
    ///
    /// What a call may reach in another way (through the object it is
    /// handed as what it is, or one it finds in memory) is not listed: the
    /// text says that it takes the `_Bool`s to hold 0 or 1 after it
    /// ([`BOOL_KEPT`]). `origins` is what the function gives its variables.
    fn covered_bools(
        &mut self,
        line: &SourceLine,
        accesses: &[BoolAccess],
        calls: &HashSet<String>,
        origins: &Origins<'_>,
    ) -> Vec<Option<String>> {
        if line.text.trim_end().ends_with(") {") && !line.text.starts_with(' ') {
            return Vec::new();
        }
        let Some(code) = operand::code(&line.text) else {
            return vec![None];
        };
        let mut out = Vec::new();
        for store in stores(&code) {
            out.extend(self.covered_by_store(line, &code, &store, accesses, calls));
            out.extend(self.covered_through_store(line, &code, &store, origins));
        }
        out.extend(self.covered_by_calls(line, &code, origins));
        out
    }

    /// What another function may cover through the address `store` leaves in
    /// memory (`g_p = (uint8_t *)&s->on`), or in a variable whose own
    /// address the text takes ([`Self::of_bytes`]).
    fn covered_through_store(
        &mut self,
        line: &SourceLine,
        code: &str,
        store: &Store,
        origins: &Origins<'_>,
    ) -> Vec<Option<String>> {
        let place = &code[store.place.0..store.place.1];
        let global = line
            .tokens
            .iter()
            .any(|token| token.start as usize == store.place.0 && token.kind == TokenKind::Global);
        if store.operator != "=" || is_identifier(place) && !global && !origins.address_taken(place)
        {
            return Vec::new();
        }
        let found = self.addresses(line, code, store.value, origins, &mut Vec::new());
        let mut out = Vec::new();
        for place in &found.places {
            if self.of_bytes(place) {
                out.extend(self.bools_from(place, false));
            }
        }
        out
    }

    /// What `store` of `line` covers ([`Self::covered_bools`]).
    fn covered_by_store(
        &mut self,
        line: &SourceLine,
        code: &str,
        store: &Store,
        accesses: &[BoolAccess],
        calls: &HashSet<String>,
    ) -> Vec<Option<String>> {
        let to = store.place;
        let place = &code[to.0..to.1];
        let token = line
            .tokens
            .iter()
            .find(|token| token.start as usize == to.0 && usize::from(token.len) == to.1 - to.0);
        let global = token.is_some_and(|token| token.kind == TokenKind::Global);
        // A variable of the text is no object's `_Bool`.
        if is_identifier(place) && !global {
            return Vec::new();
        }
        // Shown as the `_Bool` it is, which `settle_bools` looks at.
        if accesses
            .iter()
            .any(|access| (access.start, access.end) == to)
        {
            return Vec::new();
        }
        // `&=` leaves 0 or 1 in a byte that held it.
        if store.operator == "&=" {
            return Vec::new();
        }
        let value = store.value;
        let written = code[value.0..value.1].trim();
        let constant =
            operand::number(written).filter(|_| matches!(store.operator, "=" | "|=" | "^="));
        if store.operator == "="
            && matches!(
                written,
                "_mm_setzero_si128()" | "_mm_setzero_ps()" | "_mm_setzero_pd()"
            )
        {
            return Vec::new();
        }
        if global {
            let address = match token.and_then(|token| token.entity) {
                Some(EntityRef::Address { address }) => Some(address),
                _ => place
                    .strip_prefix("g_")
                    .and_then(|hex| u64::from_str_radix(hex, 16).ok()),
            };
            let bytes = self
                .spellings
                .get(place)
                .and_then(|spelling| fields::spelling_bytes(spelling));
            let place = address
                .zip(bytes)
                .map(|(at, bytes)| Object::Global(at, bytes));
            return self.covered_in(place, constant);
        }
        let object = match self.access_in(line, to) {
            Some((pointee, offset, bytes)) => Some(Object::Typed(pointee, offset, bytes)),
            None => self.object_at(&line.text, to),
        };
        let Some(object) = object else {
            // One byte that is 0 or 1, or bytes that all are.
            let bit = store.operator == "="
                && one_byte(place)
                && operand::zero_or_one(
                    code,
                    value.0,
                    value.1,
                    &operand::Known {
                        place: &|_, _| false,
                        value: &|name| calls.contains(name),
                    },
                    0,
                );
            let bits = constant
                .is_some_and(|value| value.to_le_bytes().iter().all(|byte| matches!(byte, 0 | 1)));
            return if bit || bits { Vec::new() } else { vec![None] };
        };
        // The same bytes of another object of the type.
        if constant.is_none()
            && store.operator == "="
            && let Object::Typed(pointee, Some(offset), _) = &object
        {
            let from = match self.access_in(line, value) {
                Some((pointee, offset, bytes)) => Some(Object::Typed(pointee, offset, bytes)),
                None => self.object_at(&line.text, value),
            };
            if let Some(Object::Typed(other, Some(at), _)) = from
                && at == *offset
                && self.canonical(&other, 0) == self.canonical(pointee, 0)
            {
                return Vec::new();
            }
        }
        self.covered_in(Some(object), constant)
    }

    /// The `_Bool`s in the bytes a store to `object` writes, which hold
    /// `constant` where that is known.
    fn covered_in(&mut self, object: Option<Object>, constant: Option<u64>) -> Vec<Option<String>> {
        let bit = |at: u64| {
            constant.is_some_and(|value| at >= 8 || matches!(value >> (at * 8) & 0xff, 0 | 1))
        };
        match object {
            Some(Object::Typed(pointee, Some(offset), bytes))
                if self.aggregate(&pointee).is_some() =>
            {
                self.bools_at(&pointee, offset, Some(bytes), &bit)
            }
            Some(Object::Global(address, bytes)) => {
                let used_types = self.used_types.clone();
                let cut = self.member_lookups_cut;
                let mut found = Vec::new();
                for at in (0..bytes).filter(|&at| !bit(at)) {
                    let address = address.wrapping_add(at);
                    let typed = self
                        .globals
                        .range(..=address)
                        .next_back()
                        .is_some_and(|(start, global)| address - start < global.size);
                    if !typed {
                        found.push(None);
                    } else if let Some((name, ty)) = self.global(address, 1)
                        && self.is_bool(&ty)
                    {
                        found.push(bool_place(&name).map(str::to_owned));
                    }
                }
                self.used_types = used_types;
                self.member_lookups_cut = cut;
                found
            }
            // An element at a variable index, and an object of another type
            // than a structure's: `*(uint32_t*)p` of a `uint32_t *p`.
            _ if (0..8).all(bit) => Vec::new(),
            _ => vec![None],
        }
    }

    fn is_bool(&self, ty: &Ty) -> bool {
        matches!(
            self.strip(ty),
            Ty::Base {
                encoding: Encoding::Bool,
                ..
            }
        )
    }

    /// What the calls and memory operations of `line` cover
    /// ([`Self::covered_bools`]).
    fn covered_by_calls(
        &mut self,
        line: &SourceLine,
        code: &str,
        origins: &Origins<'_>,
    ) -> Vec<Option<String>> {
        let mut out = Vec::new();
        for (open, _) in code.match_indices('(') {
            let head = &code[..open];
            let start = crate::ident::after_last(head, |c: char| {
                !(c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '~'))
            });
            let name = &head[start..];
            if name.is_empty() {
                // `((*v1)(p))`, a call through a pointer.
                if through_pointer(code, open) {
                    let arguments = call_arguments(code, open).unwrap_or_default();
                    out.extend(
                        self.covered_by_callee(line, code, &arguments, None, false, origins),
                    );
                }
                continue;
            }
            let callee = line
                .tokens
                .iter()
                .find_map(|token| match (token.kind, token.entity) {
                    (
                        TokenKind::Function | TokenKind::Import,
                        Some(EntityRef::Address { address }),
                    ) if token.start as usize + usize::from(token.len) == open => Some(address),
                    _ => None,
                });
            // What the callee is called, by whatever says so: the text may
            // show another name for `sub_140060540` later.
            let known = callee.and_then(|address| {
                self.set
                    .function_name(address)
                    .map(str::to_owned)
                    .or_else(|| self.function_name(address))
            });
            let block = known
                .as_deref()
                .and_then(Block::named)
                .or_else(|| Block::named(name));
            let arguments = call_arguments(code, open);
            if let Some(block) = block {
                out.extend(self.covered_by_block(code, block, arguments.as_deref()));
                continue;
            }
            if callee.is_none() {
                if writes_memory(name) {
                    let zero = arguments.as_deref().is_some_and(|arguments| {
                        arguments.len() == 2
                            && matches!(
                                code[arguments[1].0..arguments[1].1].trim(),
                                "_mm_setzero_si128()" | "_mm_setzero_ps()" | "_mm_setzero_pd()"
                            )
                    });
                    if !zero {
                        out.extend(self.covered_from(
                            code,
                            arguments.as_deref().unwrap_or(&[]),
                            None,
                        ));
                    }
                    continue;
                }
                // The calls of a landing pad's routine carry no token; what
                // the processor does begins with `_`.
                if !name.starts_with('_') {
                    out.extend(self.covered_by_callee(
                        line,
                        code,
                        &arguments.unwrap_or_default(),
                        None,
                        false,
                        origins,
                    ));
                }
                continue;
            }
            let signature = callee.and_then(|address| self.callee_signature(address));
            let unnamed = known.is_none() && name.starts_with("sub_");
            out.extend(self.covered_by_callee(
                line,
                code,
                &arguments.unwrap_or_default(),
                signature.as_ref(),
                unnamed,
                origins,
            ));
        }
        out
    }

    /// The `_Bool`s a callee may leave another byte in through one of
    /// `arguments`, given an address in an object as other than that object:
    /// as bytes, as another type or as an integer. Where the type of a
    /// parameter is not known, an address of a `_Bool` is one it may, and so
    /// is any address an `unnamed` function takes with two more arguments,
    /// as a block function does.
    fn covered_by_callee(
        &mut self,
        line: &SourceLine,
        code: &str,
        arguments: &[(usize, usize)],
        signature: Option<&Signature>,
        unnamed: bool,
        origins: &Origins<'_>,
    ) -> Vec<Option<String>> {
        let mut out = Vec::new();
        for (index, &argument) in arguments.iter().enumerate() {
            let param = signature
                .and_then(|signature| {
                    flow::Stated::param(self, signature, index, arguments.len())
                        .or_else(|| self.param_in_order(signature, index))
                })
                .map(|param| self.strip(&param));
            // What a pointer parameter points to; a structure by value may
            // hold a pointer, and an integer be one.
            let to = match &param {
                Some(Ty::Pointer { to, .. }) => Some(&**to),
                // Too narrow for an address, or a value.
                Some(ty) if self.floating(ty) || self.size_of(ty).is_some_and(|size| size < 8) => {
                    continue;
                }
                _ => None,
            };
            let own = to.filter(|to| self.object_type(to));
            let found = self.addresses(line, code, argument, origins, &mut Vec::new());
            for place in &found.places {
                let characters = matches!(place, Place::Object(pointee, Some(offset), _)
                    if self.characters_at(pointee, *offset));
                let raw = match (&param, own) {
                    (_, Some(own)) => !self.handed_as(place, own),
                    (Some(_), None) => !characters,
                    (None, None) => unnamed && arguments.len() == 3 || self.of_bytes(place),
                };
                if raw {
                    out.extend(self.bools_from(place, false));
                }
            }
            // Bytes it does not say are constant, wherever they are; more
            // than one lies in an object like that of the caller. What a
            // `void *` not known is of (most are freed) is taken not to be
            // the `_Bool`, and the text says so ([`BOOL_KEPT`]).
            let bytes = to.is_some_and(|to| self.writable_bytes(to));
            if own.is_none() && to.is_some() && found.stepped || bytes && found.unknown || found.cut
            {
                out.push(None);
            }
        }
        out
    }

    /// The `_Bool`s at `place`: that whose address it is (`first`), or any
    /// from there to the end of the object. Past a variable number of bytes,
    /// any of the object.
    fn bools_from(&mut self, place: &Place, first: bool) -> Vec<Option<String>> {
        match place {
            Place::Local(name) => vec![name.clone()],
            Place::Object(pointee, Some(offset), false) if first => {
                self.bools_at(pointee, *offset, Some(1), &|_| false)
            }
            // A variable steps through the array the constant is of; from
            // any other member it goes anywhere.
            Place::Object(pointee, Some(offset), true)
                if first && self.other_array_at(pointee, *offset) =>
            {
                Vec::new()
            }
            Place::Object(pointee, Some(offset), false) => {
                self.bools_at(pointee, *offset, None, &|_| false)
            }
            Place::Object(pointee, ..) => self.bools_at(pointee, 0, None, &|_| false),
            &Place::Global(address, moved) => {
                let Some((start, ty)) = self.typed_global(address) else {
                    return Vec::new();
                };
                let mut element = self.strip(&ty);
                let mut array = false;
                while let Ty::Array { of, .. } = element {
                    element = self.strip(&of);
                    array = true;
                }
                if self.is_bool(&element) {
                    let used_types = self.used_types.clone();
                    let named = self.global(address, 1);
                    self.used_types = used_types;
                    return vec![named.and_then(|(name, _)| bool_place(&name).map(str::to_owned))];
                }
                let Some(size) = self
                    .size_of(&element)
                    .filter(|&size| size > 0 && self.aggregate(&element).is_some())
                else {
                    return Vec::new();
                };
                let offset = i64::try_from((address - start) % size).unwrap_or(0);
                if first {
                    self.bools_at(&element, offset, Some(1), &|_| false)
                } else if moved || array {
                    self.bools_at(&element, 0, None, &|_| false)
                } else {
                    let rest = u64::try_from(offset).map_or(size, |offset| size - offset);
                    self.bools_at(&element, offset, Some(rest), &|_| false)
                }
            }
        }
    }

    /// Whether `ty` is a structure, also one only declared, or a `_Bool`.
    fn object_type(&self, ty: &Ty) -> bool {
        self.is_bool(ty)
            || matches!(
                self.strip(ty),
                Ty::Named {
                    kind: DefKind::Struct | DefKind::Union,
                    ..
                }
            )
    }

    /// The type of the parameter `index` of `signature` where the text
    /// lists another number of arguments, more often than not registers the
    /// callee does not read: each parameter takes one register.
    fn param_in_order(&self, signature: &Signature, index: usize) -> Option<Ty> {
        let whole = |ty: &Ty| {
            !self.floating(ty) && self.aggregate(ty).is_none() && self.size_of(ty).is_some()
        };
        if self.hidden_return(signature) != Ok(None) {
            return None;
        }
        let params = signature.params.get(..=index)?;
        params
            .iter()
            .all(|(_, ty)| whole(ty))
            .then(|| params[index].1.clone())
    }

    /// Whether a value of type `ty` may be an address.
    fn may_point(&self, ty: &Ty) -> bool {
        !self.floating(ty) && self.size_of(ty).is_none_or(|size| size >= 8)
    }

    /// Whether a pointer to `ty` is one to bytes that may be written:
    /// `char *`, `uint8_t *`.
    fn writable_bytes(&self, ty: &Ty) -> bool {
        let constant = matches!(ty, Ty::Qualified { is_const: true, .. });
        !constant && !matches!(self.strip(ty), Ty::Void) && self.size_of(ty) == Some(1)
    }

    /// Whether a union in `ty` has something else than a `_Bool` at the
    /// byte `at`: which member the code reads is not known then. `steps`
    /// counts the members looked at; past the limit it may.
    fn shares_byte(&self, ty: &Ty, at: u64, steps: &mut u32) -> bool {
        self.byte_kinds(ty, at, steps, 0) == (true, true)
    }

    /// Whether a `_Bool`, and whether something else, is at the byte `at` of
    /// `ty`.
    fn byte_kinds(&self, ty: &Ty, at: u64, steps: &mut u32, depth: usize) -> (bool, bool) {
        *steps += 1;
        if *steps > layout::MAX_MEMBER_STEPS || depth > MAX_EXPR_DEPTH {
            return (true, true);
        }
        let ty = self.strip(ty);
        if self.is_bool(&ty) {
            return (true, false);
        }
        if let Ty::Array { of, .. } = &ty {
            return match self.size_of(of).filter(|size| *size > 0) {
                Some(size) => self.byte_kinds(of, at % size, steps, depth + 1),
                None => (false, true),
            };
        }
        let Some(def) = self.aggregate(&ty) else {
            return (false, true);
        };
        let mut kinds = (false, false);
        for field in &def.fields {
            let within = at
                .checked_sub(field.offset)
                .filter(|within| self.size_of(&field.ty).is_some_and(|size| *within < size));
            if let Some(within) = within {
                // The bits of a `_Bool : 1` are never read as the byte.
                let (one, other) = match field.bits {
                    Some(_) => (false, true),
                    None => self.byte_kinds(&field.ty, within, steps, depth + 1),
                };
                kinds = (kinds.0 || one, kinds.1 || other);
            }
        }
        kinds
    }

    /// Whether `of` starts at the byte `at` of `ty` (`None`: anywhere in
    /// it): the object itself, a member, a base or an element.
    fn holds(&self, ty: &Ty, at: Option<u64>, of: &Ty, steps: &mut u32) -> bool {
        *steps += 1;
        if *steps > layout::MAX_MEMBER_STEPS {
            return false;
        }
        let ty = self.strip(ty);
        if at.is_none_or(|at| at == 0) && self.canonical(&ty, 0) == self.canonical(of, 0) {
            return true;
        }
        if let Ty::Array { of: element, .. } = &ty {
            return self
                .size_of(element)
                .filter(|size| *size > 0)
                .is_some_and(|size| self.holds(element, at.map(|at| at % size), of, steps));
        }
        self.aggregate(&ty).is_some_and(|def| {
            def.fields.iter().any(|field| match at {
                None => self.holds(&field.ty, None, of, steps),
                Some(at) => at
                    .checked_sub(field.offset)
                    .filter(|within| self.size_of(&field.ty).is_some_and(|size| *within < size))
                    .is_some_and(|within| self.holds(&field.ty, Some(within), of, steps)),
            })
        })
    }

    /// Whether `place` is the address of an object of type `of`, which a
    /// callee that takes one is handed as what it is: also a base class of
    /// the object, and a class the object is the base of.
    fn handed_as(&self, place: &Place, of: &Ty) -> bool {
        match place {
            Place::Local(_) => self.is_bool(of),
            Place::Object(ty, at, moved) => {
                let at = at.filter(|_| !moved);
                at.is_some_and(|at| at < 0)
                    || match at.map(|at| u64::try_from(at).unwrap_or(0)) {
                        Some(at) => {
                            let size = self.stride(ty).unwrap_or(1);
                            self.holds(ty, Some(at % size), of, &mut 0)
                                || at == 0 && self.holds(of, Some(0), ty, &mut 0)
                        }
                        None => self.holds(ty, None, of, &mut 0),
                    }
            }
            Place::Global(address, moved) => {
                self.typed_global(*address).is_some_and(|(start, ty)| {
                    self.holds(&ty, (!moved).then_some(address - start), of, &mut 0)
                })
            }
        }
    }

    /// Whether an address a callee takes as something not known, or that is
    /// stored where another function finds it, is that of the bytes and not
    /// of the object: of a `_Bool`, or of a member inside an object that is
    /// no object of its own nor an array of characters.
    fn of_bytes(&mut self, place: &Place) -> bool {
        if !self.bools_from(place, true).is_empty() {
            return true;
        }
        let Place::Object(pointee, Some(offset), false) = place else {
            return false;
        };
        let Ok(at) = u64::try_from(*offset) else {
            return false;
        };
        let size = self.stride(pointee).unwrap_or(1);
        at % size != 0
            && !self.aggregate_at(pointee, at % size, &mut 0)
            && !self.characters_at(pointee, *offset)
    }

    /// Whether a structure or an array of them starts at the byte `at` of
    /// `ty`.
    fn aggregate_at(&self, ty: &Ty, at: u64, steps: &mut u32) -> bool {
        *steps += 1;
        if *steps > layout::MAX_MEMBER_STEPS {
            return false;
        }
        let mut ty = self.strip(ty);
        let mut at = at;
        while let Ty::Array { of, .. } = &ty {
            let Some(size) = self.size_of(of).filter(|size| *size > 0) else {
                return false;
            };
            at %= size;
            ty = self.strip(of);
        }
        let Some(def) = self.aggregate(&ty) else {
            return false;
        };
        at == 0
            || def.fields.iter().any(|field| {
                at.checked_sub(field.offset)
                    .filter(|within| self.size_of(&field.ty).is_some_and(|size| *within < size))
                    .is_some_and(|within| self.aggregate_at(&field.ty, within, steps))
            })
    }

    /// Whether an array of something else than `_Bool`s is at `offset` of a
    /// `pointee`.
    fn other_array_at(&mut self, pointee: &Ty, offset: i64) -> bool {
        let used_types = self.used_types.clone();
        let cut = self.member_lookups_cut;
        let member = [1, 2, 4, 8, 16]
            .into_iter()
            .find_map(|bytes| self.member("p", pointee, offset, bytes));
        self.used_types = used_types;
        self.member_lookups_cut = cut;
        member.is_some_and(|(member, ty)| member.contains('[') && !self.is_bool(&ty))
    }

    /// The addresses the expression at `span` of `line` may be: in the
    /// object of a typed pointer, of a global or of the frame, also as one
    /// of two (`c ? p : q`), at a variable index and through the variables
    /// it is held in. `within`: the variables being followed.
    fn addresses(
        &mut self,
        line: &SourceLine,
        code: &str,
        span: (usize, usize),
        origins: &Origins<'_>,
        within: &mut Vec<String>,
    ) -> Addresses {
        let any = || Addresses {
            unknown: true,
            stepped: true,
            ..Addresses::default()
        };
        origins.steps.set(origins.steps.get() + 1);
        if origins.steps.get() > Origins::STEPS || within.len() > MAX_EXPR_DEPTH {
            return Addresses { cut: true, ..any() };
        }
        let trim = |(from, to): (usize, usize)| {
            let text = &code[from..to];
            let from = from + text.len() - text.trim_start().len();
            (from, from + text.trim().len())
        };
        let (mut from, mut to) = trim(span);
        // `rdi=v1`
        if let Some((name, value)) = code[from..to].split_once('=')
            && is_identifier(name)
            && !value.starts_with([' ', '='])
        {
            from += name.len() + 1;
        }
        // The conversion nearest the outside.
        let mut step = None;
        let mut converted = false;
        while code[from..to].starts_with('(') {
            let Ok(Some((_, close))) = operand::enclosing(code, from + 1, from + 1) else {
                return any();
            };
            if close + 1 >= to {
                (from, to) = trim((from + 1, close.min(to)));
                continue;
            }
            let spelling = code[from + 1..close].trim();
            if !operand::operators(code, from, to).is_empty() {
                break;
            }
            let bytes = operand::integer(spelling);
            let element = spelling.strip_suffix('*').map(str::trim);
            if bytes.is_none() && element.is_none() {
                break;
            }
            if bytes.is_some_and(|bytes| bytes < 8) {
                return Addresses::default();
            }
            if !converted {
                converted = true;
                step = match element {
                    None => Some(1),
                    Some("void" | "char") => Some(1),
                    Some(element) => {
                        operand::integer(element).and_then(|bytes| i64::try_from(bytes).ok())
                    }
                };
            }
            (from, to) = trim((close + 1, to));
        }
        let mut found = if operand::operators(code, from, to).is_empty() {
            self.address_of(line, code, (from, to), origins, within)
        } else {
            self.address_sum(line, code, (from, to), origins, within)
        };
        if converted {
            found.step = step;
        }
        found
    }

    /// [`Self::addresses`] of an expression with an operator in it.
    fn address_sum(
        &mut self,
        line: &SourceLine,
        code: &str,
        (from, to): (usize, usize),
        origins: &Origins<'_>,
        within: &mut Vec<String>,
    ) -> Addresses {
        let all = operand::operators(code, from, to);
        if let Some(question) = all.iter().position(|operator| operator.text == "?") {
            let mut open = 0usize;
            let Some(colon) = all[question + 1..].iter().find(|operator| {
                match operator.text {
                    "?" => open += 1,
                    ":" if open == 0 => return true,
                    ":" => open -= 1,
                    _ => {}
                }
                false
            }) else {
                return Addresses::default();
            };
            let one = (all[question].end(), colon.at);
            let other = (colon.end(), to);
            let one = self.addresses(line, code, one, origins, within);
            return one.or(self.addresses(line, code, other, origins, within));
        }
        // `p & ~7`: an address in the same object.
        if let Some(mask) = all
            .iter()
            .find(|operator| matches!(operator.text, "&" | "|" | "^"))
        {
            if all.iter().any(|operator| {
                operator.precedence() < mask.precedence() || operator.text != mask.text
            }) {
                return Addresses::default();
            }
            let one = self.addresses(line, code, (from, mask.at), origins, within);
            let other = self.addresses(line, code, (mask.end(), to), origins, within);
            return Addresses {
                step: Some(1),
                ..one.or(other).moved()
            };
        }
        if all
            .iter()
            .any(|operator| operator.precedence() < operand::ADD)
        {
            return Addresses::default();
        }
        let mut at = from;
        let mut minus = false;
        let mut constant = 0i64;
        let mut moved = false;
        let mut base: Option<Addresses> = None;
        let mut unknown = false;
        let mut stepped = false;
        let mut cyclic = false;
        let ends = all
            .iter()
            .filter(|operator| matches!(operator.text, "+" | "-"))
            .map(|operator| (operator.at, operator.end(), operator.text == "-"))
            .chain([(to, to, false)]);
        for (end, next, negative) in ends {
            let term = (at, end);
            let sign = std::mem::replace(&mut minus, negative);
            at = next;
            let number = operand::number(code[term.0..term.1].trim())
                .filter(|&number| self.typed_global(number).is_none());
            if let Some(number) = number {
                let number = number as i64;
                constant = if sign {
                    constant.wrapping_sub(number)
                } else {
                    constant.wrapping_add(number)
                };
                continue;
            }
            // `v1 * 4`
            if !operand::operators(code, term.0, term.1).is_empty() {
                moved = true;
                continue;
            }
            if !sign
                && code[term.0..term.1].trim() == self.stack_pointer
                && all.len() == 1
                && let offset = operand::number(code[next..to].trim()).unwrap_or(0) as i64
                && let Some(slot) = self.slots.get(&offset).cloned()
            {
                let name = self.shown_slot(offset, &slot).unwrap_or_default();
                return self.local_address(&name, &slot.ty);
            }
            let found = self.addresses(line, code, term, origins, within);
            cyclic |= found.cyclic;
            if found.places.is_empty() {
                moved |= !matches!(code[term.0..term.1].trim(), "0");
                unknown |= found.unknown && !sign;
                stepped |= found.stepped && !sign;
            } else if sign || base.is_some() {
                // The difference of two.
                return Addresses::default();
            } else {
                stepped |= found.stepped;
                base = Some(found);
            }
        }
        let Some(mut base) = base else {
            return Addresses {
                unknown,
                stepped: unknown || stepped,
                step: Some(1),
                cyclic,
                ..Addresses::default()
            };
        };
        let bytes = base.step.and_then(|step| constant.checked_mul(step));
        let mut own = Vec::new();
        for place in &mut base.places {
            match place {
                Place::Object(_, offset, _) => {
                    *offset = offset
                        .zip(bytes)
                        .and_then(|(at, more)| at.checked_add(more));
                }
                Place::Global(address, past) => match bytes {
                    Some(bytes) => *address = address.wrapping_add_signed(bytes),
                    None => *past = true,
                },
                Place::Local(_) => {}
            }
            own.push(place.clone());
        }
        base.places = own;
        base.stepped |= stepped || base.unknown;
        base.cyclic = cyclic;
        if moved { base.moved() } else { base }
    }

    /// The typed global `address` is in: where it starts, and its type.
    fn typed_global(&self, address: u64) -> Option<(u64, Ty)> {
        let (&start, global) = self.globals.range(..=address).next_back()?;
        (address - start < global.size).then(|| (start, global.ty.clone()))
    }

    /// The address of the frame's variable shown as `name`, of type `ty`.
    fn local_address(&self, name: &str, ty: &Ty) -> Addresses {
        let mut element = self.strip(ty);
        while let Ty::Array { of, .. } = element {
            element = self.strip(&of);
        }
        let places = if self.is_bool(&element) {
            vec![Place::Local(bool_place(name).map(str::to_owned))]
        } else if self.aggregate(&element).is_some() {
            vec![Place::Object(element, Some(0), false)]
        } else {
            Vec::new()
        };
        Addresses {
            places,
            ..Addresses::default()
        }
    }

    /// [`Self::addresses`] of one operand: `v1`, `&g_4020`, a load, a call.
    fn address_of(
        &mut self,
        line: &SourceLine,
        code: &str,
        (from, to): (usize, usize),
        origins: &Origins<'_>,
        within: &mut Vec<String>,
    ) -> Addresses {
        let text = &code[from..to];
        let found = |places: Vec<Place>, step: Option<i64>| Addresses {
            places,
            step,
            ..Addresses::default()
        };
        // A pointer to a structure is an address in it; what another
        // pointer points to may be a part of one the text took before.
        let object = |context: &Self, ty: &Ty| match context.strip(ty) {
            Ty::Pointer { to, .. } if context.aggregate(&to).is_some() || context.is_bool(&to) => {
                Some(vec![Place::Object(*to, Some(0), false)])
            }
            _ => None,
        };
        if let Some(number) = operand::number(text) {
            let known = self.typed_global(number).is_some();
            let places = known.then_some(Place::Global(number, false));
            return found(places.into_iter().collect(), Some(1));
        }
        if text.is_empty() || text.starts_with('"') {
            return found(Vec::new(), Some(1));
        }
        let global = |start: usize, name: &str| {
            line.tokens
                .iter()
                .find(|token| token.start as usize == start && token.kind == TokenKind::Global)
                .and_then(|token| match token.entity {
                    Some(EntityRef::Address { address }) => Some(address),
                    _ => None,
                })
                .or_else(|| u64::from_str_radix(name.strip_prefix("g_")?, 16).ok())
        };
        let word = |text: &str| {
            text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(text.len())
        };
        if let Some(inner) = text.strip_prefix('&') {
            let name = &inner[..word(inner)];
            // `&g_cur /* 0x5018 */`: the note is the address, whatever the
            // data is called.
            if let Some(address) = line.text[to..]
                .trim_start()
                .strip_prefix("/* 0x")
                .and_then(|note| note.split_once(" */"))
                .and_then(|(digits, _)| u64::from_str_radix(digits, 16).ok())
            {
                return found(vec![Place::Global(address, false)], None);
            }
            if let Some(address) = global(from + 1, name) {
                return found(vec![Place::Global(address, name.len() < inner.len())], None);
            }
            if is_identifier(name)
                && !inner[name.len()..].starts_with("->")
                && let Some(ty) = self.vars.get(name).map(|var| var.ty.clone())
                && !matches!(self.strip(&ty), Ty::Pointer { .. })
            {
                return self.local_address(&self.display(name), &ty);
            }
            // `&((struct s_1000_1 *)rdi)->field_10`
            let mut places = Vec::new();
            for word in inner.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                if let Some(pointee) = self.pointee_of(word) {
                    places.push(Place::Object(pointee, None, true));
                    break;
                }
            }
            return found(places, None);
        }
        if is_identifier(text) {
            if text == self.stack_pointer {
                return found(Vec::new(), Some(1));
            }
            let step = self
                .declared_as(text)
                .and_then(|declared| declared.step())
                .and_then(|step| i64::try_from(step).ok());
            let ty = match self.vars.get(text) {
                Some(var) => Some(var.ty.clone()),
                None => global(from, text)
                    .and_then(|address| self.globals.get(&address))
                    .map(|global| global.ty.clone()),
            };
            if let Some(places) = ty.as_ref().and_then(|ty| object(self, ty)) {
                return found(places, step);
            }
            if within.iter().any(|name| name == text) {
                return Addresses {
                    cyclic: true,
                    step,
                    ..Addresses::default()
                };
            }
            let known = origins.found.borrow().get(text).cloned();
            let mut held = known.unwrap_or_else(|| {
                let mut held = Addresses {
                    step,
                    ..Addresses::default()
                };
                let mut updated = false;
                within.push(text.to_owned());
                for given in origins.given.get(text).into_iter().flatten() {
                    updated |= given.updates;
                    if let Some(code) = &origins.codes[given.line] {
                        let line = &origins.lines[given.line];
                        let value = self.addresses(line, code, given.value, origins, within);
                        held = held.or(value);
                    }
                }
                within.pop();
                if updated || held.cyclic {
                    held = held.moved();
                }
                if !held.cyclic || within.is_empty() {
                    held.cyclic = false;
                    origins
                        .found
                        .borrow_mut()
                        .insert(text.to_owned(), held.clone());
                }
                held
            });
            held.step = step;
            // The caller's, of a type that is not a pointer to one.
            if !origins.given.contains_key(text) && ty.as_ref().is_none_or(|ty| self.may_point(ty))
            {
                held.unknown = true;
            }
            return held;
        }
        // What is loaded, or a call's result, by its type.
        let ty = if text.ends_with(')') && !text.starts_with('*') {
            let name = &text[..word(text)];
            line.tokens
                .iter()
                .find(|token| token.start as usize == from && usize::from(token.len) == name.len())
                .and_then(called)
                .and_then(|address| self.callee_signature(address))
                .and_then(|signature| signature.ret)
        } else {
            let used_types = self.used_types.clone();
            let cut = self.member_lookups_cut;
            let ty = Parser::new(&line.text, from, self.abi.pointer_size)
                .deref(0)
                .filter(|(end, _)| *end >= to)
                .and_then(|(_, node)| self.eval(&node, 0))
                .and_then(|shown| shown.ty);
            self.used_types = used_types;
            self.member_lookups_cut = cut;
            ty
        };
        match ty {
            Some(ty) => match object(self, &ty) {
                Some(places) => found(places, Some(1)),
                None => Addresses {
                    unknown: self.may_point(&ty),
                    step: Some(1),
                    ..Addresses::default()
                },
            },
            None => Addresses {
                unknown: true,
                step: Some(1),
                ..Addresses::default()
            },
        }
    }

    /// The `_Bool`s whose byte the function reads as no `_Bool` is
    /// ([`read_as_byte`]), where it is loaded or in the variable that holds
    /// it: the source reads the byte, whatever wrote it.
    fn bools_read_as_bytes(
        origins: &Origins<'_>,
        accesses: &[Vec<BoolAccess>],
    ) -> Vec<Option<String>> {
        let mut out = Vec::new();
        for (index, (code, accesses)) in origins.codes.iter().zip(accesses).enumerate() {
            let Some(code) = code.as_deref() else {
                continue;
            };
            for access in accesses
                .iter()
                .filter(|access| access.memory && !access.written())
            {
                let holds = |given: &Given| {
                    let (from, to) = given.value;
                    given.line == index
                        && !given.updates
                        && access.start >= from
                        && access.end <= to
                        && code[access.end..to].trim_matches([' ', ')']).is_empty()
                        && code[from..access.start].split('(').all(|part| {
                            part.is_empty() || {
                                part.strip_suffix(')')
                                    .is_some_and(|cast| operand::integer(cast).is_some())
                            }
                        })
                };
                let raw = read_as_byte(code, access.start, access.end)
                    || origins.given.iter().any(|(name, given)| {
                        given.iter().any(holds)
                            && origins.codes.iter().flatten().any(|code| {
                                code.match_indices(name.as_str()).any(|(at, _)| {
                                    let end = at + name.len();
                                    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
                                    !code[..at].ends_with(word)
                                        && !code[end..].starts_with(word)
                                        && read_as_byte(code, at, end)
                                })
                            })
                    });
                let place = access.place().map(str::to_owned);
                if raw && !out.contains(&place) {
                    out.push(place);
                }
            }
        }
        out
    }

    /// What a call of `block` with `arguments` covers.
    fn covered_by_block(
        &mut self,
        code: &str,
        block: Block,
        arguments: Option<&[(usize, usize)]>,
    ) -> Vec<Option<String>> {
        let Some(arguments) = arguments.filter(|arguments| arguments.len() >= 2) else {
            return vec![None];
        };
        let number = |index: usize| {
            arguments
                .get(index)
                .and_then(|&(from, to)| operand::number(code[from..to].trim()))
        };
        if block == Block::Zero || block == Block::Set && matches!(number(1), Some(0 | 1)) {
            return Vec::new();
        }
        if block == Block::Other {
            return vec![None];
        }
        // One object copied to another.
        if block == Block::Copy
            && let Some((to, at)) = self.address_in(code, arguments[0])
            && let Some((from, other)) = self.address_in(code, arguments[1])
            && at == other
            && self.canonical(&from, 0) == self.canonical(&to, 0)
        {
            return Vec::new();
        }
        self.covered_from(code, arguments, number(2))
    }

    /// The `_Bool`s in the `length` bytes (`None`: any number) at the
    /// address that is the first of `arguments`.
    fn covered_from(
        &mut self,
        code: &str,
        arguments: &[(usize, usize)],
        length: Option<u64>,
    ) -> Vec<Option<String>> {
        match arguments
            .first()
            .and_then(|&to| self.address_in(code, to))
            .filter(|(pointee, _)| self.aggregate(pointee).is_some())
        {
            Some((pointee, offset)) => self.bools_at(&pointee, offset, length, &|_| false),
            None => vec![None],
        }
    }

    /// The object the access that is all of `from..to` of `text` is in,
    /// where its address is that of a typed global, a frame slot or a
    /// member's value (`*(uint32_t*)(*(uint64_t*)(rdi + 0x10) + 8)`), as
    /// [`Self::access_in`] gives it.
    fn object_at(&mut self, text: &str, (from, to): (usize, usize)) -> Option<Object> {
        let (end, node) = Parser::new(text, from, self.abi.pointer_size).deref(0)?;
        let Node::Deref { size, operand, .. } = node else {
            return None;
        };
        // The address in a note after it: `*(uint32_t*)&g_cur /* 0xd050 */`.
        if end < to || !without_comments(&text[to..end])?.trim().is_empty() {
            return None;
        }
        let (base, offset) = match *operand {
            Node::Offset(base, offset) => (*base, offset),
            other => (other, 0),
        };
        if matches!(&base, Node::Ident(_)) {
            return None;
        }
        let used_types = self.used_types.clone();
        let cut = self.member_lookups_cut;
        let inner = self.eval(&base, 0);
        self.used_types = used_types;
        self.member_lookups_cut = cut;
        let inner = inner?;
        if let Some(address) = inner.address {
            return Some(Object::Global(address.checked_add_signed(offset)?, size));
        }
        match self.strip(inner.ty.as_ref()?) {
            Ty::Pointer { to, .. } => Some(Object::Typed(*to, Some(offset), size)),
            _ => None,
        }
    }

    /// Whether an array of characters of a `pointee` starts at `offset`:
    /// what a callee takes a pointer to one for ends with it.
    fn characters_at(&mut self, pointee: &Ty, offset: i64) -> bool {
        let used_types = self.used_types.clone();
        let cut = self.member_lookups_cut;
        let member = self.member("p", pointee, offset, 1);
        self.used_types = used_types;
        self.member_lookups_cut = cut;
        member.is_some_and(|(member, ty)| {
            member.ends_with("[0]")
                && matches!(
                    self.strip(&ty),
                    Ty::Base {
                        encoding: Encoding::SignedChar | Encoding::UnsignedChar,
                        ..
                    }
                )
        })
    }

    /// The `_Bool`s of a `pointee` in the `length` bytes at `offset`, but
    /// those `bit` says the byte at which of the range is 0 or 1. An access
    /// of one of them alone is not listed: it is shown as the member.
    fn bools_at(
        &mut self,
        pointee: &Ty,
        offset: i64,
        length: Option<u64>,
        bit: &dyn Fn(u64) -> bool,
    ) -> Vec<Option<String>> {
        const LONGEST: u64 = 256;
        let size = self.stride(pointee).unwrap_or(0);
        if self.aggregate(pointee).is_none() && size != 1 {
            return Vec::new();
        }
        // Before the object is another one's; a length not known may reach
        // into the next of an array, up to the same place.
        if offset < 0 {
            return vec![None];
        }
        let length = length.unwrap_or(size);
        if length > LONGEST {
            return vec![None];
        }
        let used_types = self.used_types.clone();
        let cut = self.member_lookups_cut;
        let mut found = Vec::new();
        for at in 0..length {
            if bit(at) {
                continue;
            }
            let Some(offset) = i64::try_from(at).ok().and_then(|at| offset.checked_add(at)) else {
                break;
            };
            if let Some((member, ty)) = self.member("p", pointee, offset, 1)
                && matches!(
                    self.strip(&ty),
                    Ty::Base {
                        encoding: Encoding::Bool,
                        ..
                    }
                )
            {
                found.push(bool_place(&member).map(str::to_owned));
            }
        }
        self.used_types = used_types;
        self.member_lookups_cut = cut;
        found
    }

    /// The object the store or load that is all of `span` of `line` goes
    /// through a typed pointer to, the offset in it (`None`: a variable one)
    /// and the bytes.
    fn access_in(
        &self,
        line: &SourceLine,
        (from, to): (usize, usize),
    ) -> Option<(Ty, Option<i64>, u64)> {
        let text = line.text.as_str();
        for token in &line.tokens {
            let start = token.start as usize;
            let end = start + usize::from(token.len);
            if !matches!(token.kind, TokenKind::Param | TokenKind::Local)
                || start < from
                || end > to
            {
                continue;
            }
            let Some(pointee) = text.get(start..end).and_then(|name| self.pointee_of(name)) else {
                continue;
            };
            let declared = self.declared_as(&text[start..end])?;
            let found = fields::occurrence(
                text,
                start,
                usize::from(token.len),
                &declared,
                &self.structs,
            );
            if (found.start, found.end) == (from, to) {
                let fields::Use::Access {
                    access,
                    address: false,
                } = found.shown
                else {
                    return None;
                };
                let bytes = fields::spelling_bytes(&access.spelling)?;
                return Some((pointee, Some(access.offset), bytes));
            }
            // `*(uint8_t*)(p + v1)`: the address is a sum the pointer is a
            // term of.
            let spelling = text[from..to].strip_prefix("*(")?;
            let spelling = &spelling[..spelling.find("*)")?];
            let bytes = fields::spelling_bytes(spelling)?;
            let open = from + "*(".len() + spelling.len() + "*)".len();
            let code = operand::code(text)?;
            let near = operand::enclosing(&code, start, end).ok()??;
            return (near == (open, to - 1)
                && operand::operators(&code, open + 1, to - 1)
                    .iter()
                    .all(|operator| operator.precedence() >= operand::ADD))
            .then_some((pointee, None, bytes));
        }
        None
    }

    /// The object and the offset in it of the address `p + 0x28` at `span`
    /// of `code`, for a typed pointer `p`.
    fn address_in(&self, code: &str, (from, to): (usize, usize)) -> Option<(Ty, i64)> {
        let mut text = code.get(from..to)?.trim();
        // `rdi=p + 8`, `(void *)(p + 8)`.
        if let Some((name, value)) = text.split_once('=')
            && is_identifier(name)
        {
            text = value;
        }
        while let Some(inner) = text.strip_prefix('(') {
            let close = operand::enclosing(text, 1, 1).ok()??.1;
            if close + 1 == text.len() {
                text = &inner[..close - 1];
            } else if value::spelled(&inner[..close - 1]) == Kind::Integer
                || inner[..close - 1].ends_with('*')
            {
                text = text[close + 1..].trim();
            } else {
                return None;
            }
        }
        let (name, offset) = match text.split_once(" + ") {
            Some((name, offset)) => (name, i64::try_from(operand::number(offset)?).ok()?),
            None => (text, 0),
        };
        let pointee = self.pointee_of(name)?;
        let step = match offset {
            0 => 1,
            _ => i64::try_from(self.declared_as(name)?.step()?).ok()?,
        };
        Some((pointee, offset.checked_mul(step)?))
    }

    /// What the typed variable `name` points to.
    fn pointee_of(&self, name: &str) -> Option<Ty> {
        match self.strip(&self.vars.get(name)?.ty) {
            Ty::Pointer { to, .. } => Some(*to),
            _ => None,
        }
    }

    /// How the text declares `name`.
    fn declared_as(&self, name: &str) -> Option<fields::Declared> {
        match self.decls.get(name) {
            Some(decl) => decl.declared.clone(),
            None => Some(fields::Declared::Integer("uint64_t".into())),
        }
    }

    /// The `_Bool`s on each line of `function`, leaving what the page says
    /// of itself as it was.
    fn bools_of(&mut self, function: &[SourceLine]) -> Vec<Vec<BoolAccess>> {
        self.quietly(|this| {
            function
                .iter()
                .map(|line| {
                    this.line(line, &mut Vec::new());
                    this.bools.take()
                })
                .collect()
        })
    }

    /// The names `lines` call functions by whose prototype returns a
    /// `_Bool`: the convention has them leave 0 or 1 in the byte.
    fn bool_calls(&self, lines: &[SourceLine]) -> HashSet<String> {
        let mut calls = HashSet::new();
        for line in lines {
            for token in &line.tokens {
                if let (
                    TokenKind::Function | TokenKind::Import,
                    Some(EntityRef::Address { address }),
                ) = (token.kind, token.entity)
                    && let Some(name) = line
                        .text
                        .get(token.start as usize..token.start as usize + usize::from(token.len))
                    && flow::Stated::signature(
                        self,
                        self.bound_callees.get(&address).copied().unwrap_or(address),
                    )
                    .is_some_and(|signature| self.bool_result(&signature))
                {
                    calls.insert(name.to_owned());
                }
            }
        }
        calls
    }

    /// The type with typedefs and qualifiers followed everywhere a
    /// pointer or an array reaches: two spellings of one type compare
    /// equal.
    fn canonical(&self, ty: &Ty, depth: usize) -> Ty {
        match self.strip(ty) {
            Ty::Pointer { to, size, .. } if depth < 8 => Ty::Pointer {
                to: Box::new(self.canonical(&to, depth + 1)),
                size,
                reference: false,
            },
            Ty::Array { of, count } if depth < 8 => Ty::Array {
                of: Box::new(self.canonical(&of, depth + 1)),
                count,
            },
            other => other,
        }
    }

    /// The type of the member of `bytes` bytes at `offset` of what
    /// `pointee` is, and its name as `->name` would print it.
    fn member_type(&mut self, pointee: &Ty, offset: i64, bytes: u64) -> Option<(Ty, String)> {
        let offset = u64::try_from(offset).ok()?;
        let element = self.stride(pointee)?;
        let (index, within) = (offset / element, offset % element);
        let whole = || (within == 0 && element == bytes).then(|| (pointee.clone(), String::new()));
        let Some(def) = self.aggregate(pointee) else {
            return whole().map(|(ty, _)| (ty, format!("[{index}]")));
        };
        let (path, ty) = self.member_lookup(&def, within, bytes)?;
        if path.is_empty() {
            return whole().map(|(ty, _)| (ty, format!("[{index}]")));
        }
        let shown = path_text("", &path, index == 0);
        let shown = match shown.strip_prefix("->") {
            Some(member) => member.to_owned(),
            None => format!("[{index}]{shown}"),
        };
        Some((ty, shown))
    }

    /// Whether `ty` is a floating-point value.
    fn floating(&self, ty: &Ty) -> bool {
        matches!(
            self.strip(ty),
            Ty::Base {
                encoding: Encoding::Float,
                ..
            }
        )
    }

    /// The function the `token` of `line` calls, and the name the text with
    /// `edits` shows for it. None where the call is written another way.
    fn callee_shown(
        &self,
        line: &SourceLine,
        token: &Token,
        edits: &[LineEdit],
    ) -> Option<(u64, String)> {
        let address = called(token)?;
        let start = token.start as usize;
        let end = start + usize::from(token.len);
        let over = edits
            .iter()
            .find(|edit| edit.start < end && start < edit.end);
        let name = match over {
            Some(edit) if (edit.start, edit.end) == (start, end) => {
                crate::ident::display_text(&edit.text).into_owned()
            }
            Some(_) => return None,
            None => match self.set.function_name(address) {
                Some(name) => store::in_text::shown(self.set, name),
                None => line.text.get(start..end).unwrap_or_default().to_owned(),
            },
        };
        Some((address, name))
    }

    /// What the callees the text of `lines` under `edits` names return, as a
    /// variable of that type is declared, where the debug information or a
    /// user says so. `?` is any other type, and two functions of one name
    /// that differ.
    fn shown_results(
        &self,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
    ) -> crate::decompile::Results {
        let mut found: BTreeMap<String, Option<String>> = BTreeMap::new();
        for (line, edits) in lines.iter().zip(edits) {
            for token in &line.tokens {
                let Some((address, name)) = self.callee_shown(line, token, edits) else {
                    continue;
                };
                let callee = self.bound_callees.get(&address).copied().unwrap_or(address);
                let says = self.result_stated(address)
                    && !self.result_differs(callee)
                    && !self.result_differs(address);
                let signature = self.callee_signature(address).filter(|_| says);
                let ty = signature.map(|signature| {
                    let shown = (signature.ret.as_ref()).and_then(|ret| self.number_spelled(ret));
                    shown.unwrap_or_else(|| "?".to_owned())
                });
                let known = found.entry(name).or_insert_with(|| ty.clone());
                if *known != ty {
                    *known = Some("?".to_owned());
                }
            }
        }
        crate::decompile::Results(
            (found.into_iter())
                .filter(|(name, _)| !name.is_empty())
                .filter_map(|(name, ty)| Some((name, ty?)))
                .collect(),
        )
    }

    /// The type `ty` of a number or a pointer as the text declares a variable
    /// of it.
    fn number_spelled(&self, ty: &Ty) -> Option<String> {
        Some(match self.strip(ty) {
            Ty::Base { encoding, size, .. } => match (encoding, size) {
                (Encoding::Bool, 1) => "bool".to_owned(),
                (Encoding::Signed | Encoding::SignedChar, 1 | 2 | 4 | 8) => {
                    format!("int{}_t", size * 8)
                }
                (Encoding::Unsigned | Encoding::UnsignedChar, 1 | 2 | 4 | 8) => {
                    format!("uint{}_t", size * 8)
                }
                (Encoding::Float, 4) => "float".to_owned(),
                (Encoding::Float, 8) => "double".to_owned(),
                _ => return None,
            },
            Ty::Pointer {
                reference: false, ..
            }
            | Ty::Named {
                kind: DefKind::Enum,
                ..
            } => c::render(ty, ""),
            _ => return None,
        })
    }

    /// What the text of `lines` under `edits` calls the functions that
    /// return `bool` and the `_Bool`s in memory (`bools`, by line), where a
    /// prototype or a declaration of the debug information or a user says so
    /// and nothing else shown has the name.
    fn shown_bools(
        &self,
        lines: &[SourceLine],
        edits: &[Vec<LineEdit>],
        bools: &[Vec<BoolAccess>],
    ) -> crate::decompile::Bools {
        let mut calls: BTreeMap<String, bool> = BTreeMap::new();
        for (line, edits) in lines.iter().zip(edits) {
            for token in &line.tokens {
                let Some((address, name)) = self.callee_shown(line, token, edits) else {
                    continue;
                };
                let callee = self.bound_callees.get(&address).copied().unwrap_or(address);
                let says = self.result_stated(address)
                    && !self.result_differs(callee)
                    && !self.result_differs(address)
                    && self
                        .callee_signature(address)
                        .is_some_and(|signature| self.bool_result(&signature));
                let known = calls.entry(name).or_insert(says);
                *known &= says;
            }
        }
        let mut places = BTreeSet::new();
        let mut others = self.no_bools.borrow().clone();
        for access in bools.iter().flatten() {
            if let Some((one, two)) = crate::decompile::bool_keys(&access.member) {
                let keys = [Some(one), two].into_iter().flatten();
                match access.shared {
                    true => others.extend(keys),
                    false => places.extend(keys),
                }
            }
        }
        let known = |names: &BTreeMap<String, bool>| {
            (names.iter())
                .filter(|(name, says)| **says && !name.is_empty())
                .map(|(name, _)| name.clone())
                .collect()
        };
        crate::decompile::Bools {
            calls: known(&calls),
            virtuals: known(&self.virtual_bools),
            places: places.difference(&others).cloned().collect(),
        }
    }

    /// The types the set states for the variables of the function at
    /// `entry` (the function shown: what it loaded).
    fn stated_variables(&self, entry: u64, artifact: &str) -> HashMap<String, Ty> {
        if entry == self.entry {
            return self.stated.clone();
        }
        let mut out = HashMap::new();
        if let Some(signature) = flow::Stated::signature(self, entry) {
            for (register, index) in self.parameter_registers(&signature) {
                out.insert(register.to_owned(), signature.params[index].1.clone());
            }
        }
        let prefix = format!("0x{entry:x}/");
        for (key, value) in self.set.prefixed(store::VARIABLE, &prefix) {
            if !self.set.pin_holds(entry, &value.value["pin"], artifact) {
                continue;
            }
            let variable = &key[prefix.len()..];
            if store::stack_slot(variable, self.stack_pointer).is_some() {
                continue;
            }
            if let Ok(ty) = store::in_text::ty_from_json(self.set, &value.value["type"]) {
                out.insert(variable.to_owned(), ty);
            }
        }
        out
    }
}

impl Context<'_> {
    /// Whether each variable a PDB has in a register from code in `span` on, in
    /// the function at `entry`, is as `fits` says.
    fn begun(
        &self,
        entry: u64,
        span: std::ops::RangeInclusive<u64>,
        fits: &dyn Fn(&Value) -> bool,
    ) -> bool {
        let Some(signature) = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(entry))
        else {
            return true;
        };
        let value = store::unpack(&signature.value);
        let begins = |range: &Value| {
            // The register, whether it is doubtful, and pairs of an offset
            // and a length.
            let Some(range) = range.as_array() else {
                return false;
            };
            let live = range.get(2..).unwrap_or_default();
            (live.chunks(2)).any(|live| {
                (live[0].as_i64())
                    .is_some_and(|start| span.contains(&entry.wrapping_add_signed(start)))
            })
        };
        (value["registers"].as_array().into_iter().flatten()).all(|local| {
            // What a function inlined there has begins at a value of its own.
            local["inlined"] == true
                || fits(local)
                || !(local["ranges"].as_array().into_iter().flatten()).any(begins)
        })
    }
}

impl flow::Stated for Context<'_> {
    fn variables(&self, entry: u64, artifact: &str) -> HashMap<String, Ty> {
        self.stated_variables(entry, artifact)
    }

    fn global(&self, address: u64) -> Option<Ty> {
        self.globals.get(&address).map(|global| global.ty.clone())
    }

    fn signature(&self, entry: u64) -> Option<Signature> {
        let callee = entry != self.entry;
        let address = entry;
        let entry = self
            .set
            .get(store::SIGNATURE, &annotations::address_key(entry))
            .filter(|_| !(callee && self.clones.contains(&entry)));
        let Some(entry) = entry else {
            return callee.then(|| self.public_prototype(address)).flatten();
        };
        let value = store::unpack(&entry.value);
        // Another function's prototype is not applied where it belongs to
        // the source function of a compiler's copy, or where functions
        // identical code folding merged give their parameters other
        // types.
        if callee && (value["clone"] == true || value["folded_params_differ"] == true) {
            return None;
        }
        let signature = store::in_text::signature_from_json(self.set, &value).ok()?;
        Some(self.by_address(signature))
    }

    fn param(&self, signature: &Signature, index: usize, count: usize) -> Option<Ty> {
        let fixed = signature.params.len();
        if count != fixed && !(signature.variadic && count >= fixed) {
            return None;
        }
        // A call passes a hidden result pointer among its arguments.
        if self.hidden_return(signature) != Ok(None) {
            return None;
        }
        // Arguments print in the order of their registers: only a
        // parameter after integer ones only is the printed one.
        let before = signature.params.get(..=index)?;
        before
            .iter()
            .all(|(_, ty)| integer_class(ty, &self.abi, &self.resolvers, 0))
            .then(|| signature.params[index].1.clone())
    }

    fn member(&mut self, pointer: &Ty, offset: i64, bytes: u64) -> Option<(Ty, String)> {
        let Ty::Pointer { to, .. } = self.strip(pointer) else {
            return None;
        };
        self.member_type(&to, offset, bytes)
    }

    fn element(
        &mut self,
        pointer: &Ty,
        offset: i64,
        scales: &[(i64, ranges::Bounds)],
        bytes: Option<u64>,
    ) -> Option<Ty> {
        let Ty::Pointer { to, .. } = self.strip(pointer) else {
            return None;
        };
        let (scales, bounds): (Vec<i64>, Vec<ranges::Bounds>) = scales.iter().copied().unzip();
        self.scaled_member(&to, offset, &scales, bytes, &[], &bounds)
            .filter(|(path, _)| !self.other_stride(&to, path, &bounds))
            .map(|(_, ty)| ty)
    }

    fn inside_global(&self, address: u64, bytes: Option<u64>) -> Option<Ty> {
        let (start, ty) = self.typed_global(address)?;
        let offset = i64::try_from(address - start).ok()?;
        self.scaled_member(&ty, offset, &[], bytes, &[], &[])
            .map(|(_, ty)| ty)
    }

    fn structure(&self, name: &str) -> Option<Ty> {
        let to = Ty::Named {
            kind: DefKind::Struct,
            name: name.to_owned(),
        };
        self.size_of(&to).filter(|size| *size > 0)?;
        Some(Ty::Pointer {
            to: Box::new(to),
            size: self.abi.pointer_size,
            reference: false,
        })
    }

    fn result(&self, signature: &Signature) -> Option<Ty> {
        match self.hidden_return(signature) {
            Ok(None) => signature.ret.clone(),
            Ok(Some(_)) => Some(Ty::Pointer {
                to: Box::new(signature.ret.clone()?),
                size: self.abi.pointer_size,
                reference: false,
            }),
            Err(()) => None,
        }
    }

    fn converts(&self, address: u64) -> bool {
        self.function_name(address)
            .is_some_and(|name| flow::converts(&name))
    }

    fn life(&self, address: u64) -> Option<flow::Life> {
        flow::life(&self.function_name(address)?)
    }

    fn returns_this(&self) -> bool {
        self.abi.name == "win64"
    }

    fn virtual_ends(&self, pointer: &Ty, offset: i64) -> bool {
        self.entry_at(pointer, offset)
            .is_some_and(|function| function.name.starts_with('~'))
    }

    fn has_virtual(&self, pointer: &Ty, offset: i64) -> bool {
        self.virtual_at(pointer, offset).is_some()
    }

    fn virtual_function(&self, pointer: &Ty, offset: i64) -> Option<Signature> {
        self.virtual_at(pointer, offset)
            .map(|function| self.by_address(function.signature))
    }

    fn several(&self, pointer: &Ty, offset: i64) -> bool {
        let Ty::Pointer { to, .. } = self.strip(pointer) else {
            return false;
        };
        u64::try_from(offset).is_ok_and(|offset| self.several_pointers(&to, offset))
    }

    fn several_global(&self, address: u64) -> bool {
        self.typed_global(address)
            .is_some_and(|(start, ty)| self.several_pointers(&ty, address - start))
    }

    fn to_function(&self, ty: &Ty) -> bool {
        matches!(self.strip(ty), Ty::Pointer { to, .. }
            if matches!(self.strip(&to), Ty::Function(_)))
    }

    fn pointed_function(&self, ty: &Ty, name: &str) -> Option<Signature> {
        self.function_pointed(ty, name)
    }

    fn begins(&self, outer: &Ty, inner: &Ty) -> bool {
        let (Ty::Pointer { to: outer, .. }, Ty::Pointer { to: inner, .. }) =
            (self.strip(outer), self.strip(inner))
        else {
            return false;
        };
        let inner = self.canonical(&inner, 0);
        let mut at = *outer;
        for _ in 0..16 {
            let Some(base) = self.aggregate(&at).and_then(|def| {
                (def.fields.iter())
                    .find(|field| field.offset == 0 && field.name.starts_with("__base_"))
                    .map(|field| field.ty.clone())
            }) else {
                return false;
            };
            if self.canonical(&base, 0) == inner {
                return true;
            }
            at = base;
        }
        false
    }

    fn states_result(&self, callee: u64) -> bool {
        !self.result_differs(callee) && self.result_stated(callee)
    }

    fn travels(&self, ty: &Ty) -> bool {
        let Ty::Pointer { to, .. } = self.strip(ty) else {
            return false;
        };
        let mut to = *to;
        if let Ty::Function(signature) = self.strip(&to) {
            return self.in_text_order(&signature);
        }
        for _ in 0..4 {
            match self.strip(&to) {
                Ty::Named {
                    kind: DefKind::Struct | DefKind::Union,
                    ..
                } => return true,
                Ty::Pointer { to: inner, .. } => to = *inner,
                _ => return false,
            }
        }
        false
    }

    fn shared(&self, pointer: &Ty, offset: i64, bytes: u64) -> bool {
        let Ty::Pointer { to, .. } = self.strip(pointer) else {
            return true;
        };
        let (mut ty, Ok(mut at)) = (self.strip(&to), u64::try_from(offset)) else {
            return true;
        };
        for _ in 0..16 {
            if let Ty::Array { of, .. } = &ty {
                let Some(size) = self.size_of(of).filter(|size| *size > 0) else {
                    return true;
                };
                at %= size;
                ty = self.strip(of);
                continue;
            }
            let Some(def) = self.aggregate(&ty) else {
                return false;
            };
            let mut over = def.fields.iter().filter(|field| {
                let size = self.size_of(&field.ty).unwrap_or(0);
                // A base class without members has no bytes of its own: it
                // is where the first member is.
                let empty = field.name.starts_with("__base_")
                    && size == 1
                    && (self.aggregate(&field.ty)).is_some_and(|base| base.fields.is_empty());
                field.offset < at + bytes && at < field.offset + size && !empty
            });
            let (Some(field), None) = (over.next(), over.next()) else {
                return true;
            };
            let Some(within) = at.checked_sub(field.offset) else {
                return true;
            };
            at = within;
            ty = self.strip(&field.ty);
        }
        true
    }

    fn untyped_pointer(&self, ty: &Ty) -> bool {
        matches!(self.strip(ty), Ty::Pointer { to, .. } if self.strip(&to) == Ty::Void)
    }

    fn stored_as(&self, from: &Ty, to: &Ty) -> bool {
        match (self.strip(from), self.strip(to)) {
            (Ty::Pointer { to: a, .. }, Ty::Pointer { to: b, .. }) => {
                let (a, b) = (self.strip(&a), self.strip(&b));
                b == Ty::Void || flow::Stated::same(self, &a, &b) || self.begins(from, to)
            }
            _ => true,
        }
    }

    fn to_const(&self, pointer: &Ty) -> bool {
        match self.strip(pointer) {
            Ty::Pointer { to, .. } => (self.qualifiers(&to)).is_none_or(|(constant, _)| constant),
            _ => false,
        }
    }

    fn to_number(&self, ty: &Ty) -> bool {
        let Ty::Pointer { to, .. } = self.strip(ty) else {
            return false;
        };
        match self.strip(&to) {
            // `void **` is how a table of functions is declared: it says
            // nothing of what stands there.
            Ty::Pointer { to, .. } => !matches!(self.strip(&to), Ty::Void),
            Ty::Base { .. } | Ty::Void => true,
            Ty::Named { kind, .. } => kind == DefKind::Enum,
            _ => false,
        }
    }

    fn to_plain_number(&self, ty: &Ty) -> bool {
        self.points_to_plain_number(ty)
    }

    fn to_char(&self, ty: &Ty) -> bool {
        self.points_to_char(ty)
    }

    fn text(&self) -> Option<Ty> {
        if self.no_texts {
            return None;
        }
        Some(Ty::Pointer {
            to: Box::new(Ty::Qualified {
                ty: Box::new(Ty::Base {
                    name: "char".to_owned(),
                    size: 1,
                    encoding: Encoding::SignedChar,
                }),
                is_const: true,
                is_volatile: false,
            }),
            size: self.abi.pointer_size,
            reference: false,
        })
    }

    fn takes_text(&self, ty: &Ty) -> bool {
        let Ty::Pointer { to, .. } = self.strip(ty) else {
            return false;
        };
        let constant = matches!(self.qualifiers(&to), Some((true, false)));
        constant && (self.strip(&to) == Ty::Void || self.points_to_char(ty))
    }

    fn text_param(&self, signature: &Signature, index: usize) -> bool {
        let Some(taken) = signature.params.get(..=index) else {
            // One of `...`, or one left over that the call does not show.
            return true;
        };
        // As in `param`, which also asks that the call has as many.
        let printed = self.hidden_return(signature) == Ok(None)
            && (taken.iter()).all(|(_, ty)| integer_class(ty, &self.abi, &self.resolvers, 0));
        printed && self.takes_text(&taken[index].1)
    }

    fn text_from(&self, entry: u64, at: u64) -> bool {
        self.begun(entry, at..=at, &|local| {
            local["parameter"] == true || local["kind"] == "pointer" && local["to"] == 1
        })
    }

    fn held_as(&self, entry: u64, line: usize, ty: &Ty) -> bool {
        let Some(neighbours) = self.neighbours else {
            return true;
        };
        match neighbours.held(entry, line) {
            flow::LocalsHeld::NoRecord => true,
            flow::LocalsHeld::Unknown => false,
            flow::LocalsHeld::Types(types) => types.iter().all(|of| {
                store::in_text::ty_from_json(self.set, of)
                    .is_ok_and(|of| flow::Stated::same(self, &of, ty))
            }),
        }
    }

    fn literal(&self, address: u64) -> bool {
        self.short_literal(address).is_some()
    }

    fn same(&self, a: &Ty, b: &Ty) -> bool {
        self.canonical(a, 0) == self.canonical(b, 0)
    }

    fn pointee_size(&self, pointer: &Ty) -> Option<u64> {
        match self.strip(pointer) {
            Ty::Pointer { to, .. } => self.size_of(&to),
            _ => None,
        }
    }
}

/// A parsed memory access.
#[derive(Debug)]
enum Node {
    Ident(String),
    /// `p->field_18` of an inferred structure.
    Field(String, String),
    Number(u64),
    Offset(Box<Node>, i64),
    /// `float`: the cast reads a floating-point value.
    Deref {
        size: u64,
        float: bool,
        operand: Box<Node>,
    },
}

struct Parser<'a> {
    text: &'a [u8],
    at: usize,
    pointer_size: u64,
}

/// How a variable the text computes with is used.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PointerUse {
    /// Its value is computed with: an operand of a binary arithmetic or
    /// bitwise operator, or read through (`*p`).
    Value,
    /// Indexed (`p[k]`, `p->f`): a postfix operator binds tighter than a
    /// cast, so the cast is parenthesised.
    Indexed,
    /// The target of an update (`p += k`, `p++`, `--p`).
    Updated,
}

/// How the token at `start..end` of `text` is used, as the printer writes
/// it (a binary operator has spaces on both sides; a unary one has none
/// after it), when the text reads through it or computes with it, there or
/// further out ([`value::reaches_arithmetic`]). `None` only where nothing
/// but the address counts, whatever the pointer points to: a declaration, a
/// copy, an argument, a comparison, a return, a conversion, `!p` and `&p`.
/// What cannot be read is taken to compute.
fn pointer_use(text: &str, start: usize, end: usize) -> Option<PointerUse> {
    const OPERATORS: [&str; 10] = ["+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>"];
    let after = &text[end..];
    let before = &text[..start];
    let operand_end = |rest: &str| {
        rest.ends_with(|last: char| last.is_ascii_alphanumeric() || "_)]".contains(last))
    };
    if after.starts_with("++")
        || after.starts_with("--")
        || before.ends_with("++")
        || before.ends_with("--")
        || OPERATORS.iter().any(|operator| {
            after
                .strip_prefix(' ')
                .and_then(|rest| rest.strip_prefix(operator))
                .is_some_and(|rest| rest.starts_with("= "))
        })
    {
        return Some(PointerUse::Updated);
    }
    let binary = OPERATORS.iter().any(|operator| {
        after
            .strip_prefix(' ')
            .and_then(|rest| rest.strip_prefix(operator))
            .is_some_and(|rest| rest.starts_with(' '))
            || before
                .strip_suffix(' ')
                .and_then(|rest| rest.strip_suffix(operator))
                .and_then(|rest| rest.strip_suffix(' '))
                .is_some_and(operand_end)
            || before
                .strip_suffix(' ')
                .and_then(|rest| rest.strip_suffix('='))
                .and_then(|rest| rest.strip_suffix(operator))
                .is_some_and(|rest| rest.ends_with(' '))
    });
    if after.starts_with('[') || after.starts_with("->") {
        return Some(PointerUse::Indexed);
    }
    if binary || unary_star(before) || before.ends_with(['~', '-']) {
        return Some(PointerUse::Value);
    }
    // Any other `*` is a declaration's (`uint32_t *p`), and without a
    // parenthesis every other operator beside it compares, chooses or
    // assigns.
    if before.ends_with('*') || !before.contains(['(', '[']) {
        return None;
    }
    // Further out: `(c ? p : q) + k`, `*(c ? p : q)`, `(p = q) + k`.
    let Some(code) = operand::code(text) else {
        return Some(PointerUse::Value);
    };
    value::reaches_arithmetic(&code, start, end).then(|| {
        if code[end..].trim_start().starts_with("= ") {
            PointerUse::Updated
        } else {
            PointerUse::Value
        }
    })
}

/// `ident` at `start..end`, which the text declares a pointer to `declared`
/// and the types a `void *` shown as `shown`, with its offset in bytes where
/// that is a constant: `p[3]` is `*(float *)((uint8_t *)p + 0xc)`,
/// `*(uint8_t*)(p + 5 /* 0x14 bytes */)` is `*(uint8_t*)((uint8_t *)p + 0x14)`,
/// and `(uint64_t)p` stays.
fn byte_pointer_use(
    text: &str,
    (start, end): (usize, usize),
    shown: &str,
    declared: Option<&fields::Declared>,
) -> Option<LineEdit> {
    let Some(fields::Declared::Pointer { element, bytes }) = declared else {
        return None;
    };
    let edit = |end: usize, new: String| {
        Some(LineEdit {
            start,
            end,
            text: new,
            kind: "parameter",
            was: text[start..end].to_owned(),
        })
    };
    let (before, after) = (&text[..start], &text[end..]);
    let bytes_in = |step: u64| step.checked_mul(*bytes).filter(|&all| all < 1 << 31);
    if before.ends_with("(uint64_t)") {
        return edit(end, shown.to_owned());
    }
    if let Some(rest) = after.strip_prefix('[') {
        let close = rest.find(']')?;
        let offset = bytes_in(literal_value(&rest[..close])?)?;
        let past = &rest[close + 1..];
        // A postfix operator would bind to the parenthesis.
        if past.starts_with(['[', '.'])
            || past.starts_with("->")
            || past.starts_with("++")
            || past.starts_with("--")
            || before.ends_with(['&', '+', '-'])
        {
            return None;
        }
        let place = if offset == 0 {
            shown.to_owned()
        } else {
            format!("((uint8_t *){shown} + {offset:#x})")
        };
        return edit(end + close + 2, format!("*({element} *){place}"));
    }
    // `*(uint8_t*)(p + 0x109 /* 0x424 bytes */)`
    let rest = after.strip_prefix(" + ")?;
    let close = rest.find(')')?;
    let inside = &rest[..close];
    let number = inside.split(" /*").next()?;
    if !before.ends_with("*)(")
        || inside
            .strip_prefix(number)
            .is_some_and(|note| !note.is_empty() && !note.ends_with(" bytes */"))
    {
        return None;
    }
    let offset = bytes_in(literal_value(number)?)?;
    edit(
        end + " + ".len() + close,
        format!("(uint8_t *){shown} + {offset:#x}"),
    )
}

/// How the stored text reads the bytes a member, a local or a global is
/// shown in place of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Integer {
        signed: bool,
    },
    Float,
    /// A pointer that steps by `step` bytes; `None` for a pointer the
    /// printer never computes with (a struct-types structure's).
    Pointer {
        step: Option<u64>,
    },
}

/// The type the text declares a field, a slot or a global of `size` bytes
/// read as `read` with.
fn declared_spelling(size: u64, read: Read) -> String {
    match read {
        Read::Integer { .. } => format!("uint{}_t", size * 8),
        Read::Float if size == 4 => "float".to_owned(),
        Read::Float => "double".to_owned(),
        Read::Pointer { .. } => "void *".to_owned(),
    }
}

/// Where the shown expression stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// The target of a plain assignment.
    Stored,
    /// Computed with, indexed or updated ([`pointer_use`]).
    Computed(PointerUse),
    /// Copied, passed, compared or returned.
    Read,
}

fn standing(text: &str, start: usize, end: usize) -> Standing {
    if let Some(used) = pointer_use(text, start, end) {
        return Standing::Computed(used);
    }
    // The printer may note the address after the place (`/* 0x4010 */`).
    let after = &text[end..];
    let after = match after
        .strip_prefix(" /*")
        .and_then(|note| note.split_once("*/"))
    {
        Some((_, rest)) => rest,
        None => after,
    };
    if after.starts_with(" = ") {
        return Standing::Stored;
    }
    Standing::Read
}

const INTEGER_CAST: &str = "(uint64_t)";

/// Where the call starts whose callee's name is at `name`: `Cls::f(...)`
/// with its class.
fn call_start(text: &str, name: usize) -> usize {
    let bytes = text.as_bytes();
    let part = |at: &usize| in_name(bytes, *at) || matches!(bytes[*at], b':' | b'~');
    let start = name - (0..name).rev().take_while(part).count();
    if text[start..name].contains("::") {
        start
    } else {
        name
    }
}

/// Whether `text` ends with a unary `*` (one that reads or writes through
/// what follows). The printer writes a binary one with spaces on both
/// sides, so any other than a declaration's, which follows the name of a
/// type, is one: `(uint32_t)*p`, `if (c) *p = 1;`, `return *p`, `**p`.
fn unary_star(text: &str) -> bool {
    let rest = text.trim_end_matches('*');
    if rest.len() == text.len() {
        return false;
    }
    let rest = rest.trim_end();
    let name = &rest[name_start(rest.as_bytes(), rest.len())..];
    matches!(name, "" | "return" | "else" | "do" | "case")
}

/// The parameters the header `line` declares, with the type each has there:
/// the body computes with them as those (`uint32_t rdi`).
fn stored_parameters(line: &SourceLine) -> Vec<(String, String)> {
    line.tokens
        .iter()
        .filter(|token| token.kind == TokenKind::Param)
        .filter_map(|token| {
            let at = token.start as usize;
            let name = line.text.get(at..at + usize::from(token.len))?;
            let before = &line.text[..at];
            let spelled = before[before.rfind(['(', ','])? + 1..].trim();
            Some((name.to_owned(), spelled.to_owned()))
        })
        .collect()
}

/// Whether the token at `start..end` of `text` is a name a declaration
/// line declares (`uint32_t local_24, local_c;`, `extern uint64_t g_6b4f0;`,
/// `const char *local_30;`).
fn declarator(text: &str, start: usize, end: usize) -> bool {
    let line = text.trim();
    let after = &text[end..];
    let before = text[..start].trim_end_matches('*');
    (after.starts_with(',') || after.starts_with(';'))
        && line.ends_with(';')
        && !line.contains(['=', '(', '['])
        && (before.ends_with(' ') || before.ends_with(", "))
        && before.trim_start() != ""
        && !line.starts_with("return ")
        && !line.starts_with("goto ")
}

/// The type the access at `start` of `text` reads (`*(uint32_t*)...`).
fn access_spelling(text: &str, start: usize) -> Option<&str> {
    let rest = text.get(start..)?.strip_prefix("*(")?;
    let name = &rest[..rest.find("*)")?];
    (cast_size(name).is_some() || name.ends_with('*') && fields::spelling_bytes(name).is_some())
        .then_some(name)
}

/// `code` with an empty pair for each parenthesized group that does not hold
/// `start..end`: `() + v1` of `(v2 >> 31) + v1`.
fn groups_beside(code: &str, start: usize, end: usize) -> String {
    let mut out = String::with_capacity(code.len());
    let mut open = Vec::new();
    for (at, byte) in code.char_indices() {
        out.push(byte);
        match byte {
            '(' => open.push((at, out.len())),
            ')' => {
                if let Some((from, kept)) = open.pop()
                    && !(from < start && end <= at)
                {
                    out.truncate(kept);
                    out.push(')');
                }
            }
            _ => {}
        }
    }
    out
}

/// `part` without the printer's notes (`/* 0x4010 */`); `None` for a note
/// that does not end.
fn without_comments(part: &str) -> Option<String> {
    let mut out = String::with_capacity(part.len());
    let mut rest = part;
    while let Some(open) = rest.find("/*") {
        out.push_str(&rest[..open]);
        let close = rest[open..].find("*/")?;
        rest = &rest[open + close + 2..];
    }
    out.push_str(rest);
    Some(out)
}

/// Whether `expression` uses only integer conversions and operators whose
/// result's low bits depend on their operands' low bits alone: `+ - * & |
/// ^ ~` and a shift left by a constant. No comparison, logical operator,
/// division, right shift, condition, call, subscript, member, string or
/// floating-point value.
fn low_bits_only(expression: &str) -> bool {
    let shifts_by_constants = expression.match_indices("<<").all(|(at, _)| {
        expression[at + 2..]
            .trim_start()
            .starts_with(|first: char| first.is_ascii_digit())
    });
    let operators = expression.replace("<<", "");
    shifts_by_constants
        && !operators.contains(['<', '>', '/', '%', '?', '!', '=', ',', '[', '.', '"', ';'])
        && !expression.contains("&&")
        && !expression.contains("||")
        && !expression.contains("float")
        && !expression.contains("double")
        && !expression.match_indices('(').any(|(open, _)| {
            expression[..open].ends_with(|last: char| last.is_ascii_alphanumeric() || last == '_')
        })
}

/// Whether `expression` is, at its top level, a chain of `&` one of whose
/// operands is a constant below `limit`: its value is below `limit`.
fn masked(expression: &str, limit: u64) -> bool {
    let bytes = expression.as_bytes();
    let mut depth = 0usize;
    let mut cuts = vec![0];
    for (at, &byte) in bytes.iter().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'|' | b'^' if depth == 0 => return false,
            b'&' if depth == 0 => {
                // A binary `&` follows an operand; a unary one takes an
                // address.
                let operand = expression[..at].trim_end().ends_with(|last: char| {
                    last.is_ascii_alphanumeric() || last == '_' || last == ')'
                });
                if operand {
                    cuts.push(at);
                }
            }
            _ => {}
        }
    }
    if cuts.len() < 2 {
        return false;
    }
    cuts.push(expression.len());
    cuts.windows(2).any(|pair| {
        let operand = expression[pair[0]..pair[1]].trim_start_matches('&').trim();
        let operand = match operand.strip_suffix('u') {
            Some(digits) if operand.starts_with(|first: char| first.is_ascii_digit()) => digits,
            _ => operand,
        };
        let value = match operand.strip_prefix("0x") {
            Some(hex) => u64::from_str_radix(hex, 16).ok(),
            None => operand.parse::<u64>().ok(),
        };
        value.is_some_and(|value| value < limit)
    })
}

/// Where the statement of `text` starts that a condition in front of it, or
/// none, decides on: `v1 = v2;` of `if (v3 < 2) v1 = v2;`.
fn unconditional(text: &str) -> usize {
    let first = text.len() - text.trim_start().len();
    let after = || {
        let at = first
            + ["if (", "else if ("]
                .iter()
                .find(|start| text[first..].starts_with(**start))?
                .len();
        let code = operand::code(text)?;
        let (_, close) = operand::enclosing(&code, at, at).ok()??;
        text[close + 1..].starts_with(' ').then_some(close + 2)
    };
    after().unwrap_or(first)
}

/// Where the returned expression starts in a line that is a `return`
/// statement, alone or under a condition (`if (v1 > 3) return v2;`).
fn returned(text: &str) -> Option<usize> {
    let mut at = text.len() - text.trim_start().len();
    if text[at..].starts_with("if (") {
        let code = operand::code(text)?;
        let open = at + "if (".len();
        let (_, close) = operand::enclosing(&code, open, open).ok()??;
        at = close + 1 + text[close + 1..].strip_prefix(' ').map(|_| 1)?;
    }
    text[at..]
        .starts_with("return ")
        .then_some(at + "return ".len())
}

/// The expression of `text` when it is a statement `return expression;`
/// (with `true`) or `place = expression;` (with `false`), without the
/// printer's notes.
fn statement(text: &str, anywhere: bool) -> Option<(bool, String)> {
    let from = if anywhere { unconditional(text) } else { 0 };
    let text = without_comments(&text[from..])?;
    let body = text.trim().strip_suffix(';')?;
    if let Some(value) = body.strip_prefix("return ") {
        return Some((true, value.trim().to_owned()));
    }
    let (_, value) = body.split_once(" = ")?;
    Some((false, value.trim().to_owned()))
}

pub(super) fn cast_size(name: &str) -> Option<u64> {
    Some(match name {
        "int8_t" | "uint8_t" | "char" | "bool" => 1,
        "int16_t" | "uint16_t" => 2,
        "int32_t" | "uint32_t" | "float" => 4,
        "int64_t" | "uint64_t" | "double" => 8,
        "int128_t" | "uint128_t" => 16,
        _ => return None,
    })
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, at: usize, pointer_size: u32) -> Self {
        Self {
            text: text.as_bytes(),
            at,
            pointer_size: pointer_size.into(),
        }
    }

    fn eat(&mut self, literal: &str) -> bool {
        if self.text[self.at.min(self.text.len())..].starts_with(literal.as_bytes()) {
            self.at += literal.len();
            true
        } else {
            false
        }
    }

    fn spaces(&mut self) {
        while self.text.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
    }

    fn word(&mut self) -> Option<&'a str> {
        let start = self.at;
        while self
            .text
            .get(self.at)
            .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
        {
            self.at += 1;
        }
        (self.at > start)
            .then(|| std::str::from_utf8(&self.text[start..self.at]).ok())
            .flatten()
    }

    /// `*(T*)operand`; returns the end offset and the node.
    fn deref(&mut self, depth: usize) -> Option<(usize, Node)> {
        if depth > MAX_EXPR_DEPTH || !self.eat("*(") {
            return None;
        }
        let name = self.word()?;
        // `*(uint32_t **)(p + 8)`: a pointer is read.
        let mut stars = 0;
        self.eat(" ");
        while self.eat("*") {
            stars += 1;
        }
        if stars == 0 || !self.eat(")") {
            return None;
        }
        let size = if stars > 1 {
            self.pointer_size
        } else {
            cast_size(name)?
        };
        let operand = self.operand(depth + 1)?;
        Some((
            self.at,
            Node::Deref {
                size,
                float: stars == 1 && matches!(name, "float" | "double"),
                operand: Box::new(operand),
            },
        ))
    }

    fn atom(&mut self, depth: usize) -> Option<Node> {
        match self.text.get(self.at)? {
            b'*' => self.deref(depth).map(|(_, node)| node),
            // A constant address the constant-literal pass printed as the
            // named data it points at, with the address in a comment after
            // it (`&g_counter /* 0x4010 */`): the address, as printed
            // before that pass.
            b'&' => {
                self.at += 1;
                self.word()?;
                self.spaces();
                if !self.eat("/* 0x") {
                    return None;
                }
                let value = u64::from_str_radix(self.word()?, 16).ok()?;
                self.spaces();
                self.eat("*/").then_some(Node::Number(value))
            }
            b'0' if self.text.get(self.at + 1) == Some(&b'x') => {
                self.at += 2;
                let digits = self.word()?;
                u64::from_str_radix(digits, 16).ok().map(Node::Number)
            }
            byte if byte.is_ascii_alphabetic() || *byte == b'_' => {
                let word = self.word()?;
                // A call or an index is not a plain operand.
                if matches!(self.text.get(self.at), Some(b'(' | b'[')) {
                    return None;
                }
                if self.eat("->") {
                    let field = self.word()?;
                    if matches!(self.text.get(self.at), Some(b'(' | b'[' | b'.'))
                        || self.text[self.at.min(self.text.len())..].starts_with(b"->")
                    {
                        return None;
                    }
                    return Some(Node::Field(word.to_owned(), field.to_owned()));
                }
                Some(Node::Ident(word.to_owned()))
            }
            byte if byte.is_ascii_digit() => {
                let digits = self.word()?;
                digits.parse().ok().map(Node::Number)
            }
            _ => None,
        }
    }

    fn operand(&mut self, depth: usize) -> Option<Node> {
        if !self.eat("(") {
            return self.atom(depth);
        }
        let base = self.atom(depth)?;
        self.spaces();
        let node = if self.eat(")") {
            return Some(base);
        } else if self.eat("+") || self.text.get(self.at) == Some(&b'-') {
            let negative = self.eat("-");
            self.spaces();
            let Node::Number(value) = self.atom(depth)? else {
                return None;
            };
            let value = i64::try_from(value).ok()?;
            Node::Offset(Box::new(base), if negative { -value } else { value })
        } else {
            return None;
        };
        self.spaces();
        self.eat(")").then_some(node)
    }
}

/// The value of a node: its text, its type when known, and whether this
/// layer changed it.
struct Shown {
    text: String,
    ty: Option<Ty>,
    rewritten: bool,
    kind: &'static str,
    /// The node is an address (a number), not a value.
    address: Option<u64>,
}

/// A signature with every name a debug file or a caller chose (parameter,
/// type and base-type names, calling convention) made printable as code
/// (see [`crate::ident`]).
pub(crate) fn safe_signature(sig: &Signature) -> Signature {
    fn base_name(name: &str) -> String {
        // `unsigned long long`: words of letters, digits and _, one space.
        let words = !name.is_empty()
            && !name.starts_with(' ')
            && !name.ends_with(' ')
            && !name.contains("  ")
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b' ');
        if words {
            name.to_owned()
        } else {
            crate::ident::display(name).into_owned()
        }
    }
    fn safe_ty(ty: &Ty) -> Ty {
        match ty {
            Ty::Base {
                name,
                size,
                encoding,
            } => Ty::Base {
                name: base_name(name),
                size: *size,
                encoding: *encoding,
            },
            Ty::Named { kind, name } => Ty::Named {
                kind: *kind,
                name: crate::ident::display(name).into_owned(),
            },
            Ty::Pointer {
                to,
                size,
                reference,
            } => Ty::Pointer {
                to: Box::new(safe_ty(to)),
                size: *size,
                reference: *reference,
            },
            Ty::Array { of, count } => Ty::Array {
                of: Box::new(safe_ty(of)),
                count: *count,
            },
            Ty::Function(sig) => Ty::Function(Box::new(safe_signature(sig))),
            Ty::Qualified {
                ty,
                is_const,
                is_volatile,
            } => Ty::Qualified {
                ty: Box::new(safe_ty(ty)),
                is_const: *is_const,
                is_volatile: *is_volatile,
            },
            Ty::Unknown { reason, size } => Ty::Unknown {
                reason: crate::ident::display_text(reason).into_owned(),
                size: *size,
            },
            Ty::Void => Ty::Void,
        }
    }
    let mut safe = sig.clone();
    safe.ret = sig.ret.as_ref().map(safe_ty);
    for (name, ty) in &mut safe.params {
        if !name.is_empty() {
            *name = crate::ident::display(name).into_owned();
        }
        *ty = safe_ty(ty);
    }
    safe.calling_convention = sig
        .calling_convention
        .as_deref()
        .map(|convention| crate::ident::display(convention).into_owned());
    safe
}

/// The globals `lines` name, and where each is; `None` for a name that two
/// addresses go by.
fn global_names<'l>(lines: impl Iterator<Item = &'l SourceLine>) -> HashMap<String, Option<u64>> {
    let mut names: HashMap<String, Option<u64>> = HashMap::new();
    for line in lines {
        for token in &line.tokens {
            let start = token.start as usize;
            let Some(shown) = line.text.get(start..start + usize::from(token.len)) else {
                continue;
            };
            // `&g /* 0x4028 */` is one token.
            let name = shown.strip_prefix('&').unwrap_or(shown);
            let name = name.split_once(" /*").map_or(name, |(name, _)| name);
            let address = match token.entity {
                Some(EntityRef::Address { address }) => Some(address),
                Some(_) => None,
                None => name
                    .strip_prefix("g_")
                    .and_then(|hex| u64::from_str_radix(hex, 16).ok()),
            };
            if token.kind == TokenKind::Global
                && is_identifier(name)
                && let Some(address) = address
            {
                names
                    .entry(name.to_owned())
                    .and_modify(|known| *known = known.filter(|known| *known == address))
                    .or_insert(Some(address));
            }
        }
    }
    names
}

fn path_text(base: &str, path: &[PathStep], arrow: bool) -> String {
    let mut out = base.to_owned();
    let mut first = true;
    for step in path {
        match step {
            PathStep::Field(name) => {
                out.push_str(if first && arrow { "->" } else { "." });
                // A member name of a type definition: one identifier.
                out.push_str(&crate::ident::display(name));
            }
            PathStep::Index(index) => {
                if first && arrow {
                    out = format!("{out}[0]");
                }
                out.push_str(&format!("[{index}]"));
            }
        }
        first = false;
    }
    out
}

impl Context<'_> {
    /// Follow typedefs and qualifiers to the type itself.
    fn strip(&self, ty: &Ty) -> Ty {
        let mut ty = ty.clone();
        for _ in 0..32 {
            ty = match ty {
                Ty::Qualified { ty, .. } => *ty,
                Ty::Named {
                    kind: DefKind::Typedef,
                    ref name,
                } => match self
                    .resolvers
                    .lookup(DefKind::Typedef, name)
                    .and_then(|def| def.target)
                {
                    Some(target) => target,
                    None => return ty,
                },
                other => return other,
            };
        }
        ty
    }

    fn aggregate(&self, ty: &Ty) -> Option<Rc<TypeDef>> {
        match self.strip(ty) {
            Ty::Named {
                kind: kind @ (DefKind::Struct | DefKind::Union),
                name,
            } => self.resolvers.definition(kind, &name),
            _ => None,
        }
    }

    /// The bytes from one object of type `pointee` to the next. A class whose
    /// members are known and its size is not has no next one: every offset
    /// is one in the object itself.
    fn stride(&self, pointee: &Ty) -> Option<u64> {
        let size = self.size_of(pointee).filter(|size| *size > 0);
        size.or_else(|| {
            self.aggregate(pointee)
                .filter(|def| def.size.is_none() && !def.fields.is_empty())
                .map(|_| u64::MAX)
        })
    }

    fn size_of(&self, ty: &Ty) -> Option<u64> {
        layout::size_align(ty, &self.abi, &self.resolvers).map(|(size, _)| size)
    }

    /// `base` points to `pointee`: the member at `offset` of `size` bytes.
    fn member(&mut self, base: &str, pointee: &Ty, offset: i64, size: u64) -> Option<(String, Ty)> {
        let offset = u64::try_from(offset).ok()?;
        let element = self.stride(pointee)?;
        let index = offset / element;
        let within = offset % element;
        self.note_type(pointee);
        let base = if index > 0 {
            format!("{base}[{index}]")
        } else {
            base.to_owned()
        };
        if let Some(def) = self.aggregate(pointee) {
            let (path, ty) = self.member_lookup(&def, within, size)?;
            if self.is_bool(&ty) && self.shares_byte(pointee, within, &mut 0) {
                let name = bool_place(&path_text(&base, &path, true)).map(str::to_owned);
                self.shared_bools.insert(name);
            }
            if path.is_empty() {
                return (within == 0 && element == size).then(|| {
                    (
                        if index > 0 { base } else { format!("*{base}") },
                        pointee.clone(),
                    )
                });
            }
            return Some((path_text(&base, &path, index == 0), ty));
        }
        (within == 0 && element == size).then(|| {
            (
                if index > 0 { base } else { format!("*{base}") },
                pointee.clone(),
            )
        })
    }

    fn global(&mut self, address: u64, size: u64) -> Option<(String, Ty)> {
        let (&start, global) = self.globals.range(..=address).next_back()?;
        let offset = address - start;
        if offset.checked_add(size)? > global.size {
            return None;
        }
        let global = global.clone();
        let name = self
            .global_label(start)
            .unwrap_or_else(|| format!("g_{start:x}"));
        self.note_type(&global.ty);
        if offset == 0 && size == global.whole {
            return Some((name, global.ty));
        }
        // The global as the only, unnamed member of a wrapper, so arrays,
        // structs and their nesting are searched alike (`g[2][4]`, `g.a.b`).
        let mut wrapper = TypeDef::new(DefKind::Struct, "");
        wrapper.size = Some(global.whole);
        wrapper.fields.push(super::model::Field {
            name: String::new(),
            ty: global.ty.clone(),
            offset: 0,
            bits: None,
        });
        let (path, ty) = self.member_lookup(&wrapper, offset, size)?;
        if self.is_bool(&ty) && self.shares_byte(&global.ty, offset, &mut 0) {
            let name = bool_place(&path_text(&name, &path, false)).map(str::to_owned);
            self.shared_bools.insert(name);
        }
        (!path.is_empty()).then(|| (path_text(&name, &path, false), ty))
    }

    /// What `find` finds for the access `start..end` of `text`, which reads or
    /// writes its bytes as `read`: that says which member of a union it is of
    /// ([`Context::member_lookup`]). Bytes that are only moved as an integer
    /// may be a number too: they say nothing.
    fn reading<T>(
        &mut self,
        text: &str,
        (start, end): (usize, usize),
        read: Option<Read>,
        mut find: impl FnMut(&mut Self) -> T,
    ) -> T {
        // The address of it may be read as anything.
        let address = text[..start].ends_with('&') && !text[..start].ends_with("&&");
        self.read_as = match read {
            _ if address => None,
            Some(Read::Float) => Some(layout::ReadAs::Float),
            Some(Read::Integer { .. }) => Some(layout::ReadAs::Integer),
            Some(Read::Pointer { .. }) | None => None,
        };
        self.by_integer = false;
        let mut found = find(self);
        // The line is only read where it matters.
        if self.by_integer && !computed_with(text, start, end) {
            self.read_as = None;
            found = find(self);
        }
        self.read_as = None;
        found
    }

    /// The member of `def` at `offset` with `size` bytes. A lookup given up
    /// because the type's members overlap too much to search
    /// ([`layout::MAX_MEMBER_STEPS`]) leaves the access as printed, like no
    /// member, and is counted so the reply says some accesses were not
    /// resolved rather than that they have no member.
    fn member_lookup(
        &mut self,
        def: &TypeDef,
        offset: u64,
        size: u64,
    ) -> Option<(Vec<layout::PathStep>, Ty)> {
        let find =
            |read| layout::member_read_as(def, offset, size, read, &self.abi, &self.resolvers);
        let first = find(None);
        // An integer as wide as an address may be one: a pointer keeps it.
        let other = match (self.read_as, &first) {
            (Some(layout::ReadAs::Integer), Ok(Some((_, ty)))) if !self.floating(ty) => None,
            (read, _) => read,
        };
        let found = match other.map(|read| find(Some(read))) {
            Some(Ok(Some(found))) => {
                self.by_integer = other == Some(layout::ReadAs::Integer);
                Ok(Some(found))
            }
            _ => first,
        };
        match found {
            // A class of nothing but its table is as large as that.
            Ok(Some((path, ty))) => self
                .aggregate(&ty)
                .and_then(|_| self.table_member(def, offset, size))
                .or_else(|| Some((self.without_bases(def, path), ty))),
            Ok(None) => self.table_member(def, offset, size),
            Err(layout::MemberLookupCut) => {
                self.member_lookups_cut += 1;
                None
            }
        }
    }

    /// The global `ident` (`g_140065390`) the text declares as an integer
    /// and the set as a pointer to a structure, converted to that pointer.
    fn pointer_global(&self, ident: &str) -> Option<(String, Ty)> {
        if self.spellings.get(ident).map(String::as_str) != Some("uint64_t") {
            return None;
        }
        let hex = ident.strip_prefix("g_");
        let address = match self.global_names.get(ident) {
            Some(address) => *address,
            None => u64::from_str_radix(hex?, 16).ok()?,
        };
        let (name, pointer) = self.global_pointer(address)?;
        // Declared as the pointer it is ([`Context::plan_locals`]).
        if self.retyped.contains_key(ident) {
            return Some((name, pointer));
        }
        let shown = format!("(({}){name})", c::render(&pointer, ""));
        Some((shown, pointer))
    }

    /// The name and the type of the global at `address`, where the set types
    /// it as a pointer to a structure.
    fn global_pointer(&self, address: u64) -> Option<(String, Ty)> {
        let global = self.globals.get(&address)?;
        let Ty::Pointer { to, size, .. } = self.strip(&global.ty) else {
            return None;
        };
        self.aggregate(&to)?;
        let pointer = Ty::Pointer {
            to,
            size,
            reference: false,
        };
        Some((self.global_label(address)?, pointer))
    }

    fn eval(&mut self, node: &Node, depth: usize) -> Option<Shown> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        match node {
            Node::Ident(ident) => {
                if !self.vars.contains_key(ident)
                    && let Some((text, ty)) = self.pointer_global(ident)
                {
                    self.note_type(&ty);
                    return Some(Shown {
                        text,
                        ty: Some(ty),
                        rewritten: false,
                        kind: "global",
                        address: None,
                    });
                }
                let ty = self.vars.get(ident).map(|var| var.ty.clone());
                Some(Shown {
                    text: self.typed_base(ident, ty.as_ref()),
                    ty,
                    rewritten: false,
                    kind: "variable",
                    address: None,
                })
            }
            Node::Number(number) => Some(Shown {
                text: format!("0x{number:x}"),
                ty: None,
                rewritten: false,
                kind: "number",
                address: Some(*number),
            }),
            Node::Offset(..) => None,
            Node::Field(ident, name) => {
                let offset = i64::from_str_radix(name.strip_prefix("field_")?, 16).ok()?;
                let (size, _) = self.inferred(ident, name)?;
                let ty = self.vars.get(ident)?.ty.clone();
                let Ty::Pointer { to, .. } = self.strip(&ty) else {
                    return None;
                };
                let base = self.typed_base(ident, Some(&ty));
                let (text, ty) = self.member(&base, &to, offset, size)?;
                Some(Shown {
                    text,
                    ty: Some(ty),
                    rewritten: true,
                    kind: "field",
                    address: None,
                })
            }
            Node::Deref {
                size,
                float,
                operand,
            } => {
                // Of this access alone, not of those it loads its address by.
                let read_as = self.read_as.take();
                let (base, offset) = match operand.as_ref() {
                    Node::Offset(base, offset) => (base.as_ref(), *offset),
                    other => (other, 0),
                };
                // `p + k` steps by the element of the type the text
                // declares `p` with (a structure's size is not printed).
                let offset = match base {
                    Node::Ident(ident) if offset != 0 && ident != self.stack_pointer => {
                        match self
                            .decls
                            .get(ident)
                            .and_then(|decl| decl.declared.as_ref())
                        {
                            Some(declared) => {
                                offset.checked_mul(i64::try_from(declared.step()?).ok()?)?
                            }
                            None => offset,
                        }
                    }
                    _ => offset,
                };
                // A stack slot.
                if let Node::Ident(ident) = base
                    && ident == self.stack_pointer
                {
                    let var = self.slots.get(&offset)?.clone();
                    if self.aliased_slots.contains(&offset)
                        || self.size_of(&var.ty) != Some(*size)
                        || self.floating(&var.ty) != *float
                        || self.names_a_parameter(&var)
                    {
                        return None;
                    }
                    self.note_type(&var.ty);
                    self.note_slot(offset, &var);
                    return Some(Shown {
                        text: self.shown_slot(offset, &var)?,
                        ty: Some(var.ty),
                        rewritten: true,
                        kind: "local",
                        address: None,
                    });
                }
                // Only a typed variable or a typed global can be rewritten:
                // anything else is left as printed, without building its
                // text.
                match base {
                    Node::Ident(ident)
                        if !self.vars.contains_key(ident)
                            && self.pointer_global(ident).is_none() =>
                    {
                        return None;
                    }
                    Node::Field(ident, _) if !self.vars.contains_key(ident) => {
                        return None;
                    }
                    // Added to as a pointer: the step is its element's.
                    Node::Field(ident, name)
                        if offset != 0
                            && !matches!(
                                self.inferred(ident, name),
                                Some((_, Read::Integer { .. }))
                            ) =>
                    {
                        return None;
                    }
                    Node::Number(_) if self.globals.is_empty() => return None,
                    _ => {}
                }
                let inner = self.eval(base, depth + 1)?;
                if let Some(address) = inner.address {
                    let address = address.checked_add_signed(offset)?;
                    self.read_as = read_as;
                    let global = self.global(address, *size);
                    self.read_as = None;
                    let (text, ty) = global?;
                    return Some(Shown {
                        text,
                        ty: Some(ty),
                        rewritten: true,
                        kind: "global",
                        address: None,
                    });
                }
                let pointee = match self.strip(inner.ty.as_ref()?) {
                    Ty::Pointer { to, .. } => *to,
                    Ty::Array { of, .. } => *of,
                    _ => return None,
                };
                let base_text = if inner.text.starts_with('*')
                    || inner.text.contains(' ') && !inner.text.starts_with("((")
                {
                    format!("({})", inner.text)
                } else {
                    inner.text
                };
                self.read_as = read_as;
                let member = self.member(&base_text, &pointee, offset, *size);
                self.read_as = None;
                let (text, ty) = member?;
                Some(Shown {
                    text,
                    ty: Some(ty),
                    rewritten: true,
                    kind: "field",
                    address: None,
                })
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        annotations::{Entry, Source},
        decompile::{origin::Basis, tokens::Token},
        types::c::ParseOptions,
    };

    fn token(start: u32, len: u16, kind: TokenKind, entity: Option<EntityRef>) -> Token {
        Token {
            start,
            len,
            kind,
            origin: 0,
            basis: Basis::Derived,
            origin_truncated: false,
            entity,
            assumption: None,
        }
    }

    pub(super) fn entry(value: Value) -> Entry {
        Entry {
            value,
            by: Source::Agent,
            author: None,
            time_ms: 0,
            revision: 1,
        }
    }

    /// A load in every spelling the text has for one, against products and
    /// conversions.
    #[test]
    fn a_load_after_a_conversion_is_no_product() {
        for load in [
            "*r",
            "(uint32_t)*r",
            "(uint64_t)*(uint32_t*)(v1 + 4)",
            "(uint64_t)*(*r)",
            "(uint64_t)**r",
            "v1 + (uint32_t)*r",
            "r->state",
            "r[2]",
            "(uint32_t)r[v1]",
            "(uint32_t)g_5000",
            "f(v1)",
        ] {
            assert!(!pure_argument(load), "{load}");
        }
        for value in [
            "v1",
            "v1 * 3",
            "(v1 + 2) * 3",
            "(uint64_t)(uint32_t)v1 * v2",
            "(uint32_t *)v1",
            "(uint32_t*)v1",
            "rax",
        ] {
            assert!(pure_argument(value), "{value}");
        }
        let global = |name: &str| name == "armed";
        assert!(names_read("(uint32_t)armed", global));
        assert!(names_read("v1 & armed", global));
        assert!(!names_read("(uint64_t)&armed", global));
        assert!(!names_read("(uint32_t)disarmed + 1", global));
    }

    /// Tokens as the native pipeline gives them for a simple line.
    fn line(text: &str) -> SourceLine {
        let mut tokens = Vec::new();
        let bytes = text.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            if text[at..].starts_with("*(")
                && let Some(end) = text[at..].find("*)")
            {
                tokens.push(token(
                    at as u32,
                    (end + 2) as u16,
                    TokenKind::Operator,
                    None,
                ));
                at += end + 2;
                continue;
            }
            if text[at..].starts_with("->") {
                tokens.push(token(at as u32, 2, TokenKind::Operator, None));
                at += 2;
                continue;
            }
            if bytes[at].is_ascii_alphabetic() {
                let start = at;
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                let word = &text[start..at];
                let kind = if word.starts_with("sub_") {
                    TokenKind::Function
                } else if text[..start].ends_with("->") {
                    TokenKind::Field
                } else if ["rdi", "rsi", "rdx", "rcx"].contains(&word) {
                    TokenKind::Param
                } else if word == "rsp" || word.starts_with("g_") {
                    TokenKind::Global
                } else {
                    TokenKind::Local
                };
                let entity = (kind == TokenKind::Function).then(|| EntityRef::Address {
                    address: u64::from_str_radix(&word[4..], 16).unwrap_or(0),
                });
                tokens.push(token(start as u32, (at - start) as u16, kind, entity));
                continue;
            }
            at += 1;
        }
        SourceLine {
            frame_store: None,
            text: text.to_owned(),
            source: None,
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens,
        }
    }

    pub(super) fn set() -> AnnotationSet {
        let abi = Abi::SYSV_X86_64;
        let parsed = c::parse(
            "struct inner { short a; short b[4]; };\
             struct conn { int fd; int state; struct conn *next; struct inner in; \
             unsigned flags : 3; long total; };\
             enum mode { M_OFF, M_ON, M_WAIT = 4, M_NEG = -1 };",
            &abi,
            &c::NoTypes,
            ParseOptions::default(),
        )
        .unwrap();
        let mut set = AnnotationSet::default();
        let local = store::SetResolver::new(&set);
        let _ = &local;
        let values: Vec<(&str, String, Value)> = parsed
            .types
            .iter()
            .map(|def| {
                (
                    store::def_kind_name(def.kind),
                    def.name.clone(),
                    store::def_to_json(def, store::DECLARED, &abi, &c::NoTypes, None),
                )
            })
            .collect();
        for (kind, name, value) in values {
            set.insert_for_tests(kind, &name, entry(value));
        }
        // Scalars the C parser does not spell, as debug information gives
        // them.
        for (name, base, size, encoding) in [
            ("half_t", "_Float16", 2, Encoding::Float),
            ("brain_t", "__bf16", 2, Encoding::Float),
            ("quad_t", "__float128", 16, Encoding::Float),
            ("ext_t", "long double", 16, Encoding::Float),
            ("cplx_t", "complex float", 8, Encoding::Other),
            ("dec_t", "_Decimal64", 8, Encoding::Other),
            ("cplxd_t", "complex double", 16, Encoding::Other),
        ] {
            let def = TypeDef {
                kind: DefKind::Typedef,
                name: name.to_owned(),
                anonymous: false,
                size: None,
                align: None,
                fields: Vec::new(),
                enumerators: Vec::new(),
                target: Some(Ty::Base {
                    name: base.to_owned(),
                    size,
                    encoding,
                }),
                declaration_only: false,
                pack: None,
                member_linkage: None,
                member_addresses: Vec::new(),
                member_functions: false,
                virtuals: Vec::new(),
                virtual_table: false,
                other_names: None,
                pass_by_reference: None,
                returned_in_memory: false,
                passed_in_memory: false,
                members_cut: false,
                agreed: None,
            };
            let value = store::def_to_json(&def, store::DECLARED, &abi, &c::NoTypes, None);
            set.insert_for_tests(store::def_kind_name(def.kind), name, entry(value));
        }
        let (name, sig) = c::parse_prototype(
            "long handle(struct conn *c, int n)",
            &abi,
            &crate::types::store::SetResolver::new(&set),
        )
        .unwrap();
        set.insert_for_tests(
            store::SIGNATURE,
            "0x1000",
            entry(store::signature_to_json(Some(&name), &sig, store::DECLARED)),
        );
        set.insert_for_tests(
            store::CONFIG,
            store::CONFIG_KEY,
            entry(store::config_value(&abi, Platform::Posix, "elf", "x86_64")),
        );
        let array = c::parse_type("struct conn [4]", &abi, &store::SetResolver::new(&set)).unwrap();
        set.insert_for_tests(
            store::GLOBAL,
            "0x5000",
            entry(
                json!({"source": "declared", "name": "g_conns", "type": store::ty_to_json(&array)}),
            ),
        );
        set.insert_for_tests(
            store::GLOBAL,
            "0x6000",
            entry(json!({"source": "declared", "name": "g_speed", "type": store::ty_to_json(&Ty::Base{name: "float".into(), size: 4, encoding: Encoding::Float})})),
        );
        set.insert_for_tests(
            store::VARIABLE,
            "0x1000/rsp-0x20",
            entry(json!({"source": "debug_info", "name": "count", "type": store::ty_to_json(&Ty::Base{name: "int".into(), size: 4, encoding: Encoding::Signed})})),
        );
        set
    }

    fn shown(set: &AnnotationSet, text: &str) -> String {
        shown_lines(set, &[text]).remove(0)
    }

    pub(super) fn shown_lines(set: &AnnotationSet, texts: &[&str]) -> Vec<String> {
        let lines: Vec<SourceLine> = texts.iter().map(|text| line(text)).collect();
        let applied = apply(
            set,
            &"a".repeat(64),
            0x1000,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            None,
            None,
        )
        .unwrap();
        let replaced = |(text, edits): (&&str, &Vec<LineEdit>)| {
            let mut out = String::new();
            let mut last = 0;
            for edit in edits {
                out.push_str(&text[last..edit.start]);
                out.push_str(&edit.text);
                last = edit.end;
            }
            out.push_str(&text[last..]);
            out
        };
        texts.iter().zip(&applied.edits).map(replaced).collect()
    }

    /// `prototype` at 0x1000 with a parser's cursor: `cur` 0x0, `end` 0x8,
    /// `sc` 0x10, `flag` 0x11, `more` 0x12, `sh` 0x14, `idx` 0x18.
    fn scan_set(prototype: &str) -> AnnotationSet {
        set_with(
            "struct scan { char *cur; char *end; signed char sc; _Bool flag; _Bool more; \
             short sh; int idx; };",
            prototype,
        )
    }

    /// `prototype` at 0x1000 with the types of `definitions`.
    pub(super) fn set_with(definitions: &str, prototype: &str) -> AnnotationSet {
        let abi = Abi::SYSV_X86_64;
        let parsed = c::parse(definitions, &abi, &c::NoTypes, ParseOptions::default()).unwrap();
        let mut set = AnnotationSet::default();
        for def in &parsed.types {
            let value = store::def_to_json(def, store::DECLARED, &abi, &c::NoTypes, None);
            set.insert_for_tests(store::def_kind_name(def.kind), &def.name, entry(value));
        }
        let (name, sig) =
            c::parse_prototype(prototype, &abi, &store::SetResolver::new(&set)).unwrap();
        set.insert_for_tests(
            store::SIGNATURE,
            "0x1000",
            entry(store::signature_to_json(Some(&name), &sig, store::DECLARED)),
        );
        set.insert_for_tests(
            store::CONFIG,
            store::CONFIG_KEY,
            entry(store::config_value(&abi, Platform::Posix, "elf", "x86_64")),
        );
        set
    }

    /// A name inside a typed object, of data or of a function, ends what its
    /// type covers; so does what the loader read ends it at.
    #[test]
    fn an_object_ends_where_another_name_begins() {
        // `g_conns` is four of 0x28 bytes.
        let texts = ["5004", "502c", "5054"]
            .map(|at| format!("    extern uint32_t g_{at};\n    v1 = g_{at};"));
        let texts: Vec<&str> = texts.iter().flat_map(|text| text.lines()).collect();
        let named = |set: &AnnotationSet| {
            let shown = shown_lines(set, &texts);
            let kept = |(shown, text): (&String, &&str)| shown != text;
            let named: Vec<bool> = shown.iter().zip(&texts).map(kept).collect();
            [named[1], named[3], named[5]]
        };
        assert_eq!(named(&set()), [true, true, true]);
        for kind in [store::PUBLIC, store::GLOBAL] {
            let mut set = set();
            let inside =
                json!({"source": "debug_info", "name": "inside", "linkage_name": "inside"});
            set.insert_for_tests(kind, "0x5050", entry(inside));
            assert_eq!(named(&set), [true, true, false], "{kind}");
        }
        let mut set = set();
        let mut value = set
            .kind(store::GLOBAL)
            .find(|(key, _)| *key == "0x5000")
            .unwrap()
            .1
            .value
            .clone();
        value["extent"] = json!(0x28);
        set.insert_for_tests(store::GLOBAL, "0x5000", entry(value));
        assert_eq!(named(&set), [true, false, false]);
    }

    /// An address takes all 64 bits of its index, so a signed member read
    /// as unsigned keeps its conversion there, however narrow the place the
    /// loaded value goes to: -1 indexes 255 in the machine code, and -1 in C
    /// without it. Outside the address, or under a conversion that keeps the
    /// low bits only, the sign does not matter and nothing is added.
    #[test]
    fn a_signed_member_keeps_its_conversion_in_an_address() {
        let set = scan_set("long f(struct scan *s)");
        let cases = [
            (
                "    v1 = (uint8_t)*(uint8_t*)(v2 + *(uint8_t*)(rdi + 0x10));",
                "    v1 = (uint8_t)*(uint8_t*)(v2 + (uint8_t)s->sc);",
            ),
            (
                "    *(uint8_t*)v3 = *(uint8_t*)(v2 + *(uint8_t*)(rdi + 0x10));",
                "    *(uint8_t*)v3 = *(uint8_t*)(v2 + (uint8_t)s->sc);",
            ),
            (
                "    *(uint8_t*)v3 = v2[*(uint16_t*)(rdi + 0x14)];",
                "    *(uint8_t*)v3 = v2[(uint16_t)s->sh];",
            ),
            (
                "    *(uint8_t*)v3 = v2 << *(uint8_t*)(rdi + 0x10);",
                "    *(uint8_t*)v3 = v2 << (uint8_t)s->sc;",
            ),
            (
                "    *(uint8_t*)v3 = *(uint8_t*)(rdi + 0x10) + 3;",
                "    *(uint8_t*)v3 = s->sc + 3;",
            ),
            (
                "    *(uint8_t*)v3 = *(uint8_t*)(v2 + (uint8_t)(*(uint8_t*)(rdi + 0x10) ^ 0x55));",
                "    *(uint8_t*)v3 = *(uint8_t*)(v2 + (uint8_t)(s->sc ^ 0x55));",
            ),
        ];
        for (stored, expected) in cases {
            assert_eq!(shown(&set, stored), expected, "{stored}");
        }
    }

    /// `char * - char *` is a signed `ptrdiff_t` in C and the stored text
    /// computes the difference as `uint64_t`: they differ where the sign is
    /// used (order, division, right shift, conversion to a wider or a
    /// floating-point type). An integer cast, a store, or an equality takes
    /// the same bits, and pointers compared with each other are unsigned
    /// already.
    #[test]
    fn a_difference_of_byte_pointers_stays_unsigned() {
        let set = scan_set("long f(struct scan *s)");
        let end = "*(uint64_t*)(rdi + 0x8)";
        let cur = "*(uint64_t*)rdi";
        let unsigned = "(uint64_t)s->end - (uint64_t)s->cur";
        for (before, after) in [
            ("    if (", " > 15) {"),
            ("    if (15 < ", ") {"),
            ("    v1 = (", ") / 24;"),
            ("    v1 = (", ") % 24;"),
            ("    v1 = (", ") >> 4;"),
            ("    v1 = (double)(", ");"),
            ("    if (", " - 2 >= 8) {"),
        ] {
            assert_eq!(
                shown(&set, &format!("{before}{end} - {cur}{after}")),
                format!("{before}{unsigned}{after}")
            );
        }
        for (before, after) in [
            ("    v1 = ", ";"),
            ("    if ((int64_t)(", ") > 15) {"),
            ("    v1 = (uint64_t)(", ") >> 4;"),
        ] {
            assert_eq!(
                shown(&set, &format!("{before}{end} - {cur}{after}")),
                format!("{before}s->end - s->cur{after}")
            );
        }
        assert_eq!(
            shown(&set, &format!("    if ({cur} < {end}) {{")),
            "    if (s->cur < s->end) {"
        );
        assert_eq!(
            shown(&set, &format!("    if ({cur} + 16 <= {end}) {{")),
            "    if (s->cur + 16 <= s->end) {"
        );
        // Moved by an integer and read through, whatever the width.
        assert_eq!(
            shown(
                &set,
                &format!("    *(uint128_t*)({cur} + 0x10) = *(uint128_t*)({end} + 1);")
            ),
            "    *(uint128_t*)(s->cur + 0x10) = *(uint128_t*)(s->end + 1);"
        );
        // C has no `&` on a pointer.
        assert_eq!(
            shown(&set, &format!("    if (({cur} & 7) == 0) {{")),
            "    if (((uint64_t)s->cur & 7) == 0) {"
        );
    }

    /// A store to a `_Bool` converts to 0 or 1 in C and the machine code
    /// writes the byte. Only a value that is 0 or 1 is assigned to the
    /// member; any other is written through its address, and the member is
    /// then read as a byte, since the compiler takes a `_Bool` for 0 or 1.
    #[test]
    fn a_byte_stored_to_a_bool_keeps_its_value() {
        let set = scan_set("long f(struct scan *s)");
        for truth in ["1", "0", "v2 > 5", "v2 == v3 | v4 != 0", "v2 & 1"] {
            assert_eq!(
                shown(&set, &format!("    *(uint8_t*)(rdi + 0x11) = {truth};")),
                format!("    s->flag = {truth};")
            );
        }
        for byte in ["2", "v2", "v2 + 1", "v2 & 3", "v2 > 5 ? v3 : 0"] {
            assert_eq!(
                shown(&set, &format!("    *(uint8_t*)(rdi + 0x11) = {byte};")),
                format!("    *(uint8_t*)&s->flag = {byte};")
            );
        }
        // A value named first.
        assert_eq!(
            shown_lines(
                &set,
                &[
                    "    uint8_t v2 = v1 > 5;",
                    "    *(uint8_t*)(rdi + 0x11) = v2;"
                ]
            )[1],
            "    s->flag = v2;"
        );
        assert_eq!(
            shown_lines(
                &set,
                &[
                    "    *(uint8_t*)(rdi + 0x11) = v2;",
                    "    v3 = *(uint8_t*)(rdi + 0x11) + 1;",
                    "    v4 = *(uint8_t*)(rdi + 0x12) + 1;",
                ]
            ),
            [
                "    *(uint8_t*)&s->flag = v2;",
                "    v3 = *(uint8_t*)&s->flag + 1;",
                "    v4 = s->more + 1;",
            ]
        );
    }

    /// A result returned under a condition is shown by its type as one
    /// returned alone is.
    #[test]
    fn a_return_under_a_condition_has_the_result_type() {
        typed_texts(
            Abi::SYSV_X86_64,
            &[
                ("0x2000", "double wide(unsigned long n)"),
                ("0x3000", "_Bool low(long k, unsigned long v)"),
            ],
            &[
                (
                    0x2000,
                    &[
                        "uint64_t sub_2000(uint64_t rdi) {",
                        "    if ((int64_t)rdi >= 0) return /*double*/ __double_bits((double)(int64_t)rdi);",
                        "    return /*double*/ __double_bits(1.0);",
                        "}",
                    ],
                    &[
                        "    if ((int64_t)n >= 0) return (double)(int64_t)n;",
                        "    return 1.0;",
                        "}",
                    ],
                ),
                (
                    0x3000,
                    &[
                        "uint64_t sub_3000(int64_t rdi, uint64_t rsi) {",
                        "    if (rdi > 5) return rsi + 1;",
                        "    return rsi + 2;",
                        "}",
                    ],
                    &[
                        "    if (k > 5) return (uint8_t)(v + 1);",
                        "    return (uint8_t)(v + 2);",
                        "}",
                    ],
                ),
            ],
        );
    }

    #[test]
    fn a_group_beside_a_value_is_an_operand_of_its_own() {
        let beside = |code: &str| {
            let at = code.find("v1").unwrap();
            groups_beside(code, at, at + 2)
        };
        assert_eq!(beside("((v2 >> 31) & 1 | (v3)) + v1"), "() + v1");
        assert_eq!(beside("((uint32_t)v1 + (v2 / 3)) >> 2"), "(()v1 + ()) >> 2");
        assert_eq!(beside("(v2 < (v1 + 1)) + (v3)"), "(v2 < (v1 + 1)) + ()");
    }

    #[test]
    fn exact_members_are_named_and_the_rest_is_left_alone() {
        let set = set();
        assert_eq!(
            shown(&set, "    v1 = *(uint32_t*)(rdi + 0x4);"),
            "    v1 = (uint32_t)c->state;"
        );
        assert_eq!(
            shown(&set, "    v1 = *(uint32_t*)rdi;"),
            "    v1 = (uint32_t)c->fd;"
        );
        assert_eq!(
            shown(
                &set,
                "    v1 = *(uint32_t*)(*(uint64_t*)(rdi + 0x8) + 0x4);"
            ),
            "    v1 = (uint32_t)c->next->state;"
        );
        assert_eq!(
            shown(&set, "    v1 = *(uint16_t*)(rdi + 0x14);"),
            "    v1 = (uint16_t)c->in.b[1];"
        );
        // Inside a member, a size that differs, a bitfield: unchanged,
        // with the pointer shown as the integer the bytes are added to
        // (C would scale `c + 0x5` by the structure's size).
        assert_eq!(
            shown(&set, "    v1 = *(uint16_t*)(rdi + 0x5);"),
            "    v1 = *(uint16_t*)((uint64_t)c + 0x5);"
        );
        assert_eq!(
            shown(&set, "    v1 = *(uint64_t*)(rdi + 0x4);"),
            "    v1 = *(uint64_t*)((uint64_t)c + 0x4);"
        );
        assert_eq!(
            shown(&set, "    v1 = *(uint32_t*)(rdi + 0x20);"),
            "    v1 = *(uint32_t*)((uint64_t)c + 0x20);"
        );
        assert_eq!(
            shown(&set, "    v2 = (uint32_t *)(rdi + 0x18);"),
            "    v2 = (uint32_t *)((uint64_t)c + 0x18);"
        );
        assert_eq!(
            shown(&set, "    v2 = rsi + (rdi << 4);"),
            "    v2 = n + ((uint64_t)c << 4);"
        );
        // Not arithmetic: the pointer keeps its type.
        assert_eq!(shown(&set, "    v2 = rdi;"), "    v2 = c;");
        assert_eq!(shown(&set, "    f(rdi, -rsi);"), "    f(c, -n);");
        // An untyped register is left alone, a parameter is renamed.
        assert_eq!(
            shown(&set, "    v1 = *(uint32_t*)(rdx + 0x4) + rsi;"),
            "    v1 = *(uint32_t*)(rdx + 0x4) + n;"
        );
        // A typed global array and a stack slot.
        assert_eq!(
            shown(&set, "    *(uint64_t*)0x5058 = 1;"),
            "    g_conns[2].next = 1;"
        );
        assert_eq!(
            shown(&set, "    *(uint32_t*)(rsp - 0x20) = 1;"),
            "    count = 1;"
        );
        assert_eq!(
            shown(&set, "    *(uint64_t*)(rsp - 0x20) = 1;"),
            "    *(uint64_t*)(rsp - 0x20) = 1;"
        );
        // Index expressions are not guessed.
        assert_eq!(
            shown(&set, "    v1 = *(uint32_t*)(rdi + rsi * 8 + 0x4);"),
            "    v1 = *(uint32_t*)((uint64_t)c + n * 8 + 0x4);"
        );
    }

    /// A member shown in place of an access keeps the value and the type
    /// the stored text reads: a pointer the text adds bytes to is converted
    /// to the integer (C would step by the pointee), a signed member read as
    /// unsigned is converted, an array is read through its address, and an
    /// update goes through the address in the stored type.
    #[test]
    fn a_member_keeps_the_value_the_access_reads() {
        let set = set();
        let cases = [
            (
                "    v1 = *(uint64_t*)(rdi + 0x8) + rsi * 8;",
                "    v1 = (uint64_t)c->next + n * 8;",
            ),
            (
                "    v1 = *(uint32_t*)(*(uint64_t*)(rdi + 0x8) + rsi * 0x28 + 0x4);",
                "    v1 = *(uint32_t*)((uint64_t)c->next + n * 0x28 + 0x4);",
            ),
            (
                "    *(uint64_t*)(rdi + 0x8) = *(uint64_t*)(rdi + 0x8) + 0x10;",
                "    c->next = (uint64_t)&c->next->in;",
            ),
            (
                "    *(uint64_t*)(rdi + 0x8) = *(uint64_t*)(rdi + 0x8) + 0x11;",
                "    c->next = (uint64_t)c->next + 0x11;",
            ),
            (
                "    *(uint64_t*)(rdi + 0x8) += 0x10;",
                "    *(uint64_t*)&c->next += 0x10;",
            ),
            ("    v2 = *(uint64_t*)(rdi + 0x8);", "    v2 = c->next;"),
            (
                "    v1 = *(uint64_t*)0x5008 + rsi;",
                "    v1 = (uint64_t)g_conns[0].next + n;",
            ),
            (
                "    v1 = *(uint64_t*)(rdi + 0x12);",
                "    v1 = *(uint64_t*)&c->in.b;",
            ),
            (
                "    if (*(uint32_t*)(rdi + 0x4) > 5) {",
                "    if ((uint32_t)c->state > 5) {",
            ),
            ("    *(uint32_t*)(rdi + 0x4) = 1;", "    c->state = 1;"),
            (
                "    *(uint32_t*)(rdi + 0x4) >>= 1;",
                "    *(uint32_t*)&c->state >>= 1;",
            ),
            (
                "    v1 = *(int32_t*)(rdi + 0x4) >> 1;",
                "    v1 = c->state >> 1;",
            ),
            (
                "    v1 = (int32_t)*(uint32_t*)(rdi + 0x4) >> 1;",
                "    v1 = (int32_t)c->state >> 1;",
            ),
            (
                "    v1 = (uint16_t)*(uint32_t*)(rdi + 0x4);",
                "    v1 = (uint16_t)c->state;",
            ),
            (
                "    v1 = (uint64_t)*(uint32_t*)(rdi + 0x4);",
                "    v1 = (uint64_t)(uint32_t)c->state;",
            ),
            (
                "    *(uint32_t*)(rdi + 0x4) = *(uint32_t*)(rdi + 0x4) + rsi;",
                "    c->state = c->state + n;",
            ),
            (
                "    *(uint32_t*)(rdi + 0x4) = *(uint32_t*)(rdi + 0x4) >> 1;",
                "    c->state = (uint32_t)c->state >> 1;",
            ),
            (
                "    *(uint16_t*)(rdi + 0x4) = *(uint32_t*)(rdi + 0x4) + 1;",
                "    *(uint16_t*)((uint64_t)c + 0x4) = c->state + 1;",
            ),
            (
                "    *(uint32_t*)(rdi + 0x4) /* 0x4 */ = *(uint32_t*)(rdi + 0x4) + rsi;",
                "    c->state /* 0x4 */ = c->state + n;",
            ),
            (
                "    *(uint64_t*)(rdi + 0x8) = *(uint32_t*)(rdi + 0x4) + 1;",
                "    c->next = (uint32_t)c->state + 1;",
            ),
        ];
        for (stored, expected) in cases {
            assert_eq!(shown(&set, stored), expected, "{stored}");
        }
    }

    /// A declaration names the member; the uses convert it where they
    /// compute with it. A pointer read through as an integer reads at the
    /// same address, so it is shown as the pointer.
    #[test]
    fn declarations_and_calls_through_keep_the_member() {
        let set = set();
        let texts = [
            "    extern uint64_t g_5008;",
            "    v1 = g_5008 + rsi;",
            "    extern uint32_t g_6000;",
            "    g_6000 = v2;",
        ];
        let lines = texts.map(line);
        let applied = apply(
            &set,
            &"a".repeat(64),
            0x1000,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            None,
            None,
        )
        .unwrap();
        let out: Vec<String> = texts
            .iter()
            .zip(&applied.edits)
            .map(|(text, edits)| {
                let mut out = String::new();
                let mut last = 0;
                for edit in edits {
                    out.push_str(&text[last..edit.start]);
                    out.push_str(&edit.text);
                    last = edit.end;
                }
                out.push_str(&text[last..]);
                out
            })
            .collect();
        assert_eq!(
            out,
            [
                "    extern struct conn g_conns[4];",
                "    v1 = (uint64_t)g_conns[0].next + n;",
                "    extern float g_speed;",
                "    *(uint32_t*)&g_speed = v2;",
            ]
        );
        assert_eq!(
            shown(&set, "    v1 = (**(uint64_t*)(rdi + 0x8))(rdi);"),
            "    v1 = (*c->next)(c);"
        );
    }

    /// The struct-types layer's fields through a pointer of a known type
    /// are shown as its members when the width agrees, from definitions on
    /// the page or before it.
    #[test]
    fn inferred_fields_through_a_known_pointer_are_its_members() {
        let set = set();
        let definitions: Vec<SourceLine> = [
            "struct s_1000_1 {",
            "    uint32_t field_0;",
            "    uint32_t field_4;",
            "    uint64_t field_8;",
            "    uint64_t field_10;",
            "    uint64_t field_20;",
            "};",
        ]
        .into_iter()
        .map(line)
        .collect();
        let shown_with = |text: &str| {
            let lines = [line(text)];
            let applied = apply(
                &set,
                &"a".repeat(64),
                0x1000,
                &"b".repeat(64),
                &lines,
                &definitions,
                &lines,
                None,
                None,
            )
            .unwrap();
            let mut out = String::new();
            let mut last = 0;
            for edit in &applied.edits[0] {
                out.push_str(&text[last..edit.start]);
                out.push_str(&edit.text);
                last = edit.end;
            }
            out.push_str(&text[last..]);
            out
        };
        assert_eq!(
            shown_with("    v1 = rdi->field_4;"),
            "    v1 = (uint32_t)c->state;"
        );
        // An address is one of the member, not of its converted value.
        assert_eq!(
            shown_with("    v1 = *(uint8_t*)&rdi->field_4 & 1;"),
            "    v1 = *(uint8_t*)&c->state & 1;"
        );
        assert_eq!(
            shown_with("    sub_2000(&rdi->field_4);"),
            "    sub_2000(&c->state);"
        );
        assert_eq!(
            shown_with("    v1 = rdi->field_0;"),
            "    v1 = (uint32_t)c->fd;"
        );
        assert_eq!(shown_with("    rdi->field_8 = 0;"), "    c->next = 0;");
        assert_eq!(
            shown_with("    v1 = rdi->field_20;"),
            "    v1 = (uint64_t)c->total;"
        );
        // No member of 8 bytes at 0x10 (`in` is 10), or an untyped base:
        // unchanged but for the parameter's name.
        assert_eq!(
            shown_with("    v1 = rdi->field_10;"),
            "    v1 = c->field_10;"
        );
        assert_eq!(
            shown_with("    v1 = rdx->field_4;"),
            "    v1 = rdx->field_4;"
        );
        // Without the definitions the width is not known: unchanged.
        assert_eq!(
            shown(&set, "    v1 = rdi->field_4;"),
            "    v1 = c->field_4;"
        );
    }

    /// A field is what the structure its pointer is declared with has:
    /// two definitions may declare fields of one name otherwise.
    #[test]
    fn an_inferred_field_is_the_one_of_its_pointer_s_structure() {
        let fields = struct_fields(
            [
                "struct s_1000_1 {",
                "    uint32_t field_4;",
                "    float field_8;",
                "};",
                "struct s_1000_2 {",
                "    float field_4;",
                "    float field_8;",
                "};",
            ]
            .into_iter(),
        );
        let integer = Some((4, Read::Integer { signed: false }));
        let float = Some((4, Read::Float));
        assert_eq!(fields.get(Some("struct s_1000_1 *"), "field_4"), integer);
        assert_eq!(fields.get(Some("struct s_1000_2 *"), "field_4"), float);
        assert_eq!(fields.get(None, "field_4"), None);
        assert_eq!(fields.get(None, "field_8"), float);
    }

    /// A parameter typed as a structure pointer that the text indexes,
    /// reads through or updates by the element it declares (`uint32_t *`)
    /// is cast back to that pointer, parenthesised before a postfix
    /// operator: C would step by the structure. An index that names a
    /// member, also of a nested structure, is shown as the member.
    #[test]
    fn a_typed_parameter_indexed_by_another_element_is_cast_back() {
        let set = set();
        let shown = |texts: &[&str]| -> Vec<String> {
            let lines: Vec<SourceLine> = texts
                .iter()
                .map(|text| crate::types::flow::tests::stored(text, None))
                .collect();
            let applied = apply(
                &set,
                &"a".repeat(64),
                0x1000,
                &"b".repeat(64),
                &lines,
                &[],
                &lines,
                None,
                None,
            )
            .unwrap();
            texts
                .iter()
                .zip(&applied.edits)
                .skip(1)
                .map(|(text, edits)| {
                    let mut out = String::new();
                    let mut last = 0;
                    for edit in edits {
                        out.push_str(&text[last..edit.start]);
                        out.push_str(&edit.text);
                        last = edit.end;
                    }
                    out.push_str(&text[last..]);
                    out
                })
                .collect()
        };
        assert_eq!(
            shown(&[
                "uint64_t sub_1000(uint32_t *rdi) {",
                "    return rdi[-8] + rdi[-3];",
                "    v1 = rdi[3] + rdi[1];",
                "    v2 = *rdi + *(rdi + 2);",
                "    rdi++;",
                "    rdi += v4;",
                "    v3 = rdi;",
                "}",
            ]),
            [
                "    return ((uint32_t *)c)[-8] + ((uint32_t *)c)[-3];",
                "    v1 = ((uint32_t *)c)[3] + (uint32_t)c->state;",
                "    v2 = (uint32_t)c->fd + *((uint32_t *)c + 2);",
                "    (*(uint32_t **)&c)++;",
                "    (*(uint32_t **)&c) += v4;",
                "    v3 = c;",
                "}",
            ]
        );
        // `uint16_t *`: an index into the nested structure's array names
        // its element; a negative one is cast.
        assert_eq!(
            shown(&[
                "uint64_t sub_1000(uint16_t *rdi, uint64_t rsi) {",
                "    v1 = rdi[10] + rdi[-1];",
                "}",
            ]),
            ["    v1 = (uint16_t)c->in.b[1] + ((uint16_t *)c)[-1];", "}"]
        );
        // `float *`: an integer member there is read as the float the
        // instruction reads, never converted.
        assert_eq!(
            shown(&[
                "uint64_t sub_1000(float *rdi) {",
                "    v1 = rdi[1] * rdi[-3];",
                "    rdi[1] = 2.0f;",
                "    float *v2 = rdi + v4;",
                "}",
            ]),
            [
                "    v1 = *(float*)&c->state * ((float *)c)[-3];",
                "    *(float*)&c->state = 2.0f;",
                "    float *v2 = (float *)c + v4;",
                "}",
            ]
        );
    }

    /// Every place a parameter is read through or computed with keeps the
    /// element the stored header gives it, whatever the prototype says it
    /// points to; a copy, an argument, a comparison or a conversion of the
    /// address needs nothing.
    #[test]
    fn a_read_through_a_parameter_keeps_its_element_at_every_place() {
        for pointee in [
            "long long",
            "char *",
            "double",
            "struct conn",
            "float",
            "enum state",
        ] {
            // The bytes of a `float *` or an enum are not a `uint8_t` either.
            let prototype = format!("unsigned f({pointee} *p, unsigned n)");
            typed_texts(
                Abi::WIN64,
                &[("0x6000", &prototype)],
                &[(
                    0x6000,
                    &[
                        "uint32_t sub_6000(uint8_t *rcx, uint32_t rdx) {",
                        "    v1 = (uint32_t)*rcx;",
                        "    v1 = v2 - (uint32_t)*rcx;",
                        "    v1 = v2 * *rcx;",
                        "    if (*rcx == 3 && (int8_t)*rcx < 0) {",
                        "    sub_7000((uint32_t)*rcx, *rcx, rcx, (uint64_t)rcx);",
                        "    v3 += (uint32_t)*rcx;",
                        "    *rcx = 1;",
                        "    if (v1 != 0) *rcx = 1;",
                        "    } else *rcx = 2;",
                        "    v1 = *(rdx != 0 ? rcx : v4);",
                        "    v1 = (uint32_t)(rdx != 0 ? rcx : v4)[1];",
                        "    v1 = v5[*rcx];",
                        "    v4 = rcx;",
                        "    if (rcx == v4 || !rcx) {",
                        "    return *rcx;",
                    ],
                    &[
                        "    v1 = (uint32_t)*(uint8_t *)p;",
                        "    v1 = v2 - (uint32_t)*(uint8_t *)p;",
                        "    v1 = v2 * *(uint8_t *)p;",
                        "    if (*(uint8_t *)p == 3 && (int8_t)*(uint8_t *)p < 0) {",
                        "    sub_7000((uint32_t)*(uint8_t *)p, *(uint8_t *)p, p, (uint64_t)p);",
                        "    v3 += (uint32_t)*(uint8_t *)p;",
                        "    *(uint8_t *)p = 1;",
                        "    if (v1 != 0) *(uint8_t *)p = 1;",
                        "    } else *(uint8_t *)p = 2;",
                        "    v1 = *(n != 0 ? (uint8_t *)p : v4);",
                        "    v1 = (uint32_t)(n != 0 ? (uint8_t *)p : v4)[1];",
                        "    v1 = v5[*(uint8_t *)p];",
                        "    v4 = p;",
                        "    if (p == v4 || !p) {",
                        "    return *(uint8_t *)p;",
                    ],
                )],
            );
        }
        // Elements of one size: a number is no integer, an address is
        // neither, and an address the prototype calls an integer steps and
        // reads by nothing else than the stored element.
        for (stored, pointee) in [
            ("float", "unsigned"),
            ("uint32_t", "float"),
            ("double", "long long"),
            ("uint8_t *", "unsigned long long"),
            ("int32_t", "unsigned"),
        ] {
            let star = if stored.ends_with('*') { "*" } else { " *" };
            let prototype = format!("unsigned f({pointee} *p)");
            typed_texts(
                Abi::WIN64,
                &[("0x6100", &prototype)],
                &[(
                    0x6100,
                    &[
                        &format!("uint32_t sub_6100({stored}{star}rcx) {{"),
                        "    v1 = (uint64_t)*rcx;",
                        "    return (uint32_t)*(rcx + 2);",
                    ],
                    &[
                        // The value of an integer is converted, not read anew.
                        &match pointee {
                            "unsigned" if stored == "int32_t" => {
                                "    v1 = (uint64_t)(int32_t)*p;".to_owned()
                            }
                            _ => format!("    v1 = (uint64_t)*({stored}{star})p;"),
                        },
                        &format!("    return (uint32_t)*(({stored}{star})p + 2);"),
                    ],
                )],
            );
        }
        typed_texts(
            Abi::WIN64,
            &[
                ("0x6200", "unsigned f(unsigned long long handle)"),
                ("0x6300", "unsigned f(int handle)"),
            ],
            &[
                (
                    0x6200,
                    &[
                        "uint32_t sub_6200(uint32_t *rcx) {",
                        "    v1 = rcx[3] + *(uint16_t*)(rcx + 2);",
                        "    return (uint32_t)*rcx;",
                    ],
                    &[
                        "    v1 = ((uint32_t *)handle)[3] + *(uint16_t*)((uint32_t *)handle + 2);",
                        "    return (uint32_t)*(uint32_t *)handle;",
                    ],
                ),
                (
                    0x6300,
                    &[
                        "uint32_t sub_6300(uint32_t *rcx) {",
                        "    return (uint32_t)*rcx;",
                    ],
                    // Under the stored header, which declares the pointer.
                    &["    return (uint32_t)*handle;"],
                ),
            ],
        );
    }

    /// An integer parameter the prototype declares with another
    /// signedness or width than the stored header is converted where the
    /// text computes with it, and left alone where only its low bits reach
    /// a place no wider; a frame slot named like a parameter (where
    /// unoptimized code spills it) keeps its own name.
    #[test]
    fn a_typed_integer_parameter_keeps_the_value_the_text_computes() {
        let mut set = set();
        set.insert_for_tests(
            store::VARIABLE,
            "0x1000/rsp-0x10",
            entry(json!({"source": "debug_info", "name": "n", "type": store::ty_to_json(&Ty::Base{name: "int".into(), size: 4, encoding: Encoding::Signed})})),
        );
        let texts = [
            "uint64_t sub_1000(uint64_t rdi, uint32_t rsi) {",
            "    uint32_t local_10;",
            "    local_10 = rsi;",
            "    v1 = rsi >> 3;",
            "    v2 = rsi < 5;",
            "    *(uint32_t*)(rdi + 4) = rsi + 1;",
            "    v3 = (uint32_t)rsi;",
            "    return rsi;",
            "}",
        ];
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        let applied = apply(
            &set,
            &"a".repeat(64),
            0x1000,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            None,
            None,
        )
        .unwrap();
        let shown: Vec<String> = texts
            .iter()
            .zip(&applied.edits)
            .skip(1)
            .map(|(text, edits)| {
                let mut out = String::new();
                let mut last = 0;
                for edit in edits {
                    out.push_str(&text[last..edit.start]);
                    out.push_str(&edit.text);
                    last = edit.end;
                }
                out.push_str(&text[last..]);
                out
            })
            .collect();
        assert_eq!(
            shown,
            [
                "    uint32_t local_10;",
                "    local_10 = n;",
                "    v1 = (uint32_t)n >> 3;",
                "    v2 = (uint32_t)n < 5;",
                "    c->state = n + 1;",
                "    v3 = (uint32_t)n;",
                "    return (uint32_t)n;",
                "}",
            ]
        );
    }

    /// The edits of `applied` applied to `texts`, the header left out.
    fn edited(texts: &[&str], applied: &Applied) -> Vec<String> {
        texts
            .iter()
            .zip(&applied.edits)
            .skip(1)
            .map(|(text, edits)| {
                let mut out = String::new();
                let mut last = 0;
                for edit in edits {
                    out.push_str(&text[last..edit.start]);
                    out.push_str(&edit.text);
                    last = edit.end;
                }
                out.push_str(&text[last..]);
                out
            })
            .collect()
    }

    /// A value the text declares as an integer that holds a typed pointer
    /// wherever it is read is declared as that pointer.
    #[test]
    fn a_value_holding_a_typed_pointer_is_declared_as_one() {
        let set = set();
        let texts = [
            "uint64_t sub_1000(uint64_t rdi, uint32_t rsi) {",
            "    uint64_t v1;",
            "    v1 = rdi;",
            "    *(uint32_t*)(v1 + 4) = rsi;",
            "    return 0;",
            "}",
        ];
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        let applied = apply(
            &set,
            &"a".repeat(64),
            0x1000,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            None,
            None,
        )
        .unwrap();
        assert_eq!(
            edited(&texts, &applied),
            [
                "    struct conn *v1;",
                "    v1 = c;",
                "    v1->state = n;",
                "    return 0;",
                "}",
            ]
        );
    }

    /// A `float` or `double` parameter is its XMM register: by its name
    /// where the text reads the register as the value (`float xmm0`), as
    /// its bits where it reads the bits (`uint128_t xmm0`).
    #[test]
    fn a_typed_float_parameter_is_its_register() {
        let mut set = set();
        let abi = Abi::SYSV_X86_64;
        for (entry_key, prototype) in [
            ("0x2000", "long fbits(float f)"),
            ("0x3000", "long fcmp(float f, long k)"),
            ("0x4000", "long dmix(long a, double d, double e)"),
            ("0x5000", "float dlow(double d, double e)"),
        ] {
            let (name, sig) = c::parse_prototype(
                prototype,
                &abi,
                &crate::types::store::SetResolver::new(&set),
            )
            .unwrap();
            set.insert_for_tests(
                store::SIGNATURE,
                entry_key,
                entry(store::signature_to_json(Some(&name), &sig, store::DECLARED)),
            );
        }
        for (address, texts, expected) in [
            (
                0x2000,
                &[
                    "uint64_t sub_2000(uint128_t xmm0) {",
                    "    return (uint32_t)xmm0 >> 0x17;",
                    "}",
                ][..],
                &["    return __float_bits(f) >> 0x17;", "}"][..],
            ),
            (
                0x3000,
                &[
                    "uint64_t sub_3000(uint64_t rdi, float xmm0) {",
                    "    return (uint8_t)((float)(int64_t)rdi > xmm0);",
                    "}",
                ][..],
                &["    return (uint8_t)((float)(int64_t)k > f);", "}"][..],
            ),
            (
                0x4000,
                &[
                    "uint64_t sub_4000(uint64_t rdi, uint128_t xmm0, double xmm1) {",
                    "    return rdi + (xmm0 ^ 1) + (uint64_t)xmm1;",
                    "}",
                ][..],
                &[
                    "    return a + (((uint128_t)__double_bits(d)) ^ 1) + (uint64_t)e;",
                    "}",
                ][..],
            ),
            // The low half of a `double` as a lane of a vector.
            (
                0x5000,
                &[
                    "float sub_5000(uint128_t xmm0, __m128 xmm1) {",
                    "    __m128 v1 = _mm_setr_ps(_mm_cvtss_f32((__m128)xmm0), _mm_cvtss_f32(xmm1), 0.0f, 0.0f);",
                    "    return v1[1];",
                    "}",
                ][..],
                &[
                    "    __m128 v1 = _mm_setr_ps(__float_from_bits((uint32_t)__double_bits(d)), \
                     __float_from_bits((uint32_t)__double_bits(e)), 0.0f, 0.0f);",
                    "    return v1[1];",
                    "}",
                ][..],
            ),
        ] {
            let lines: Vec<SourceLine> = texts
                .iter()
                .map(|text| crate::types::flow::tests::stored(text, None))
                .collect();
            let applied = apply(
                &set,
                &"a".repeat(64),
                address,
                &"b".repeat(64),
                &lines,
                &[],
                &lines,
                None,
                None,
            )
            .unwrap();
            assert_eq!(edited(texts, &applied), expected, "{texts:?}");
        }
    }

    /// Every line of `texts` (the function at `address`) under the
    /// signatures `prototypes` of `abi`, where the body reads the
    /// registers `caller_left` as the caller left them (the stored header
    /// declares none of them); an `// assumes:` line is one token, as the
    /// pipeline gives it.
    fn caller_left_texts(
        abi: Abi,
        prototypes: &[(&str, &str)],
        address: u64,
        caller_left: &[&str],
        texts: &[&str],
    ) -> Vec<String> {
        folded_texts(abi, prototypes, &[], address, caller_left, texts)
    }

    /// [`caller_left_texts`], where debug information gives the functions
    /// at `folded` (entry keys) as folded with others that pass their
    /// values otherwise.
    fn folded_texts(
        abi: Abi,
        prototypes: &[(&str, &str)],
        folded: &[&str],
        address: u64,
        caller_left: &[&str],
        texts: &[&str],
    ) -> Vec<String> {
        let flags: Vec<(&str, &str)> = folded
            .iter()
            .flat_map(|key| {
                [
                    (*key, "folded_passing_differs"),
                    (*key, "folded_return_differs"),
                ]
            })
            .collect();
        flagged_texts(abi, prototypes, &flags, address, caller_left, texts, None)
    }

    /// [`folded_texts`] with the flags `flags` (entry, member) set on the
    /// stored signatures and the other functions' texts `world` gives.
    pub(super) fn flagged_texts(
        abi: Abi,
        prototypes: &[(&str, &str)],
        flags: &[(&str, &str)],
        address: u64,
        caller_left: &[&str],
        texts: &[&str],
        world: Option<&dyn flow::World>,
    ) -> Vec<String> {
        let mut set = set();
        if abi.name != Abi::SYSV_X86_64.name {
            set.insert_for_tests(
                store::CONFIG,
                store::CONFIG_KEY,
                entry(store::config_value(&abi, Platform::Windows, "pe", "x86_64")),
            );
        }
        for (entry_key, prototype) in prototypes {
            // The decorated name of a public symbol without a type record.
            if prototype.starts_with('?') {
                let sha = "0123456789abcdef".repeat(4);
                let names = 1 + flags.iter().filter(|(key, _)| key == entry_key).count();
                let public = json!({
                    "source": store::DEBUG_INFO,
                    "name": crate::demangle_msvc::qualified_name(prototype),
                    "linkage_name": prototype,
                    "names": names,
                    "debug_file": store::debug_ref(&sha),
                });
                set.insert_for_tests(store::PUBLIC, entry_key, entry(public));
                set.insert_for_tests(
                    store::DEBUG_FILE,
                    &sha,
                    entry(json!({"sha256": sha, "format": "pdb"})),
                );
                continue;
            }
            let (name, sig) = c::parse_prototype(
                prototype,
                &abi,
                &crate::types::store::SetResolver::new(&set),
            )
            .unwrap();
            let mut value = store::signature_to_json(Some(&name), &sig, store::DECLARED);
            for (_, flag) in flags.iter().filter(|(key, _)| key == entry_key) {
                if matches!(*flag, "one_prototype" | "debug_info" | "assembly") {
                    value["source"] = json!(store::DEBUG_INFO);
                    value["one_prototype"] = json!(*flag != "debug_info");
                    value["assembly"] = json!(*flag == "assembly");
                    continue;
                }
                value["folded"] = json!(2);
                if *flag == "pdb_record_without_flag" {
                    // From a PDB whose record a store written before the
                    // folds_unseen flag holds: neither says it.
                    let sha = "0123456789abcdef".repeat(4);
                    value["source"] = json!(store::DEBUG_INFO);
                    value["debug_file"] = json!(store::debug_ref(&sha));
                    set.insert_for_tests(
                        store::DEBUG_FILE,
                        &sha,
                        entry(json!({"sha256": sha, "format": "pdb"})),
                    );
                } else {
                    value[*flag] = json!(true);
                }
            }
            set.insert_for_tests(store::SIGNATURE, entry_key, entry(value));
        }
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| {
                let mut line = crate::types::flow::tests::stored(text, None);
                if text.starts_with("// assumes: ") {
                    line.tokens = vec![token(0, text.len() as u16, TokenKind::Punct, None)];
                } else if !text.ends_with(") {") {
                    for token in &mut line.tokens {
                        let at = token.start as usize;
                        if caller_left.contains(&&text[at..at + usize::from(token.len)]) {
                            token.kind = TokenKind::Global;
                        }
                    }
                }
                line
            })
            .collect();
        let applied = apply(
            &set,
            &"a".repeat(64),
            address,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            world,
            None,
        )
        .unwrap();
        texts
            .iter()
            .zip(&applied.edits)
            .map(|(text, edits)| {
                let mut out = String::new();
                let mut last = 0;
                for edit in edits {
                    out.push_str(&text[last..edit.start]);
                    out.push_str(&edit.text);
                    last = edit.end;
                }
                out.push_str(&text[last..]);
                out
            })
            .collect()
    }

    /// A `float` or `double` parameter the stored header does not declare
    /// (Microsoft x64: the XMM register of its position, which the stored
    /// header gave an integer register) is shown by its name once the
    /// header shows the prototype, where the code reads the scalar alone:
    /// the low lane, or the register passed on whole to a callee whose
    /// prototype declares that argument with the same type. Where a read
    /// still shows the register, the `// assumes:` line still lists it.
    #[test]
    fn a_float_parameter_the_stored_header_misses_is_named_on_win64() {
        let prototypes: &[(&str, &str)] = &[
            (
                "0x2800",
                "unsigned long long mix(unsigned long long a, unsigned long long b, float s, long long *q)",
            ),
            (
                "0x2900",
                "unsigned long long take(unsigned long long a, unsigned long long b, unsigned long long c, float f)",
            ),
            (
                "0x2a00",
                "unsigned long long taked(unsigned long long a, unsigned long long b, unsigned long long c, double d)",
            ),
            (
                "0x2b00",
                "unsigned long long mix2(unsigned long long a, unsigned long long b, float s, long long *q)",
            ),
        ];
        let named = caller_left_texts(
            Abi::WIN64,
            prototypes,
            0x2800,
            &["xmm2"],
            &[
                "// assumes: rbx, xmm2 read as the caller left them; no parameter carries them",
                "uint64_t sub_2800(uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9) {",
                "    v1 = v3 * _mm_cvtss_f32((__m128)xmm2);",
                "    v2 = sub_2900(rcx, rdx, rdx, /*xmm3*/ xmm2);",
                "    return v1 + v2;",
                "}",
            ],
        );
        // R8 is no parameter: the third is a `float`. The body does not
        // read it.
        assert_eq!(
            named[0],
            "// assumes: rbx read as the caller left it; no parameter carries it"
        );
        assert_eq!(
            named[2..],
            [
                "    v1 = v3 * s;",
                "    v2 = take(a, b, b, /*xmm3*/ s);",
                "    return v1 + v2;",
                "}",
            ]
        );
        // The whole register stored, passed as a double or to a callee
        // whose prototype is not known: the lanes above the scalar are
        // the caller's.
        let kept = caller_left_texts(
            Abi::WIN64,
            prototypes,
            0x2b00,
            &["xmm2"],
            &[
                "// assumes: xmm2 read as the caller left it; no parameter carries it",
                "uint64_t sub_2b00(uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9) {",
                "    v4 = xmm2;",
                "    v1 = v3 * _mm_cvtss_f32((__m128)xmm2);",
                "    v2 = sub_2a00(rcx, rdx, r8, /*xmm3*/ xmm2);",
                "    return v1 + v2 + sub_2c00(/*xmm0*/ xmm2);",
                "}",
            ],
        );
        assert_eq!(
            kept[0],
            "// assumes: xmm2 read as the caller left it; no parameter carries it"
        );
        // The prototype would declare neither R8 nor XMM2.
        assert!(
            kept[1].contains("(uint64_t a, uint64_t b, uint64_t r8, long long *q)"),
            "{kept:?}"
        );
        assert_eq!(
            kept[2..],
            [
                "    v4 = xmm2;",
                "    v1 = v3 * _mm_cvtss_f32((__m128)xmm2);",
                "    v2 = taked(a, b, r8, /*xmm3*/ xmm2);",
                "    return v1 + v2 + sub_2c00(/*xmm0*/ xmm2);",
                "}",
            ]
        );
    }

    /// `long both(double a, double b, bool c, float d)` under Microsoft x64
    /// takes XMM0, XMM1, R8 and XMM3; the code ignores `b` and `d` and passes
    /// `a` on whole, as the seventh argument (a `double` in a stack slot) or
    /// beside a note of registers that may pass more. The stored header has
    /// the integer register of the second position.
    #[test]
    fn an_ignored_float_is_no_integer_register_on_win64() {
        let prototypes: &[(&str, &str)] = &[
            ("0x2800", "int both(double a, double b, _Bool c, float d)"),
            (
                "0x2900",
                "float seven(int a, short b, int c, int d, _Bool e, int f, double g)",
            ),
            ("0x2a00", "int three(int a, double b, int c)"),
            (
                "0x2b00",
                "float six(int a, short b, int c, int d, _Bool e, float f)",
            ),
            ("0x2c00", "int last(short a, double b, short c)"),
        ];
        let header = "uint32_t sub_2800(uint128_t xmm0, uint64_t rdx, uint8_t r8) {";
        let shown = |body: &[&str]| {
            let mut lines = vec![header];
            lines.extend(body);
            caller_left_texts(Abi::WIN64, prototypes, 0x2800, &[], &lines)
        };
        let texts = shown(&[
            "    return (uint32_t)(int32_t)sub_2900(5, 3, 7, 7, 1, 9, xmm0);",
            "}",
        ]);
        assert!(
            texts[0].contains("both(double a, double b, _Bool c, float d)"),
            "{texts:?}"
        );
        assert!(
            texts[1].contains("seven(5, 3, 7, 7, true, 9, a)"),
            "{texts:?}"
        );
        let texts = shown(&[
            "    return sub_2a00(5, /*xmm1*/ xmm0, 7 /* r9=v1? */) + \
             sub_2a00(5, /*xmm1*/ xmm0 /* r8=v1? */);",
            "}",
        ]);
        assert!(
            texts[0].contains("both(double a, double b, _Bool c, float d)"),
            "{texts:?}"
        );
        assert!(
            texts[1].contains("three(5, /*xmm1*/ a, 7 /* r9=v1? */)"),
            "{texts:?}"
        );
        assert!(
            // R8 holds the third argument, whatever put it there.
            texts[1].contains("three(5, /*xmm1*/ a, v1);"),
            "{texts:?}"
        );
        // A `float` parameter reads another number out of the slot: the whole
        // register stays, and the header that declares it. The second
        // parameter is a `double` all the same.
        let texts = shown(&["    return sub_2b00(5, 3, 7, 7, 1, xmm0);", "}"]);
        assert!(
            texts[0].contains("(uint128_t a, double b, uint8_t c)"),
            "{texts:?}"
        );
        // One the body names is what the code reads.
        let texts = shown(&["    return sub_2b00(rdx, 3, 7, 7, 1, xmm0);", "}"]);
        assert!(
            texts[0].contains("(uint128_t a, uint64_t rdx, uint8_t c)"),
            "{texts:?}"
        );
    }

    /// System V counts the floating-point parameters apart: the second
    /// parameter, the first `float`, is XMM0, the third, a `double`, XMM1.
    /// A read of a register as a scalar of another width keeps it.
    #[test]
    fn a_float_parameter_the_stored_header_misses_is_named_on_sysv() {
        let prototypes: &[(&str, &str)] = &[
            ("0x2e00", "long sv(long a, float f, double d)"),
            ("0x2f00", "long sv2(long a, float f, double d)"),
        ];
        let named = caller_left_texts(
            Abi::SYSV_X86_64,
            prototypes,
            0x2e00,
            &["xmm0", "xmm1"],
            &[
                "// assumes: xmm1, xmm0 read as the caller left them; no parameter carries them",
                "uint64_t sub_2e00(uint64_t rdi, uint64_t rsi, uint64_t rdx) {",
                "    v1 = _mm_cvtsd_f64((__m128d)xmm1);",
                "    v2 = _mm_cvtss_f32((__m128)xmm0);",
                "}",
            ],
        );
        assert_eq!(named[0], "");
        assert_eq!(named[2..], ["    v1 = d;", "    v2 = f;", "}"]);
        let kept = caller_left_texts(
            Abi::SYSV_X86_64,
            prototypes,
            0x2f00,
            &["xmm1", "xmm2"],
            &[
                "// assumes: default MXCSR; xmm1, xmm2 read as the caller left them; no parameter carries them",
                "uint64_t sub_2f00(uint64_t rdi, uint64_t rsi, uint64_t rdx) {",
                "    v1 = _mm_cvtss_f32((__m128)xmm1);",
                "    v2 = _mm_cvtss_f32((__m128)xmm2);",
                "}",
            ],
        );
        assert_eq!(
            kept[0],
            "// assumes: default MXCSR; xmm1, xmm2 read as the caller left them; no parameter carries them"
        );
        assert_eq!(
            kept[2..],
            [
                "    v1 = _mm_cvtss_f32((__m128)xmm1);",
                "    v2 = _mm_cvtss_f32((__m128)xmm2);",
                "}",
            ]
        );
    }

    /// System V passes `_Float16`, `__bf16` and `__float128` in the next
    /// XMM register and `long double` in memory, so the floats after them
    /// are in the registers that follow; a complex or decimal float is not
    /// classified here, so no XMM register after it is named. Microsoft x64
    /// counts positions whatever the first parameter is.
    #[test]
    fn floats_after_other_floating_scalars_take_the_registers_that_follow() {
        // The stored header lists one register for each parameter.
        let texts = |entry: u64, stored: &str| {
            vec![
                format!("uint64_t sub_{entry:x}({stored}) {{"),
                "    v1 = _mm_cvtss_f32((__m128)xmm0);".to_owned(),
                "    v2 = _mm_cvtss_f32((__m128)xmm1);".to_owned(),
                "    v3 = _mm_cvtss_f32((__m128)xmm2);".to_owned(),
                "}".to_owned(),
            ]
        };
        let run = |abi: Abi, entry: u64, prototype: &str| {
            let address = format!("0x{entry:x}");
            let stored = if abi.name == Abi::WIN64.name {
                "uint64_t rcx, uint64_t rdx, uint64_t r8"
            } else {
                "uint64_t rdi, uint64_t rsi, uint64_t rdx, uint64_t rcx"
            };
            let lines = texts(entry, stored);
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            let shown = caller_left_texts(
                abi,
                &[(address.as_str(), prototype)],
                entry,
                &["xmm0", "xmm1", "xmm2"],
                &lines,
            );
            shown[1..4].join(" ")
        };
        let xmm0 = "v1 = _mm_cvtss_f32((__m128)xmm0);";
        let all = "v1 = _mm_cvtss_f32((__m128)xmm0); v2 = _mm_cvtss_f32((__m128)xmm1); \
                   v3 = _mm_cvtss_f32((__m128)xmm2);";
        let sysv = Abi::SYSV_X86_64;
        for (entry, first) in [(0x4000, "half_t"), (0x4100, "brain_t"), (0x4200, "quad_t")] {
            let shown = run(
                sysv,
                entry,
                &format!("long f(long n, {first} h, float a, float b)"),
            );
            assert_eq!(
                shown,
                format!("    {xmm0}     v2 = a;     v3 = b;"),
                "{first}"
            );
        }
        let shown = run(sysv, 0x4300, "long f(long n, ext_t l, float a, float b)");
        assert_eq!(
            shown,
            "    v1 = a;     v2 = b;     v3 = _mm_cvtss_f32((__m128)xmm2);"
        );
        for (entry, first) in [(0x4400, "cplx_t"), (0x4500, "dec_t"), (0x4600, "cplxd_t")] {
            let shown = run(
                sysv,
                entry,
                &format!("long f(long n, {first} c, float a, float b)"),
            );
            assert_eq!(
                shown.split_whitespace().collect::<Vec<_>>().join(" "),
                all,
                "{first}"
            );
        }
        for (entry, first) in [(0x4700, "half_t"), (0x4800, "quad_t"), (0x4900, "cplx_t")] {
            let shown = run(
                Abi::WIN64,
                entry,
                &format!("long f({first} h, float a, float b)"),
            );
            assert_eq!(
                shown,
                format!("    {xmm0}     v2 = a;     v3 = b;"),
                "{first}"
            );
        }
    }

    /// The prototype replaces a stored header with more parameters where
    /// the body passes each extra one on whole to a direct call and reads
    /// it nowhere else: those are the registers the caller left, which the
    /// `// assumes:` line says, with the prototype it rests on. An extra
    /// one computed with, a memory address made of one, or another
    /// function folded at the address that passes its values otherwise
    /// keeps the stored header.
    #[test]
    fn a_prototype_with_fewer_parameters_replaces_the_header_where_the_rest_are_forwarded() {
        let prototypes: &[(&str, &str)] = &[
            ("0x3000", "unsigned long long only(unsigned long long a)"),
            ("0x3100", "unsigned long long one(unsigned long long a)"),
            ("0x3200", "unsigned long long uno(unsigned long long a)"),
            ("0x3300", "unsigned long long ein(unsigned long long a)"),
        ];
        let body = |entry: u64, read: &str| {
            vec![
                format!(
                    "uint64_t sub_{entry:x}(uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9) {{"
                ),
                format!("    v1 = sub_3900(rcx, rdx, /*r8*/ r9, {read});"),
                "    return v1 + 1;".to_owned(),
                "}".to_owned(),
            ]
        };
        let run = |entry: u64, read: &str, folded: &[&str]| {
            let texts = body(entry, read);
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            folded_texts(Abi::WIN64, prototypes, folded, entry, &[], &texts)
        };
        // The text names every one of them, and the prototype would declare
        // none: the header keeps its count and is renamed by
        // register; the return type is the prototype's unless a function
        // folded with this one returns another.
        for (entry, name, read, folded) in [
            (0x3000, "only", "r8", &[][..]),
            (0x3100, "one", "r8 + 1", &[][..]),
            (0x3200, "uno", "*(uint64_t*)r8", &[][..]),
            (0x3300, "ein", "r8", &["0x3300"][..]),
        ] {
            let shown = run(entry, read, folded);
            let returned = if folded.is_empty() {
                "unsigned long long "
            } else {
                "uint64_t "
            };
            let kept: Vec<String> = body(entry, read)
                .iter()
                .map(|line| {
                    line.replace("uint64_t sub_", &format!("{returned}sub_"))
                        .replace(&format!("sub_{entry:x}"), name)
                        .replace("rcx", "a")
                })
                .collect();
            assert_eq!(shown, kept, "{read} {folded:?}");
        }
        // Where an `// assumes:` line is, the clause is on it.
        let texts = [
            "// assumes: rbx read as the caller left it; no parameter carries it",
            "uint64_t sub_3000(uint64_t rcx, uint64_t rdx) {",
            "    return sub_3900(rcx, rdx);",
            "}",
        ];
        let shown = folded_texts(Abi::WIN64, prototypes, &[], 0x3000, &["rbx"], &texts);
        assert_eq!(
            shown[0],
            "// assumes: rbx read as the caller left it; no parameter carries it"
        );
        assert_eq!(
            shown[1..3],
            [
                "unsigned long long only(uint64_t a, uint64_t rdx) {",
                "    return sub_3900(a, rdx);"
            ]
        );
    }

    /// A `float` parameter the stored header declares as its whole
    /// register (`uint128_t xmm2`) read for its low lane through the
    /// vector type is shown by its name; read for a `double`, it is not.
    #[test]
    fn a_float_parameter_read_through_its_vector_type_is_named() {
        typed_texts(
            Abi::WIN64,
            &[("0x2d00", "long push(long a, long b, float f)")],
            &[(
                0x2d00,
                &[
                    "uint64_t sub_2d00(uint64_t rcx, uint64_t rdx, uint128_t xmm2) {",
                    "    v1 = v3 * _mm_cvtss_f32((__m128)xmm2);",
                    "    v2 = _mm_cvtsd_f64((__m128d)xmm2);",
                    "    return v1;",
                    "}",
                ],
                // The eight bytes read are no `float`: `f` is what the
                // stored header declares, the register.
                &[
                    "    v1 = v3 * _mm_cvtss_f32((__m128)f);",
                    "    v2 = _mm_cvtsd_f64((__m128d)f);",
                    "    return v1;",
                    "}",
                ],
            )],
        );
        typed_texts(
            Abi::WIN64,
            &[("0x2d00", "long push(long a, long b, float f)")],
            &[(
                0x2d00,
                &[
                    "uint64_t sub_2d00(uint64_t rcx, uint64_t rdx, uint128_t xmm2) {",
                    "    v1 = v3 * _mm_cvtss_f32((__m128)xmm2);",
                    "    return v1;",
                    "}",
                ],
                &["    v1 = v3 * f;", "    return v1;", "}"],
            )],
        );
    }

    /// The texts of `cases` under the signatures `prototypes` of `abi`.
    fn typed_texts(abi: Abi, prototypes: &[(&str, &str)], cases: &[(u64, &[&str], &[&str])]) {
        typed_texts_in(abi, prototypes, cases, None);
    }

    /// An image whose PLT stubs or GOT slots bind the definitions given.
    struct Bound(HashMap<u64, u64>);

    impl flow::World for Bound {
        fn text(&self, _entry: u64) -> Option<flow::Text> {
            None
        }

        fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
            None
        }

        fn bound(&self, address: u64) -> Option<u64> {
            self.0.get(&address).copied()
        }
    }

    fn typed_texts_in(
        abi: Abi,
        prototypes: &[(&str, &str)],
        cases: &[(u64, &[&str], &[&str])],
        world: Option<&dyn flow::World>,
    ) {
        let mut set = set();
        if abi.name != Abi::SYSV_X86_64.name {
            set.insert_for_tests(
                store::CONFIG,
                store::CONFIG_KEY,
                entry(store::config_value(&abi, Platform::Windows, "pe", "x86_64")),
            );
        }
        for (entry_key, prototype) in prototypes {
            let (name, sig) = c::parse_prototype(
                prototype,
                &abi,
                &crate::types::store::SetResolver::new(&set),
            )
            .unwrap();
            set.insert_for_tests(
                store::SIGNATURE,
                entry_key,
                entry(store::signature_to_json(Some(&name), &sig, store::DECLARED)),
            );
        }
        for (address, texts, expected) in cases {
            let lines: Vec<SourceLine> = texts
                .iter()
                .map(|text| crate::types::flow::tests::stored(text, None))
                .collect();
            let applied = apply(
                &set,
                &"a".repeat(64),
                *address,
                &"b".repeat(64),
                &lines,
                &[],
                &lines,
                world,
                None,
            )
            .unwrap();
            let shown = edited(texts, &applied);
            assert_eq!(shown, *expected, "{texts:?}");
            // No register the stored header declares is left undeclared.
            let header = edited_line(&lines[0], &applied.edits[0]);
            let words = |text: &str| -> Vec<String> {
                text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                    .map(str::to_owned)
                    .collect()
            };
            let declared = words(&header);
            // Nothing the shown header calls a number is read through.
            for parameter in header.split_once('(').unwrap().1.split([',', ')']) {
                let Some(name) = parameter.rsplit(' ').next().filter(|name| {
                    !parameter.contains('*') && parameter.contains(' ') && is_identifier(name)
                }) else {
                    continue;
                };
                for line in &shown {
                    assert!(
                        ![" *", "(*", ")*"]
                            .iter()
                            .any(|star| line.contains(&format!("{star}{name}")))
                            && !line.contains(&format!(" {name}[")),
                        "{line} under {header}"
                    );
                }
            }
            let parameters = texts[0].split_once('(').unwrap().1;
            for register in parameters
                .split([',', ')'])
                .filter_map(|p| p.rsplit([' ', '*']).next())
            {
                for line in &shown {
                    let code = operand::code(line).unwrap_or_default();
                    assert!(
                        register.is_empty()
                            || register == "{"
                            || declared.contains(&register.to_owned())
                            || !words(&code).contains(&register.to_owned()),
                        "{register} in {line} under {header}"
                    );
                }
            }
        }
    }

    /// An element is `p[k]` only where the declared pointer's element is
    /// of the kind the text reads or writes: C converts a float stored
    /// through an `int *`, and an integer read through a `float *` is the
    /// value, not the bits. Between integers of the same size the sign
    /// matters only to `/`, `>>`, `<` and conversions.
    #[test]
    fn an_element_of_another_kind_keeps_its_own_pointer() {
        let prototypes: &[(&str, &str)] = &[
            ("0x2600", "void put(int *p, unsigned long long k)"),
            ("0x2700", "int bits(float *p, unsigned long long k)"),
            ("0x2800", "int half(double *p, unsigned long long k)"),
            ("0x2900", "void flag(bool *p, unsigned long long k)"),
            ("0x2a00", "int third(short *p, unsigned long long k)"),
        ];
        let run = |entry: u64, texts: &[&str]| {
            flagged_texts(Abi::WIN64, prototypes, &[], entry, &[], texts, None)
        };
        let shown = run(
            0x2600,
            &[
                "void sub_2600(float *rcx, uint64_t rdx) {",
                "    rcx[rdx] = 1.5f;",
                "    rcx[rdx + 1] = rcx[rdx] * 2.0f;",
                "    g_180001000 = &rcx[rdx];",
                "}",
            ],
        );
        assert_eq!(
            shown,
            [
                "void put(int *p, unsigned long long k) {",
                "    ((float *)p)[k] = 1.5f;",
                "    ((float *)p)[k + 1] = ((float *)p)[k] * 2.0f;",
                "    g_180001000 = &((float *)p)[k];",
                "}",
            ],
            "{shown:#?}"
        );
        let shown = run(
            0x2600,
            &[
                "void sub_2600(uint32_t *rcx, uint64_t rdx) {",
                "    rcx[rdx] = rcx[rdx + 1] / 7;",
                "    rcx[rdx] = rcx[rdx + 1] + 7;",
                "    rcx[rdx + 2] >>= 3;",
                "    if (rcx[rdx] < 9) return;",
                "}",
            ],
        );
        assert_eq!(
            shown,
            [
                "void put(int *p, unsigned long long k) {",
                "    p[k] = ((uint32_t *)p)[k + 1] / 7;",
                "    p[k] = ((uint32_t *)p)[k + 1] + 7;",
                "    ((uint32_t *)p)[k + 2] >>= 3;",
                "    if (((uint32_t *)p)[k] < 9) return;",
                "}",
            ],
            "{shown:#?}"
        );
        let shown = run(
            0x2700,
            &[
                "uint32_t sub_2700(uint32_t *rcx, uint64_t rdx) {",
                "    return rcx[rdx] >> 23 & 0xff;",
                "}",
            ],
        );
        assert_eq!(
            shown[1], "    return ((uint32_t *)p)[k] >> 23 & 0xff;",
            "{shown:#?}"
        );
        let shown = run(
            0x2800,
            &[
                "uint64_t sub_2800(uint64_t *rcx, uint64_t rdx) {",
                "    return rcx[rdx] & 0x7fffffffffffffff;",
                "}",
            ],
        );
        assert_eq!(
            shown[1], "    return ((uint64_t *)p)[k] & 0x7fffffffffffffff;",
            "{shown:#?}"
        );
        let shown = run(
            0x2900,
            &[
                "void sub_2900(uint8_t *rcx, uint64_t rdx) {",
                "    rcx[rdx] = 1;",
                "    rcx[rdx + 1] = rdx;",
                "}",
            ],
        );
        assert_eq!(
            shown[1..3],
            [
                "    ((uint8_t *)p)[k] = 1;",
                "    ((uint8_t *)p)[k + 1] = k;"
            ],
            "{shown:#?}"
        );
        // A star after a conversion reads through the pointer too.
        let shown = run(
            0x2a00,
            &[
                "uint32_t sub_2a00(uint16_t *rcx, uint64_t rdx) {",
                "    return (uint32_t)*rcx * 0xaaab >> 0x11;",
                "}",
            ],
        );
        assert_eq!(
            shown[1], "    return (uint32_t)(uint16_t)*p * 0xaaab >> 0x11;",
            "{shown:#?}"
        );
        let shown = run(
            0x2a00,
            &[
                "uint32_t sub_2a00(uint16_t *rcx, uint64_t rdx) {",
                "    g_180001000 = (float)(int32_t)(uint32_t)*rcx;",
                "}",
            ],
        );
        assert_eq!(
            shown[1], "    g_180001000 = (float)(int32_t)(uint32_t)(uint16_t)*p;",
            "{shown:#?}"
        );
    }

    /// A call whose callee's prototype has fewer parameters than the code
    /// sets shows only the parameters' arguments, where the others are
    /// computed without a load, a call or an assignment (the statement
    /// computing one stays); fewer arguments than parameters get a note;
    /// a stack argument written in its low 32 bits to a 32-bit parameter
    /// loses its note; a wider variable is converted; a literal to an enum
    /// is its enumerator, and so is one compared with a variable holding
    /// a call's enum result. Arguments of `...`, and calls whose register
    /// classes disagree with the prototype's, stay as printed, an integer
    /// register for a number marked under Microsoft x64.
    #[test]
    fn callee_prototypes_shape_their_calls() {
        let prototypes: &[(&str, &str)] = &[
            ("0x6000", "long one(long a)"),
            ("0x6100", "long three(long a, long b, long c)"),
            ("0x6200", "int pr(const char *f, ...)"),
            (
                "0x6300",
                "void set(enum mode m, int n, int a, int b, int c, int d)",
            ),
            ("0x6400", "long fl(double d, long k)"),
            ("0x6500", "enum mode get(long k)"),
        ];
        let texts = [
            "uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {",
            "    uint32_t v1;",
            "    uint64_t v2;",
            "    v2 = sub_9000();",
            "    sub_6000(rcx, rdx, v2 + 1);",
            "    sub_6000(rcx, sub_9000());",
            "    sub_6000(rcx, *(uint64_t *)rdx);",
            "    sub_6000(rcx, g_180001000);",
            "    sub_6100(rcx, rdx);",
            "    sub_6200(rcx, rdx, v2);",
            "    sub_6300(1, v2, 2, 3, /*low 32*/ 0xff, /*low 32*/ v2);",
            "    sub_6300(5, v2, 2, 3, /*low 16*/ 0xff, 0);",
            "    sub_6400(rcx, rdx);",
            "    v1 = sub_6500(rcx);",
            "    if (v1 == 4) return 1;",
            "    return 0;",
            "}",
        ];
        // The callee's own text reads one register.
        let reads_one = callee_headers(&[(0x6000, "uint64_t sub_6000(uint64_t rcx) {")]);
        let shown = flagged_texts(
            Abi::WIN64,
            prototypes,
            &[],
            0x5000,
            &[],
            &texts,
            Some(&reads_one),
        );
        let expected = [
            "uint64_t sub_5000(uint64_t rcx, uint64_t rdx) { // assumes: a callee's prototype \
             lists every parameter it reads; get returns the enum its prototype gives",
            "    uint32_t v1;",
            "    uint64_t v2;",
            "    v2 = sub_9000();",
            "    one((long)rcx);",
            "    one(rcx, sub_9000());",
            "    one(rcx, *(uint64_t *)rdx);",
            "    one(rcx, g_180001000);",
            // Fewer values than parameters: none is converted or named.
            "    three(rcx, rdx) /* the prototype has 3 parameters; the call shows 2 */;",
            "    pr(rcx, rdx, v2);",
            "    set(M_ON, (int)v2, 2, 3, 0xff, (int)v2);",
            // A value no enumerator has; a parameter wider than written.
            "    set((enum mode)5, (int)v2, 2, 3, /*low 16*/ 0xff, 0);",
            // A `double` is not in RCX.
            "    fl(/*?*/ rcx, rdx);",
            "    v1 = get((long)rcx);",
            "    if (v1 == M_WAIT) return 1;",
            "    return 0;",
            "}",
        ];
        assert_eq!(shown, expected, "{shown:#?}");
        // System V: `long` is the register's width.
        let texts = [
            "uint64_t sub_5000(uint64_t rdi, uint64_t rsi) {",
            "    sub_6000(rdi, rsi);",
            "    sub_6400(rdi, xmm0);",
            "}",
        ];
        let reads_one = callee_headers(&[(0x6000, "uint64_t sub_6000(uint64_t rdi) {")]);
        let shown = flagged_texts(
            Abi::SYSV_X86_64,
            prototypes,
            &[],
            0x5000,
            &[],
            &texts,
            Some(&reads_one),
        );
        assert_eq!(shown[1], "    one(rdi);", "{shown:#?}");
        assert_eq!(shown[2], "    fl(rdi, xmm0);", "{shown:#?}");
        // Folded with a function that passes its values otherwise.
        let shown = folded_texts(
            Abi::WIN64,
            prototypes,
            &["0x6000"],
            0x5000,
            &[],
            &texts[..2],
        );
        assert_eq!(shown[1], "    one(rdi, rsi);", "{shown:#?}");
    }

    /// A bracket, a comma or a `/*` in a string or a character is none of
    /// the call's: the note stands behind the list, no text of the image is
    /// changed, and the arguments count as the source wrote them. A `?` is
    /// no argument the text shows.
    #[test]
    fn literals_do_not_end_an_argument_list() {
        let prototypes: &[(&str, &str)] = &[
            ("0x6000", "void one(const char *s)"),
            (
                "0x6100",
                "char *join(char *to, const char *from, long size, int most)",
            ),
        ];
        let shown = flagged_texts(
            Abi::WIN64,
            prototypes,
            &[],
            0x5000,
            &[],
            &[
                "uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {",
                "    sub_6100(rcx, \" ) \");",
                "    sub_6100(rcx, \"a, (b\", 0x100);",
                "    sub_6100(rcx, \"\\\") /*\", ')', 0xffffffff);",
                "    sub_6100(rcx, \"[\", ?);",
                "    sub_6000(\"a, b\");",
                "    sub_6100(rcx, \"]\", 0x100, ?);",
                "    sub_6000(?);",
                "    return rcx;",
                "}",
            ],
            None,
        );
        assert_eq!(
            shown[1..8],
            [
                "    join(rcx, \" ) \") /* the prototype has 4 parameters; the call shows 2 */;",
                "    join(rcx, \"a, (b\", 0x100) \
                 /* the prototype has 4 parameters; the call shows 3 */;",
                "    join(rcx, \"\\\") /*\", ')', 0xffffffff);",
                "    join(rcx, \"[\", ?) /* the prototype has 4 parameters; the call shows 2 */;",
                "    one(\"a, b\");",
                "    join(rcx, \"]\", 0x100, ?) \
                 /* the prototype has 4 parameters; the call shows 3 */;",
                "    one(?) /* the prototype has 1 parameters; the call shows 0 */;",
            ],
            "{shown:#?}"
        );
    }

    /// The texts of other functions: their headers, by entry.
    fn callee_headers(headers: &[(u64, &str)]) -> Texts {
        let stored = crate::types::flow::tests::stored;
        Texts(std::sync::Mutex::new(
            headers
                .iter()
                .map(|&(entry, header)| {
                    let lines = [stored(header, None), stored("}", None)];
                    (entry, Arc::new(flow::Body::read(&lines, entry, 8)))
                })
                .collect(),
        ))
    }

    /// What an image says of its functions where the store holds no text of
    /// them.
    struct Code(HashMap<u64, flow::ParametersRead>);

    impl Code {
        fn new(functions: &[(u64, usize, bool)]) -> Self {
            Self(
                functions
                    .iter()
                    .map(|&(entry, count, whole)| {
                        let registers = (1 << count.min(31)) - 1;
                        (
                            entry,
                            flow::ParametersRead {
                                count,
                                registers,
                                whole,
                            },
                        )
                    })
                    .collect(),
            )
        }
    }

    impl flow::World for Code {
        fn text(&self, _entry: u64) -> Option<flow::Text> {
            None
        }

        fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
            None
        }

        fn parameters_read(
            &self,
            entry: u64,
            _abi: &str,
            _extra: std::ops::Range<usize>,
            _all: bool,
        ) -> Option<flow::ParametersRead> {
            self.0.get(&entry).copied()
        }
    }

    /// The arguments a callee's prototype does not list go by what the
    /// callee's code reads, whether or not other functions' texts are read
    /// for the answer; a callee that reads them keeps them.
    #[test]
    fn extra_arguments_go_by_the_code_of_the_callee_not_by_the_texts_at_hand() {
        let prototypes: &[(&str, &str)] = &[
            ("0x6000", "long one(long a)"),
            ("0x6100", "long two(long a)"),
            ("0x6200", "long cut(long a)"),
        ];
        let texts = [
            "uint64_t sub_5000(uint64_t rdi, uint64_t rsi) {",
            "    sub_6000(rdi, rsi);",
            "    sub_6100(rdi, rsi);",
            "    sub_6200(rdi, rsi);",
            "}",
        ];
        // The last callee's code was not read whole: it may read more.
        let code = Code::new(&[(0x6000, 1, true), (0x6100, 2, true), (0x6200, 1, false)]);
        let shown = flagged_texts(
            Abi::SYSV_X86_64,
            prototypes,
            &[],
            0x5000,
            &[],
            &texts,
            Some(&code),
        );
        assert_eq!(shown[1], "    one(rdi);", "{shown:#?}");
        assert_eq!(shown[2], "    two(rdi, rsi);", "{shown:#?}");
        assert_eq!(shown[3], "    cut(rdi, rsi);", "{shown:#?}");
    }

    /// A register read only in arguments a callee's prototype leaves out is
    /// read nowhere in the text shown: neither the header nor the
    /// `// assumes:` line says the caller left it. One still read stays,
    /// and a line that loses its only clause says what the text rests on
    /// instead.
    #[test]
    fn a_register_that_goes_with_its_argument_is_no_register_the_caller_left() {
        let prototypes: &[(&str, &str)] =
            &[("0x5000", "long f(long a)"), ("0x6000", "long one(long a)")];
        let code = Code::new(&[(0x6000, 1, true)]);
        let rests = "a callee's prototype lists every parameter it reads";
        let run = |caller_left: &[&str], texts: &[&str]| {
            flagged_texts(
                Abi::SYSV_X86_64,
                prototypes,
                &[],
                0x5000,
                caller_left,
                texts,
                Some(&code),
            )
        };
        let header = "uint64_t sub_5000(uint64_t rdi, uint64_t rsi) {";
        // The header's own parameter.
        let shown = run(&[], &[header, "    return sub_6000(rdi, rsi);", "}"]);
        assert_eq!(
            shown[..2],
            [
                format!("long f(long a) {{ // assumes: {rests}"),
                "    return one((uint64_t)a);".to_owned(),
            ],
        );
        // It is still read by another call: the declared header has no
        // parameter for it, so the stored one stays.
        let shown = run(
            &[],
            &[
                header,
                "    sub_9000(rdi, rsi);",
                "    return sub_6000(rdi, rsi);",
                "}",
            ],
        );
        assert_eq!(
            shown[0],
            format!("long f(uint64_t a, uint64_t rsi) {{ // assumes: {rests}")
        );
        // Registers of the `// assumes:` line, one of them still read.
        let one = "uint64_t sub_5000(uint64_t rdi) {";
        let shown = run(
            &["rbx"],
            &[
                "// assumes: rbx read as the caller left it; no parameter carries it",
                one,
                "    return sub_6000(rdi, rbx);",
                "}",
            ],
        );
        assert_eq!(shown[0], format!("// assumes: {rests}"));
        assert_eq!(shown[2], "    return one((uint64_t)a);");
        let shown = run(
            &["rbx", "r12"],
            &[
                "// assumes: default MXCSR; rbx, r12 read as the caller left them; no \
                 parameter carries them",
                one,
                "    sub_6000(rdi, rbx);",
                "    return sub_6000(r12, rbx);",
                "}",
            ],
        );
        assert_eq!(
            shown[0],
            format!(
                "// assumes: default MXCSR; r12 read as the caller left it; no parameter \
                 carries it; {rests}"
            )
        );
    }

    #[test]
    fn a_register_is_part_of_its_64_bit_register() {
        for (part, whole) in [
            ("edx", "rdx"),
            ("dl", "rdx"),
            ("r8d", "r8"),
            ("r9", "r9"),
            ("r15w", "r15"),
            ("ecx", "rcx"),
            ("xmm1", "xmm1"),
        ] {
            assert_eq!(register64(part), whole, "{part}");
        }
    }

    /// A callee's prototype shapes no call where the callee's own text
    /// reads more registers than the prototype has parameters (a
    /// compiler's copy that takes a structure's fields), or where its text
    /// is not known and the call passes more; nor where the prototype is
    /// the source function's of a compiler's copy, or functions identical
    /// code folding merged give their parameters other types. An
    /// enumerator named from a PDB's prototype says which function the
    /// PDB names at the callee's address.
    #[test]
    fn prototypes_of_copies_and_folds_shape_no_call() {
        let prototypes: &[(&str, &str)] = &[
            ("0x6000", "long one(long a)"),
            (
                "0x6300",
                "void set(enum mode m, int n, int a, int b, int c, int d)",
            ),
            ("0x6500", "enum mode get(long k)"),
        ];
        let texts = [
            "uint64_t sub_5000(uint64_t rcx, uint64_t rdx) {",
            "    uint32_t v1;",
            "    uint64_t v2;",
            "    sub_6000(rcx, rdx);",
            "    sub_6300(1, v2, 2, 3, 4, 5);",
            "    v1 = sub_6500(rcx);",
            "    if (v1 == 4) return 1;",
            "    return 0;",
            "}",
        ];
        let run = |flags: &[(&str, &str)], world: Option<&dyn flow::World>| {
            flagged_texts(Abi::WIN64, prototypes, flags, 0x5000, &[], &texts, world)
        };
        // The callee reads both registers: the call stays.
        let reads_two =
            callee_headers(&[(0x6000, "uint64_t sub_6000(uint64_t rcx, uint64_t rdx) {")]);
        let shown = run(&[], Some(&reads_two));
        assert_eq!(shown[3], "    one(rcx, rdx);", "{shown:#?}");
        assert!(!shown[0].contains("lists every parameter"), "{shown:#?}");
        // Not known what it reads: the call stays.
        let shown = run(&[], None);
        assert_eq!(shown[3], "    one(rcx, rdx);", "{shown:#?}");
        // Known to read one: the other goes.
        let reads_one = callee_headers(&[(0x6000, "uint64_t sub_6000(uint64_t rcx) {")]);
        let shown = run(&[], Some(&reads_one));
        assert_eq!(shown[3], "    one((long)rcx);", "{shown:#?}");
        assert_eq!(
            shown[4], "    set(M_ON, (int)v2, 2, 3, 4, 5);",
            "{shown:#?}"
        );
        assert!(!shown[0].contains("PDB"), "{shown:#?}");
        // A compiler's copy, or folded functions whose parameters differ:
        // no enumerator, no conversion, no result enum.
        for flag in ["clone", "folded_params_differ"] {
            let shown = run(&[("0x6300", flag), ("0x6500", flag)], None);
            // A copy is not the function it was made of.
            let name = if flag == "clone" {
                "set_copy_6300"
            } else {
                "set"
            };
            assert_eq!(
                shown[4],
                format!("    {name}(1, v2, 2, 3, 4, 5);"),
                "{flag}: {shown:#?}"
            );
            assert_eq!(shown[6], "    if (v1 == 4) return 1;", "{flag}: {shown:#?}");
        }
        // Functions folded at one address that pass the same types still
        // name the enumerator.
        let shown = run(&[("0x6300", "folded_return_differs")], None);
        assert_eq!(
            shown[4], "    set(M_ON, (int)v2, 2, 3, 4, 5);",
            "{shown:#?}"
        );
        // A PDB's prototypes: the assumption is stated, for an argument's
        // enumerator and a result's. Also where a store written before the
        // flag existed holds the PDB's record without it.
        for flag in ["folds_unseen", "pdb_record_without_flag"] {
            let shown = run(&[("0x6300", flag), ("0x6500", flag)], None);
            assert_eq!(
                shown[4], "    set(M_ON, (int)v2, 2, 3, 4, 5);",
                "{flag}: {shown:#?}"
            );
            assert_eq!(
                shown[6], "    if (v1 == M_WAIT) return 1;",
                "{flag}: {shown:#?}"
            );
            for callee in ["0x6300", "0x6500"] {
                assert!(
                    shown[0].contains(&format!(
                        "the callee at {callee} is the function its PDB names \
                         (identical-code folding may merge others)"
                    )),
                    "{flag}: {shown:#?}"
                );
            }
        }
        // A compiler's copy shows its own header as the code has it.
        let own = [
            "uint64_t sub_6000(uint64_t rcx, uint64_t rdx) {",
            "    return rcx + rdx;",
            "}",
        ];
        let shown = flagged_texts(
            Abi::WIN64,
            prototypes,
            &[("0x6000", "clone")],
            0x6000,
            &[],
            &own,
            None,
        );
        assert_eq!(
            shown,
            [
                "uint64_t one_copy_6000(uint64_t rcx, uint64_t rdx) {",
                "    return rcx + rdx;",
                "}"
            ],
            "{shown:#?}"
        );
        let shown = flagged_texts(Abi::WIN64, prototypes, &[], 0x6000, &[], &own, None);
        assert!(shown[0].starts_with("long one("), "{shown:#?}");
    }

    /// Where the stored parameters stay (a register the prototype lacks is
    /// read, not passed on), the return type the signature gives still
    /// replaces the stored one, and the constants the function returns,
    /// alone or as either operand of a conditional, print as enumerators.
    /// It does not where the stored header returns fewer bytes, returns
    /// nothing or something unknown, or a function folded with this one
    /// returns another type.
    #[test]
    fn the_return_type_is_shown_where_the_stored_parameters_stay() {
        let prototypes: &[(&str, &str)] = &[
            ("0x2200", "enum mode pick(long k)"),
            ("0x2300", "char *name(long k)"),
        ];
        let texts = |head: &str| {
            vec![
                head.to_owned(),
                "    if (rcx == 0) return 4;".to_owned(),
                "    return (uint64_t)(uint32_t)(rdx + rcx != 0 ? 1 : 6);".to_owned(),
                "}".to_owned(),
            ]
        };
        let run = |entry: u64, head: &str, folded: &[&str]| {
            let texts = texts(head);
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            folded_texts(Abi::WIN64, prototypes, folded, entry, &[], &texts)
        };
        let shown = run(
            0x2200,
            "uint64_t sub_2200(uint64_t rcx, uint64_t rdx) {",
            &[],
        );
        assert_eq!(
            shown,
            [
                "enum mode pick(uint64_t k, uint64_t rdx) {",
                "    if (k == 0) return M_WAIT;",
                "    return (uint64_t)(uint32_t)(rdx + k != 0 ? M_ON : (enum mode)6);",
                "}",
            ],
            "{shown:?}"
        );
        // An inferred integer is no contradiction.
        let shown = run(
            0x2200,
            "uint64_t /*~*/ sub_2200(uint64_t rcx, uint64_t rdx) {",
            &[],
        );
        assert!(shown[0].starts_with("enum mode pick("), "{shown:?}");
        let shown = run(
            0x2300,
            "uint64_t sub_2300(uint64_t rcx, uint64_t rdx) {",
            &[],
        );
        assert!(shown[0].starts_with("char *name("), "{shown:?}");
        // A member function's class stays after the return type.
        let shown = run(
            0x2200,
            "uint64_t Cls::sub_2200(uint64_t rcx, uint64_t rdx) {",
            &[],
        );
        assert!(shown[0].starts_with("enum mode Cls::"), "{shown:?}");
        for (entry, head, folded) in [
            (
                0x2200,
                "uint64_t Tpl<int, 2>::sub_2200(uint64_t rcx, uint64_t rdx) {",
                &[][..],
            ),
            (
                0x2300,
                "uint32_t sub_2300(uint64_t rcx, uint64_t rdx) {",
                &[][..],
            ),
            (0x2200, "void sub_2200(uint64_t rcx, uint64_t rdx) {", &[]),
            (
                0x2200,
                "/*?*/ void sub_2200(uint64_t rcx, uint64_t rdx) {",
                &[],
            ),
            (
                0x2200,
                "uint64_t sub_2200(uint64_t rcx, uint64_t rdx) {",
                &["0x2200"],
            ),
        ] {
            let shown = run(entry, head, folded);
            assert!(
                shown[0].starts_with(head.split_once("sub_").unwrap().0),
                "{head}: {shown:?}"
            );
            assert!(shown[1].ends_with("return 4;"), "{head}: {shown:?}");
            assert!(shown[2].contains("? 1 : 6"), "{head}: {shown:?}");
        }
    }

    /// A constant a value of an enum the function states is switched on,
    /// compared with or returned as prints as the enumerator of exactly
    /// that value; a value no enumerator has (a combination of flags too)
    /// as the constant cast to the enum. A constant compared with more
    /// than the value, with another value, or with a value narrower than
    /// `int` that only modulo its width equals an enumerator stays a
    /// number (or a cast).
    #[test]
    fn constants_of_a_stated_enum_print_as_its_enumerators() {
        let prototypes: &[(&str, &str)] = &[
            ("0x2000", "long pick(enum mode m, long k)"),
            ("0x2100", "enum mode next(long k)"),
        ];
        let texts = [
            "uint64_t sub_2000(uint32_t rcx, uint32_t rdx) {",
            "    switch (rcx) {",
            "    case 0:",
            "        return 7;",
            "    case 1: case 4:",
            "        return rdx;",
            "    case 5:",
            "        return 2;",
            "    case 0xffffffff:",
            "        switch (rdx) {",
            "        case 1:",
            "            return 3;",
            "        }",
            "        return 4;",
            "    }",
            "    if (rcx == 4 || rcx != 0x10) return 1;",
            "    if (rcx + 1 == 2 || rdx == 1 || (uint8_t)rcx == 0xff) return 5;",
            "    return 0;",
            "}",
        ];
        let shown = folded_texts(Abi::WIN64, prototypes, &[], 0x2000, &[], &texts);
        let body = shown[1..].join("\n");
        for expected in [
            "    case M_OFF:\n",
            "    case M_ON: case M_WAIT:\n",
            "    case (enum mode)5:\n",
            "    case M_NEG:\n",
            // The inner switch is on another value.
            "        case 1:\n",
            "== M_WAIT || ",
            "!= (enum mode)16) return 1;",
            "+ 1 == 2 || ",
            "k == 1 || ",
            // Not M_NEG: C compares the byte as an int.
            "== (enum mode)255) return 5;",
            // Numbers that are no value of the enum.
            "        return 7;\n",
            "    return 0;\n",
        ] {
            assert!(body.contains(expected), "{expected}\n{body}");
        }
        let texts = [
            "uint64_t sub_2100(uint64_t rcx) {",
            "    if (rcx == 0) return 1;",
            "    if (rcx == 1) return 6;",
            "    return 0xffffffff;",
            "}",
        ];
        let shown = folded_texts(Abi::WIN64, prototypes, &[], 0x2100, &[], &texts);
        assert_eq!(
            shown[1..],
            [
                "    if (k == 0) return M_ON;",
                "    if (k == 1) return (enum mode)6;",
                "    return M_NEG;",
                "}",
            ],
            "{shown:?}"
        );
    }

    /// The labels of a `switch` on a variable that holds a parameter of an
    /// enum, or constants, are enumerators; not where the text computes with
    /// the variable, or gives it something else.
    #[test]
    fn case_labels_of_a_variable_that_holds_an_enum_are_its_enumerators() {
        let prototypes: &[(&str, &str)] = &[
            ("0x2000", "long pick(enum mode m, long k)"),
            ("0x2100", "enum mode next(long k)"),
        ];
        let texts = |given: &str, inner: &str| {
            [
                "uint64_t sub_2000(uint32_t rcx, uint32_t rdx) {",
                given,
                "    switch (v1) {",
                "    case 0:",
                "        v1 = 4;",
                "        break;",
                "    case 1: case 4:",
                "        switch (rdx) {",
                "        case 1:",
                "            return 3;",
                "        }",
                "        break;",
                "    case 5:",
                inner,
                "    }",
                "    return sub_2000(v1, 1);",
                "}",
            ]
            .map(str::to_owned)
        };
        let shown = |given: &str, inner: &str| {
            let texts = texts(given, inner);
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            folded_texts(Abi::WIN64, prototypes, &[], 0x2000, &[], &texts).join("\n")
        };
        let named = shown("    uint32_t v1 = rcx;", "        return 2;");
        for expected in [
            "    case M_OFF:\n        v1 = M_WAIT;\n",
            "    case M_ON: case M_WAIT:\n",
            // On another value.
            "        case 1:\n",
            // No enumerator.
            "    case (enum mode)5:\n        return 2;\n",
        ] {
            assert!(named.contains(expected), "{expected}\n{named}");
        }
        for (given, inner) in [
            ("    uint32_t v1 = rcx + 1;", "        return 2;"),
            ("    uint32_t v1 = rdx;", "        return 2;"),
            ("    uint32_t v1 = rcx;", "        return v1 * 2;"),
        ] {
            let kept = shown(given, inner);
            for expected in ["    case 0:\n", "    case 1: case 4:\n"] {
                assert!(kept.contains(expected), "{expected}\n{kept}");
            }
        }
    }

    /// Nothing but the readable view.
    struct Readable;
    impl flow::World for Readable {
        fn text(&self, _entry: u64) -> Option<flow::Text> {
            None
        }

        fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
            None
        }

        fn readable(&self) -> bool {
            true
        }
    }

    /// A parameter whose upper bytes the statement cuts off is the one the
    /// prototype declares, wherever the cut is: a variable declared with its
    /// first value or above, a condition in front, a `return`. One that
    /// another statement uses whole keeps its register.
    #[test]
    fn an_int_whose_upper_half_is_cut_off_is_declared_as_one() {
        let shown_in = |body: &[&str], world: Option<&dyn flow::World>| {
            let mut texts = vec!["uint64_t sub_2000(uint64_t rcx, uint64_t rdx) {"];
            texts.extend(body);
            texts.push("}");
            flagged_texts(
                Abi::WIN64,
                &[("0x2000", "int f(int *p, int n)")],
                &[],
                0x2000,
                &[],
                &texts,
                world,
            )
        };
        let shown = |body: &[&str]| shown_in(body, Some(&Readable));
        // Nothing keeps the sums unsigned in the other view.
        let sum = ["    int32_t v1 = *(int32_t*)rcx + rdx;", "    return v1;"];
        assert!(shown_in(&sum, None)[0].contains("uint64_t n"));
        for body in [
            &["    int32_t v1 = *(int32_t*)rcx + rdx;", "    return v1;"][..],
            &["    int32_t v1;", "    v1 = rdx;", "    return v1;"],
            &["    *(uint32_t*)rcx = rdx - 1;", "    return 0;"],
            // What is shifted stands beside the parameter.
            &[
                "    uint32_t v1 = ((*(uint32_t*)rcx >> 31) & 1) + rdx;",
                "    return v1;",
            ],
            &["    if ((uint32_t)rdx == 0) return rdx;", "    return 0;"],
            &[
                "    int32_t v1 = 0;",
                "    if (*(int32_t*)rcx < 9) v1 = rdx;",
                "    return v1;",
            ],
        ] {
            let shown = shown(body);
            assert_eq!(shown[0], "int f(int *p, int n) {", "{shown:#?}");
            assert!(!shown.join("\n").contains("rdx"), "{shown:#?}");
        }
        for body in [
            &["    uint64_t v1 = rdx;", "    return v1;"][..],
            &["    uint64_t v1;", "    v1 = rdx + 1;", "    return v1;"],
            // The value decides, not the place.
            &["    int32_t v1 = rdx / 3;", "    return v1;"],
            &["    int32_t v1 = rdx < 3;", "    return v1;"],
            &["    int32_t v1 = (rdx + 1) >> 3;", "    return v1;"],
            &[
                "    int32_t v1 = ((rdx + (*(int32_t*)rcx)) / 3) + 1;",
                "    return v1;",
            ],
            &["    if (rdx == 0) return 1;", "    return 0;"],
            &["    if (rdx < 9) *(uint32_t*)rcx = 1;", "    return 0;"],
        ] {
            let shown = shown(body);
            assert_ne!(shown[0], "int f(int *p, int n) {", "{shown:#?}");
        }
    }

    /// `(unsigned)k * (unsigned)k * (unsigned)s->idx` of a `long long`:
    /// `k * k` would be a signed product of 64 bits, which the source never
    /// computes. However the type is spelled, behind a condition as before it.
    #[test]
    fn the_low_half_of_a_wide_parameter_is_multiplied_as_one() {
        for ty in ["long long", "long", "int64_t", "wide"] {
            let prototype = format!("unsigned long own(struct rec *s, {ty} k)");
            for before in ["", "if ((rsi & 7) != 0) "] {
                let store = format!(
                    "    {before}*(uint32_t*)(rdi + 0x2c) = \
                     rsi * rsi * *(uint32_t*)(rdi + 0x2c);"
                );
                let texts = [
                    "uint64_t sub_1000(uint64_t rdi, uint32_t rsi) {",
                    &store,
                    "    return 0;",
                    "}",
                ];
                let lines: Vec<SourceLine> = (texts.iter())
                    .map(|text| crate::types::flow::tests::stored(text, None))
                    .collect();
                let applied = rec_applied_in(&[("0x1000", &prototype)], &lines, Some(&Readable));
                let shown = edited(&texts, &applied).join("\n");
                assert!(
                    shown.contains("s->idx = (uint32_t)k * (uint32_t)k * s->idx;"),
                    "{ty}: {shown}"
                );
            }
        }
    }

    /// A narrow integer parameter read beyond the bytes the convention
    /// defines (System V: 32 bits, Microsoft x64: its own) stays the
    /// register; read within them, or narrowed first, it is the parameter.
    /// A `bool` result is the byte the code leaves in AL.
    #[test]
    fn narrow_parameters_read_whole_stay_registers() {
        typed_texts(
            Abi::SYSV_X86_64,
            &[
                ("0x2000", "long wide(signed char c)"),
                ("0x3000", "long low(signed char c, long k)"),
                ("0x3100", "long low2(signed char c)"),
                ("0x3200", "long pass(signed char c)"),
                ("0x3300", "long mix(unsigned char a, short b)"),
                ("0x3400", "int lea(int a, unsigned b)"),
                ("0x4000", "_Bool flag(int v, long k)"),
            ],
            &[
                (
                    0x2000,
                    &[
                        "uint64_t sub_2000(uint64_t rdi) {",
                        "    return rdi + (uint64_t)(int8_t)rdi;",
                        "}",
                    ],
                    &["    return c + (uint64_t)(int8_t)c;", "}"],
                ),
                // The byte moves out of an `int`: C needs the 64 bits.
                (
                    0x3300,
                    &[
                        "uint64_t sub_3300(uint64_t rdi, uint64_t rsi) {",
                        "    return (rdi << 0x20) ^ (rsi << 0x30);",
                        "}",
                    ],
                    &[
                        "    return ((uint64_t)a << 0x20) ^ ((uint64_t)b << 0x30);",
                        "}",
                    ],
                ),
                // Four bytes of a sum of whole registers are the sum's.
                (
                    0x3400,
                    &[
                        "uint64_t sub_3400(uint64_t rdi, uint64_t rsi) {",
                        "    uint32_t v1 = rdi + rsi * 2;",
                        "    return v1;",
                        "}",
                    ],
                    &["    uint32_t v1 = a + b * 2;", "    return v1;", "}"],
                ),
                (
                    0x3000,
                    &[
                        "uint64_t sub_3000(uint32_t rdi, uint64_t rsi) {",
                        "    return (uint64_t)(int32_t)rdi + rsi;",
                        "}",
                    ],
                    &["    return (uint64_t)(int32_t)c + k;", "}"],
                ),
                (
                    0x3100,
                    &[
                        "uint64_t sub_3100(uint32_t rdi) {",
                        "// assumes: saves of rbx not shown",
                        "    return (uint64_t)(int32_t)rdi;",
                        "}",
                    ],
                    &[
                        "// assumes: saves of rbx not shown; callers extend integer arguments \
                         narrower than 32 bits to 32 bits",
                        "    return (uint64_t)(int32_t)c;",
                        "}",
                    ],
                ),
                (
                    0x3200,
                    &[
                        "uint64_t sub_3200(uint64_t rdi) {",
                        "// assumes: saves of rbx not shown",
                        "    return sub_5000(rdi) + 1;",
                        "}",
                    ],
                    &[
                        "// assumes: saves of rbx not shown; callers extend integer arguments \
                         narrower than 32 bits to 32 bits",
                        "    return sub_5000(c) + 1;",
                        "}",
                    ],
                ),
                (
                    0x4000,
                    &[
                        "uint64_t sub_4000(uint32_t rdi, uint64_t rsi) {",
                        "    return rsi & 0xffffffffffffff00 | (uint64_t)((int32_t)rdi > 0);",
                        "}",
                    ],
                    &[
                        "    return (uint8_t)((uint64_t)k & 0xffffffffffffff00 | (uint64_t)((int32_t)v > 0));",
                        "}",
                    ],
                ),
            ],
        );
        typed_texts(
            Abi::WIN64,
            &[
                ("0x2000", "long wide(_Bool b)"),
                ("0x2100", "long callee(_Bool b, long k)"),
                ("0x2200", "long hand(_Bool b)"),
                ("0x2300", "long q_b(_Bool b)"),
                ("0x2400", "long by_name(_Bool b)"),
                ("0x2500", "long two(_Bool a, _Bool b)"),
            ],
            &[
                (
                    0x2000,
                    &[
                        "uint64_t sub_2000(uint32_t rcx) {",
                        "    return (uint64_t)rcx + 1;",
                        "}",
                    ],
                    &["    return (uint64_t)b + 1;", "}"],
                ),
                (
                    0x2200,
                    &[
                        "uint64_t sub_2200(uint64_t rcx) {",
                        "    return sub_2100(rcx, 2) + sub_2100(rcx ^ 1, 3);",
                        "}",
                    ],
                    &[
                        "    return callee((uint8_t)b, 2) + callee((uint8_t)(b ^ 1), 3);",
                        "}",
                    ],
                ),
                // An inferred argument list longer than the prototype: by
                // position; the header, which keeps its own list, is no call.
                // (R8 is not passed on whole: the header keeps its count;
                // the extra argument loads, so it stays.)
                (
                    0x2500,
                    &[
                        "uint64_t sub_2500(uint64_t rcx, uint64_t rdx, uint64_t r8) {",
                        "    return sub_2100(rcx & 1, 2, *(uint64_t *)r8) + 1;",
                        "}",
                    ],
                    &[
                        "    return callee((uint8_t)(a & 1), 2, *(uint64_t *)r8) + 1;",
                        "}",
                    ],
                ),
            ],
        );
        // A pure extra argument after a narrowed one is dropped where the
        // callee's own text reads one register; the `)` closing the
        // narrowing cast stays.
        typed_texts_in(
            Abi::WIN64,
            &[("0x2300", "long q_b(_Bool b)")],
            &[(
                0x2600,
                &[
                    "uint64_t sub_2600(uint64_t rcx, uint64_t rdx, uint64_t r8) {",
                    "    return sub_2300(rcx ^ 1, r8) + 1;",
                    "}",
                ],
                &["    return q_b((uint8_t)(rcx ^ 1)) + 1;", "}"],
            )],
            Some(&callee_headers(&[(
                0x2300,
                "uint64_t sub_2300(uint64_t rcx) {",
            )])),
        );
    }

    /// System V callers extend a narrow argument to 32 bits; a line that
    /// reads those 32 bits but cuts what lies above the parameter off
    /// again before it reaches anything (a conversion to the parameter's
    /// width, a small mask, a `return` the prototype narrows) computes the
    /// same whatever the caller left there, and the text does not rest on
    /// the extension. A line that uses the bits above does.
    #[test]
    fn a_narrow_parameter_whose_extension_is_cut_off_again_needs_no_clause() {
        const ASSUMES: &str = "// assumes: saves of rbx not shown";
        const EXTENDED: &str = "// assumes: saves of rbx not shown; callers extend integer \
                                arguments narrower than 32 bits to 32 bits";
        let case = |address: u64, body: &'static str| {
            let header: &'static str = Box::leak(
                format!("uint64_t sub_{address:x}(uint32_t rdi, uint64_t rsi) {{").into_boxed_str(),
            );
            let texts: &'static [&'static str] =
                Box::leak(vec![header, ASSUMES, body, "}"].into_boxed_slice());
            texts
        };
        let cases: Vec<(u64, &[&str], Vec<&str>)> = vec![
            // Converted back to its own width.
            (
                0x5000,
                case(0x5000, "    return sub_9000((uint8_t)(rdi ^ 1)) + 8;"),
                vec![ASSUMES],
            ),
            // Masked below 0x100.
            (
                0x5100,
                case(
                    0x5100,
                    "    return *(uint64_t*)(rsi + (uint64_t)(rdi & 0x3f) * 8);",
                ),
                vec![ASSUMES],
            ),
            // Returned as the prototype's `unsigned char`.
            (
                0x5200,
                case(0x5200, "    return rdi * rdi + 3;"),
                vec![ASSUMES],
            ),
            // Handed whole to a call as well.
            (
                0x5300,
                case(0x5300, "    return sub_9000((uint8_t)(rdi ^ 1), rdi) + 8;"),
                vec![EXTENDED],
            ),
            // A mask that keeps a bit above the parameter.
            (
                0x5400,
                case(0x5400, "    return (uint64_t)(rdi & 0x1ff);"),
                vec![EXTENDED],
            ),
            // A right shift moves a bit above the parameter into it.
            (
                0x5500,
                case(0x5500, "    return (uint64_t)(uint8_t)(rdi >> 1);"),
                vec![EXTENDED],
            ),
            // A compare reads all 32 bits.
            (
                0x5600,
                case(0x5600, "    return (uint64_t)(uint8_t)(rdi == 1);"),
                vec![EXTENDED],
            ),
            // The narrowing conversion is of the call's result, not of the
            // argument.
            (
                0x5700,
                case(0x5700, "    return (uint8_t)(sub_9000(rdi));"),
                vec![EXTENDED],
            ),
            // A subscript, member access or call after the group applies to
            // the whole sum before the cast: it is used as an address.
            (
                0x5800,
                case(0x5800, "    return (uint8_t)(rsi + rdi)[2];"),
                vec![EXTENDED],
            ),
            (
                0x5900,
                case(0x5900, "    return (uint8_t)(rsi + rdi)->field_8;"),
                vec![EXTENDED],
            ),
            (
                0x5a00,
                case(0x5a00, "    return (uint8_t)(rsi + rdi).field_8;"),
                vec![EXTENDED],
            ),
            (
                0x5b00,
                case(0x5b00, "    return (uint8_t)(rsi + rdi)(1);"),
                vec![EXTENDED],
            ),
        ];
        let prototypes = [
            ("0x5000", "long c1(unsigned char c, long p)"),
            ("0x5100", "long c2(unsigned char c, const long *p)"),
            ("0x5200", "unsigned char c3(unsigned char c, long p)"),
            ("0x5300", "long c4(unsigned char c, long p)"),
            ("0x5400", "long c5(unsigned char c, long p)"),
            ("0x5500", "long c6(unsigned char c, long p)"),
            ("0x5600", "long c7(unsigned char c, long p)"),
            ("0x5700", "long c8(unsigned char c, long p)"),
            ("0x5800", "long c9(unsigned char c, long p)"),
            ("0x5900", "long c10(unsigned char c, long p)"),
            ("0x5a00", "long c11(unsigned char c, long p)"),
            ("0x5b00", "long c12(unsigned char c, long p)"),
        ];
        for (address, texts, expected) in cases {
            let applied = applied_lines(Abi::SYSV_X86_64, &prototypes, address, texts);
            let assumes: Vec<&str> = applied
                .iter()
                .filter(|line| line.starts_with("// assumes: "))
                .map(String::as_str)
                .collect();
            assert_eq!(assumes, expected, "{texts:?} -> {applied:?}");
        }
    }

    /// The lines of `texts`, a stored text of the function at `address`,
    /// with the prototypes given applied.
    fn applied_lines(
        abi: Abi,
        prototypes: &[(&str, &str)],
        address: u64,
        texts: &[&str],
    ) -> Vec<String> {
        let mut set = set();
        for (entry_key, prototype) in prototypes {
            let (name, sig) = c::parse_prototype(
                prototype,
                &abi,
                &crate::types::store::SetResolver::new(&set),
            )
            .unwrap();
            set.insert_for_tests(
                store::SIGNATURE,
                entry_key,
                entry(store::signature_to_json(Some(&name), &sig, store::DECLARED)),
            );
        }
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        let applied = apply(
            &set,
            &"a".repeat(64),
            address,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            None,
            None,
        )
        .unwrap();
        edited(texts, &applied)
    }

    /// A bool argument through a PLT stub or GOT slot takes the prototype
    /// of the image's own definition the slot binds, and only that: a
    /// function of the same name the slot does not bind (a local one, or
    /// one of another module) gives none. Arguments meet their parameters
    /// by the convention's places, past a float.
    #[test]
    fn bool_arguments_follow_the_bound_callee_and_the_convention() {
        let prototypes: &[(&str, &str)] = &[
            ("0x2300", "long q_b(_Bool b)"),
            ("0x2400", "long via(_Bool b)"),
            ("0x2600", "long q_fb(float f, _Bool b)"),
            ("0x2700", "long fb(_Bool b, float f)"),
        ];
        let via: &[&str] = &[
            "uint64_t sub_2400(uint64_t rcx) {",
            "    return q_b(rcx) + 7;",
            "}",
        ];
        let bound = Bound(HashMap::from([(0xf000, 0x2300)]));
        typed_texts_in(
            Abi::WIN64,
            prototypes,
            &[(0x2400, via, &["    return q_b(b) + 7;", "}"])],
            Some(&bound),
        );
        typed_texts_in(
            Abi::WIN64,
            prototypes,
            &[(0x2400, via, &["    return q_b(b) + 7;", "}"])],
            Some(&Bound(HashMap::new())),
        );
        typed_texts(
            Abi::WIN64,
            prototypes,
            &[(
                0x2700,
                &[
                    "uint64_t sub_2700(uint64_t rcx) {",
                    "    return sub_2600(/*xmm0*/ xmm1, rcx) + 1;",
                    "}",
                ],
                &["    return q_fb(/*xmm0*/ f, b) + 1;", "}"],
            )],
        );
        typed_texts(
            Abi::SYSV_X86_64,
            prototypes,
            &[(
                0x2700,
                &[
                    "uint64_t sub_2700(uint64_t rdi) {",
                    "    return sub_2600(rdi, /*xmm0*/ xmm0) + 1;",
                    "}",
                ],
                &["    return q_fb(b, /*xmm0*/ f) + 1;", "}"],
            )],
        );
    }

    /// A function whose prototype returns a `float` or `double` returns
    /// the value: the one whose bits the stored text returns, the value of
    /// the bits an integer variable holds, or the parameter the register
    /// holds. A returned call is left as it is.
    #[test]
    fn a_typed_float_result_is_returned_as_its_value() {
        typed_texts(
            Abi::SYSV_X86_64,
            &[
                ("0x2000", "double one(double d)"),
                ("0x3000", "double sel(double a, double b, long k)"),
                ("0x4000", "float same(float f)"),
                ("0x5000", "double pass(double d)"),
                ("0x5100", "double pick(double a, double b)"),
            ],
            &[
                (
                    0x2000,
                    &[
                        "uint64_t sub_2000(double xmm0) {",
                        "    return /*double*/ __double_bits(xmm0 + 0.5 /* 0x3000 */);",
                        "}",
                    ],
                    &["    return d + 0.5 /* 0x3000 */;", "}"],
                ),
                (
                    0x3000,
                    &[
                        "uint64_t sub_3000(uint8_t rdi, uint128_t xmm0, uint128_t xmm1) {",
                        "    uint128_t v1;",
                        "    v1 = *(uint128_t*)0x5000;",
                        "    return /*?*/ /*xmm0*/ v1;",
                        "}",
                    ],
                    &[
                        "    uint128_t v1;",
                        "    v1 = *(uint128_t*)0x5000;",
                        "    return /*?*/ __double_from_bits(v1);",
                        "}",
                    ],
                ),
                (
                    0x4000,
                    &[
                        "uint64_t sub_4000(uint128_t xmm0) {",
                        "    return /*float*/ xmm0;",
                        "}",
                    ],
                    &["    return f;", "}"],
                ),
                (
                    0x5000,
                    &[
                        "uint64_t sub_5000(double xmm0) {",
                        "    return /*?*/ sub_2000(xmm0);",
                        "}",
                    ],
                    &["    return /*?*/ one(d);", "}"],
                ),
                (
                    0x5100,
                    &[
                        "uint64_t sub_5100(uint128_t xmm0, uint128_t xmm1) {",
                        "    uint128_t v1;",
                        "    v1 = *(uint128_t*)0x5000;",
                        "    return /*?*/ /*double*/ (uint64_t)v1;",
                        "}",
                    ],
                    &[
                        "    uint128_t v1;",
                        "    v1 = *(uint128_t*)0x5000;",
                        "    return /*?*/ __double_from_bits((uint64_t)v1);",
                        "}",
                    ],
                ),
            ],
        );
    }

    /// A `float` parameter the stored text declares as a vector register:
    /// its low lane read as a scalar is the parameter, the register read
    /// whole stays the register (its other lanes are the caller's);
    /// parameters passed on
    /// the stack are named, and floats after an integer that went to the
    /// stack still take the next XMM registers (System V), or their
    /// position's slot (Microsoft x64).
    #[test]
    fn vector_and_stack_parameters_are_named() {
        typed_texts(
            Abi::SYSV_X86_64,
            &[
                ("0x6000", "long both(float f)"),
                ("0x6100", "long upper(double d, float f)"),
                ("0x6200", "long lane(float f)"),
                (
                    "0x7000",
                    "long mix7(long a, long b, long c, long d, long e, long f, double x, long g, \
                     double y)",
                ),
            ],
            &[
                (
                    0x6000,
                    &[
                        "uint64_t sub_6000(__m128 xmm0) {",
                        "    return (uint64_t)((uint32_t)_mm_movemask_ps(xmm0) & 1) + \
                         (uint64_t)(int64_t)_mm_cvtss_f32(xmm0);",
                        "}",
                    ],
                    &[
                        "    return (uint64_t)((uint32_t)_mm_movemask_ps(f) & 1) + \
                         (uint64_t)(int64_t)_mm_cvtss_f32(f);",
                        "}",
                    ],
                ),
                (
                    0x6100,
                    &[
                        "uint64_t sub_6100(uint128_t xmm0, uint128_t xmm1) {",
                        "    uint64_t v1 = xmm0 >> 0x40;",
                        "    return v1 + (uint32_t)xmm1 + xmm1;",
                        "}",
                    ],
                    &[
                        "    uint64_t v1 = d >> 0x40;",
                        "    return v1 + (uint32_t)f + f;",
                        "}",
                    ],
                ),
                (
                    0x6200,
                    &[
                        "uint64_t sub_6200(uint128_t xmm0) {",
                        "    return (uint32_t)xmm0;",
                        "}",
                    ],
                    &["    return __float_bits(f);", "}"],
                ),
                (
                    0x7000,
                    &[
                        "uint64_t sub_7000(uint64_t rdi, uint64_t rsi, uint64_t rdx, uint64_t rcx, \
                         uint64_t r8, uint64_t r9, uint64_t stack_8, double xmm0, double xmm1) {",
                        "    return (uint64_t)(int64_t)(xmm1 * 5.0) + stack_8 * 8;",
                        "}",
                    ],
                    &[
                        "    return (uint64_t)(int64_t)(y * 5.0) + (uint64_t)g * 8;",
                        "}",
                    ],
                ),
            ],
        );
        typed_texts(
            Abi::WIN64,
            &[(
                "0x8000",
                "long long mix(long long a, long long b, long long c, long long d, long long e, \
                 double x)",
            )],
            &[(
                0x8000,
                &[
                    "uint64_t sub_8000(uint64_t rcx, uint64_t rdx, uint64_t r8, uint64_t r9, \
                     uint64_t stack_28, uint64_t stack_30) {",
                    "    return stack_28 * 8 + (uint64_t)(int64_t)(*(double*)&stack_30 * 3.0);",
                    "}",
                ],
                &[
                    "    return (uint64_t)e * 8 + (uint64_t)(int64_t)(x * 3.0);",
                    "}",
                ],
            )],
        );
    }

    /// A pointer declared as one to a structure has a cast where it goes to a
    /// variable that also holds something else and stays an `uint32_t *`.
    #[test]
    fn a_copy_to_a_pointer_of_another_type_has_a_cast() {
        let texts = [
            "uint64_t sub_1000(uint32_t *rdi, uint64_t rsi) {",
            "    uint32_t *v4;",
            "    rdi[1] = 2;",
            "    if (rsi != 0) {",
            "        v4 = (uint32_t *)(uint64_t)0x5000;",
            "    } else {",
            "        v4 = rdi;",
            "    }",
            "    return v4[1];",
            "}",
        ];
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        let applied = apply(
            &set(),
            &"a".repeat(64),
            0x1000,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            None,
            None,
        )
        .unwrap();
        let shown = |line: usize| references::shown(&lines[line], &applied.edits[line]).text;
        assert_eq!(shown(1), "    uint32_t *v4;");
        assert_eq!(shown(6), "        v4 = (uint32_t *)c;");
        assert_eq!(shown(4), texts[4]);
    }

    /// So has a member copied, and either copied to a pointer to an inferred
    /// structure.
    #[test]
    fn a_member_copied_to_a_pointer_of_another_type_has_a_cast() {
        for (kept, value, expected) in [
            ("struct s_1000_1 *", "rdi", "c"),
            ("struct s_1000_1 *", "*(uint64_t*)(rdi + 0x8)", "c->next"),
            ("uint32_t *", "*(uint64_t*)(rdi + 0x8)", "c->next"),
        ] {
            let texts = [
                "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {".to_owned(),
                format!("    {kept}v4;"),
                "    *(uint32_t*)(rdi + 4) = 2;".to_owned(),
                "    if (rsi != 0) {".to_owned(),
                format!("        v4 = ({kept})(uint64_t)0x5000;"),
                "    } else {".to_owned(),
                format!("        v4 = {value};"),
                "    }".to_owned(),
                "    return (uint64_t)v4;".to_owned(),
                "}".to_owned(),
            ];
            let lines: Vec<SourceLine> = texts
                .iter()
                .map(|text| crate::types::flow::tests::stored(text, None))
                .collect();
            let applied = apply(
                &set(),
                &"a".repeat(64),
                0x1000,
                &"b".repeat(64),
                &lines,
                &[],
                &lines,
                None,
                None,
            )
            .unwrap();
            let shown = |line: usize| references::shown(&lines[line], &applied.edits[line]).text;
            assert_eq!(shown(1), texts[1]);
            assert_eq!(shown(6), format!("        v4 = ({kept}){expected};"));
        }
    }

    /// `neg; sbb` leaves `p > 0` of a number without a sign, which C++ has
    /// not for a pointer. `!=` binds looser: nothing may stand beside it.
    #[test]
    fn an_address_above_null_is_not_null() {
        for (given, expected) in [
            ("    return (0 - (uint64_t)(rdi > 0)) & rsi;", "(s != 0)"),
            ("    if (rsi != 0 && rdi > 0) sub_9000(rsi);", "&& s != 0)"),
            ("    if ((rdi > 0 == rsi) != 0) sub_9000(rsi);", "s > 0 == "),
            ("    if (rsi > 0) sub_9000(rsi);", "(k > 0)"),
        ] {
            let texts = [
                "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
                given,
                "    return *(uint64_t*)(rdi + 8);",
                "}",
            ];
            let prototypes = [(
                "0x1000",
                "unsigned long run(struct shown *s, unsigned long k)",
            )];
            let text = rec_texts(&prototypes, &texts).0.join("\n");
            assert!(text.contains(expected), "{expected}: {text}");
        }
        // Of a number with a sign it is another question.
        for (header, given) in [
            ("int64_t rdi", "    if (rdi > 0) sub_9000(rsi);"),
            ("uint64_t rdi", "    if ((int64_t)rdi > 0) sub_9000(rsi);"),
        ] {
            let texts = [
                &format!("uint64_t sub_1000({header}, uint64_t rsi) {{"),
                given,
                "    return *(uint64_t*)(rdi + 8);",
                "}",
            ];
            let prototypes = [(
                "0x1000",
                "unsigned long run(struct shown *s, unsigned long k)",
            )];
            let text = rec_texts(&prototypes, &texts).0.join("\n");
            assert!(!text.contains("!= 0"), "{text}");
        }
    }

    /// Both arms are the pointer the function returns, with one conversion
    /// each.
    #[test]
    fn a_number_beside_an_address_is_the_pointer_returned() {
        for (given, expected) in [
            (
                "    return rsi != 0 ? rsi : (uint64_t)&g_5000;",
                "return k != 0 ? (struct one *)k : (struct one *)&g_5000;",
            ),
            (
                "    return rsi == 0 ? 0 : rsi;",
                "return k == 0 ? 0 : (struct one *)k;",
            ),
            (
                "    return rdi == 0 ? 0 : rdi + 8;",
                "return s == 0 ? 0 : (struct one *)((uint64_t)s + 8);",
            ),
            (
                "    return rsi != 0 ? rsi : rsp - 0x38;",
                "return k != 0 ? (struct one *)k : (struct one *)(rsp - 0x38);",
            ),
            (
                "    return rsi != 0 ? *(uint64_t*)(rsi + 0x30) : rsp - 0x38;",
                "(struct one *)*(uint64_t*)(k + 0x30) : (struct one *)(rsp - 0x38);",
            ),
            (
                "    return rsi != 0 ? sub_9000(rsi) : rsp - 0x38;",
                "return k != 0 ? sub_9000(k) : rsp - 0x38;",
            ),
        ] {
            let texts = [
                "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
                given,
                "}",
            ];
            let prototypes = [(
                "0x1000",
                "struct one *run(struct shown *s, unsigned long k)",
            )];
            let text = rec_texts(&prototypes, &texts).0.join("\n");
            assert!(text.contains(expected), "{expected}: {text}");
        }
    }

    /// Accesses through a variable the text declares as a typed pointer
    /// step by its element, in each form the printer writes; a member read
    /// as another kind of value, and a declaration, are left alone; a type
    /// travels to a copy.
    #[test]
    fn typed_pointer_forms_are_members() {
        let set = set();
        let texts = [
            "uint64_t sub_1000(uint32_t *rdi, uint64_t rsi) {",
            "    rdi[1] = 2;",
            "    *rdi = 3;",
            "    v1 = *(uint64_t*)(rdi + 2);",
            "    v2 = *(float*)(rdi + 1);",
            "    uint32_t *v3 = rdi;",
            "    *v3 = 5;",
            "    v3[2] = 6;",
            "}",
        ];
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        let applied = apply(
            &set,
            &"a".repeat(64),
            0x1000,
            &"b".repeat(64),
            &lines,
            &[],
            &lines,
            None,
            None,
        )
        .unwrap();
        let shown: Vec<String> = texts
            .iter()
            .zip(&applied.edits)
            .map(|(text, edits)| {
                let mut out = String::new();
                let mut last = 0;
                for edit in edits {
                    out.push_str(&text[last..edit.start]);
                    out.push_str(&edit.text);
                    last = edit.end;
                }
                out.push_str(&text[last..]);
                out
            })
            .collect();
        assert_eq!(
            shown[1..],
            [
                "    c->state = 2;",
                "    c->fd = 3;",
                "    v1 = c->next;",
                "    v2 = *(float*)&c->state;",
                "    struct conn *v3 = c;",
                "    v3->fd = 5;",
                // The low half of `next`: no member has these four bytes.
                "    ((uint32_t *)v3)[2] = 6;",
                "}",
            ]
        );
        // `v1` holds `c->next`, `v3` a copy of `c`.
        let variables = applied.summary["propagated"]["variables"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["variable"].as_str().unwrap(),
                    row["type"].as_str().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            variables,
            [("v1", "struct conn *"), ("v3", "struct conn *")]
        );
    }

    /// Other functions' texts, which can be stored between two answers.
    struct Texts(std::sync::Mutex<std::collections::HashMap<u64, Arc<flow::Body>>>);

    impl flow::World for Texts {
        fn text(&self, entry: u64) -> Option<flow::Text> {
            let body = self.0.lock().unwrap().get(&entry)?.clone();
            Some(flow::Text {
                artifact: format!("{entry:x}"),
                body,
            })
        }

        fn callers(&self, _: u64) -> Option<Vec<(u64, u64)>> {
            None
        }

        fn parameters_read(
            &self,
            entry: u64,
            _abi: &str,
            _extra: std::ops::Range<usize>,
            _all: bool,
        ) -> Option<flow::ParametersRead> {
            let text = self.text(entry)?;
            text.body.declared.then_some(flow::ParametersRead {
                count: text.body.params.len(),
                registers: (1 << text.body.params.len().min(31)) - 1,
                whole: true,
            })
        }
    }

    /// A type that travels through another function's text is carried
    /// once a finished sweep has that text, although an answer before it
    /// had kept what it solved.
    #[test]
    fn a_kept_flow_is_solved_again_once_a_text_it_missed_is_stored() {
        let set = set();
        let stored = crate::types::flow::tests::stored;
        let lines = vec![
            stored("uint64_t sub_2000(uint64_t rdi) {", None),
            stored("    return sub_3000(rdi);", Some(0x2010)),
            stored("}", None),
        ];
        let callee = flow::Body::read(
            &[
                stored("uint64_t sub_3000(uint64_t rdi) {", None),
                stored("    return sub_1000(rdi, 0);", Some(0x3010)),
                stored("}", None),
            ],
            0x3000,
            8,
        );
        let texts = Texts(Default::default());
        let carried = |texts: &Texts| -> Vec<(String, String)> {
            let applied = apply(
                &set,
                &"a".repeat(64),
                0x2000,
                &"b".repeat(64),
                &lines,
                &[],
                &lines,
                Some(texts),
                None,
            )
            .unwrap();
            applied.summary["propagated"]["variables"]
                .as_array()
                .map(|rows| {
                    rows.iter()
                        .map(|row| {
                            (
                                row["variable"].as_str().unwrap().to_owned(),
                                row["type"].as_str().unwrap().to_owned(),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        assert_eq!(carried(&texts), []);
        texts.0.lock().unwrap().insert(0x3000, Arc::new(callee));
        assert_eq!(
            carried(&texts),
            [("rdi".to_owned(), "struct conn *".to_owned())]
        );
    }

    #[test]
    fn the_header_shows_the_prototype() {
        let set = set();
        let header = "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {";
        assert_eq!(shown(&set, header), "long handle(struct conn *c, int n) {");
        // A parameter the code never reads is declared all the same.
        let other = "uint64_t sub_1000(uint64_t rdi) {";
        assert_eq!(shown(&set, other), "long handle(struct conn *c, int n) {");
    }

    #[test]
    fn hostile_lines_do_not_panic() {
        let set = set();
        for text in [
            "*(",
            "*(uint32_t*)",
            "*(uint32_t*)(",
            "*(uint32_t*)(rdi +",
            "*(uint32_t*)(rdi + 0x)",
            "*(uint32_t*)(rdi - 0xffffffffffffffff)",
            "*(uint32_t*)0xffffffffffffffff",
            "*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)*(uint32_t*)rdi",
        ] {
            let _ = shown(&set, text);
        }
    }

    /// `texts`, the stored text of the function at 0x1000, under the C
    /// `prototypes` over `struct rec` (`cur` 0x0, `end` 0x8, `up` 0x10,
    /// `ul` 0x18, `d` 0x20, `f` 0x28, `idx` 0x2c, `flag` 0x30, `more` 0x31,
    /// `tail` 0x38), and why they are not proven.
    fn rec_texts(
        prototypes: &[(&str, &str)],
        texts: &[&str],
    ) -> (Vec<String>, Option<&'static str>) {
        let applied = rec_applied(prototypes, texts);
        // `edited` leaves the header out.
        (edited(texts, &applied), applied.unproven)
    }

    /// [`rec_texts`], with the edits of the header.
    fn rec_applied(prototypes: &[(&str, &str)], texts: &[&str]) -> Applied {
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        rec_applied_to(prototypes, &lines)
    }

    /// [`rec_applied`] of stored lines.
    fn rec_applied_to(prototypes: &[(&str, &str)], lines: &[SourceLine]) -> Applied {
        rec_applied_in(prototypes, lines, None)
    }

    fn rec_applied_in(
        prototypes: &[(&str, &str)],
        lines: &[SourceLine],
        world: Option<&dyn flow::World>,
    ) -> Applied {
        rec_applied_with(prototypes, lines, world, &Value::Null)
    }

    /// [`rec_applied_in`] where a PDB has the locals `registers` of the
    /// function.
    fn rec_applied_with(
        prototypes: &[(&str, &str)],
        lines: &[SourceLine],
        world: Option<&dyn flow::World>,
        registers: &Value,
    ) -> Applied {
        let abi = Abi::SYSV_X86_64;
        let parsed = c::parse(
            "struct rec { char *cur; char *end; unsigned char *up; unsigned long ul; double d; \
             float f; int idx; _Bool flag; _Bool more; unsigned long tail; }; \
             struct both { double a; double b; }; struct one { long a; }; \
             union twin { _Bool b; unsigned char c; }; \
             struct has { int k; union twin u; _Bool plain; }; \
             struct part { _Bool on; unsigned char rest[3]; }; \
             struct val { unsigned char *to; long n; }; typedef long long wide; \
             struct shown { struct one *__vftable; struct one *first; unsigned int *words; };",
            &abi,
            &c::NoTypes,
            ParseOptions::default(),
        )
        .unwrap();
        let mut set = AnnotationSet::default();
        for def in &parsed.types {
            let value = store::def_to_json(def, store::DECLARED, &abi, &c::NoTypes, None);
            set.insert_for_tests(store::def_kind_name(def.kind), &def.name, entry(value));
        }
        for (address, prototype) in prototypes {
            // `struct rec &s`, which is no C: a pointer marked as a reference.
            let pointers = prototype.replace('&', "*");
            let (name, mut sig) =
                c::parse_prototype(&pointers, &abi, &store::SetResolver::new(&set)).unwrap();
            for (parameter, spelled) in sig.params.iter_mut().zip(prototype.split(',')) {
                if let Ty::Pointer { reference, .. } = &mut parameter.1 {
                    *reference = spelled.contains('&');
                }
            }
            let mut value = store::signature_to_json(Some(&name), &sig, store::DECLARED);
            if *address == "0x1000" && !registers.is_null() {
                value["registers"] = registers.clone();
            }
            set.insert_for_tests(store::SIGNATURE, address, entry(value));
        }
        let pointer = store::ty_to_json(
            &c::parse_type("struct rec *", &abi, &store::SetResolver::new(&set)).unwrap(),
        );
        for (variable, value) in [
            (
                "rsp-0x10",
                json!({"source": "debug_info", "name": "kept", "type": pointer}),
            ),
            ("local_10", json!({"source": "inferred", "type": pointer})),
        ] {
            set.insert_for_tests(store::VARIABLE, &format!("0x1000/{variable}"), entry(value));
        }
        for (address, name, ty) in [
            ("0x5000", "count", "int"),
            ("0x5010", "kept_rec", "struct rec"),
            ("0x5200", "gain", "float"),
        ] {
            let ty = c::parse_type(ty, &abi, &store::SetResolver::new(&set)).unwrap();
            set.insert_for_tests(
                store::GLOBAL,
                address,
                entry(json!({"source": "declared", "name": name, "type": store::ty_to_json(&ty)})),
            );
        }
        set.insert_for_tests(
            store::CONFIG,
            store::CONFIG_KEY,
            entry(store::config_value(&abi, Platform::Posix, "elf", "x86_64")),
        );
        apply(
            &set,
            &"a".repeat(64),
            0x1000,
            &"b".repeat(64),
            lines,
            &[],
            lines,
            world,
            None,
        )
        .unwrap()
    }

    /// What the debug information has of the value of each line.
    struct Locals(Vec<(usize, flow::LocalsHeld)>);

    impl flow::World for Locals {
        fn text(&self, _entry: u64) -> Option<flow::Text> {
            None
        }

        fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
            None
        }

        fn held(&self, _entry: u64, line: usize) -> flow::LocalsHeld {
            (self.0.iter())
                .find(|(at, _)| *at == line)
                .map_or(flow::LocalsHeld::Unknown, |(_, held)| held.clone())
        }
    }

    /// A value the debug information has a local for is of that local's type
    /// or of none, whatever the one call that takes it says.
    #[test]
    fn what_only_a_deciding_call_takes_is_not_a_local_of_another_type() {
        use flow::LocalsHeld;
        let shown = |held: LocalsHeld| {
            let texts = [
                "uint64_t sub_1000(uint64_t rdi) {",
                "    uint64_t v1 = sub_900(1);",
                "    if ((uint32_t)sub_2300(v1) == 0) return 1;",
                "    return 0;",
                "}",
            ];
            let lines = texts.map(|text| crate::types::flow::tests::stored(text, None));
            let prototypes = [
                ("0x1000", "unsigned long run(unsigned long k)"),
                ("0x2300", "unsigned int check(struct one *s)"),
            ];
            let world = Locals(vec![(1, held)]);
            let applied = rec_applied_with(&prototypes, &lines, Some(&world), &Value::Null);
            edited(&texts, &applied).join("\n")
        };
        let to = |name: &str| json!({"ptr": name, "size": 8});
        for held in [
            LocalsHeld::NoRecord,
            LocalsHeld::Types(vec![]),
            LocalsHeld::Types(vec![to("struct one")]),
        ] {
            let text = shown(held);
            assert!(text.contains("struct one *v1 = "), "{text}");
        }
        for held in [
            LocalsHeld::Unknown,
            LocalsHeld::Types(vec![to("struct both")]),
            // Of the size a `struct one` has.
            LocalsHeld::Types(vec![to("base 8 signed long")]),
            LocalsHeld::Types(vec![to("void")]),
            LocalsHeld::Types(vec![json!("base 8 unsigned unsigned long")]),
            // One whose type is not known, as in what an older zword stored.
            LocalsHeld::Types(vec![Value::Null]),
            LocalsHeld::Types(vec![to("struct one"), to("struct both")]),
        ] {
            let text = shown(held);
            assert!(text.contains("uint64_t v1 = "), "{text}");
        }
    }

    /// Each value of the variable is a local of that type; null is one of any.
    #[test]
    fn each_value_a_deciding_call_takes_is_a_local_of_its_type() {
        use flow::LocalsHeld;
        let shown = |second: LocalsHeld| {
            let texts = [
                "uint64_t sub_1000(uint64_t rdi) {",
                "    uint64_t v1;",
                "    v1 = 0;",
                "    if (rdi != 0) v1 = sub_900(2);",
                "    if ((uint32_t)sub_2300(v1) == 0) return 1;",
                "    return 0;",
                "}",
            ];
            let lines = texts.map(|text| crate::types::flow::tests::stored(text, None));
            let prototypes = [
                ("0x1000", "unsigned long run(unsigned long k)"),
                ("0x2300", "unsigned int check(struct one *s)"),
            ];
            let world = Locals(vec![(3, second)]);
            let applied = rec_applied_with(&prototypes, &lines, Some(&world), &Value::Null);
            edited(&texts, &applied).join("\n")
        };
        let one = json!({"ptr": "struct one", "size": 8});
        let text = shown(LocalsHeld::Types(vec![one]));
        assert!(text.contains("struct one *v1;"), "{text}");
        let text = shown(LocalsHeld::Types(vec![json!("base 8 signed long")]));
        assert!(text.contains("uint64_t v1;"), "{text}");
    }

    /// C has no difference of a number and a pointer: the call has its
    /// conversion before it also where its argument is shown by its name.
    #[test]
    fn a_pointer_a_call_returns_is_converted_beside_its_edited_argument() {
        let prototypes = [
            ("0x1000", "unsigned long run(struct rec *s)"),
            ("0x2300", "unsigned char *place(struct rec *s)"),
        ];
        let texts = [
            "uint64_t sub_1000(uint64_t rdi) {",
            "    return *(uint64_t*)(rdi + 0x18) - sub_2300(rdi);",
            "}",
        ];
        let text = rec_texts(&prototypes, &texts).0.join("\n");
        assert!(
            text.contains("return s->ul - (uint64_t)place(s);"),
            "{text}"
        );
    }

    /// C++ converts no pointer to another by itself: what a variable gets that
    /// goes on being declared as the text reads it has a cast. The address of a
    /// table has one where its object was kept in the frame alone.
    #[test]
    fn a_member_is_converted_to_the_pointer_a_variable_is_declared_as() {
        for (at, given, shown) in [
            (
                "rdi",
                "uint32_t *v2 = *(uint32_t **)(rdi + 8);",
                "(uint32_t *)s->first;",
            ),
            (
                "rdi",
                "uint32_t *v2 = *(uint32_t **)(rdi + 0x10);",
                " = s->words;",
            ),
            (
                "v1",
                "uint32_t *v2 = *(uint32_t **)(v1 + 8);",
                "(uint32_t *)v1->first;",
            ),
            (
                "rdi",
                "uint64_t *v2 = *(uint64_t **)rdi;",
                "uint64_t *v2 = s->__vftable;",
            ),
            (
                "v1",
                "uint64_t *v2 = *(uint64_t **)v1;",
                "uint64_t *v2 = (uint64_t *)v1->__vftable;",
            ),
        ] {
            let given = format!("    {given}");
            let texts = [
                "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
                "    *(uint64_t*)(rsp - 0x20) = rdi;",
                "    sub_9000(rsi);",
                "    uint64_t v1 = *(uint64_t*)(rsp - 0x20);",
                "    if (*(uint64_t*)(v1 + 8) == 0) return 0;",
                &given,
                "    sub_9000(v2 + 1);",
                "    return v2[3];",
                "}",
            ];
            let prototypes = [(
                "0x1000",
                "unsigned long run(struct shown *s, unsigned long k)",
            )];
            let text = rec_texts(&prototypes, &texts).0.join("\n");
            assert!(text.contains(shown), "{at} {shown}: {text}");
        }
    }

    #[test]
    fn a_parameter_given_a_value_of_another_type_is_shown_by_that_type() {
        // `one` holds its `a` where `shown` holds its table.
        for (body, shown, not) in [
            // Before the write it is the caller's.
            (
                &[
                    "    sub_9000(*(uint64_t*)(rdi + 8));",
                    "    rdi = *(uint64_t*)(rdi + 8);",
                    "    sub_9000(rsi);",
                    "    return *(uint64_t*)rdi;",
                ][..],
                &["sub_9000(s->first)", "return ((struct one *)s)->a;"][..],
                "s->__vftable",
            ),
            // A copy, and what is kept in the frame, have the type as well.
            (
                &[
                    "    rdi = *(uint64_t*)(rdi + 8);",
                    "    *(uint64_t*)(rsp - 0x20) = rdi;",
                    "    sub_9000(rsi);",
                    "    uint64_t v1 = *(uint64_t*)(rsp - 0x20);",
                    "    return *(uint64_t*)v1;",
                ],
                &["return v1->a;"],
                "__vftable",
            ),
            // Either of two types: none.
            (
                &[
                    "    if (rsi > 3) rdi = *(uint64_t*)(rdi + 8);",
                    "    sub_9000(rsi);",
                    "    return *(uint64_t*)rdi;",
                ],
                &[
                    "if (k > 3) s = (struct shown *)s->first;",
                    "return *(uint64_t*)((uint64_t)s);",
                ],
                "return s->__vftable",
            ),
            // The second turn of a loop reads what the first one wrote.
            (
                &[
                    "    do {",
                    "        sub_9000(*(uint64_t*)rdi);",
                    "        rdi = *(uint64_t*)(rdi + 8);",
                    "    } while (rdi != 0);",
                    "    return 0;",
                ],
                &["sub_9000(*(uint64_t*)((uint64_t)s));", "while ("],
                "s->__vftable",
            ),
            // What a call returns.
            (
                &[
                    "    rdi = sub_3100();",
                    "    sub_9000(rsi);",
                    "    return *(uint64_t*)rdi;",
                ],
                &[
                    "s = (struct shown *)first();",
                    "return ((struct one *)s)->a;",
                ],
                "s->__vftable",
            ),
            // A store through it does not change it.
            (
                &[
                    "    *(uint128_t*)rdi = 0;",
                    "    return *(uint64_t*)(rdi + 8);",
                ],
                &["return s->first;"],
                "(struct shown *)s",
            ),
            // One of the same type.
            (
                &[
                    "    rdi = sub_3000();",
                    "    sub_9000(rsi);",
                    "    return *(uint64_t*)(rdi + 8);",
                ],
                &["return s->first;"],
                "(struct shown *)s",
            ),
        ] {
            let mut texts = vec!["uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {"];
            texts.extend(body);
            texts.push("}");
            let prototypes = [
                (
                    "0x1000",
                    "unsigned long run(struct shown *s, unsigned long k)",
                ),
                ("0x3000", "struct shown *next()"),
                ("0x3100", "struct one *first()"),
            ];
            let text = rec_texts(&prototypes, &texts).0.join("\n");
            for shown in shown {
                assert!(text.contains(shown), "{shown}: {text}");
            }
            assert!(!text.contains(not), "{not}: {text}");
        }
    }

    #[test]
    fn a_variable_of_literals_is_a_pointer_to_text() {
        for (body, shown) in [
            // One of two.
            (
                &[
                    "    uint64_t v1;",
                    "    if (rsi > 3) {",
                    "        v1 = (uint64_t)\"low\";",
                    "    } else {",
                    "        v1 = (uint64_t)\"high\";",
                    "    }",
                    "    sub_9000(v1);",
                    "    return 0;",
                ][..],
                &["const char *v1;", "v1 = \"low\";", "v1 = \"high\";"][..],
            ),
            // Beside a `char *` of a structure.
            (
                &[
                    "    uint64_t v1 = *(uint64_t*)rdi;",
                    "    if (v1 == 0) v1 = (uint64_t)\"none\";",
                    "    sub_9000(v1);",
                    "    return 0;",
                ],
                &["const char *v1 = s->cur;", "v1 = \"none\";"],
            ),
            // Written through.
            (
                &[
                    "    uint64_t v1 = *(uint64_t*)rdi;",
                    "    if (v1 == 0) v1 = (uint64_t)\"none\";",
                    "    if (rsi == 3) *(uint8_t*)(v1 + 2) = 0;",
                    "    return 0;",
                ],
                &["uint64_t v1 = ", "v1 = (uint64_t)\"none\";"],
            ),
            // Returned by a function that returns a number.
            (
                &[
                    "    uint64_t v1 = (uint64_t)\"low\";",
                    "    if (rsi > 3) v1 = (uint64_t)\"high\";",
                    "    return v1;",
                ],
                &["uint64_t v1 = (uint64_t)\"low\";", "return v1;"],
            ),
            // Half of the address.
            (
                &[
                    "    uint64_t v1 = (uint64_t)\"low\";",
                    "    if (rsi > 3) v1 = (uint64_t)\"high\";",
                    "    sub_9000((uint32_t)v1);",
                    "    return 0;",
                ],
                &["uint64_t v1 = (uint64_t)\"low\";"],
            ),
            // A copy that goes on as a number.
            (
                &[
                    "    uint64_t v1 = (uint64_t)\"low\";",
                    "    if (rsi > 3) v1 = (uint64_t)\"high\";",
                    "    uint64_t v2 = v1;",
                    "    if (rsi > 5) v2 = rsi;",
                    "    sub_9000(v1, v2);",
                    "    return 0;",
                ],
                &["uint64_t v1 = (uint64_t)\"low\";", "uint64_t v2 = v1;"],
            ),
            // Given to a function a parameter points to, which takes a number.
            (
                &[
                    "    uint64_t v1 = (uint64_t)\"low\";",
                    "    if (rsi > 3) v1 = (uint64_t)\"high\";",
                    "    (*rdx)(v1, 2);",
                    "    return 0;",
                ],
                &["uint64_t v1 = (uint64_t)\"low\";", "fp(v1, 2)"],
            ),
            // Kept in a member that is a number.
            (
                &[
                    "    uint64_t v1 = (uint64_t)\"low\";",
                    "    if (rsi > 3) v1 = (uint64_t)\"high\";",
                    "    *(uint64_t*)(rdi + 0x18) = v1;",
                    "    return 0;",
                ],
                &["uint64_t v1 = (uint64_t)\"low\";", "s->ul = v1;"],
            ),
            // Beside a number.
            (
                &[
                    "    uint64_t v1 = *(uint64_t*)(rdi + 0x18);",
                    "    if (v1 == 0) v1 = (uint64_t)\"none\";",
                    "    sub_9000(v1);",
                    "    return 0;",
                ],
                &["uint64_t v1 = s->ul;", "v1 = (uint64_t)\"none\";"],
            ),
            // Beside bytes, which are no text.
            (
                &[
                    "    uint64_t v1 = *(uint64_t*)(rdi + 0x10);",
                    "    if (v1 == 0) v1 = (uint64_t)\"none\";",
                    "    sub_9000(v1);",
                    "    return 0;",
                ],
                &["uint64_t v1 = ", "v1 = (uint64_t)\"none\";"],
            ),
        ] {
            let mut texts = vec!["uint64_t sub_1000(uint64_t rdi, uint64_t rsi, uint64_t rdx) {"];
            texts.extend(body);
            texts.push("}");
            let prototypes = [(
                "0x1000",
                "unsigned long run(struct rec *s, unsigned long k, int (*fp)(unsigned long, int))",
            )];
            let text = rec_texts(&prototypes, &texts).0.join("\n");
            for shown in shown {
                assert!(text.contains(shown), "{shown}: {text}");
            }
        }
    }

    /// `return` of a function returning `ret`, over parameters `s` and `n`.
    fn returned_as(ret: &str, body: &[&str]) -> (Vec<String>, Option<&'static str>) {
        returned_from("uint64_t", ret, body)
    }

    /// `returned_as` of a text whose header returns `stored`.
    fn returned_from(
        stored: &str,
        ret: &str,
        body: &[&str],
    ) -> (Vec<String>, Option<&'static str>) {
        let header = format!("{stored} sub_1000(uint64_t rdi, uint64_t rsi) {{");
        let mut texts = vec![header.as_str()];
        texts.extend(body);
        texts.push("}");
        let own = format!("{ret} own(struct rec *s, struct rec *n)");
        let (mut shown, unproven) = rec_texts(
            &[
                ("0x1000", own.as_str()),
                ("0x2000", "double get(struct rec *s)"),
                ("0x2100", "struct rec *next(struct rec *s)"),
                ("0x2600", "struct both both(struct rec *s)"),
                ("0x2700", "void note(int x)"),
                ("0x2800", "int cnt(int x)"),
                ("0x2900", "struct one one(struct rec *s)"),
                ("0x2a00", "float getf(struct rec *s)"),
            ],
            &texts,
        );
        shown.pop();
        (shown, unproven)
    }

    /// A local declared `float` starts as the number, never as the integer
    /// of its bits converted: a member is read as one, and what the text
    /// reads as an integer (a global) leaves the local an integer.
    #[test]
    fn a_float_local_is_never_given_the_number_of_its_bits() {
        let (shown, _) = returned_as(
            "float",
            &[
                "    uint32_t v1 = *(uint32_t*)(rdi + 0x28);",
                "    *(uint32_t*)(rdi + 0x2c) = 0;",
                "    return /*float*/ __float_bits(__float_from_bits(v1) / 2.0f);",
            ],
        );
        assert_eq!(shown[0], "    float v1 = s->f;");
        assert_eq!(shown[2], "    return v1 / 2.0f;");
        let (shown, _) = returned_as(
            "float",
            &[
                "    uint32_t v1 = *(uint32_t*)&g_5200 /* 0x5200 */;",
                "    *(uint32_t*)(rdi + 0x28) = v1;",
                "    return /*float*/ __float_bits(__float_from_bits(v1) / 2.0f);",
            ],
        );
        assert!(shown[0].starts_with("    uint32_t v1 = "), "{shown:?}");
        assert_eq!(shown[1], "    *(uint32_t*)&s->f = v1;");
        assert_eq!(shown[2], "    return __float_from_bits(v1) / 2.0f;");
    }

    /// A C `return` converts an integer to the number: the 8 bytes loaded
    /// for a `double` result are to be read as the double they hold.
    #[test]
    fn a_float_result_is_never_the_number_of_its_bits() {
        for (ret, stored, expected) in [
            (
                "double",
                "return /*double*/ *(uint64_t*)(rdi + 0x20);",
                "return s->d;",
            ),
            (
                "float",
                "return /*float*/ *(uint32_t*)(rdi + 0x28);",
                "return s->f;",
            ),
            (
                "double",
                "return /*double*/ ((uint64_t *)rdi)[4];",
                "return __double_from_bits(((uint64_t *)s)[4]);",
            ),
            (
                "double",
                "if ((int32_t)*(uint32_t*)(rdi + 0x2c) > 3) return /*?*/ /*double*/ *(uint64_t*)(rsi + 0x20);",
                "if ((int32_t)s->idx > 3) return /*?*/ n->d;",
            ),
            // An integer member holding the bits, and an address no type is
            // known of.
            (
                "double",
                "return /*double*/ *(uint64_t*)(rdi + 0x18);",
                "return __double_from_bits(s->ul);",
            ),
            (
                "double",
                "return /*double*/ *(uint64_t*)v1;",
                "return *(double*)v1;",
            ),
            (
                "double",
                "return /*xmm0*/ __insert64_into128_at0(v1, __double_bits(v2 + 0.5));",
                "return v2 + 0.5;",
            ),
            (
                "float",
                "return /*xmm0*/ __insert32_into128_at0((uint128_t)v1, __float_bits(v2));",
                "return v2;",
            ),
            (
                "double",
                "return /*double*/ (uint64_t)((uint128_t)*(uint64_t*)(rdi + 0x20) ^ (uint128_t)g_2030);",
                "return __double_from_bits((uint64_t)((uint128_t)*(uint64_t*)&s->d ^ (uint128_t)g_2030));",
            ),
            (
                "double",
                "return /*double*/ 2.0 /* 0x2040 */;",
                "return /*double*/ 2.0 /* 0x2040 */;",
            ),
            ("double", "return /*double*/ 0;", "return /*double*/ 0;"),
        ] {
            let lines = [
                "    uint128_t v1;",
                "    double v2;",
                "    extern uint64_t g_2030;",
                &format!("    {stored}"),
            ]
            .map(str::to_owned);
            let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
            let (shown, unproven) = returned_as(ret, &lines);
            let last = shown.last().unwrap().trim();
            assert_eq!(last, expected, "{stored}");
            assert_eq!(unproven, None, "{stored}");
        }
        // Vectors: the low lane.
        for (declared, stored, expected) in [
            (
                "    __m128d v1;",
                "    return /*xmm0*/ v1;",
                "    return _mm_cvtsd_f64((__m128d)v1);",
            ),
            (
                "    __m128 v1;",
                "    return /*xmm0*/ _mm_xor_ps(v1, v1);",
                "    return _mm_cvtsd_f64((__m128d)_mm_xor_ps(v1, v1));",
            ),
        ] {
            let (shown, unproven) = returned_as("double", &[declared, stored]);
            assert_eq!((shown[1].as_str(), unproven), (expected, None), "{stored}");
        }
    }

    /// A callee that returns a `double` returns the value; one whose result
    /// is in XMM0 as something else, or that only its caller's jump to it
    /// says is returned, leaves it in XMM0.
    #[test]
    fn a_returned_call_gives_the_register_the_prototype_returns_in() {
        for (stored, expected) in [
            ("    return sub_2000(rdi);", "    return get(s);"),
            (
                "    return sub_3000(rdi); /* tail call */",
                "    sub_3000(s); return __double_from_bits((uint64_t)__result_xmm0()); /* tail call */",
            ),
            (
                "    if (rsi == 0) return sub_2600(rdi);",
                "    if (n == 0) { both(s); return __double_from_bits((uint64_t)__result_xmm0()); }",
            ),
            // Through a pointer: no compiler knows what the callee keeps.
            (
                "    return ((*v1)(3));",
                "    ((*v1)(3)); return __double_from_bits((uint64_t)__result_xmm0());",
            ),
        ] {
            let (shown, unproven) = returned_as("double", &[stored]);
            assert_eq!((shown[0].as_str(), unproven), (expected, None), "{stored}");
        }
    }

    /// `double t = s->d; s->e = t; note(3); return t;`: GCC knows that
    /// `note` leaves XMM0 alone (`-fipa-ra`) and keeps `t` there. The value
    /// is not `note`'s, which returns nothing, and not one the text shows.
    #[test]
    fn a_call_that_returns_no_float_is_not_the_float_returned() {
        for ret in ["double", "float"] {
            for call in [
                // `void`, `int`, a structure in RAX, the other float.
                "sub_2700(3)",
                "sub_2800(3)",
                "sub_2900(rdi)",
                if ret == "double" {
                    "sub_2a00(rdi)"
                } else {
                    "sub_2000(rdi)"
                },
                // Nothing known.
                "sub_3000(rdi)",
            ] {
                for stored in [
                    format!("    return {call};"),
                    format!("    return /*?*/ {call} /* arguments inferred */;"),
                    format!("    if (rsi == 0) return {call};"),
                ] {
                    let (shown, unproven) = returned_as(ret, &[&stored]);
                    assert_eq!(unproven, Some(KEPT_OVER_CALL), "{stored}");
                    assert!(!shown[0].contains("__result_xmm0"), "{}", shown[0]);
                    // C takes `return;` without the value, but no `?`.
                    assert!(shown[0].contains("return /*?*/;"), "{}", shown[0]);
                    assert_eq!(operand::code(&shown[0]).unwrap().matches('?').count(), 0);
                }
            }
        }
        // A jump to it does not make it return one either.
        for stored in [
            "    return sub_2700(3); /* tail call */",
            "    sub_2700(3); return /*double*/ (uint64_t)__result_xmm0(); /* tail call */",
        ] {
            let (_, unproven) = returned_as("double", &[stored]);
            assert_eq!(unproven, Some(KEPT_OVER_CALL), "{stored}");
        }
    }

    /// A stored header that returns the number says what each `return` of the
    /// text gives, with no note at the value: the number stays, a load is
    /// read as the member, and XMM0 after a call is the result only of a
    /// callee that returns one there.
    #[test]
    fn a_stored_header_that_returns_a_number_needs_no_note_at_the_value() {
        let after = |call: &str| {
            format!("    {call}; return _mm_cvtsd_f64((__m128d)__result_xmm0()); /* tail call */")
        };
        let (shown, unproven) = returned_from("double", "double", &[&after("sub_2000(rdi)")]);
        assert_eq!(unproven, None, "{shown:?}");
        assert!(shown[0].contains("get(s)"), "{shown:?}");
        for call in ["sub_2700(3)", "sub_2a00(rdi)"] {
            let (shown, unproven) = returned_from("double", "double", &[&after(call)]);
            assert_eq!(unproven, Some(KEPT_OVER_CALL), "{shown:?}");
        }
        let (shown, unproven) =
            returned_from("float", "float", &["    return *(float*)(rdi + 0x28);"]);
        assert_eq!((shown[0].as_str(), unproven), ("    return s->f;", None));
        // A lane of a vector is a number; the bits of one are none.
        let (shown, unproven) = returned_from(
            "float",
            "float",
            &[
                "    __m128 v1 = _mm_loadu_ps((float const*)rdi);",
                "    return v1[0] * v1[1];",
            ],
        );
        assert_eq!(
            (shown[1].as_str(), unproven),
            ("    return v1[0] * v1[1];", None)
        );
        // So is a lane of what the text reads as a vector; one of an
        // integer vector is bits.
        for (vector, proven) in [("__m128", true), ("__m128i", false)] {
            let line = format!("    return *(float*)(rdi + 0x28) + (({vector})v1)[3];");
            let (_, unproven) = returned_from(
                "float",
                "float",
                &["    uint128_t v1 = *(uint128_t*)rdi;", line.as_str()],
            );
            assert_eq!(unproven.is_none(), proven, "{vector}: {unproven:?}");
        }
        // A product of two names is no declaration of the second.
        let (shown, unproven) = returned_from(
            "float",
            "float",
            &[
                "    float v1 = *(float*)(rdi + 0x28);",
                "    return v1 * v1;",
            ],
        );
        assert_eq!((shown[1].as_str(), unproven), ("    return v1 * v1;", None));
        // A float where the prototype returns a double is not its value.
        let (_, unproven) =
            returned_from("float", "double", &["    return *(float*)(rdi + 0x28);"]);
        assert!(unproven.is_some());
    }

    /// Where the text returns something that is not the prototype's result,
    /// it is not proven.
    #[test]
    fn a_float_result_the_text_does_not_show_is_unproven() {
        for body in [
            &["    return;"][..],
            &["    uint64_t v1;", "    return /*?*/ v1;"],
            &["    return /*?*/ 0x140001000;"],
            &["    return /*float*/ *(uint32_t*)(rdi + 0x28);"],
            &["    return /*double*/ v7;"],
        ] {
            assert!(returned_as("double", body).1.is_some(), "{body:?}");
        }
        for body in [
            &["    return;"][..],
            &["    uint64_t v1;", "    return /*?*/ v1;"],
        ] {
            assert_eq!(returned_as("unsigned long", body).1, None, "{body:?}");
        }
    }

    /// C converts an integer argument to the `double` parameter: the bits
    /// an XMM register passes are to be read as the number they are.
    #[test]
    fn a_register_read_whole_keeps_the_header_that_declares_it() {
        // `double f(int a, int b, double x) { return k() > 3 ? x : -x; }`:
        // MSVC keeps x in a register over the call, all 128 bits of it.
        let windows = Abi::WIN64;
        let prototypes = [("0x2000", "double f(int a, int b, double x)")];
        let body = |read: &str| {
            [
                "uint64_t sub_2000(uint64_t rcx, uint64_t rdx, uint128_t xmm2) {".to_owned(),
                "    uint128_t v2;".to_owned(),
                format!("    v2 = {read};"),
                "    return /*double*/ (uint64_t)v2;".to_owned(),
                "}".to_owned(),
            ]
        };
        let shown = |read: &str| {
            let texts = body(read);
            let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
            caller_left_texts(windows, &prototypes, 0x2000, &[], &texts)
        };
        // The prototype would declare `xmm2` nowhere: the stored header,
        // which declares the whole register, stays under the name.
        let whole = shown("xmm2");
        assert!(whole[0].contains("uint128_t x) {"), "{whole:#?}");
        assert!(!whole.join("\n").contains("xmm2"), "{whole:#?}");
        assert_eq!(whole[2], "    v2 = x;", "{whole:#?}");
        // Read for the number alone, the register does not show.
        let low = shown("(uint64_t)xmm2");
        assert!(!low.join("\n").contains("xmm2"), "{low:#?}");
    }

    #[test]
    fn a_float_argument_is_never_the_number_of_its_bits() {
        for (stored, expected) in [
            (
                "sub_3000(rdi, /*double*/ *(uint64_t*)(rdi + 0x20), /*float*/ *(uint32_t*)(rdi + 0x28));",
                "sub_3000(s, /*double*/ s->d, /*float*/ s->f);",
            ),
            (
                "sub_3000(/*double*/ *(uint64_t*)v1);",
                "sub_3000(/*double*/ *(double*)v1);",
            ),
            (
                "sub_3000(/*double*/ *(uint64_t*)(rdi + 0x18), 3);",
                "sub_3000(/*double*/ __double_from_bits(s->ul), 3);",
            ),
            (
                "sub_3000(/*double*/ (uint64_t)((uint128_t)v1 ^ (uint128_t)g_2030));",
                "sub_3000(/*double*/ __double_from_bits((uint64_t)((uint128_t)v1 ^ (uint128_t)g_2030)));",
            ),
            (
                "sub_3000(/*double*/ __double_bits(v2 + 1.0 /* 0x2040 */), 3);",
                "sub_3000(/*double*/ v2 + 1.0 /* 0x2040 */, 3);",
            ),
            (
                "if (rsi == 0) return sub_2800(/*float*/ *(uint32_t*)(rdi + 0x28));",
                "if (n == 0) { cnt(/*float*/ s->f); return; }",
            ),
            (
                "sub_3000(/*double*/ 2.0 /* 0x2040 */, /*double*/ 0, /*float*/ 1.0f);",
                "sub_3000(/*double*/ 2.0 /* 0x2040 */, /*double*/ 0, /*float*/ 1.0f);",
            ),
        ] {
            let (shown, unproven) = returned_as(
                "void",
                &["    uint64_t v1;", &format!("    {stored}"), "    return;"],
            );
            assert_eq!(shown[1], format!("    {expected}"), "{stored}");
            assert_eq!(unproven, None, "{stored}");
        }
    }

    /// `int t = s->idx; s->k = t; note(3); return t;`: the same in RAX.
    #[test]
    fn a_void_or_float_call_gives_no_integer() {
        for body in [
            "    return sub_2700(3);",
            "    v1 = sub_2700(3); *(uint64_t*)rsi = v1;",
            "    if ((int32_t)sub_2700(3) > 3) v1 = 2;",
            "    if (rsi == 0) return /*?*/ sub_2700(3) /* arguments inferred */;",
            "    sub_2800(sub_2700(3));",
        ] {
            let (_, unproven) = returned_as("int", &["    uint64_t v1;", body]);
            assert_eq!(unproven, Some(VOID_RESULT), "{body}");
        }
        for body in [
            "    sub_2700(3);",
            "    if (rsi == 0) sub_2700(3);",
            "    else sub_2700(3);",
            "    v1 = 3; sub_2700(3);",
            // Nothing reads what RAX holds.
            "    v1 = sub_2700(3);",
            "    if (rsi == 0) v1 = sub_2700(3);",
            "    v1 = 3; if (v1 == rsi) v1 = 2;",
            "    return sub_2800(3);",
        ] {
            let (_, unproven) = returned_as("int", &["    uint64_t v1;", body]);
            assert_eq!(unproven, None, "{body}");
        }
        // No prototype says that this one returns anything (`f.isra.0`).
        let taken = &[
            "    uint64_t v1;",
            "    v1 = sub_3000(3);",
            "    return v1;",
        ];
        assert_eq!(returned_as("int", taken).1, Some(UNKNOWN_RESULT));
        assert_eq!(returned_as("int", &taken[..2]).1, None);
        let (_, unproven) = returned_as("void", &["    return sub_2700(3); /* tail call */"]);
        assert_eq!(unproven, None);
        // Written in assembly, with no type in the debug information.
        for (prototype, expected) in [
            ("void memcpy(void)", None),
            ("void copy(void)", Some(VOID_RESULT)),
        ] {
            let (_, unproven) = rec_texts(
                &[("0x1000", "int own(struct rec *s)"), ("0x2700", prototype)],
                &[
                    "uint64_t sub_1000(uint64_t rdi) {",
                    "    uint64_t v1 = sub_2700(rdi, 3, 1) /* arguments inferred */;",
                    "    return v1;",
                    "}",
                ],
            );
            assert_eq!(unproven, expected, "{prototype}");
        }
        // `double get(struct rec *s)` returns in XMM0, not in RAX.
        for (body, expected) in [
            ("    v1 = sub_2000(rsi); rsi = v1;", Some(RAX_KEPT)),
            // Nothing reads it.
            ("    v1 = sub_2000(rsi);", None),
            ("    v1 = *(uint64_t*)sub_2000(rsi);", Some(RAX_KEPT)),
            ("    d1 = sub_2000(rsi);", None),
            ("    sub_2000(rsi);", None),
        ] {
            let (_, unproven) = returned_as("int", &["    uint64_t v1;", "    double d1;", body]);
            assert_eq!(unproven, expected, "{body}");
        }
    }

    /// The test before a `return` reads the value the `void` function itself
    /// does not return.
    #[test]
    fn a_void_call_keeps_the_variable_a_test_reads() {
        for (line, kept) in [
            ("    if ((uint32_t)v1 == 0) return /*?*/ v1;", true),
            ("    if (v1 != 0) return v1;", true),
            ("    if (rsi == 0) return /*?*/ v1;", false),
            ("    return v1;", false),
        ] {
            let body = ["    uint64_t v1 = sub_2700(3);", line, "    sub_2700(4);"];
            let (shown, _) = returned_as("void", &body);
            let text = shown.join("\n");
            assert_eq!(text.contains("uint64_t v1 = "), kept, "{text}");
        }
    }

    /// In a loop the next round gives the variable a value before it is read
    /// again, or reads what the call left.
    #[test]
    fn a_void_call_in_a_loop_keeps_what_the_next_round_reads() {
        // Where the value tested is given again: in each round, only around
        // the inner loop, or never.
        for (outer, inner, kept) in [
            ("        ;", "            v1 = sub_2800(3);", false),
            ("        v1 = sub_2800(3);", "            ;", true),
            ("        ;", "            ;", true),
        ] {
            let body = [
                "    uint64_t v1;",
                "    v1 = 0;",
                "    while (*(uint32_t*)(rdi + 0x20) != 0) {",
                outer,
                "        while (*(uint32_t*)(rdi + 0x24) != 0) {",
                inner,
                "            if ((uint32_t)v1 == 3) return v1;",
                "            v1 = sub_2700(4);",
                "            sub_2700(5);",
                "        }",
                "    }",
                "    return v1;",
            ];
            let (shown, _) = returned_as("void", &body);
            let text = shown.join("\n");
            assert_eq!(text.contains("v1 = note(4)"), kept, "{text}");
        }
    }

    /// A read above the call and in no loop with it does not read what the
    /// call leaves, also where the text has jumps down.
    #[test]
    fn a_void_call_after_the_last_read_stands_alone() {
        let first = "    if ((uint32_t)v1 == 3) return v1;";
        for (body, kept) in [
            (
                vec![
                    "    uint64_t v1 = sub_2800(3);",
                    first,
                    "    if (rsi == 0) goto label_1050;",
                    "    v1 = sub_2700(4);",
                    "    sub_2700(5);",
                    "label_1050:",
                    "    return v1;",
                ],
                false,
            ),
            // Back to the test.
            (
                vec![
                    "    uint64_t v1 = sub_2800(3);",
                    "label_1050:",
                    first,
                    "    v1 = sub_2700(4);",
                    "    if (rsi == 0) goto label_1050;",
                    "    return v1;",
                ],
                true,
            ),
            // Each round declares its own.
            (
                vec![
                    "    while (*(uint32_t*)(rdi + 0x20) != 0) {",
                    "        uint64_t v1 = sub_2800(3);",
                    "        if ((uint32_t)v1 == 3) return v1;",
                    "        v1 = sub_2700(4);",
                    "        sub_2700(5);",
                    "    }",
                    "    return;",
                ],
                false,
            ),
        ] {
            let (shown, _) = returned_as("void", &body);
            let text = shown.join("\n");
            assert_eq!(text.contains("v1 = note(4)"), kept, "{text}");
        }
    }

    /// A PDB writes a routine in assembly as `void name(void)`, and also a C
    /// function with an old-style definition (`static void note(n) int n; {
    /// ... }`), whose callers know what it leaves alone. That its code reads
    /// parameters does not tell them apart.
    #[test]
    fn parameters_read_under_an_empty_prototype_show_no_result() {
        let texts = [
            "uint64_t sub_1000(uint64_t rdi) {",
            "    uint64_t v1 = sub_2700(rdi, 3) /* arguments inferred */;",
            "    return v1;",
            "}",
        ];
        let lines: Vec<SourceLine> = texts
            .iter()
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        for (prototype, read) in [
            ("void compare(void)", Some(2)),
            ("void compare(void)", Some(0)),
            ("void compare(void)", None),
            ("void compare(int a)", Some(2)),
        ] {
            let functions: Vec<_> = read
                .map(|count| (0x2700, count, true))
                .into_iter()
                .collect();
            let code = Code::new(&functions);
            let applied = rec_applied_in(
                &[("0x1000", "int own(struct rec *s)"), ("0x2700", prototype)],
                &lines,
                Some(&code),
            );
            assert_eq!(applied.unproven, Some(VOID_RESULT), "{prototype} {read:?}");
        }
    }

    /// The registers a compiler counts as lost over a call of a function.
    struct Losing(u32);

    impl flow::World for Losing {
        fn text(&self, _entry: u64) -> Option<flow::Text> {
            None
        }

        fn callers(&self, _entry: u64) -> Option<Vec<(u64, u64)>> {
            None
        }

        fn lost_over_call(&self, entry: u64, _abi: &str) -> u32 {
            if entry == 0x2900 {
                argument_losses::ALL
            } else {
                self.0
            }
        }
    }

    /// Why the text `body` of `own` is partial where a call of `callee`
    /// (0x2700) loses `lost`. 0x2800 has no prototype.
    fn unproven_where(
        own: Option<&str>,
        callee: Option<&str>,
        lost: u32,
        header: &str,
        body: &[&str],
    ) -> Option<&'static str> {
        let mut prototypes = vec![("0x2900", "void loud(int n)")];
        prototypes.extend(own.map(|own| ("0x1000", own)));
        prototypes.extend(callee.map(|callee| ("0x2700", callee)));
        let lines: Vec<SourceLine> = [header]
            .iter()
            .chain(body)
            .chain(&["}"])
            .map(|text| crate::types::flow::tests::stored(text, None))
            .collect();
        rec_applied_in(&prototypes, &lines, Some(&Losing(lost))).unproven
    }

    /// What a call that returns nothing left in RAX stands for a value where
    /// the program reads it: not in a variable that is read before the call
    /// alone, but in one a loop, a jump or a later line reads.
    #[test]
    fn a_variable_nothing_reads_after_the_call_holds_no_result() {
        let call = "    if (v1 <= 0x27) v1 = sub_2700(3);";
        for (body, expected) in [
            (&["    v1 = rdi;", call, "    return 1;"][..], None),
            (
                &["    v1 = rdi;", call, "    v1 = 4;", "    return 1;"],
                None,
            ),
            (
                &["    v1 = rdi;", call, "    return v1;"],
                Some(VOID_RESULT),
            ),
            (
                &[
                    "    v1 = rdi;",
                    call,
                    "    *(uint32_t*)rsi = v1;",
                    "    return 1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                &[
                    "    v1 = rdi;",
                    "    while (rsi != 0) {",
                    "    if (v1 <= 0x27) v1 = sub_2700(3);",
                    "    rsi = *(uint64_t*)rsi;",
                    "    }",
                    "    return 1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                &["    v1 = rdi;", "L1:", call, "    goto L1;"],
                Some(VOID_RESULT),
            ),
            (
                &[
                    "    v1 = rdi;",
                    "    if (sub_2700(3) != 0) v1 = 2;",
                    "    return 1;",
                ],
                Some(VOID_RESULT),
            ),
        ] {
            let mut body = body.to_vec();
            body.insert(0, "    uint64_t v1;");
            assert_eq!(returned_as("int", &body).1, expected, "{body:?}");
        }
    }

    /// `int f(...) { int t = p->n; note(3); return t; }`: a compiler that
    /// sees that `note` leaves RAX, or another register, alone keeps `t`
    /// there, and the text has the call's value for it. Where `note`
    /// overwrites them no caller does.
    #[test]
    fn a_call_that_loses_the_callers_registers_hides_no_result() {
        const RDX: u32 = 1 << 2;
        let all = argument_losses::ALL;
        let rax = argument_losses::RESULT;
        let int = Some("int own(struct rec *s)");
        let header = "uint64_t sub_1000(uint64_t rdi) {";
        let void = Some("void note(int n)");
        let half = Some("double half(int n)");
        let taken = &["    uint64_t v1 = sub_2700(3);", "    return v1;"][..];
        let returned = &["    return /*?*/ sub_2700(3) /* arguments inferred */;"][..];
        // `float x = scaled(p, p->c);` in a copy GCC makes of `scaled` takes
        // XMM0, which `scaled` writes.
        let xmm0 = argument_losses::FLOAT_RESULT;
        let number = &["    float v1 = sub_2700(3);", "    *(float*)rdi = v1;"][..];
        for (lost, expected) in [
            (xmm0, None),
            (all, None),
            (rax, None),
            (0, Some(UNKNOWN_RESULT)),
        ] {
            let own = Some("void own(struct rec *s)");
            let found = unproven_where(own, None, lost, "void sub_1000(uint64_t rdi) {", number);
            assert_eq!(found, expected, "{lost:#x}");
        }
        let found = unproven_where(int, None, xmm0, header, number);
        assert_eq!(found, Some(UNKNOWN_RESULT));
        for (callee, lost, expected) in [
            (void, 0, Some(VOID_RESULT)),
            (void, all & !rax, Some(VOID_RESULT)),
            (void, rax, None),
            (void, all, None),
            // A copy of a function GCC makes has no prototype.
            (None, 0, Some(UNKNOWN_RESULT)),
            (None, rax, None),
            // The text shows the call's RAX, not the value: that it is lost
            // does not say what the function returns.
            (half, 0, Some(RAX_KEPT)),
            (half, all, Some(RAX_KEPT)),
            (Some("int note(int n)"), 0, None),
        ] {
            for body in [taken, returned] {
                let found = unproven_where(int, callee, lost, header, body);
                assert_eq!(found, expected, "{callee:?} {lost:#x} {body:?}");
            }
        }

        // The text returns nothing after the call.
        let bare = &[
            "    if (rdi == 0) return 0;",
            "    sub_2700(3);",
            "    return;",
        ][..];
        let large = &[
            "    if (rdi == 0) return 0;",
            "    (*0x2700)(3);",
            "    return;",
        ][..];
        for (own, header, callee, lost, expected) in [
            (int, header, void, 0, Some(NO_RESULT_SHOWN)),
            // GCC moves the value to RAX after the call.
            (int, header, void, rax, Some(NO_RESULT_SHOWN)),
            (int, header, half, rax, Some(NO_RESULT_SHOWN)),
            (int, header, void, all, None),
            // The stored text says that the function returns a value.
            (None, header, void, rax, Some(NO_RESULT_SHOWN)),
            (None, "void sub_1000(uint64_t rdi) {", void, 0, None),
            (Some("void own(struct rec *s)"), header, void, 0, None),
        ] {
            for body in [bare, large] {
                let found = unproven_where(own, callee, lost, header, body);
                assert_eq!(found, expected, "{own:?} {callee:?} {lost:#x} {body:?}");
            }
        }
        let void_header = "void sub_1000(uint64_t rdi) {";
        let falls = &["    sub_2700(3);"][..];
        for (lost, expected) in [(rax, Some(NO_RESULT_SHOWN)), (all, None)] {
            let found = unproven_where(int, void, lost, void_header, falls);
            assert_eq!(found, expected, "{lost:#x}");
        }
        // `void *` is a value, and the text returns it.
        let pointer = "void *sub_1000(uint64_t rdi) {";
        let body = &["    sub_2700(3);", "    return rdi;"][..];
        let found = unproven_where(Some("char *own(struct rec *s)"), void, 0, pointer, body);
        assert_eq!(found, None);
        // Without a prototype the text says what the function returns, unless
        // all it says is that it ends in the call (a linker's stub).
        for (header, expected) in [
            (header, Some(VOID_RESULT)),
            ("/*?*/ auto sub_1000(uint64_t rdi) {", None),
        ] {
            let found = unproven_where(None, void, 0, header, returned);
            assert_eq!(found, expected, "{header}");
        }
        // One call that may leave them alone is enough.
        let two = &["    sub_2900(3);", "    sub_2700(3);"][..];
        let found = unproven_where(int, void, 0, void_header, two);
        assert_eq!(found, Some(NO_RESULT_SHOWN));

        // The second register of a result.
        let second = &[
            "    sub_2700(3);",
            "    uint64_t v1 = __result_rdx();",
            "    return v1;",
        ][..];
        for (callee, lost, expected) in [
            (void, 0, Some(SECOND_KEPT)),
            (void, rax, Some(SECOND_KEPT)),
            (Some("int note(int n)"), 0, Some(SECOND_KEPT)),
            (None, 0, Some(SECOND_KEPT)),
            (void, RDX, None),
            (Some("struct val note(int n)"), 0, None),
        ] {
            let found = unproven_where(int, callee, lost, header, second);
            assert_eq!(found, expected, "{callee:?} {lost:#x}");
        }

        // XMM0 where the prototype has the result in RAX.
        let bits = &["    return /*double*/ __double_bits((double)(int32_t)rdi * 0.5);"][..];
        let found = unproven_where(int, void, all, header, bits);
        assert_eq!(found, Some(XMM0_SHOWN));
        // `long own(double x) { dv = x * 2; }`: the stored header says that
        // the text returns XMM0, and the value has no note. RAX is not `v1`.
        for stored in ["double", "/*?*/ double", "float"] {
            let body = &["    double v1 = 2.0;", "    return v1;"];
            for (ret, expected) in [
                ("int", Some(XMM0_SHOWN)),
                ("struct rec *", Some(XMM0_SHOWN)),
            ] {
                let (_, found) = returned_from(stored, ret, body);
                assert_eq!(found, expected, "{stored} {ret}");
            }
        }
        let body = &["    double v1 = 2.0;", "    return v1;"];
        assert_eq!(returned_from("double", "double", body).1, None);
        let pointer = &["    return rdi;"];
        assert_eq!(returned_from("double *", "struct rec *", pointer).1, None);
    }

    /// The names MSVC gives the code that cleans up after an exception, for
    /// which a PDB has no type. A function of a program with such a name has
    /// one.
    #[test]
    fn cleanup_code_of_msvc_returns_nothing() {
        let returning = |ret: Ty| Signature {
            ret: Some(ret),
            ..Signature::default()
        };
        let unknown = returning(Ty::Unknown {
            reason: String::new(),
            size: None,
        });
        for (name, expected) in [
            ("`f'::`1'::dtor$0", true),
            ("f$dtor$12", true),
            ("f$fin$0", true),
            // A handler returns the address to go on at.
            ("`f'::`1'::catch$0", false),
            ("f$dtor$", false),
            ("f$dtor$x", false),
            ("dtor", false),
        ] {
            assert_eq!(is_cleanup(Some(name), &unknown), expected, "{name}");
        }
        assert!(!is_cleanup(None, &unknown));
        assert!(!is_cleanup(Some("f$dtor$0"), &returning(Ty::Void)));
    }

    /// `void own(...) { ...; note(3); }`: the stored text returns RAX, which
    /// the prototype says is no value. Read by anything else it is one.
    #[test]
    fn a_void_calls_value_that_only_a_void_function_returns_is_none() {
        for (own, body, expected) in [
            (
                "void",
                &["    v1 = sub_2700(3);", "    return /*?*/ v1;"][..],
                None,
            ),
            (
                "void",
                &["    uint64_t v1 = sub_2700(3);", "    return v1;"],
                None,
            ),
            (
                "void",
                &[
                    "    v1 = 5;",
                    "    sub_2800(v1);",
                    "    if (rdi != 0) {",
                    "        v1 = sub_2700(3);",
                    "    } else {",
                    "        sub_2800(v1);",
                    "    }",
                    "    return v1;",
                ],
                None,
            ),
            // The read stands before the next value, on no way there.
            (
                "void",
                &[
                    "    v1 = 5;",
                    "    if (rdi != 0) {",
                    "        v1 = sub_2700(3);",
                    "        return v1;",
                    "    }",
                    "    sub_2800(v1);",
                    "    v1 = sub_2700(3);",
                    "    return v1;",
                ],
                None,
            ),
            (
                "void",
                &[
                    "    v1 = 5;",
                    "    if (rdi != 0) {",
                    "        v1 = sub_2700(3);",
                    "    }",
                    "    sub_2800(v1);",
                    "    v1 = sub_2700(3);",
                    "    return v1;",
                ],
                Some(VOID_RESULT),
            ),
            // Its own line reads it in the next round, unless that starts with
            // another value.
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    do {",
                    "        v1 = sub_2800(rdi);",
                    "        if ((uint8_t)v1 != 0) v1 = sub_2700(v1);",
                    "        rdi = rdi - 1;",
                    "    } while (rdi != 0);",
                    "    return 0;",
                ],
                None,
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    do {",
                    "        if ((uint8_t)v1 != 0) v1 = sub_2700(v1);",
                    "        rdi = rdi - 1;",
                    "    } while (rdi != 0);",
                    "    return 0;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    while ((uint8_t)v1 != 0) v1 = sub_2700(3);",
                    "    return 0;",
                ],
                Some(VOID_RESULT),
            ),
            // The condition of the loop reads it, a `case` runs on into the
            // reader, and one that ends before does not.
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    do {",
                    "        sub_2800(v1);",
                    "        if (rdi != 0) {",
                    "            v1 = 1;",
                    "        }",
                    "        v1 = sub_2700(3);",
                    "    } while (v1 == 1);",
                    "    return 0;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    switch (rdi) {",
                    "    case 0:",
                    "        v1 = sub_2700(3);",
                    "    case 1:",
                    "        sub_2800(v1);",
                    "        break;",
                    "    }",
                    "    return 0;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    switch (rdi) {",
                    "    case 0:",
                    "        v1 = sub_2700(3);",
                    "        break;",
                    "    case 1:",
                    "        sub_2800(v1);",
                    "        break;",
                    "    }",
                    "    return 0;",
                ],
                None,
            ),
            // The argument is what a call that returns nothing left.
            (
                "void",
                &["    v1 = sub_2800(sub_2700(3));", "    return v1;"],
                Some(VOID_RESULT),
            ),
            // Every way to the reader gives another value.
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    sub_2800(v1);",
                    "    v1 = sub_2700(3);",
                    "    if (rdi != 0) {",
                    "        v1 = 1;",
                    "    } else {",
                    "        v1 = 2;",
                    "    }",
                    "    return v1;",
                ],
                None,
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    if (rdi != 0) {",
                    "        v1 = sub_2700(3);",
                    "        goto out;",
                    "    }",
                    "    sub_2800(v1);",
                    "    return v1;",
                    "    out:",
                    "    v1 = 2;",
                    "    return v1;",
                ],
                None,
            ),
            // One way does not.
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    sub_2800(v1);",
                    "    v1 = sub_2700(3);",
                    "    if (rdi != 0) {",
                    "        v1 = 1;",
                    "    }",
                    "    return v1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    sub_2800(v1);",
                    "    v1 = sub_2700(3);",
                    "    if (rdi != 0) {",
                    "        if (rdi == 7) v1 = 1;",
                    "    } else {",
                    "        v1 = 2;",
                    "    }",
                    "    return v1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    do {",
                    "        if (rdi != 0) {",
                    "            v1 = 1;",
                    "        } else {",
                    "            sub_2800(v1);",
                    "        }",
                    "        v1 = sub_2700(3);",
                    "    } while (rdi == 1);",
                    "    return 0;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "int",
                &[
                    "    v1 = 5;",
                    "    if (rdi != 0) {",
                    "        v1 = sub_2700(3);",
                    "        goto out;",
                    "    }",
                    "    sub_2800(v1);",
                    "    return v1;",
                    "    out:",
                    "    return v1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "int",
                &["    v1 = sub_2700(3);", "    return /*?*/ v1;"],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &[
                    "    v1 = sub_2700(3);",
                    "    sub_2800(v1);",
                    "    return v1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &["    v1 = sub_2700(3);", "    v2 = v1;", "    return v2;"],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &["    v1 = sub_2700(3);", "    return v1 + 1;"],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &["    v1 = sub_2700(3) + 1;", "    return v1;"],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &["    v1 = sub_2700(3);", "    *v1 = 2;", "    return v1;"],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &[
                    "    sub_2100(&v1);",
                    "    v1 = sub_2700(3);",
                    "    return v1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &[
                    "    while (rdi != 0) {",
                    "        sub_2800(v1);",
                    "        v1 = sub_2700(3);",
                    "    }",
                    "    return v1;",
                ],
                Some(VOID_RESULT),
            ),
            (
                "void",
                &["    *(uint64_t*)rdi = sub_2700(3);", "    return;"],
                Some(VOID_RESULT),
            ),
        ] {
            let mut texts = vec!["    uint64_t v1;"];
            texts.extend(body);
            let (_, unproven) = returned_as(own, &texts);
            assert_eq!(unproven, expected, "{own} {body:#?}");
        }
    }

    /// The result of any call that only the function's own `return` would read,
    /// where it returns nothing.
    #[test]
    fn a_void_function_keeps_no_result_that_nothing_reads() {
        let calls = |own: &str, body: &[&str]| {
            let mut texts = vec!["    uint64_t v1;"];
            texts.extend(body);
            let (shown, unproven) = returned_as(own, &texts);
            assert_eq!(unproven, None, "{own} {body:#?}");
            let calls = shown.into_iter().filter(|line| line.contains("(3)"));
            calls.collect::<Vec<_>>().concat()
        };
        let last = ["    v1 = sub_2800(3);", "    return v1;"];
        assert_eq!(calls("void", &last), "    cnt(3);");
        assert_eq!(calls("int", &last), "    v1 = cnt(3);");
        let read = [
            "    v1 = sub_2800(3);",
            "    sub_2800(v1);",
            "    return v1;",
        ];
        assert_eq!(calls("void", &read), "    v1 = cnt(3);");
        // The declaration stays with the value where another line needs it.
        let declared = [
            "    uint64_t v2 = sub_2800(3);",
            "    v2 = sub_2800(4);",
            "    sub_2800(v2);",
            "    return;",
        ];
        assert_eq!(calls("void", &declared), "    uint64_t v2 = cnt(3);");
    }

    /// Also where the header stays as it is stored, since the prototype has
    /// other parameters than the text: `uint64_t sub_1000(uint64_t rdi)`
    /// returns RAX.
    #[test]
    fn a_text_that_returns_rax_under_a_float_prototype_is_unproven() {
        let own = |ret: &str, header: &str, body: &[&str]| {
            let mut texts = vec![header];
            texts.extend(body);
            texts.push("}");
            let prototype = format!("{ret} own(struct rec *s, struct both b)");
            rec_texts(
                &[
                    ("0x1000", &prototype),
                    ("0x2000", "double get(struct rec *s)"),
                ],
                &texts,
            )
            .1
        };
        let rax = "/*?*/ uint64_t sub_1000(uint64_t rdi) {";
        for body in [
            &["    uint64_t v1;", "    return /*?*/ v1;"][..],
            &["    return sub_2000(rdi);"],
            &[
                "    if (rdi != 0) return /*?*/ /*double*/ 2.0;",
                "    return /*?*/ 0;",
            ],
            &["    return /*float*/ *(uint32_t*)(rdi + 0x28);"],
        ] {
            assert_eq!(own("double", rax, body), Some(NO_FLOAT_SHOWN), "{body:?}");
            // A `long` is in RAX, which a function that returns a float
            // does not set.
            let long = match body {
                [line] if line.contains("sub_2000") => Some(RAX_KEPT),
                [.., line] if line.ends_with("v1;") => None,
                _ => Some(XMM0_SHOWN),
            };
            assert_eq!(own("long", rax, body), long, "{body:?}");
        }
        // Its result is that of the call it ends in.
        let auto = "/*?*/ auto sub_1000(uint64_t rdi) {";
        let tail = "    return /*?*/ sub_2000(rdi) /* arguments inferred */; /* tail call */";
        assert_eq!(own("double", auto, &[tail]), None);
        assert_eq!(own("float", auto, &[tail]), Some(NO_FLOAT_SHOWN));
        assert_eq!(own("double", rax, &[tail]), Some(NO_FLOAT_SHOWN));
        let nothing = "/*?*/ void sub_1000(uint64_t rdi) {";
        assert_eq!(
            own("float", nothing, &["    sub_9000(rdi);"]),
            Some(NO_FLOAT_SHOWN)
        );
        for (ret, body) in [
            (
                "double",
                "    return /*?*/ /*double*/ *(uint64_t*)(rdi + 0x20);",
            ),
            ("float", "    return /*float*/ *(uint32_t*)(rdi + 0x28);"),
            ("double", "    return /*xmm0*/ v1;"),
        ] {
            let header = "/*double*/ uint64_t sub_1000(uint64_t rdi) {";
            assert_eq!(own(ret, header, &[body]), None, "{body}");
        }
    }

    /// C steps a `struct rec *` by the structure's size: the byte offsets
    /// of the text are added to integers, wherever the pointer comes from.
    #[test]
    fn a_byte_offset_is_added_to_an_integer_not_to_a_pointer() {
        for (stored, expected) in [
            (
                "    v1 = *(uint64_t*)((v2 > 3 ? rdi : rsi) + 0x18);",
                "    v1 = *(uint64_t*)((v2 > 3 ? (uint64_t)s : (uint64_t)n) + 0x18);",
            ),
            (
                "    v1 = *(uint64_t*)((v2 > 3 ? rdi : v2 > 1 ? rsi : 0) + 0x18);",
                "    v1 = *(uint64_t*)((v2 > 3 ? (uint64_t)s : v2 > 1 ? (uint64_t)n : 0) + 0x18);",
            ),
            (
                "    v1 = sub_2100(rdi) + 0x18;",
                "    v1 = (uint64_t)next(s) + 0x18;",
            ),
            (
                "    v1 = sub_2100(rdi) /* arguments inferred */ + 0x18;",
                "    v1 = (uint64_t)next(s) /* arguments inferred */ + 0x18;",
            ),
            (
                "    v1 = *(uint64_t*)(sub_2100(rdi) + 0x1c);",
                "    v1 = *(uint64_t*)((uint64_t)next(s) + 0x1c);",
            ),
            // The whole of one member through the result is that member.
            (
                "    v1 = *(uint64_t*)(sub_2100(rdi) + 0x18);",
                "    v1 = next(s)->ul;",
            ),
            // No arithmetic: nothing to convert.
            ("    v1 = sub_2100(rdi);", "    v1 = next(s);"),
            ("    v1 = v2 > 3 ? rdi : rsi;", "    v1 = v2 > 3 ? s : n;"),
            // C has no integer minus pointer, no sum of pointers, and no
            // difference of pointers to different types.
            (
                "    v1 = v2 - *(uint64_t*)rdi;",
                "    v1 = v2 - (uint64_t)s->cur;",
            ),
            (
                "    v1 = *(uint64_t*)(rdi + 0x10) - *(uint64_t*)rdi;",
                "    v1 = (uint64_t)s->up - (uint64_t)s->cur;",
            ),
            (
                "    v1 = *(uint64_t*)(rdi + 8) - *(uint64_t*)rdi;",
                "    v1 = s->end - s->cur;",
            ),
            (
                "    v1 = (*(uint64_t*)(rdi + 8) /* 8 bytes */ - *(uint64_t*)rdi) & 7;",
                "    v1 = (s->end /* 8 bytes */ - s->cur) & 7;",
            ),
        ] {
            let (shown, unproven) = returned_as("unsigned long", &["    uint64_t v1, v2;", stored]);
            assert_eq!((shown[1].as_str(), unproven), (expected, None), "{stored}");
        }
    }

    /// `_Bool` in C is 0 or 1. Where the function stores other bytes over
    /// one without naming it, its value is not read as `s->flag`.
    #[test]
    fn a_bool_whose_byte_is_stored_raw_is_read_as_the_byte() {
        let read = "    v1 = *(uint8_t*)(rdi + 0x30);";
        for store in [
            "    *(uint64_t*)(rdi + 0x2c) = rsi;",
            "    *(uint32_t*)(rdi + 0x30) = 0x2ff;",
            "    memcpy(rdi + 0x28, rsi, 0x10);",
        ] {
            let (shown, _) = returned_as("unsigned long", &["    uint64_t v1, v2;", store, read]);
            assert_eq!(shown[2], "    v1 = *(uint8_t*)&s->flag;", "{store}");
        }
        for store in [
            "    *(uint8_t*)(rdi + 0x30) = v2 > 3;",
            "    *(uint32_t*)(rdi + 0x30) = 0x101;",
            "    *(uint64_t*)(rdi + 0x38) = rsi;",
            "    memset(rdi + 0x28, 0, 0x10);",
            "    *(uint16_t*)(rdi + 0x30) = *(uint16_t*)(rsi + 0x30);",
        ] {
            let (shown, _) = returned_as("unsigned long", &["    uint64_t v1, v2;", store, read]);
            assert_eq!(shown[2], "    v1 = s->flag;", "{store}");
        }
    }

    /// Also where the store does not say which object it is to, or what the
    /// line calls writes it.
    #[test]
    fn a_bool_any_store_may_have_covered_is_read_as_the_byte() {
        let read = "    v1 = *(uint8_t*)(rdi + 0x30);";
        let shown = |store: &str| {
            let (shown, unproven) = rec_texts(
                &[
                    ("0x1000", "unsigned long own(struct rec *s, struct rec *n)"),
                    (
                        "0x2200",
                        "void *memset(void *to, int byte, unsigned long length)",
                    ),
                    (
                        "0x2300",
                        "void *memcpy(void *to, const void *from, unsigned long length)",
                    ),
                    ("0x2400", "void fill(unsigned char *to, int byte)"),
                    ("0x2500", "void look(struct rec *s, int k)"),
                ],
                &[
                    "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
                    "    uint64_t v1, v2;",
                    store,
                    read,
                    "}",
                ],
            );
            assert_eq!(unproven, None, "{store}");
            shown[2].clone()
        };
        for store in [
            // `*(uint32_t *)(a & 1 ? s : n)->on = a`
            "    *(uint32_t*)(((v2 & 1) != 0 ? rdi : rsi) + 0x30) = v2;",
            "    *(uint32_t*)(v2 + 8) = v1;",
            "    *(uint32_t*)v2 += v1;",
            "    if (v1 > 2) *(uint64_t*)(v2 + 8) = v1;",
            "    if (v1 > 2) { v2 = 3; *(uint64_t*)(v2 + 8) = v1; }",
            "    *(uint8_t*)(v2 + v1) = v1;",
            "    *(uint8_t*)(v2 + 3) = 2;",
            "    ++*(uint8_t*)(v2 + 3);",
            "    *(uint32_t*)(*(uint64_t*)(rdi + 0x18) + 8) = v1;",
            // `kept_rec`, which `s` may point to.
            "    *(uint32_t*)&g_5040 /* 0x5040 */ = v1;",
            "    *(uint32_t*)0x5040 = v1;",
            "    *(uint32_t*)0x6040 = v1;",
            // Block functions, whatever the stored text calls them.
            "    sub_2200(rdi + 0x28, v2, 0x10);",
            "    sub_2200(rdi + 0x28, 2, 0x10);",
            "    sub_2200(v2, v1, 0x10);",
            "    sub_2300(rdi + 0x28, v2, v1);",
            "    sub_2300((v1 & 3) + rdi + 0x28, v2, 8);",
            "    __memset_chk(rdi + 0x28, v2, 0x10, 0x20);",
            "    sub_9000(rdi + 0x28, v2, 0x10);",
            "    __atomic_fetch_add((uint32_t *)(rdi + 0x30), v2, 5);",
            "    _mm_storeu_si128((__m128i *)(v2 + 0x20), v1);",
            // A callee that takes bytes.
            "    sub_2400(rdi + 0x30, v2);",
            "    sub_9000(rdi + 0x30, v2);",
        ] {
            assert_eq!(shown(store), "    v1 = *(uint8_t*)&s->flag;", "{store}");
        }
        for store in [
            "    v2 = v1 + 1;",
            "    uint64_t v3 = v1;",
            "    uint32_t *v3 = rdi;",
            "    *(uint32_t*)(rdi + 0x2c) = v2;",
            "    if (v2 > 2) *(uint32_t*)(rdi + 0x2c) += v2;",
            "    *(uint32_t*)&g_5000 /* 0x5000 */ = v1;",
            "    *(uint32_t*)&g_503c /* 0x503c */ = v1;",
            "    *(uint8_t*)(v2 + 3) = v2 > 3;",
            "    *(uint32_t*)(v2 + 8) = 0;",
            "    *(uint32_t*)(((v2 & 1) != 0 ? rdi : rsi) + 0x30) = 0x10001;",
            "    sub_2200(v2, 0, v1);",
            "    sub_2300(rdi, rsi, 0x38);",
            "    sub_2300(rdi + 0x18, v2, 0x10);",
            "    _mm_storeu_si128((__m128i *)(rdi + 0x28), _mm_setzero_si128());",
            "    sub_2500(rdi, 3);",
            "    sub_9000(rdi);",
            "    sub_9000(rdi=rdi, rsi=v2);",
            "    if (v2 == 3 && v2 <= 4) sub_9000(v2 >= 2, v2 != 3);",
        ] {
            assert_eq!(shown(store), "    v1 = s->flag;", "{store}");
        }
    }

    /// `if (s->flag)` compiles to a test of the byte, whatever is in it: the
    /// condition has the `bool`. What does anything else with the byte does it
    /// with all of its bits, and `s->flag` would have 0 or 1 for it.
    #[test]
    fn a_condition_tests_a_bool_whatever_its_byte_is() {
        let shown = |read: &str| {
            let (shown, unproven) = rec_texts(
                &[
                    ("0x1000", "unsigned long own(struct rec *s, struct rec *n)"),
                    ("0x2500", "void look(struct rec *s, int k)"),
                    ("0x2600", "int seen(struct rec *s, int k)"),
                ],
                &[
                    "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
                    "    uint64_t v1, v2;",
                    "    *(uint32_t*)(v2 + 8) = v1;",
                    read,
                    "}",
                ],
            );
            assert_eq!(unproven, None, "{read}");
            shown[2..].join("\n")
        };
        let byte = "*(uint8_t*)(rdi + 0x30)";
        for read in [
            "    if (BYTE != 0) return 1;",
            "    if (BYTE == 0) return 1;",
            "    if (v1 > 3 && BYTE != 0) return 1;",
            "    if ((v1 & 2) != 0 || (BYTE == 0 && v1 < 9)) return 1;",
            "    if (!(BYTE != 0)) return 1;",
            "    while (BYTE != 0) v1 = v1 + 1;",
            "    v1 = BYTE != 0 ? 5 : v2;",
            "    v1 = v2 + (v2 > 1 && BYTE != 0 ? 5 : 6);",
        ] {
            let shown = shown(&read.replace("BYTE", byte));
            assert!(
                shown.contains("s->flag") && !shown.contains("uint8_t"),
                "{shown}"
            );
        }
        for read in [
            "    v1 = BYTE;",
            "    v1 = v2 + BYTE;",
            "    v1 = BYTE != 0;",
            "    if (BYTE == 2) return 1;",
            "    if (BYTE != v1) return 1;",
            "    if ((BYTE & 2) != 0) return 1;",
            "    if (v2 + BYTE != 0) return 1;",
            "    if ((v1 != 0 ? BYTE : v2) != 0) return 1;",
            "    if (v1 != 0) v2 = BYTE;",
            "    if (sub_2600(rdi, BYTE) != 0) return 1;",
            "    return BYTE;",
            "    return BYTE != 0;",
            "    *(uint8_t*)(rsi + 0x40) = BYTE;",
            "    sub_2500(rdi, BYTE);",
        ] {
            let shown = shown(&read.replace("BYTE", byte));
            assert!(shown.contains("*(uint8_t*)&s->flag"), "{read}: {shown}");
        }
    }

    /// C takes a `bool` to be 0 or 1, the code tests its byte: where a call or
    /// a store may have left another one the text says what it rests on. Of
    /// `union twin` the source may ask for the byte, which is no `bool`.
    #[test]
    fn a_condition_says_that_it_takes_a_bool_to_be_kept() {
        const FLAG: &str = "    if (*(uint8_t*)(rdi + 0x30) != 0) return 1;";
        const TWIN: &str = "    if (*(uint8_t*)(rsi + 4) != 0) return 1;";
        const STORE: &str = "    *(uint32_t*)(rdx + 8) = v1;";
        const CALL: &str = "    sub_2600(3);";
        for (lines, read, clause) in [
            ([STORE, FLAG], "s->flag", Some(BOOL_COVERED)),
            ([CALL, FLAG], "s->flag", Some(BOOL_KEPT)),
            ([FLAG, STORE], "s->flag", None),
            (["    ;", FLAG], "s->flag", None),
            (
                ["    *(uint32_t*)(rdx + 8) = sub_2600(3);", FLAG],
                "s->flag",
                Some(BOOL_COVERED),
            ),
            (
                [STORE, "    v1 = *(uint8_t*)(rdi + 0x30);"],
                "*(uint8_t*)&s->flag",
                None,
            ),
            ([STORE, TWIN], "*(uint8_t*)&h->u.b", None),
            (["    ;", TWIN], "*(uint8_t*)&h->u.b", None),
            ([CALL, TWIN], "*(uint8_t*)&h->u.b", None),
        ] {
            let texts = [
                "uint64_t sub_1000(uint64_t rdi, uint64_t rsi, uint64_t rdx) {",
                "    uint64_t v1;",
                lines[0],
                lines[1],
                "}",
            ];
            let applied = rec_applied(
                &[
                    (
                        "0x1000",
                        "unsigned long own(struct rec *s, struct has *h, unsigned char *p)",
                    ),
                    ("0x2600", "int note(int k)"),
                ],
                &texts,
            );
            let shown = edited(&texts, &applied).join("\n");
            assert!(shown.contains(&format!("({read}")) || shown.contains(&format!("= {read}")));
            let said: Vec<&str> = (applied.edits.iter().flatten())
                .flat_map(|edit| [BOOL_KEPT, BOOL_COVERED].map(|it| (it, edit.text.matches(it))))
                .flat_map(|(it, found)| found.map(move |_| it))
                .collect();
            assert_eq!(said, clause.into_iter().collect::<Vec<_>>(), "{shown}");
        }
    }

    /// The source of each is a call that stores its last argument's byte
    /// where the first one points, `put((uint8_t *)&s->on, a)`, in the ways
    /// gcc and cl compile the address: the callee takes it as an integer, it
    /// is that of a global, at a variable index, one of two, or held in a
    /// variable. The function reads the byte after it.
    #[test]
    fn a_bool_a_callee_may_have_covered_is_read_as_the_byte() {
        let shown = |lines: &[&str], read: &str| {
            let mut texts = vec!["uint64_t sub_1000(uint64_t rdi, uint64_t rsi, uint32_t rdx) {"];
            texts.push("    uint64_t v1;");
            texts.extend(lines);
            texts.push(read);
            texts.push("}");
            let (shown, unproven) = rec_texts(
                &[
                    (
                        "0x1000",
                        "unsigned long own(struct rec *s, struct rec *n, int a)",
                    ),
                    ("0x2200", "void puti(unsigned long to, int byte)"),
                    ("0x2300", "void put(unsigned char *to, int byte)"),
                    ("0x2400", "void any(void *to, int byte)"),
                    ("0x2500", "void look(struct rec *s, int k)"),
                    ("0x2600", "void count(int k, unsigned char byte)"),
                ],
                &texts,
            );
            assert_eq!(unproven, None, "{lines:?}");
            shown[lines.len() + 1].clone()
        };
        let read = "    v1 = *(uint8_t*)(rdi + 0x30);";
        let byte = "    v1 = *(uint8_t*)&s->flag;";
        for lines in [
            &["    sub_2200(rdi + 0x30, rdx);"][..],
            &["    sub_2200((uint64_t)rdi + 0x30, rdx) /* arguments inferred */;"],
            &["    sub_2200(rdi=rdi + 0x30, rsi=rdx);"],
            &["    sub_2300(rdi + (uint64_t)(rdx & 1) + 0x30, rdx);"],
            &["    sub_2300(rdi + 0x28 + rdx, 2);"],
            &["    sub_2300(((rdx & 1) != 0 ? rdi : rsi) + 0x30, rdx >> 1);"],
            &["    sub_2300((rdx & 1) != 0 ? rdi + 0x30 : rsi + 0x31, rdx);"],
            // gcc -O0, and a loop.
            &["    uint64_t v2 = rdi + 0x30;", "    sub_2200(v2, rdx);"],
            &[
                "    uint64_t v2 = rdi;",
                "    uint64_t v3 = v2 + 0x30;",
                "    sub_2400(v3, rdx);",
            ],
            &[
                "    uint64_t v2 = rdi + 0x20;",
                "    do { sub_2300(v2, rdx); v2 = v2 + 1; } while (v2 != rdi + 0x34);",
            ],
            &[
                "    uint64_t v2 = rdi + 0x20;",
                "    sub_2300(v2, rdx);",
                "    v2 += 8;",
            ],
            &["    ((*(uint64_t*)(rsi + 0x18))(rdi + 0x30, rdx));"],
            &["    sub_9000((uint64_t)(rdx & 1) + rdi + 0x30, rdx);"],
            // `put(s->up, a)`: it may point to the flag.
            &["    sub_2300(*(uint64_t*)(rdi + 0x10), rdx);"],
            &["    sub_9000(rdi + (uint64_t)(uint32_t)((int32_t)rdx <= 3 ? 0x30 : 0x31), rdx);"],
        ] {
            assert_eq!(shown(lines, read), byte, "{lines:?}");
        }
        for lines in [
            // As the object it is, and nothing of it.
            &["    sub_2500(((rdx & 1) != 0 ? rdi : rsi), rdx);"][..],
            &["    uint64_t v2 = rdi;", "    sub_2500(v2, rdx);"],
            &["    sub_2600(rdx, *(uint8_t*)(rdi + 0x31));"],
            &["    sub_2200(rdi - rsi, rdx);"],
            &["    sub_2200(rdx + 0x30, rdx);"],
        ] {
            assert_eq!(shown(lines, read), "    v1 = s->flag;", "{lines:?}");
        }
        // `kept_rec`'s own, and one only a store through `s` reaches.
        let read = "    v1 = *(uint8_t*)&g_5040 /* 0x5040 */;";
        let global = |line: &str| shown(&[line], read);
        for line in [
            "    sub_2300(&g_5040 /* 0x5040 */, rdx);",
            "    sub_2200(&g_5038 /* 0x5038 */, rdx);",
            "    sub_2300(&kept_flag /* 0x5040 */, rdx);",
            "    sub_2300(&g_5010 + rdx, 2);",
            // `memset(&kept_rec.flag, a, 8)` through a jump without a name.
            "    sub_9000(&g_5040 /* 0x5040 */, rdx, 8);",
            "    sub_9000(&g_5038 /* 0x5038 */, rdx, 16);",
            "    sub_9000(0x5040, rdx);",
            "    sub_2300(0x5010 + rdx, 2);",
        ] {
            assert_eq!(
                global(line),
                "    v1 = *(uint8_t*)&kept_rec.flag;",
                "{line}"
            );
        }
        for line in [
            "    sub_2200(&g_5044 /* 0x5044 */, rdx);",
            "    sub_2300(&g_5000 /* 0x5000 */, rdx);",
        ] {
            assert_eq!(global(line), "    v1 = kept_rec.flag;", "{line}");
        }
    }

    /// `own(s, h, p)` with the lines, and whether it says what it takes the
    /// `_Bool`s to hold after a call.
    fn bool_after(lines: &[&str]) -> (Vec<String>, bool) {
        let mut texts = vec!["uint64_t sub_1000(uint64_t rdi, uint64_t rsi, uint64_t rdx) {"];
        texts.push("    uint64_t v1;");
        texts.extend(lines);
        texts.push("}");
        let applied = rec_applied(
            &[
                (
                    "0x1000",
                    "unsigned long own(struct rec *s, struct has *h, unsigned char *p)",
                ),
                ("0x2300", "void put(unsigned char *to, int byte)"),
                ("0x2400", "void any(void *to, int byte)"),
                ("0x2410", "void see(const unsigned char *from, int byte)"),
                ("0x2500", "void look(struct rec *s, int k)"),
                ("0x2600", "int note(int k)"),
                ("0x2710", "void putu(union twin *u, int byte)"),
                ("0x2720", "void putp(struct part *u, int byte)"),
                ("0x2730", "void fill(struct val v, int byte)"),
            ],
            &texts,
        );
        assert_eq!(applied.unproven, None, "{lines:?}");
        let says = applied
            .edits
            .iter()
            .flatten()
            .any(|edit| edit.text.contains(BOOL_KEPT));
        (edited(&texts, &applied), says)
    }

    /// The callee is C that stores 2 in the byte of a `_Bool` through what
    /// it is handed or finds, and the function that asks `byte == 1` after
    /// it was compiled from a read of the byte. gcc and MSVC make the same
    /// load of both.
    #[test]
    fn a_bool_is_the_byte_whatever_the_callee_takes_its_address_as() {
        let read = "    return *(uint8_t*)(rdi + 0x30) == 1 ? 7 : 9;";
        let byte = "    return *(uint8_t*)&s->flag == 1 ? 7 : 9;";
        for lines in [
            // `putp((struct part *)&s->flag, 2)`
            &["    sub_2720(rdi + 0x30, 2);"][..],
            // `fill((struct val){(uint8_t *)&s->idx, 5}, 2)`, in registers
            // and as MSVC passes it.
            &["    sub_2730(rdi + 0x2c, 5, 2);"],
            &[
                "    *(uint64_t*)(rsp - 0x18) = (uint64_t)rdi + 0x2c;",
                "    sub_2730(rsp - 0x18, 2);",
            ],
            // `gp = (uint8_t *)&s->flag; note(2);`
            &[
                "    g_6000 /* 0x6000 */ = (uint64_t)rdi + 0x30;",
                "    sub_2600(2);",
            ],
            // `put(p, 2)`, `put(s->up, 2)`
            &["    sub_2300(rdx, 2);"],
            &["    sub_2300(*(uint64_t*)(rdi + 0x10), 2);"],
        ] {
            let mut all = lines.to_vec();
            all.push(read);
            let (shown, says) = bool_after(&all);
            assert_eq!(shown[lines.len() + 1], byte, "{lines:?}");
            assert!(!says, "{lines:?}");
        }
        // The other member of the union may be the one the source reads,
        // whoever wrote it.
        let read = "    return *(uint8_t*)(rsi + 4) == 1 ? 7 : 9;";
        for lines in [&["    sub_2710(rsi + 4, 2);"][..], &["    v1 = 3;"]] {
            let mut all = lines.to_vec();
            all.push(read);
            let (shown, _) = bool_after(&all);
            assert_eq!(
                shown[lines.len() + 1],
                "    return *(uint8_t*)&h->u.b == 1 ? 7 : 9;",
                "{lines:?}"
            );
        }
        let (shown, _) = bool_after(&["    return *(uint8_t*)(rsi + 5) == 1 ? 7 : 9;"]);
        assert!(shown[1].contains("h->plain == 1"), "{shown:?}");
    }

    /// `s.idx` of a reference is the `int` that `s->idx` of a pointer is, and
    /// `k`, which the header makes an `int`, still wraps in a product.
    #[test]
    fn the_readable_view_converts_the_members_of_a_reference_as_those_of_a_pointer() {
        for (prototype, member) in [
            ("unsigned long own(struct rec *s, int k)", "s->idx"),
            ("unsigned long own(struct rec &s, int k)", "s.idx"),
        ] {
            let texts = [
                "uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {",
                "    if ((int32_t)*(uint32_t*)(rdi + 0x2c) > 0) return 1;",
                "    uint32_t v1 = rsi * 8;",
                "    uint32_t v2 = *(uint32_t*)(rdi + 0x2c) * 3;",
                "    return v1 + v2;",
                "}",
            ];
            let lines: Vec<SourceLine> = texts
                .iter()
                .map(|text| crate::types::flow::tests::stored(text, None))
                .collect();
            let applied = rec_applied_in(&[("0x1000", prototype)], &lines, Some(&Readable));
            assert_eq!(applied.unproven, None);
            let shown = edited(&texts, &applied);
            assert_eq!(shown[0], format!("    if ({member} > 0) return 1;"));
            assert_eq!(shown[1], "    uint32_t v1 = k * 8u;");
            assert_eq!(shown[2], format!("    uint32_t v2 = {member} * 3u;"));
        }
    }

    /// A callee may find the object in ways the text does not show. A
    /// `_Bool` is still one after it, and the text says it is taken so; one
    /// no call comes before needs no such word.
    #[test]
    fn a_bool_read_after_a_call_says_what_it_takes() {
        const READ: &str = "    v1 = *(uint8_t*)(rdi + 0x30);";
        const CALL: &str = "    sub_2600(2);";
        for (lines, expected) in [
            (&[READ, CALL][..], false),
            (&["    v1 = 3;", READ], false),
            (&[CALL, READ], true),
            (&["    sub_2500(rdi, 2);", READ], true),
            (&["    sub_2400(rdx, 2);", READ], true),
            (&["    sub_2410(rdx, 2);", READ], true),
            (&["    v1 = (*(uint64_t*)(rdi + 0x18))(2);", READ], true),
            (&["    sub_2600(*(uint8_t*)(rdi + 0x30));"], false),
            // A branch that returns, and one that does not.
            (
                &["    if (rdx == 0) {", CALL, "    return 1;", "    }", READ],
                false,
            ),
            (
                &["    if (rdx == 0) {", CALL, "    v1 = 1;", "    }", READ],
                true,
            ),
            (&["    if (rdx == 0) return sub_2600(2);", READ], false),
            (&["    if (sub_2600(2) == 0) return 1;", READ], true),
            (
                &["    if (rdx == 0) {", CALL, "    } else {", READ, "    }"],
                false,
            ),
            (
                &[
                    "    if (rdx == 0) {",
                    CALL,
                    "    } else {",
                    "    v1 = 1;",
                    "    }",
                    READ,
                ],
                true,
            ),
            (
                &[
                    "    if (rdx == 0) {",
                    CALL,
                    "    } else if (*(uint8_t*)(rdi + 0x30) != 0) {",
                    "    v1 = 1;",
                    "    }",
                ],
                false,
            ),
            // The next time around, and out of a loop.
            (&["    while (rdx != v1) {", READ, CALL, "    }"], true),
            (
                &[
                    "    do {",
                    CALL,
                    "    } while (*(uint8_t*)(rdi + 0x30) != 0);",
                ],
                true,
            ),
            (
                &[
                    "    while (true) {",
                    CALL,
                    "    if (rdx == 0) break;",
                    "    return 1;",
                    "    }",
                    READ,
                ],
                true,
            ),
            (
                &[
                    "    while (true) {",
                    "    if (rdx == 0) {",
                    READ,
                    "    } else {",
                    CALL,
                    "    }",
                    "    }",
                ],
                true,
            ),
            (
                &[
                    "    goto L1;",
                    "    L2:",
                    READ,
                    "    return 1;",
                    "    L1:",
                    CALL,
                    "    goto L2;",
                ],
                true,
            ),
        ] {
            let (shown, says) = bool_after(lines);
            assert!(shown.join("\n").contains("s->flag"), "{shown:?}");
            assert!(!shown.join("\n").contains("&s->flag"), "{shown:?}");
            assert_eq!(says, expected, "{lines:?}");
        }
    }

    /// g++: `try { return f(s); } catch (...) { put(&s->flag); return
    /// *(uint8_t *)&s->flag == 1; }`. The routine of a landing pad is
    /// entered from the call that threw, also where the text returns what
    /// that call gives, and no token names what the routine calls.
    #[test]
    fn a_landing_pad_reads_a_bool_after_the_call_that_threw() {
        const READ: &str = "    v1 = *(uint8_t*)(rdi + 0x30);";
        let shown = |pad: &[&str]| {
            let mut texts = vec!["uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {"];
            texts.push("    uint64_t v1;");
            texts.push("    try { // catch-all region 1");
            texts.push("        return sub_2600(2);");
            texts.push("    } catch (...) {");
            texts.push("        __continue_in(landing_pad_1040); // rdx = 1");
            texts.push("    }");
            texts.push("}");
            texts.push("// landing pad 0x1040 (catch or filter, catch-all region 1): a routine");
            texts.push("void landing_pad_1040() {");
            texts.extend(pad);
            texts.push("    __continue_in_body(0x1020); // rax = v1");
            texts.push("}");
            let lines: Vec<SourceLine> = texts
                .iter()
                .enumerate()
                .map(|(index, text)| {
                    let mut line = crate::types::flow::tests::stored(text, None);
                    if index > 7 {
                        line.tokens.retain(|token| {
                            !matches!(token.kind, TokenKind::Function | TokenKind::Import)
                        });
                    }
                    line
                })
                .collect();
            let applied = rec_applied_to(
                &[
                    ("0x1000", "int own(struct rec *s, struct rec *n)"),
                    ("0x2600", "int note(int k)"),
                ],
                &lines,
            );
            let says = applied
                .edits
                .iter()
                .flatten()
                .any(|edit| edit.text.contains(BOOL_KEPT));
            (edited(&texts, &applied).join("\n"), says)
        };
        let (text, says) = shown(&[READ]);
        assert!(text.contains("v1 = s->flag;"), "{text}");
        assert!(says, "{text}");
        let (text, says) = shown(&["    set(rdi, 2);", READ]);
        assert!(text.contains("v1 = s->flag;"), "{text}");
        assert!(says, "{text}");
        // The address of the byte, handed over as something not known.
        let (text, _) = shown(&["    put(rdi + 0x30, 2);", READ]);
        assert!(text.contains("v1 = *(uint8_t*)&s->flag;"), "{text}");
        let (_, says) = shown(&["    v1 = 3;"]);
        assert!(!says);
        // Back in the body, after what the text says returns.
        let (_, says) = bool_after(&[
            "    try { // catch-all region 1",
            "        return sub_2600(2);",
            "    } catch (...) {",
            "        __continue_in(landing_pad_1040); // rdx = 1",
            "    }",
            READ,
        ]);
        assert!(says);
    }

    /// To a compiler a `_Bool` it loads is 0 or 1: code that asks whether it
    /// is 2, or for its other bits, is compiled from a read of the byte,
    /// whatever wrote it.
    #[test]
    fn a_bool_no_compiler_reads_as_one_is_read_as_the_byte() {
        let byte = "*(uint8_t*)&s->flag";
        let load = "*(uint8_t*)(rdi + 0x30)";
        for (line, raw) in [
            ("return @ == 2;", true),
            ("return @ != 2 ? 7 : 9;", true),
            ("return (uint32_t)@ > 1;", true),
            ("return (@ & 4) != 0;", true),
            ("return @ >> 1;", true),
            ("if (*(int8_t*)(rdi + 8) == 0 && @ == 0xff) return 1;", true),
            ("return @ == 0;", false),
            ("return @ != 1;", false),
            ("return @ >= 1;", false),
            ("return @ < 1;", false),
            ("return @ & 1;", false),
            ("return @ ^ 1;", false),
            ("return (@ & 0x1f) == 3;", true),
            ("return (uint32_t)rsi >> ((uint32_t)@ & 0x1f);", false),
            (
                "return (uint32_t)rsi << ((uint32_t)(uint8_t)(@ & 0x1f) & 0x1f);",
                false,
            ),
            ("return __x86_shift_left8(rsi, (uint8_t)(@ & 0x1f));", false),
            ("return (uint64_t)@ << 2;", false),
            ("return @ * 5;", false),
            ("return @ + 2;", false),
            ("return rdx == 2 && @;", false),
            ("return rsi + @ == 2;", false),
            ("return @ + rsi == 2;", false),
        ] {
            let (shown, unproven) = returned_as(
                "unsigned long",
                &[&format!("    {}", line.replace('@', load))],
            );
            assert_eq!(unproven, None, "{line}");
            assert_eq!(shown.join("\n").contains(byte), raw, "{line}: {shown:?}");
        }
        for (test, raw) in [
            ("    if (v1 == 2) return 1;", true),
            ("    if ((uint8_t)v1 > 1) return 1;", true),
            ("    switch (v1) {", true),
            ("    if (v1 != 0) return 1;", false),
            ("    if (v11 == 2) return 1;", false),
            ("    if (p->v1 == 2) return 1;", false),
        ] {
            let (shown, _) = returned_as(
                "unsigned long",
                &[
                    &format!("    uint64_t v1 = (uint64_t){load};"),
                    test,
                    "    return 0;",
                ],
            );
            assert_eq!(shown.join("\n").contains(byte), raw, "{test}: {shown:?}");
        }
    }

    /// The function returns a value and the text says it does not know
    /// which: `int f(int k) { int t = g; put(k); return t; }` where gcc
    /// keeps `t` in RAX over a callee it knows to leave it there, or half of
    /// a `struct both`.
    #[test]
    fn a_text_without_the_result_is_partial() {
        let unproven = |ret: &str, note: &str, body: &[&str]| {
            let own = format!("{ret} own(struct rec *s, struct rec *n)");
            let mut texts = Vec::new();
            if !note.is_empty() {
                texts.push(note);
            }
            texts.push("uint64_t sub_1000(uint64_t rdi, uint64_t rsi) {");
            texts.extend(body);
            texts.push("}");
            rec_texts(
                &[
                    ("0x1000", own.as_str()),
                    ("0x2600", "struct both both(struct rec *s)"),
                    ("0x2700", "void note(int x)"),
                ],
                &texts,
            )
            .1
        };
        let nothing = "// return type: unknown (void, or its first double argument unchanged)";
        let pair = "// return type: unknown (XMM0:XMM1 may hold a two-register result; XMM0 may \
                    hold a double result)";
        let call = &["    sub_2700(3);"][..];
        let value = &["    return *(uint64_t*)(rdi + 8);"][..];
        assert_eq!(unproven("int", nothing, call), Some(NO_RESULT_SHOWN));
        assert_eq!(
            unproven("struct rec *", nothing, call),
            Some(NO_RESULT_SHOWN)
        );
        assert_eq!(unproven("void", nothing, call), None);
        // `int f(int a) { for (;;) put(a); }`, and one that ends in `exit`.
        let never = "// return type: unknown (never returns)";
        assert_eq!(unproven("int", never, call), None);
        assert_eq!(unproven("struct both", never, call), None);
        // A function that never returns states nothing about a type.
        assert_eq!(unproven("int", "", call), None);
        assert_eq!(unproven("int", nothing, value), None);
        assert_eq!(unproven("struct both", pair, value), Some(HALF_RESULT));
        assert_eq!(unproven("struct one", pair, value), None);
        // Which integer registers a callee of a float takes is not known;
        // the text is what the code computes all the same.
        let float = &["    sub_2100(?, /*double*/ rsi) /* arguments inferred */;"];
        assert_eq!(unproven("void", "", float), None);
    }

    /// Every assignment and update of a line, by what it writes.
    #[test]
    fn the_stores_of_a_line_are_found_at_any_depth() {
        let found = |code: &str| -> Vec<(String, String, String)> {
            stores(code)
                .iter()
                .map(|store| {
                    (
                        code[store.place.0..store.place.1].to_owned(),
                        store.operator.to_owned(),
                        code[store.value.0..store.value.1].to_owned(),
                    )
                })
                .collect()
        };
        for (code, expected) in [
            ("    *p = v1;", &[("*p", "=", "v1")][..]),
            ("    v1 = f(rdi=v2, 3);", &[("v1", "=", "f(rdi=v2, 3)")]),
            ("    uint64_t v1 = v2;", &[]),
            ("    struct s_1 *v1 = v2;", &[]),
            (
                "    if (a <= b && c == d) *(uint32_t*)(p + 4) <<= 3;",
                &[("*(uint32_t*)(p + 4)", "<<=", "3")],
            ),
            ("    } while ((v1 = p->x) != 0);", &[("v1", "=", "p->x")]),
            (
                "    for (i = 0; i < 4; i++) p[i] = q[i];",
                &[("i", "=", "0"), ("p[i]", "=", "q[i]"), ("i", "++", "")],
            ),
            (
                "    x ? (*a = 1) : (*b = 2);",
                &[("*a", "=", "1"), ("*b", "=", "2")],
            ),
            (
                "    case 3: *a = *b = 1;",
                &[("*a", "=", "*b = 1"), ("*b", "=", "1")],
            ),
            ("    else --*p;", &[("*p", "--", "")]),
        ] {
            let expected: Vec<(String, String, String)> = expected
                .iter()
                .map(|(a, b, c)| ((*a).to_owned(), (*b).to_owned(), (*c).to_owned()))
                .collect();
            assert_eq!(found(code), expected, "{code}");
        }
    }

    /// The text declares a pointer it keeps as an integer or as a pointer
    /// to another structure, neither of which has the member: it is
    /// converted, by the name the text shows it by (`kept`, a frame slot
    /// the debug information names).
    #[test]
    fn a_member_is_read_through_a_pointer_of_its_type() {
        let (shown, _) = returned_as(
            "unsigned long",
            &[
                "    uint64_t local_10;",
                "    local_10 = sub_2100(rdi);",
                "    return *(uint64_t*)(local_10 + 0x18);",
            ],
        );
        assert_eq!(shown[1], "    kept = next(s);");
        assert_eq!(shown[2], "    return ((struct rec *)kept)->ul;");
    }
}
