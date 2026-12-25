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
//!   function from every other one (see [`proven`]): a name both builds
//!   observe, an import, a slot of a class's virtual table between two whose
//!   functions are told apart themselves, code no other function of either
//!   build has even with its numbers aside (see [`outline`]), or references
//!   of its own to what is told apart. Without a name, an import or a slot,
//!   one of its callers must be one of the old one's.
//!
//!   Code that only a number tells from another function's proves nothing,
//!   whatever its length: a number is a member's offset, a size or an
//!   enumeration's value, and one inserted before it makes the code of each
//!   function that of its neighbour.
//! - [`Trust::Check`] where the function is very likely the one, and its code
//!   differs or is not proven the same.
//! - [`Trust::None`] where address order, a caller or likeness alone made the
//!   pair, or nothing did.

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use iced_x86::{ConditionCode, FlowControl, Instruction, Mnemonic, OpKind};
use serde_json::{Value, json};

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
        let images = match (old.image()?, new.image()?) {
            (Ok((_, old)), Ok((_, new))) => [&**old, &**new],
            (Err(message), _) | (_, Err(message)) => {
                return Ok(Err(json!({ "status": "unsupported", "message": message })));
            }
        };
        let counterparts = judge(&prepared, &weak, images);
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

fn judge(
    prepared: &Prepared,
    weak: &HashSet<u32>,
    images: [&Image; 2],
) -> Vec<(Trust, &'static str)> {
    let pairs = &prepared.diff.pairs;
    let sides = [
        Side::new(prepared, Which::Old, images[0]),
        Side::new(prepared, Which::New, images[1]),
    ];
    let proven = proven(pairs, &sides);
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
            } else if same && proven[at] == Proof::None {
                if sides[0].unique(pair.old) && sides[1].unique(pair.new) {
                    (Trust::Check, "only_numbers_differ")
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
            } else if proven[at] == Proof::Code && !same_callers(pair, &sides, &new_of) {
                (Trust::Check, "other_callers")
            } else {
                (Trust::Sure, "")
            }
        })
        .collect()
}

/// What tells a pair's functions from every other one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proof {
    None,
    /// Their code, or what it refers to.
    Code,
    /// The slot of a class's virtual table.
    Slot,
    /// A call of a function told apart itself, the same in both builds.
    Caller,
    /// A name both builds observe, or an import.
    Name,
}

/// The hash of what is left of a function's code without its numbers, and
/// without what another number makes the compiler write another way: the
/// order of its calls, its branches and the operations on two values. Reads,
/// writes, copies, comparisons and arithmetic with a constant are left out,
/// as an offset, a size or a constant decides how many of them there are and
/// which: `x * 5` is one instruction and `x * 7` two, a comparison with zero
/// is another one than with one, and a structure is copied in as many steps
/// as it has parts.
fn outline(code: &[Instruction]) -> u64 {
    let within = code
        .first()
        .zip(code.last())
        .map_or(0..0, |(first, last)| first.ip()..last.next_ip());
    let mut tokens: Vec<u32> = Vec::new();
    for one in code {
        let mnemonic = one.mnemonic();
        let constant = (0..one.op_count()).any(|at| {
            matches!(
                one.op_kind(at),
                OpKind::Immediate8
                    | OpKind::Immediate8_2nd
                    | OpKind::Immediate16
                    | OpKind::Immediate32
                    | OpKind::Immediate64
                    | OpKind::Immediate8to16
                    | OpKind::Immediate8to32
                    | OpKind::Immediate8to64
                    | OpKind::Immediate32to64
            )
        });
        let zero = one.op_count() >= 2
            && one.op_kind(0) == OpKind::Register
            && one.op_kind(1) == OpKind::Register
            && one.op_register(0) == one.op_register(1);
        let mut repeats = false;
        let token = match one.flow_control() {
            FlowControl::Call | FlowControl::IndirectCall => 1,
            FlowControl::ConditionalBranch => 2,
            FlowControl::UnconditionalBranch if within.contains(&one.near_branch_target()) => {
                continue;
            }
            FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => 3,
            FlowControl::Return => 4,
            _ => {
                use Mnemonic::*;
                match mnemonic {
                    Mov | Movzx | Movsx | Movsxd | Lea | Push | Pop | Nop | Int3 | Endbr64
                    | Cdq | Cqo | Cdqe | Cwde | Cwd | Cbw | Movaps | Movups | Movapd | Movupd
                    | Movdqa | Movdqu | Movss | Movsd | Movd | Movq | Movlps | Movhps | Movlpd
                    | Movhpd | Movlhps | Movhlps | Unpcklps | Unpcklpd | Unpckhps | Unpckhpd
                    | Shufps | Shufpd | Pshufd | Punpckldq | Punpcklqdq | Punpckhqdq | Movsb
                    | Movsw | Movsq | Stosb | Stosw | Stosd | Stosq | Add | Sub | Inc | Dec
                    | Cmp | Test | Bt | Neg | Not => continue,
                    Shl | Shr | Sar | Rol | Ror | And | Or | Imul if constant => continue,
                    Xor if constant || zero => continue,
                    Pxor | Xorps | Xorpd if zero => continue,
                    _ => {
                        repeats = true;
                        match one.condition_code() {
                            ConditionCode::None => 16 + mnemonic as u32,
                            // A conditional move, or a condition's value.
                            _ => 5 + u32::from(one.op_count() == 1),
                        }
                    }
                }
            }
        };
        // One step for each of the parts, however many there are.
        if !(repeats && tokens.last() == Some(&token)) {
            tokens.push(token);
        }
    }
    sequence_hash(tokens.into_iter())
}

/// What the references of a function name (see [`Side::names`]).
type Names = Vec<(u8, u64)>;

/// What the functions of one build refer to.
struct Side<'a> {
    features: &'a Features,
    resolver: Resolver<'a>,
    /// The hash of a function's instructions, by ordinal.
    code: Vec<u64>,
    /// How many functions have it.
    copies: HashMap<u64, u32>,
    /// Its [`outline`].
    outline: Vec<u64>,
    outlines: HashMap<u64, u32>,
    /// The functions that call or jump to a function, by its ordinal.
    callers: HashMap<u32, Vec<u32>>,
}

impl<'a> Side<'a> {
    fn new(prepared: &'a Prepared, which: Which, image: &Image) -> Self {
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
        let outline: Vec<u64> = features
            .functions
            .iter()
            .enumerate()
            .map(|(ordinal, function)| {
                let code = match prepared.isa {
                    Isa::X86 { bits } => {
                        shifts::instructions(image, features, ordinal as u32, bits)
                    }
                    Isa::Aarch64 => None,
                };
                match code {
                    Some(code) => outline(&code),
                    None => sequence_hash(features.loose_of(function).iter().copied()),
                }
            })
            .collect();
        let mut outlines = HashMap::new();
        for hash in &outline {
            *outlines.entry(*hash).or_default() += 1;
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
            outline,
            outlines,
            callers,
        }
    }

    /// Whether no other function has the code.
    fn unique(&self, ordinal: u32) -> bool {
        self.copies.get(&self.code[ordinal as usize]) == Some(&1)
    }

    /// Whether no other function has the code, even with its numbers aside.
    fn alone(&self, ordinal: u32) -> bool {
        self.outlines.get(&self.outline[ordinal as usize]) == Some(&1)
    }

    /// The functions a function refers to, in order.
    fn reached(&self, ordinal: u32) -> Vec<u32> {
        let function = &self.features.functions[ordinal as usize];
        self.features
            .references_of(function)
            .iter()
            .filter_map(
                |one| match self.resolver.identity(one.kind, one.target, one.width) {
                    Identity::Function(callee) => Some(callee),
                    _ => None,
                },
            )
            .collect()
    }

    /// What the references of a function name, in order: a function by its
    /// proven pair, and an import, a text or other constant data, or a named
    /// place by its hash. What tells nothing apart is left out.
    fn names(&self, ordinal: u32, pair_of: &HashMap<u32, u32>) -> Names {
        let function = &self.features.functions[ordinal as usize];
        self.features
            .references_of(function)
            .iter()
            .filter_map(|reference| {
                let (kind, target) = (reference.kind, reference.target);
                match self.resolver.identity(kind, target, reference.width) {
                    Identity::Function(callee) => {
                        pair_of.get(&callee).map(|pair| (1, u64::from(*pair)))
                    }
                    Identity::Import(name) => Some((2, name)),
                    Identity::String(text) => Some((3, text)),
                    Identity::Other if !reference.indexed => {
                        if let Some(name) = self.resolver.data_name_key(target) {
                            return Some((4, name));
                        }
                        // Data no program writes and that holds no address,
                        // by its content. One read by an instruction is a
                        // number as those in code are.
                        let place = self.features.place_any(target)?;
                        (!place.writable
                            && place.pointer_count == 0
                            && !place.short
                            && !place.jump_table
                            && place.width == 0)
                            .then_some((5, place.content))
                    }
                    _ => None,
                }
            })
            .collect()
    }

    /// The table of each class with one table (by the content of its type
    /// information's name and the offset to the top): the function that
    /// starts at each slot's address.
    fn tables(&self) -> HashMap<(u64, i64), Vec<Option<u32>>> {
        let mut tables: HashMap<(u64, i64), Option<Vec<Option<u32>>>> = HashMap::new();
        for vtable in &self.features.vtables {
            let slots = self.features.slots_of(vtable).iter();
            let slots = slots
                .map(|address| Some(self.resolver.index.at_entry(*address)?.ordinal as u32))
                .collect();
            tables
                .entry((vtable.class, vtable.offset_to_top))
                .and_modify(|known| *known = None)
                .or_insert(Some(slots));
        }
        tables
            .into_iter()
            .filter_map(|(class, slots)| Some((class, slots?)))
            .collect()
    }
}

/// Per pair, what tells its functions from every other function of their
/// builds: a name or an import, code no other function has with its numbers
/// aside, references to what is told apart itself that no other function
/// with that code has, a slot of a table next to such functions, or such a
/// function that refers to them in the same place.
fn proven(pairs: &[Pair], sides: &[Side<'_>; 2]) -> Vec<Proof> {
    let ends = |pair: &Pair| [pair.old, pair.new];
    let same = |pair: &Pair| pair.identical || pair.same_code;
    let mut proven: Vec<Proof> = pairs
        .iter()
        .map(|pair| {
            if !same(pair) {
                Proof::None
            } else if matches!(pair.basis, basis::NAME | basis::IMPORT_THUNK) {
                Proof::Name
            } else if ends(pair)
                .iter()
                .zip(sides)
                .all(|(ordinal, side)| side.alone(*ordinal))
            {
                Proof::Code
            } else {
                Proof::None
            }
        })
        .collect();
    let pair_at: HashMap<(u32, u32), usize> = pairs
        .iter()
        .enumerate()
        .map(|(at, pair)| ((pair.old, pair.new), at))
        .collect();
    // The pair in each slot of the classes whose tables are as long in both
    // builds.
    let news = sides[1].tables();
    let tables: Vec<Vec<Option<usize>>> = sides[0]
        .tables()
        .into_iter()
        .filter_map(|(class, olds)| {
            let news = news.get(&class).filter(|news| news.len() == olds.len())?;
            let slots = olds.iter().zip(news);
            Some(
                slots
                    .map(|(old, new)| pair_at.get(&((*old)?, (*new)?)).copied())
                    .collect(),
            )
        })
        .collect();
    // The pairs the functions of a pair refer to, where the same code refers
    // to a pair in each of its places. Where numbers made neighbours of the
    // functions it calls, one place at least does not.
    let reached: Vec<Vec<usize>> = pairs
        .iter()
        .map(|pair| {
            if !same(pair) {
                return Vec::new();
            }
            let olds = sides[0].reached(pair.old);
            let news = sides[1].reached(pair.new);
            if olds.len() != news.len() {
                return Vec::new();
            }
            olds.into_iter()
                .zip(news)
                .map(|ends| pair_at.get(&ends).copied())
                .collect::<Option<Vec<usize>>>()
                .unwrap_or_default()
        })
        .collect();
    for _ in 0..MAX_ROUNDS {
        // One function in a slot between two that are told apart by
        // themselves is the one that was there. Of several in a row, one may
        // be new and another gone.
        let by_itself = |at: Option<&Option<usize>>| match at {
            // The end of the table.
            None => true,
            Some(at) => at.is_some_and(|at| !matches!(proven[at], Proof::None | Proof::Slot)),
        };
        let mut found: Vec<(usize, Proof)> = Vec::new();
        for slots in &tables {
            for (slot, at) in slots.iter().enumerate() {
                if let Some(at) = *at
                    && proven[at] == Proof::None
                    && same(&pairs[at])
                    && by_itself(slot.checked_sub(1).and_then(|before| slots.get(before)))
                    && by_itself(slots.get(slot + 1))
                {
                    found.push((at, Proof::Slot));
                }
            }
        }
        for (at, reached) in reached.iter().enumerate() {
            if proven[at] != Proof::None {
                let open = reached
                    .iter()
                    .filter(|one| proven[**one] == Proof::None && same(&pairs[**one]));
                found.extend(open.map(|one| (*one, Proof::Caller)));
            }
        }
        let mut pair_of = [HashMap::new(), HashMap::new()];
        for (at, pair) in pairs.iter().enumerate() {
            if proven[at] != Proof::None {
                pair_of[0].insert(pair.old, at as u32);
                pair_of[1].insert(pair.new, at as u32);
            }
        }
        // How many functions of each build have the outline and the names.
        let counted: Vec<HashMap<(u64, Names), u32>> = (0..2)
            .map(|side| {
                let mut counted = HashMap::new();
                for (ordinal, outline) in sides[side].outline.iter().enumerate() {
                    if !sides[side].alone(ordinal as u32) {
                        let names = sides[side].names(ordinal as u32, &pair_of[side]);
                        *counted.entry((*outline, names)).or_default() += 1;
                    }
                }
                counted
            })
            .collect();
        for (at, pair) in pairs.iter().enumerate() {
            if !matches!(proven[at], Proof::None | Proof::Slot) || !same(pair) {
                continue;
            }
            let keys: Vec<_> = ends(pair)
                .iter()
                .enumerate()
                .map(|(side, ordinal)| {
                    let outline = sides[side].outline[*ordinal as usize];
                    (outline, sides[side].names(*ordinal, &pair_of[side]))
                })
                .collect();
            if keys[0] == keys[1]
                && !keys[0].1.is_empty()
                && counted
                    .iter()
                    .zip(&keys)
                    .all(|(counted, key)| counted.get(key).is_none_or(|count| *count == 1))
            {
                found.push((at, Proof::Code));
            }
        }
        if found.is_empty() {
            break;
        }
        for (at, proof) in found {
            if proven[at] == Proof::None || proof == Proof::Code {
                proven[at] = proof;
            }
        }
    }
    proven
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
