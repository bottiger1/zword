//! Which function of the new build stands for a function of the old one, and
//! how far that can be relied on, for what is saved about the old build's
//! functions (see [`crate::annotations::carry`]).
//!
//! A pair of the diff says that two functions correspond as well as anything
//! in the files tells. That is not always enough to put a name on one: of
//! two functions with the same code only their order in the image tells
//! which is which, and one may be gone. So a pair counts as
//!
//! - [`Trust::Sure`] where its code is identical and it has a name of its
//!   own in both builds (see [`super::own_name`]). What the code refers to and its callers prove as much as
//!   can be, but never that (see [`super::proof`]).
//! - [`Trust::Check`] where the function is very likely the one, and its code
//!   differs or is not proven the same.
//! - [`Trust::None`] where address order, a caller or likeness alone made the
//!   pair, or nothing did.

use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
};

use anyhow::Result;
use iced_x86::{Instruction, Mnemonic};
use serde_json::{Value, json};

use super::{
    Prepared,
    features::{Features, Isa},
    globals::{Globals, Place},
    matcher::{Pair, basis, source},
    own_name, prepare,
    proof::{self, Proof, Proved, by_name},
    shifts, weak_pairs,
};
use crate::{
    function_index::{Containing, FunctionIndex},
    image::Image,
    onecall::Session,
};

pub(crate) use super::globals::{CLASS_PROVES_IT, NAME_WITHOUT_USE, SIZE_NOT_SHOWN, USES_PROVE_IT};

/// Candidates named for a function without a counterpart.
const MAX_CANDIDATES: usize = 8;
/// The reason of a pair that what the function refers to, its callers or its
/// place prove, but no name.
pub(crate) const STRUCTURE_PROVES_IT: &str = "proven_by_structure";
/// The reason of a pair with the same name in both builds, where that is a
/// name another function may have.
pub(crate) const ONLY_NAMES_AGREE: &str = "name_is_no_proof";
/// What a function or a place of the data is carried for with nothing in doubt
/// but that no name of its own proves it.
pub(crate) const LIKELY_REASONS: [&str; 7] = [
    STRUCTURE_PROVES_IT,
    MARKED_PROVE_IT,
    ONLY_NAMES_AGREE,
    USES_PROVE_IT,
    NAME_WITHOUT_USE,
    SIZE_NOT_SHOWN,
    CLASS_PROVES_IT,
];
/// The reason of one where pairs that are marked themselves are part of it.
pub(crate) const MARKED_PROVE_IT: &str = "marked_functions_prove_it";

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

/// A displacement from a register that moved between two builds of one
/// function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct MovedMember {
    /// The old displacement.
    pub offset: i64,
    pub delta: i64,
}

impl MovedMember {
    /// The old displacement and the new one, in hex.
    pub fn offsets(&self) -> (String, String) {
        let new = self.offset.wrapping_add(self.delta);
        (shifts::hex(self.offset), shifts::hex(new))
    }
}

/// The diff of two builds, asked for one old function at a time.
pub(crate) struct Carrier {
    prepared: Prepared,
    /// By pair.
    counterparts: Vec<(Trust, &'static str)>,
    /// Whether the code of a pair is the same and it is proven that the one
    /// function is the other, whatever became of the data it uses.
    proven: Vec<bool>,
    /// The new functions of the ambiguous group an old function is in.
    groups: HashMap<u32, usize>,
    /// The names of either build that other files refer to.
    names: [own_name::Globals; 2],
    /// What the functions say of the data, made when it is first asked for.
    globals: OnceCell<Globals>,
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
        let images = match (old.image()?, new.image()?) {
            (Ok((_, old)), Ok((_, new))) => [&**old, &**new],
            (Err(message), _) | (_, Err(message)) => {
                return Ok(Err(json!({ "status": "unsupported", "message": message })));
            }
        };
        let names = if use_names {
            [own_name::globals(old)?, own_name::globals(new)?]
        } else {
            Default::default()
        };
        let own = own_name::proven(&prepared, [&names[0], &names[1]]);
        let (counterparts, proven) = judge(&prepared, &weak, &own, images);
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
            proven,
            groups,
            names,
            globals: OnceCell::new(),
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

    fn globals(&self, images: [&Image; 2]) -> &Globals {
        self.globals.get_or_init(|| {
            let judged: Vec<Option<bool>> = (0..self.counterparts.len())
                .map(|pair| (self.counterparts[pair].0 != Trust::None).then(|| self.settled(pair)))
                .collect();
            Globals::new(&self.prepared, &judged, images)
        })
    }

    /// Whether a pair is proven, or carried without a look of its own: unmarked
    /// or likely.
    fn settled(&self, pair: usize) -> bool {
        let (trust, reason) = self.counterparts[pair];
        self.proven[pair]
            || trust == Trust::Sure
            || trust == Trust::Check && LIKELY_REASONS.contains(&reason)
    }

    /// Where the place of the old build's data at `address` is in the new one.
    pub fn place(&self, address: u64, images: [&Image; 2]) -> Place {
        let names = [&self.names[0], &self.names[1]];
        let settled = |pair: usize| self.settled(pair);
        (self.globals(images)).place(&self.prepared, names, address, &settled, images)
    }

    /// Where the group of virtual tables of `size` bytes at `start` is.
    pub fn table_group(&self, start: u64, size: u64, images: [&Image; 2]) -> Place {
        let settled = |pair: usize| self.settled(pair);
        (self.globals(images)).table_group(&self.prepared, (start, size), &settled, images[1])
    }

    /// The members of the object of `size` bytes at `old` that code uses at
    /// another offset in the one at `new`.
    pub fn moved_in_place(
        &self,
        old: u64,
        size: u64,
        new: u64,
        images: [&Image; 2],
    ) -> Vec<MovedMember> {
        self.globals(images).moved_members(old, size, new)
    }

    /// Whether the new function stands in the slots of virtual tables that the
    /// old one stood in.
    pub fn same_slots(&self, old: u64, new: u64, images: [&Image; 2]) -> bool {
        self.globals(images).same_slots(old, new)
    }

    /// Whether a function of the old build starts at `address`.
    pub fn is_function(&self, address: u64) -> bool {
        self.prepared.old_index.at_entry(address).is_some()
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

    /// The displacements from a register (the stack's aside) that moved in
    /// the old function at `function`: known where its counterpart is the
    /// same instructions one by one but for their operands.
    pub fn moved_members(&self, function: u64, images: [&Image; 2]) -> Vec<MovedMember> {
        let Some([old, new]) = self.instructions(function, images) else {
            return Vec::new();
        };
        if old.len() != new.len() {
            return Vec::new();
        }
        let mut moved: Vec<MovedMember> = old
            .iter()
            .zip(&new)
            .flat_map(|(old, new)| shifts::moved(old, new).0)
            .filter(|(kind, ..)| *kind == shifts::Kind::Member)
            .map(|(_, offset, delta)| MovedMember { offset, delta })
            .collect();
        moved.sort_unstable();
        moved.dedup();
        moved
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

fn same_instructions(prepared: &Prepared, pair: &Pair) -> bool {
    let (old, new) = (&prepared.old_features, &prepared.new_features);
    old.strict_of(&old.functions[pair.old as usize])
        == new.strict_of(&new.functions[pair.new as usize])
}

fn judge(
    prepared: &Prepared,
    weak: &HashSet<u32>,
    own: &[bool],
    images: [&Image; 2],
) -> (Vec<(Trust, &'static str)>, Vec<bool>) {
    let Proved {
        proofs,
        by_marked,
        unique,
    } = proof::prove(prepared, weak, own, images);
    let pairs = prepared.diff.pairs.iter().enumerate();
    let counterparts = pairs
        .map(|(at, pair)| {
            let same = pair.identical || pair.same_code;
            let guessed = !same && pair.basis == basis::STRUCTURE && !supported(pair);
            if guessed || weak.contains(&(at as u32)) {
                (Trust::None, "weak_match")
            } else if !same {
                (Trust::Check, "function_changed")
            } else if by_marked[at] {
                (Trust::Check, MARKED_PROVE_IT)
            } else if proofs[at] == Proof::OtherCallers
                || proofs[at] == Proof::Contradicted
                    && (unique[at] || supported(pair) || by_name(pair))
            {
                (Trust::Check, "other_callers")
            } else if matches!(proofs[at], Proof::None | Proof::Contradicted) {
                if unique[at] {
                    (Trust::Check, "only_numbers_differ")
                } else if supported(pair) {
                    (Trust::Check, "code_not_unique")
                } else {
                    (Trust::None, "code_not_unique")
                }
            } else if pair.same_code {
                (Trust::Check, "same_code_unproven")
            } else if pair.part {
                (Trust::Check, "part_of_function")
            } else if pair.enters_changed {
                (Trust::Check, "enters_changed_code")
            } else if proofs[at] == Proof::SameName {
                (Trust::Check, ONLY_NAMES_AGREE)
            } else if proofs[at] == Proof::Proven {
                (Trust::Check, STRUCTURE_PROVES_IT)
            } else {
                (Trust::Sure, "")
            }
        })
        .collect();
    let pairs = prepared.diff.pairs.iter().enumerate();
    let proven = pairs.map(|(at, pair)| {
        let same = pair.identical || pair.same_code;
        !(pair.part || pair.enters_changed || weak.contains(&(at as u32)))
            && match proofs[at] {
                Proof::Proven => same,
                // That the variable of a function is not beside a named one as
                // before makes the pair a changed one.
                Proof::Named => same || same_instructions(prepared, pair),
                _ => false,
            }
    });
    let proven = proven.collect();
    (counterparts, proven)
}
