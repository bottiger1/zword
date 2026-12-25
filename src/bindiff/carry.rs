//! Which function of the new build stands for a function of the old one, and
//! how far that can be relied on, for what is saved about the old build's
//! functions (see [`crate::annotations::carry`]).
//!
//! A pair of the diff says that two functions correspond as well as anything
//! in the files tells. That is not always enough to put a name on one: of
//! two functions with the same code only their order in the image tells
//! which is which, and one may be gone. So a pair counts as
//!
//! - [`Trust::Sure`] where its code is identical and something tells the
//!   function from every other one: a name both builds observe, an import, a
//!   slot of a class's virtual table, code no other function of either build
//!   has, or the same code with references of its own to what is told apart
//!   itself (see [`anchored`]). Without a name, an import or a slot, one of its
//!   callers must be one of the old one's.
//! - [`Trust::Check`] where the function is very likely the one, and its code
//!   differs or is not proven the same.
//! - [`Trust::None`] where address order, a caller or likeness alone made the
//!   pair, or nothing did.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use iced_x86::{Instruction, Mnemonic};
use serde_json::Value;

use super::{
    Prepared, Which,
    features::{Features, Isa, RefKind, sequence_hash},
    matcher::{Identity, Pair, Resolver, basis, source},
    prepare, shifts, weak_pairs,
};
use crate::{
    function_index::{Containing, FunctionIndex},
    image::Image,
    onecall::Session,
};

/// Rounds in which functions told apart tell others apart. Those a further
/// round would reach stay unproven.
const MAX_ROUNDS: usize = 16;
/// Candidates named for a function without a counterpart.
const MAX_CANDIDATES: usize = 8;
/// Up to this many instructions, code that differs from another function's by
/// its numbers alone is not relied on (see [`Side::alone`]).
const SHORT_CODE: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Trust {
    Sure,
    Check,
    None,
}

/// What stands for a function in the new build.
#[derive(Debug, Clone)]
pub(crate) struct Counterpart {
    /// Why the pair is not sure; empty where it is.
    pub reason: &'static str,
    /// The function's entry in the new build, where a pair was relied on.
    pub address: Option<u64>,
    /// Without one: entries it may be.
    pub candidates: Vec<u64>,
    /// `identical`, `same_code` or `changed`, of a pair.
    pub class: Option<&'static str>,
    pub basis: Option<&'static str>,
    pub evidence: Vec<&'static str>,
    pub similarity: Option<u16>,
}

impl Counterpart {
    fn none(reason: &'static str, candidates: Vec<u64>) -> Self {
        Self {
            reason,
            address: None,
            candidates,
            class: None,
            basis: None,
            evidence: Vec::new(),
            similarity: None,
        }
    }

    /// Whether both functions are the same instructions, relocated operands
    /// and what they refer to aside.
    pub fn same_instructions(&self) -> bool {
        self.address.is_some() && matches!(self.class, Some("identical" | "same_code"))
    }
}

/// The diff of two builds, asked for one old function at a time.
pub(crate) struct Carrier {
    prepared: Prepared,
    /// By pair.
    counterparts: Vec<(Trust, &'static str)>,
    /// The new functions of the ambiguous group an old function is in.
    groups: HashMap<u32, usize>,
}

impl Carrier {
    /// The diff of the two builds; the reply to give instead where it is not
    /// ready or the builds are not compared.
    pub fn new(
        old: &Session<'_>,
        new: &Session<'_>,
        use_names: bool,
    ) -> Result<std::result::Result<Self, Value>> {
        let prepared = match prepare(old, new, use_names)? {
            Ok(prepared) => *prepared,
            Err(reply) => return Ok(Err(reply)),
        };
        let indexes = [&*prepared.old_index, &*prepared.new_index];
        let weak = if use_names {
            weak_pairs(&prepared.diff, [old, new], indexes)
        } else {
            HashSet::new()
        };
        let counterparts = judge(&prepared, &weak);
        let groups = prepared
            .diff
            .groups
            .iter()
            .enumerate()
            .flat_map(|(at, (olds, _))| olds.iter().map(move |old| (*old, at)))
            .collect();
        Ok(Ok(Self {
            prepared,
            counterparts,
            groups,
        }))
    }

    pub fn diff_id(&self) -> &str {
        &self.prepared.diff.id
    }

    /// Why the diff is partial; empty where it is complete.
    pub fn causes(&self) -> &[String] {
        &self.prepared.diff.header.causes
    }

    pub fn new_index(&self) -> &FunctionIndex {
        &self.prepared.new_index
    }

    /// The entry of the old function whose extent holds `address`.
    pub fn function_at(&self, address: u64) -> Option<u64> {
        match self.prepared.old_index.containing(address) {
            Containing::Inside(function) => Some(function.address),
            _ => None,
        }
    }

    fn pair(&self, old: u32) -> Option<(usize, &Pair)> {
        let pairs = &self.prepared.diff.pairs;
        let at = pairs.binary_search_by_key(&old, |pair| pair.old).ok()?;
        Some((at, &pairs[at]))
    }

    /// What stands for the old function that starts at `address`.
    pub fn counterpart(&self, address: u64) -> Counterpart {
        let Some(function) = self.prepared.old_index.at_entry(address) else {
            return Counterpart::none("no_function", Vec::new());
        };
        let old = function.ordinal as u32;
        let entry = |new: u32| self.prepared.new_index.function(new as usize).address;
        let Some((at, pair)) = self.pair(old) else {
            return match self.groups.get(&old) {
                Some(group) => {
                    let news = &self.prepared.diff.groups[*group].1;
                    let candidates = news.iter().take(MAX_CANDIDATES).map(|new| entry(*new));
                    Counterpart::none("ambiguous_match", candidates.collect())
                }
                None => Counterpart::none("no_match", Vec::new()),
            };
        };
        let (trust, reason) = self.counterparts[at];
        let new = entry(pair.new);
        Counterpart {
            reason,
            address: (trust != Trust::None).then_some(new),
            candidates: if trust == Trust::None {
                vec![new]
            } else {
                Vec::new()
            },
            class: Some(class(pair)),
            basis: Some(basis::name(pair.basis)),
            evidence: if pair.basis == basis::STRUCTURE {
                source::names(pair.sources)
            } else {
                Vec::new()
            },
            similarity: Some(pair.similarity),
        }
    }

    fn instructions(&self, old: u64, images: [&Image; 2]) -> Option<[Vec<Instruction>; 2]> {
        let bits = match self.prepared.isa {
            Isa::X86 { bits } => bits,
            Isa::Aarch64 => return None,
        };
        let old = self.prepared.old_index.at_entry(old)?.ordinal as u32;
        let (_, pair) = self.pair(old)?;
        let read = |side: usize, features: &Features, ordinal: u32| {
            let mut code = shifts::instructions(images[side], features, ordinal, bits)?;
            // Padding, whose length goes by the address.
            code.retain(|one| !matches!(one.mnemonic(), Mnemonic::Nop | Mnemonic::Int3));
            Some(code)
        };
        Some([
            read(0, &self.prepared.old_features, pair.old)?,
            read(1, &self.prepared.new_features, pair.new)?,
        ])
    }

    /// The new address of the instruction at `address` of the old function
    /// at `function`: the one in the same place, where both functions are
    /// the same instructions one by one.
    pub fn instruction(&self, function: u64, address: u64, images: [&Image; 2]) -> Option<u64> {
        let [old, new] = self.instructions(function, images)?;
        let same = |(old, new)| {
            let (moved, other) = shifts::moved(old, new);
            moved.is_empty() && !other
        };
        if old.len() != new.len() || !old.iter().zip(&new).all(same) {
            return None;
        }
        let at = old.iter().position(|one| one.ip() == address)?;
        Some(new[at].ip())
    }
}

fn class(pair: &Pair) -> &'static str {
    if pair.identical {
        "identical"
    } else if pair.same_code {
        "same_code"
    } else {
        "changed"
    }
}

/// Whether two of the three things a structural match can rest on besides
/// its callers agree: the place between matched neighbours, the shape of the
/// code, and a callee. The callers alone name every function they call.
fn supported(pair: &Pair) -> bool {
    pair.sources & source::SLOT != 0
        || [source::GAP, source::SIGNATURE, source::CALLEE]
            .iter()
            .filter(|bit| pair.sources & **bit != 0)
            .count()
            >= 2
}

fn judge(prepared: &Prepared, weak: &HashSet<u32>) -> Vec<(Trust, &'static str)> {
    let pairs = &prepared.diff.pairs;
    let sides = [
        Side::new(prepared, Which::Old),
        Side::new(prepared, Which::New),
    ];
    let anchored = anchored(pairs, &sides);
    let mut new_of = HashMap::new();
    for pair in pairs {
        new_of.insert(pair.old, pair.new);
    }
    pairs
        .iter()
        .enumerate()
        .map(|(at, pair)| {
            let same = pair.identical || pair.same_code;
            if weak.contains(&(at as u32)) {
                (Trust::None, "weak_match")
            } else if same && !anchored[at] {
                if sides[0].unique(pair.old) && sides[1].unique(pair.new) {
                    (Trust::Check, "short_code")
                } else if supported(pair) {
                    (Trust::Check, "code_not_unique")
                } else {
                    (Trust::None, "code_not_unique")
                }
            } else if !same && pair.basis == basis::STRUCTURE && !supported(pair) {
                (Trust::None, "weak_match")
            } else if !same {
                (Trust::Check, "function_changed")
            } else if pair.same_code {
                (Trust::Check, "same_code_unproven")
            } else if pair.part {
                (Trust::Check, "part_of_function")
            } else if pair.enters_changed {
                (Trust::Check, "enters_changed_code")
            } else if !told_by_data(pair) && !same_callers(pair, &sides, &new_of) {
                (Trust::Check, "other_callers")
            } else {
                (Trust::Sure, "")
            }
        })
        .collect()
}

/// Whether a name, an import or a slot of a class's table made the pair.
fn told_by_data(pair: &Pair) -> bool {
    matches!(
        pair.basis,
        basis::NAME | basis::IMPORT_THUNK | basis::VTABLE_SLOT
    ) || pair.sources & source::SLOT != 0
}

/// What the functions of one build refer to.
struct Side<'a> {
    features: &'a Features,
    resolver: Resolver<'a>,
    /// The hash of a function's instructions, by ordinal.
    code: Vec<u64>,
    /// How many functions have it.
    copies: HashMap<u64, u32>,
    /// The hash of its instructions without their registers and numbers.
    shape: Vec<u64>,
    shapes: HashMap<u64, u32>,
    /// The functions that call or jump to a function, by its ordinal.
    callers: HashMap<u32, Vec<u32>>,
}

impl<'a> Side<'a> {
    fn new(prepared: &'a Prepared, which: Which) -> Self {
        let old = (&prepared.old_features, &*prepared.old_index);
        let new = (&prepared.new_features, &*prepared.new_index);
        let ((features, index), other) = match which {
            Which::Old => (old, new),
            Which::New => (new, old),
        };
        let resolver = Resolver::new(features, index, other.0, other.1);
        let code: Vec<u64> = features
            .functions
            .iter()
            .map(|function| sequence_hash(features.strict_of(function).iter().copied()))
            .collect();
        let mut copies = HashMap::new();
        for hash in &code {
            *copies.entry(*hash).or_default() += 1;
        }
        let shape: Vec<u64> = features
            .functions
            .iter()
            .map(|function| sequence_hash(features.loose_of(function).iter().copied()))
            .collect();
        let mut shapes = HashMap::new();
        for hash in &shape {
            *shapes.entry(*hash).or_default() += 1;
        }
        let mut callers: HashMap<u32, Vec<u32>> = HashMap::new();
        for (ordinal, function) in features.functions.iter().enumerate() {
            for reference in features.references_of(function) {
                if matches!(reference.kind, RefKind::Call | RefKind::Jump)
                    && let Identity::Function(callee) =
                        resolver.identity(reference.kind, reference.target, reference.width)
                    && callee != ordinal as u32
                {
                    callers.entry(callee).or_default().push(ordinal as u32);
                }
            }
        }
        Self {
            features,
            resolver,
            code,
            copies,
            shape,
            shapes,
            callers,
        }
    }

    /// Whether no other function has the code.
    fn unique(&self, ordinal: u32) -> bool {
        self.copies.get(&self.code[ordinal as usize]) == Some(&1)
    }

    /// Whether no other function has the code, and none differs from it by a
    /// number alone where there is little else: such a number is a slot or a
    /// member's offset, and moves with what the class gains, so that the code
    /// becomes another function's.
    fn alone(&self, ordinal: u32) -> bool {
        let at = ordinal as usize;
        self.unique(ordinal)
            && (self.features.functions[at].token_count as usize > SHORT_CODE
                || self.shapes.get(&self.shape[at]) == Some(&1))
    }

    /// What the references of a function name, in order: a function by its
    /// anchored pair, and an import, a text or other constant data, or a
    /// named place by its hash. Zero for what tells nothing apart.
    fn names(&self, ordinal: u32, pair_of: &HashMap<u32, u32>) -> Vec<(u8, u64)> {
        let function = &self.features.functions[ordinal as usize];
        self.features
            .references_of(function)
            .iter()
            .map(|reference| {
                let (kind, target) = (reference.kind, reference.target);
                match self.resolver.identity(kind, target, reference.width) {
                    Identity::Function(callee) if callee == ordinal => (1, 0),
                    Identity::Function(callee) => match pair_of.get(&callee) {
                        Some(pair) => (2, u64::from(*pair)),
                        None => (0, 0),
                    },
                    Identity::Import(name) => (3, name),
                    Identity::String(text) => (4, text),
                    Identity::Other if !reference.indexed => {
                        if let Some(name) = self.resolver.data_name_key(target) {
                            return (5, name);
                        }
                        // Data no program writes and that holds no address,
                        // by its content.
                        match self.features.place_any(target) {
                            Some(place) if !place.writable && place.pointer_count == 0 => {
                                (6, place.content)
                            }
                            _ => (0, 0),
                        }
                    }
                    _ => (0, 0),
                }
            })
            .collect()
    }
}

/// Per pair, whether something tells its functions from every other function
/// of their builds: a name, an import or a slot (see [`told_by_data`]), code
/// no other function has, or, of functions with the same code, references to
/// what is told apart itself that no other of them has.
fn anchored(pairs: &[Pair], sides: &[Side<'_>; 2]) -> Vec<bool> {
    let ends = |pair: &Pair| [pair.old, pair.new];
    let mut anchored: Vec<bool> = pairs
        .iter()
        .map(|pair| {
            let same = pair.identical || pair.same_code;
            let alone = ends(pair)
                .iter()
                .zip(sides)
                .all(|(ordinal, side)| side.alone(*ordinal));
            same && (told_by_data(pair) || alone)
        })
        .collect();
    // The functions that share their code, by it.
    let members: Vec<HashMap<u64, Vec<u32>>> = sides
        .iter()
        .map(|side| {
            let mut members: HashMap<u64, Vec<u32>> = HashMap::new();
            for (ordinal, code) in side.code.iter().enumerate() {
                if !side.alone(ordinal as u32) {
                    members.entry(*code).or_default().push(ordinal as u32);
                }
            }
            members
        })
        .collect();
    for _ in 0..MAX_ROUNDS {
        let mut pair_of = [HashMap::new(), HashMap::new()];
        for (at, pair) in pairs.iter().enumerate() {
            if anchored[at] {
                pair_of[0].insert(pair.old, at as u32);
                pair_of[1].insert(pair.new, at as u32);
            }
        }
        // How many functions of each build have the code and the names.
        let counted: Vec<HashMap<(u64, Vec<(u8, u64)>), u32>> = (0..2)
            .map(|side| {
                let mut counted = HashMap::new();
                for (code, ordinals) in &members[side] {
                    for ordinal in ordinals {
                        let names = sides[side].names(*ordinal, &pair_of[side]);
                        *counted.entry((*code, names)).or_default() += 1;
                    }
                }
                counted
            })
            .collect();
        let mut found = Vec::new();
        for (at, pair) in pairs.iter().enumerate() {
            if anchored[at] || !(pair.identical || pair.same_code) {
                continue;
            }
            let keys: Vec<_> = ends(pair)
                .iter()
                .enumerate()
                .map(|(side, ordinal)| {
                    let code = sides[side].code[*ordinal as usize];
                    (code, sides[side].names(*ordinal, &pair_of[side]))
                })
                .collect();
            let told = keys[0] == keys[1]
                && keys[0].1.iter().any(|(kind, _)| *kind > 1)
                && counted
                    .iter()
                    .zip(&keys)
                    .all(|(counted, key)| counted.get(key).is_none_or(|count| *count == 1));
            if told {
                found.push(at);
            }
        }
        if found.is_empty() {
            break;
        }
        for at in found {
            anchored[at] = true;
        }
    }
    anchored
}

/// Whether a function that calls the old function is paired with one that
/// calls the new one, or none calls either. A function the compiler put into
/// its callers, whose code another function has now, is told by this alone.
fn same_callers(pair: &Pair, sides: &[Side<'_>; 2], new_of: &HashMap<u32, u32>) -> bool {
    let none = Vec::new();
    let old = sides[0].callers.get(&pair.old).unwrap_or(&none);
    let new = sides[1].callers.get(&pair.new).unwrap_or(&none);
    let expected: HashSet<u32> = old
        .iter()
        .filter_map(|caller| new_of.get(caller).copied())
        .collect();
    old.is_empty() && new.is_empty() || new.iter().any(|caller| expected.contains(caller))
}
