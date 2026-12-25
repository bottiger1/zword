//! Which pairs of a diff are the same function of the source, as far as the
//! files prove it: for what may be put on the new function without a look
//! (see [`super::carry`]).
//!
//! Code that no other function has is no proof. A member, an enumeration's
//! value or a structure's size that moved makes the code of one function that
//! of its neighbour, and the compiler writes each number in the instructions
//! it likes best, so that neighbours need not even look alike. What proves a
//! pair is built outward from names both builds show, and from functions that
//! nothing calls or a proven one calls, by
//!
//! - what the code refers to that no layout or arithmetic makes: texts,
//!   imports, proven functions, and rare constants (see [`rare`]), where no
//!   other function of like shape refers to the same;
//! - a large control flow far from that of every other function;
//! - a proven caller with the same code whose references are pairs in every
//!   place;
//! - a slot of a virtual table, or a place in the image, between two proven
//!   ones, where nothing beside it could have taken its place.
//!
//! A pair that is not proven proves nothing about another, and neither does a
//! proven one that is marked for something else, such as changed code. A pair
//! that proven callers contradict is not proven, whatever else speaks for it.
//!
//! None of this is more than likely. A size or a count decides which functions
//! the code calls, how often, and how its control flow looks, so code alone
//! never proves a function. A name both builds show can be another function's
//! too, and is as good as the rest as a place to start from. Only a name of its own in both builds does (see
//! [`super::own_name`]), and only that is carried without a mark ([`Proof::Named`]).
//!
//! All of it is done a second time, where every proven pair proves others. What
//! only that proves is kept apart ([`Proved::by_marked`]).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
};

use iced_x86::{FlowControl, Mnemonic, OpKind};

use super::{
    Prepared, Which,
    features::{
        Features, Isa, RefKind, locator_end, mapped_bytes, sequence_hash, string_at, string_hash,
        type_name,
    },
    matcher::{Identity, Pair, Resolver, basis},
    shifts,
};
use crate::image::Image;

/// Rounds in which proven pairs prove others. Those a further round would
/// reach stay unproven.
const MAX_ROUNDS: usize = 64;
/// Functions compared with one that refers to the same; beyond that it is
/// taken to have one of like shape.
const MAX_ALIKE: usize = 128;
/// Steps of control flow from which on a shape can tell a function apart.
const LARGE_FLOW: usize = 20;
/// Steps kept of a control flow. A longer one is no proof.
const MAX_FLOW: usize = 1024;
/// Instructions from which on two functions with the same code are hardly so
/// by chance.
const MIN_LENGTH: u32 = 8;
/// Tables a function may be in to be told by its slots alone.
const MAX_TABLES: usize = 64;
/// Functions between two proven ones that are told by their place.
const MAX_RUN: usize = 64;

/// How far a pair is proven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Proof {
    None,
    /// By its content, but no caller of the old function is known to call the
    /// new one.
    OtherCallers,
    /// Functions matched in both builds refer to one of the two alone.
    Contradicted,
    /// By its content, its callers or its place.
    Proven,
    /// Both builds show the same name, but one that another function may have
    /// (see [`super::own_name`]).
    SameName,
    /// By a name of its own both builds show.
    Named,
}

/// What [`prove`] found, per pair.
pub(super) struct Proved {
    pub proofs: Vec<Proof>,
    /// Whether the pair, not proven, would be and would need no mark if marked
    /// pairs proved others too.
    pub by_marked: Vec<bool>,
    /// Whether no other function of its build has the code of either one.
    pub unique: Vec<bool>,
}

/// What the references of a function are, in order (see [`Side::content`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Name {
    /// A function of the build, by ordinal.
    Function(u32),
    Import(u64),
    Text(u64),
    /// A place a symbol names.
    Place(u64),
    /// The virtual table of a class, by the class's name.
    Table(ClassTable),
    Constant(u64),
}

/// The table of a class by the content of the name its type information
/// gives it, and how far into an object the pointer to it lies.
pub(super) type ClassTable = (u64, i64);

/// The virtual tables of a build by address: whose each is, and its slots.
pub(super) type ClassTables = HashMap<u64, (ClassTable, Vec<u64>)>;

/// What the functions of one build are and refer to.
struct Side<'a> {
    features: &'a Features,
    /// The hash of a function's instructions, by ordinal.
    code: Vec<u64>,
    /// The functions that have it.
    equal: HashMap<u64, Vec<u32>>,
    /// The steps of its control flow: calls, branches, returns.
    flow: Vec<Flow>,
    /// Its instructions, padding aside.
    length: Vec<u32>,
    names: Vec<Vec<Name>>,
    tables: ClassTables,
    /// What [`Self::alike`] found of two functions.
    compared: RefCell<HashMap<(u32, u32), bool>>,
    /// The functions that refer to a text.
    readers: HashMap<u64, u32>,
    /// The functions that call or jump to a function, by its ordinal.
    callers: HashMap<u32, Vec<u32>>,
    /// The functions that take a function's address, by its ordinal.
    takers: HashMap<u32, Vec<u32>>,
}

/// Whether a number of code is neither a size, an offset, a set of flags nor
/// what a compiler makes of a division: a hash, a magic number, a key.
fn rare(value: u64) -> bool {
    let signed = value as i64;
    if value > u64::from(u32::MAX) && signed != i64::from(signed as i32) {
        // Two numbers written at once are no constant of their own.
        let (low, high) = (value as u32, (value >> 32) as u32);
        return rare_word(low) && rare_word(high) && !of_division(value, 64);
    }
    rare_word(value as u32)
}

fn rare_word(value: u32) -> bool {
    let changes = (value ^ (value >> 1)).count_ones();
    let large = value.to_le_bytes().into_iter().filter(|one| *one >= 0x10);
    changes >= 9 && large.count() >= 3 && !of_division(u64::from(value), 32)
}

/// Whether multiplying by `value` divides by some number below 2^20: by the
/// high half of the product, or exactly, by the inverse.
fn of_division(value: u64, bits: u32) -> bool {
    const MAX_DIVISOR: u128 = 1 << 20;
    let mask = if bits == 64 {
        u64::MAX
    } else {
        (1 << bits) - 1
    };
    // A signed division may use the number less 2^bits, and its negation
    // divides by a negative number.
    for value in [value, value.wrapping_neg() & mask] {
        if value & 1 == 1 {
            let mut inverse = value;
            for _ in 0..6 {
                inverse = inverse.wrapping_mul(2_u64.wrapping_sub(value.wrapping_mul(inverse)));
            }
            let inverse = inverse & mask;
            if u128::from(inverse) < MAX_DIVISOR
                || u128::from(inverse.wrapping_neg() & mask) < MAX_DIVISOR
            {
                return true;
            }
        }
        // The multiplier is 2^(bits + shift) / divisor, rounded; the
        // unsigned form may leave out its highest bit.
        for value in [u128::from(value), u128::from(value) + (1_u128 << bits)] {
            for shift in 0..=20 {
                let whole = 1_u128 << (bits + shift);
                let divisor = (whole + value / 2) / value.max(1);
                if (2..MAX_DIVISOR).contains(&divisor)
                    && (value * divisor).abs_diff(whole) <= divisor * 2
                {
                    return true;
                }
            }
        }
    }
    false
}

/// The number floating point code reads: no whole number, power of two or
/// mask, which a count, a size or a conversion gives as well.
fn rare_float(bytes: &[u8]) -> bool {
    let value = match *bytes {
        [a, b, c, d] => f64::from(f32::from_le_bytes([a, b, c, d])),
        [a, b, c, d, e, f, g, h] => f64::from_le_bytes([a, b, c, d, e, f, g, h]),
        _ => return false,
    };
    let size = value.abs();
    let fraction = value.to_bits() << 12;
    (1e-12..1e12).contains(&size) && value.fract() != 0.0 && fraction != 0
}

/// The steps of a control flow, and how many there are of each two in a row.
struct Flow {
    steps: Vec<u8>,
    twos: [u16; 64],
}

impl Flow {
    fn new(steps: Vec<u8>) -> Self {
        let mut twos = [0; 64];
        for two in steps.windows(2) {
            twos[usize::from(two[0] & 7) * 8 + usize::from(two[1] & 7)] += 1;
        }
        Self { steps, twos }
    }
}

/// Whether at most `limit` insertions and removals make one flow into the
/// other. Of long ones that have about the same steps this is not reckoned
/// but taken to be so.
fn near(left: &Flow, right: &Flow, limit: usize) -> bool {
    const LONG: usize = 256;
    let twos = left.twos.iter().zip(&right.twos);
    let apart: usize = twos
        .map(|(left, right)| usize::from(left.abs_diff(*right)))
        .sum();
    // Every insertion or removal changes at most three.
    left.steps.len().abs_diff(right.steps.len()) <= limit
        && apart <= limit * 3
        && (left.steps.len().max(right.steps.len()) > LONG
            || distance(&left.steps, &right.steps, limit).is_some())
}

/// The length of the shortest list of insertions and removals that makes
/// `left` into `right`, or `None` beyond `limit`.
fn distance(left: &[u8], right: &[u8], limit: usize) -> Option<usize> {
    let (rows, columns) = (left.len(), right.len());
    if rows.abs_diff(columns) > limit {
        return None;
    }
    let far = limit + 1;
    let mut row: Vec<usize> = (0..=columns).map(|at| at.min(far)).collect();
    for (at, one) in left.iter().enumerate() {
        let from = at.saturating_sub(limit);
        let to = (at + limit + 1).min(columns);
        let mut before = row[from];
        row[from] = if from == 0 { (at + 1).min(far) } else { far };
        let mut least = row[from];
        for column in from..to {
            let above = row[column + 1];
            row[column + 1] = if *one == right[column] {
                before
            } else {
                (above.min(row[column]) + 1).min(far)
            };
            before = above;
            least = least.min(row[column + 1]);
        }
        if to < columns {
            row[to + 1] = far;
        }
        if least > limit {
            return None;
        }
    }
    (row[columns] <= limit).then_some(row[columns])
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
        let count = features.functions.len();
        let mut side = Self {
            features,
            code: Vec::with_capacity(count),
            equal: HashMap::new(),
            flow: Vec::with_capacity(count),
            length: Vec::with_capacity(count),
            names: Vec::with_capacity(count),
            tables: class_tables(image, features),
            compared: RefCell::default(),
            readers: HashMap::new(),
            callers: HashMap::new(),
            takers: HashMap::new(),
        };
        for (ordinal, function) in features.functions.iter().enumerate() {
            let code = sequence_hash(features.strict_of(function).iter().copied());
            side.equal.entry(code).or_default().push(ordinal as u32);
            side.code.push(code);
            let (flow, length) = control_flow(prepared.isa, image, features, ordinal as u32);
            side.flow.push(Flow::new(flow));
            side.length.push(length);
            let names = side.content(&resolver, image, ordinal as u32);
            let texts: HashSet<u64> = names
                .iter()
                .filter_map(|name| match name {
                    Name::Text(text) => Some(*text),
                    _ => None,
                })
                .collect();
            for text in texts {
                *side.readers.entry(text).or_default() += 1;
            }
            side.names.push(names);
            for reference in features.references_of(function) {
                let users = match reference.kind {
                    RefKind::Call | RefKind::Jump => &mut side.callers,
                    _ => &mut side.takers,
                };
                if let Identity::Function(callee) =
                    resolver.identity(reference.kind, reference.target, reference.width)
                    && callee != ordinal as u32
                {
                    users.entry(callee).or_default().push(ordinal as u32);
                }
            }
        }
        side
    }

    /// What a function refers to that says what it is about: functions,
    /// imports, texts, places with a name of their own and rare numbers. Other
    /// data is left out, as a table of offsets moves with the members.
    fn content(&self, resolver: &Resolver<'_>, image: &Image, ordinal: u32) -> Vec<Name> {
        let function = &self.features.functions[ordinal as usize];
        let references = self.features.references_of(function).iter();
        let mut names: Vec<Name> = references
            .filter_map(|reference| {
                let (kind, target) = (reference.kind, reference.target);
                let identity = resolver.identity(kind, target, reference.width);
                match identity {
                    Identity::Function(callee) => Some(Name::Function(callee)),
                    Identity::Import(name) => Some(Name::Import(name)),
                    // The features take a text for one where nothing else
                    // lies in its place, and leave out what else may be
                    // meant; to tell a function by it, it is read here, so
                    // that both builds give it the same hash.
                    Identity::String(_) | Identity::Other if !reference.indexed => {
                        if let Some((class, _)) = self.tables.get(&target) {
                            return Some(Name::Table(*class));
                        }
                        if let Some(name) = resolver.data_name_key(target) {
                            return Some(Name::Place(name));
                        }
                        // What the features take for a text has no place.
                        let Some(place) = self.features.place_any(target) else {
                            let text =
                                matches!(identity, Identity::String(_)) && reference.width == 0;
                            return text
                                .then(|| string_at(image, target))
                                .flatten()
                                .map(|text| Name::Text(string_hash(&text)));
                        };
                        let width = u64::from(reference.width);
                        if place.writable || place.jump_table {
                            return None;
                        }
                        if width == 0 {
                            let text = string_at(image, target)?;
                            return Some(Name::Text(string_hash(&text)));
                        }
                        if !matches!(width, 4 | 8) {
                            return None;
                        }
                        let bytes = mapped_bytes(image, target, target + width);
                        rare_float(&bytes).then(|| {
                            let value = bytes.iter().rev();
                            Name::Constant(value.fold(0, |all, one| all << 8 | u64::from(*one)))
                        })
                    }
                    _ => None,
                }
            })
            .collect();
        let constants = self.features.constants_of(function).iter();
        names.extend(
            constants
                .filter(|value| rare(**value))
                .map(|value| Name::Constant(*value)),
        );
        names
    }

    /// Whether no other function has the code.
    fn unique(&self, ordinal: u32) -> bool {
        self.equal[&self.code[ordinal as usize]].len() == 1
    }

    /// Whether another number could have made the one function the other.
    fn alike(&self, left: u32, right: u32) -> bool {
        let ends = (left.min(right), left.max(right));
        if let Some(known) = self.compared.borrow().get(&ends) {
            return *known;
        }
        let alike = self.compare(left, right);
        self.compared.borrow_mut().insert(ends, alike);
        alike
    }

    fn compare(&self, left: u32, right: u32) -> bool {
        let (left, right) = (left as usize, right as usize);
        let (short, long) = (
            self.length[left].min(self.length[right]),
            self.length[left].max(self.length[right]),
        );
        if long > short * 3 + 12 {
            return false;
        }
        let (left, right) = (&self.flow[left], &self.flow[right]);
        let limit = (left.steps.len().max(right.steps.len()) * 2 / 5).max(3);
        near(left, right, limit)
    }

    /// Per function of `asked`, whether it has a large control flow that is
    /// far from every other one's.
    fn far_apart(&self, asked: &HashSet<u32>) -> HashSet<u32> {
        let mut by_length: Vec<(usize, u32)> = (0_u32..)
            .zip(&self.flow)
            .filter(|(_, flow)| (LARGE_FLOW * 2 / 3..MAX_FLOW).contains(&flow.steps.len()))
            .map(|(ordinal, flow)| (flow.steps.len(), ordinal))
            .collect();
        by_length.sort_unstable();
        asked
            .iter()
            .copied()
            .filter(|ordinal| {
                let flow = &self.flow[*ordinal as usize];
                let length = flow.steps.len();
                if !(LARGE_FLOW..MAX_FLOW).contains(&length) {
                    return false;
                }
                let is_near = |(other_length, other): &(usize, u32)| {
                    let limit = (*other_length).max(length) * 3 / 10;
                    other != ordinal && near(flow, &self.flow[*other as usize], limit)
                };
                // Those of about the length first, which are the likeliest.
                let from = by_length.partition_point(|(other, _)| *other < length);
                let (shorter, longer) = by_length.split_at(from);
                !longer
                    .iter()
                    .take_while(|(other, _)| *other * 7 / 10 <= length)
                    .any(is_near)
                    && !shorter
                        .iter()
                        .rev()
                        .take_while(|(other, _)| *other >= length * 7 / 10)
                        .any(is_near)
            })
            .collect()
    }

    /// Of each class with one table, the function that starts at each
    /// slot's address.
    fn tables(&self, index: &crate::function_index::FunctionIndex) -> Tables {
        let mut tables: HashMap<ClassTable, Option<Vec<Option<u32>>>> = HashMap::new();
        for (class, slots) in self.tables.values() {
            let slots = slots
                .iter()
                .map(|address| Some(index.at_entry(*address)?.ordinal as u32))
                .collect();
            tables
                .entry(*class)
                .and_modify(|known| *known = None)
                .or_insert(Some(slots));
        }
        tables
            .into_iter()
            .filter_map(|(class, slots)| Some((class, slots?)))
            .collect()
    }
}

type Tables = HashMap<ClassTable, Vec<Option<u32>>>;

/// The virtual tables the code refers to whose type information is there.
pub(super) fn class_tables(image: &Image, features: &Features) -> ClassTables {
    const MAX_SLOTS: u64 = 4096;
    let mut tables: ClassTables = features
        .vtables
        .iter()
        .map(|table| {
            let slots = features.slots_of(table).to_vec();
            (table.address, ((table.class, table.offset_to_top), slots))
        })
        .collect();
    if image.info.format != "pe" || image.info.architecture != "x86_64" {
        return tables;
    }
    let base = image.base_and_tls().0;
    let bytes = |at: u64, count: u64| -> Option<Vec<u8>> {
        let bytes = mapped_bytes(image, at, at.checked_add(count)?);
        (bytes.len() as u64 == count).then_some(bytes)
    };
    let word = |at: u64| Some(u64::from_le_bytes(bytes(at, 8)?.try_into().ok()?));
    let half = |at: u64| Some(u32::from_le_bytes(bytes(at, 4)?.try_into().ok()?));
    let class_at = |target: u64| -> Option<ClassTable> {
        let locator = word(target.checked_sub(8)?)?;
        locator_end(image, base, locator)?;
        let offset = half(locator + 4)?;
        let name = type_name(image, base.checked_add(u64::from(half(locator + 12)?))?)?;
        // The compiler numbers these.
        let numbered = [&b"lambda"[..], b"<unnamed"]
            .iter()
            .any(|part| name.windows(part.len()).any(|at| at == *part));
        (!numbered).then(|| {
            (
                sequence_hash(name.iter().map(|one| u32::from(*one))),
                i64::from(offset),
            )
        })
    };
    let targets: HashSet<u64> = features
        .functions
        .iter()
        .flat_map(|function| features.references_of(function))
        .filter(|one| one.kind == RefKind::Data && one.width == 0 && one.target.is_multiple_of(8))
        .map(|one| one.target)
        .collect();
    for target in targets {
        let Some(class) = class_at(target) else {
            continue;
        };
        let slots = (0..MAX_SLOTS)
            .map(|at| target + at * 8)
            .take_while(|at| *at == target || features.place_any(*at).is_none())
            .map_while(word)
            .take_while(|slot| image.is_executable_address(*slot))
            .collect();
        tables.insert(target, (class, slots));
    }
    tables
}

/// The slots each function is in.
fn slots_of(tables: &Tables) -> HashMap<u32, Vec<(ClassTable, usize)>> {
    let mut slots: HashMap<u32, Vec<(ClassTable, usize)>> = HashMap::new();
    for (class, functions) in tables {
        for (slot, function) in functions.iter().enumerate() {
            if let Some(function) = function {
                slots.entry(*function).or_default().push((*class, slot));
            }
        }
    }
    for slots in slots.values_mut() {
        slots.sort_unstable();
    }
    slots
}

/// The steps of a function's control flow, and how many instructions it has.
/// Which instructions reckon between them, and how many, goes by numbers.
fn control_flow(isa: Isa, image: &Image, features: &Features, ordinal: u32) -> (Vec<u8>, u32) {
    let code = match isa {
        Isa::X86 { bits } => shifts::instructions(image, features, ordinal, bits),
        Isa::Aarch64 => None,
    };
    let Some(code) = code else {
        return (Vec::new(), 0);
    };
    let within = code
        .first()
        .zip(code.last())
        .map_or(0..0, |(first, last)| first.ip()..last.next_ip());
    let mut flow = Vec::new();
    let mut length = 0;
    for one in &code {
        if matches!(one.mnemonic(), Mnemonic::Nop | Mnemonic::Int3) {
            continue;
        }
        length += 1;
        let near = matches!(
            one.op0_kind(),
            OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
        );
        flow.push(match one.flow_control() {
            FlowControl::Call => 1,
            FlowControl::IndirectCall => 2,
            FlowControl::ConditionalBranch if near && one.near_branch_target() <= one.ip() => 3,
            FlowControl::ConditionalBranch => 4,
            FlowControl::Return => 5,
            FlowControl::UnconditionalBranch if within.contains(&one.near_branch_target()) => {
                continue;
            }
            FlowControl::UnconditionalBranch => 6,
            FlowControl::IndirectBranch => 7,
            _ => continue,
        });
    }
    flow.truncate(MAX_FLOW);
    (flow, length)
}

/// The pairs of one diff and what is proven of them so far.
struct Proofs<'a> {
    pairs: &'a [Pair],
    sides: [Side<'a>; 2],
    /// Pairs the diff itself calls weak, which nothing proves.
    weak: &'a HashSet<u32>,
    /// The pair of an old and a new function.
    pair_at: HashMap<(u32, u32), usize>,
    /// By function of each build, its pair.
    pair_of: [HashMap<u32, usize>; 2],
    proven: Vec<bool>,
    /// Of the proven pairs, those that prove others: with a name of their
    /// own, or [whole](Self::whole). The rest prove others in the second run
    /// alone.
    proves: Vec<bool>,
}

impl Proofs<'_> {
    fn same(&self, at: usize) -> bool {
        let pair = &self.pairs[at];
        (pair.identical || pair.same_code) && !self.weak.contains(&(at as u32))
    }

    /// Whether nothing but the proof of a pair is in question.
    fn whole(&self, at: usize) -> bool {
        let pair = &self.pairs[at];
        pair.identical && !pair.part && !pair.enters_changed
    }

    fn ends(&self, at: usize) -> [u32; 2] {
        [self.pairs[at].old, self.pairs[at].new]
    }

    /// Whether nothing calls the function in either build, or a proven pair
    /// calls it in both. This alone tells a function that is gone from a new
    /// one with its code and texts.
    fn called_alike(&self, at: usize) -> bool {
        let [old, new] = self.ends(at);
        let none = Vec::new();
        let olds = self.sides[0].callers.get(&old).unwrap_or(&none);
        let news = self.sides[1].callers.get(&new).unwrap_or(&none);
        olds.is_empty() && news.is_empty()
            || olds.iter().any(|caller| {
                self.pair_of[0]
                    .get(caller)
                    .is_some_and(|at| self.proves[*at] && news.contains(&self.pairs[*at].new))
            })
    }

    /// Whether another function with the same code has lost its callers to
    /// this one: a compiler that finds two equal functions makes the callers
    /// of one call the other, and keeps the one whose address is taken.
    fn left_over(&self, side: usize, ordinal: u32) -> bool {
        let side = &self.sides[side];
        side.callers.contains_key(&ordinal)
            && side.equal[&side.code[ordinal as usize]]
                .iter()
                .any(|other| {
                    *other != ordinal
                        && !side.callers.contains_key(other)
                        && side.names[*other as usize] == side.names[ordinal as usize]
                })
    }

    /// Whether the functions' callers say that they are two. A compiler that
    /// keeps one of two equal functions makes the callers of both call it, so
    /// that a proven caller alone does not tell which one it is: another one
    /// with the same code calls only one of them, or about as many callers
    /// came and went as stayed.
    fn contradicted(&self, at: usize) -> bool {
        let ends = self.ends(at);
        let mut stayed = 0;
        let mut others = [0_usize; 2];
        for (side, others) in others.iter_mut().enumerate() {
            let callers = |side: usize| -> HashSet<u32> {
                let callers = self.sides[side].callers.get(&ends[side]);
                callers.into_iter().flatten().copied().collect()
            };
            let across = callers(1 - side);
            for caller in callers(side) {
                let Some(at) = self.pair_of[side].get(&caller) else {
                    *others += 1;
                    continue;
                };
                let [old, new] = self.ends(*at);
                if across.contains(&self.ends(*at)[1 - side]) {
                    stayed += usize::from(side == 0 && self.proves[*at]);
                } else if self.proven[*at]
                    && self.sides[0].code[old as usize] == self.sides[1].code[new as usize]
                {
                    return true;
                } else {
                    *others += 1;
                }
            }
        }
        others[0].min(others[1]) * 4 > stayed || (0..2).any(|side| self.left_over(side, ends[side]))
    }

    /// Whether a function matched in both builds speaks against the pair,
    /// proven or not: it takes the address of one of the two alone, or it
    /// called one and calls a function in its place now that it did not call.
    fn spoken_against(&self, at: usize, callees: &[HashMap<u32, Vec<u32>>; 2]) -> bool {
        let ends = self.ends(at);
        (0..2).any(|side| {
            let across = 1 - side;
            let has = |users: &HashMap<u32, Vec<u32>>, user: u32| {
                users
                    .get(&ends[across])
                    .is_some_and(|users| users.contains(&user))
            };
            // The match in the other build of a function that refers to one
            // of the two here, where it does not refer to the other one.
            let parted = |users: &HashMap<u32, Vec<u32>>| -> Vec<(u32, u32)> {
                let users = users.get(&ends[side]).into_iter().flatten();
                users
                    .filter_map(|user| {
                        let at = *self.pair_of[side].get(user)?;
                        let other = self.ends(at)[across];
                        let parted = !self.weak.contains(&(at as u32))
                            && other != ends[across]
                            && !has(&self.sides[across].callers, other)
                            && !has(&self.sides[across].takers, other);
                        parted.then_some((*user, other))
                    })
                    .collect()
            };
            let called = |side: usize, function: u32| {
                callees[side].get(&function).map_or(&[][..], Vec::as_slice)
            };
            !parted(&self.sides[side].takers).is_empty()
                || parted(&self.sides[side].callers)
                    .into_iter()
                    .any(|(here, there)| {
                        called(across, there).iter().any(|callee| {
                            // What the function itself calls comes with its
                            // code, where that is written into the caller.
                            !called(across, ends[across]).contains(callee)
                                && !self.pair_of[across].get(callee).is_some_and(|at| {
                                    called(side, here).contains(&self.ends(*at)[side])
                                })
                        })
                    })
        })
    }

    /// What the function refers to that is proven to mean the same in both
    /// builds.
    fn key(&self, side: usize, ordinal: u32) -> Vec<Name> {
        self.sides[side].names[ordinal as usize]
            .iter()
            .filter_map(|name| match name {
                Name::Function(callee) => {
                    let at = *self.pair_of[side].get(callee)?;
                    self.proves[at].then_some(Name::Function(at as u32))
                }
                other => Some(*other),
            })
            .collect()
    }

    /// Whether a text only this function refers to, in each build, makes the
    /// pair, whether or not its code changed.
    fn own_text(&self, at: usize) -> bool {
        let ends = self.ends(at);
        let own = |side: usize, text: &u64| self.sides[side].readers.get(text) == Some(&1);
        self.sides[0].names[ends[0] as usize].iter().any(|name| {
            matches!(name, Name::Text(text) if own(0, text) && own(1, text))
                && self.sides[1].names[ends[1] as usize].contains(name)
        })
    }
}

/// Whether a name both builds show made the pair.
pub(super) fn by_name(pair: &Pair) -> bool {
    matches!(pair.basis, basis::NAME | basis::IMPORT_THUNK)
}

/// Per pair, whether it is proven to be the same function.
///
/// `own` says of each whether it has a name of its own in both builds.
pub(super) fn prove(
    prepared: &Prepared,
    weak: &HashSet<u32>,
    own: &[bool],
    images: [&Image; 2],
) -> Proved {
    let pairs = &prepared.diff.pairs[..];
    let sides = [
        Side::new(prepared, Which::Old, images[0]),
        Side::new(prepared, Which::New, images[1]),
    ];
    let numbered = || pairs.iter().enumerate();
    let mut all = Proofs {
        pairs,
        sides,
        weak,
        pair_at: numbered()
            .map(|(at, pair)| ((pair.old, pair.new), at))
            .collect(),
        pair_of: [
            numbered().map(|(at, pair)| (pair.old, at)).collect(),
            numbered().map(|(at, pair)| (pair.new, at)).collect(),
        ],
        proven: numbered()
            .map(|(at, pair)| by_name(pair) && !weak.contains(&(at as u32)))
            .collect(),
        proves: Vec::new(),
    };
    // What tells a pair apart whatever else is proven.
    let mut told: Vec<bool> = (0..pairs.len())
        .map(|at| !weak.contains(&(at as u32)) && all.own_text(at))
        .collect();
    let asked = |side: usize| -> HashSet<u32> {
        let same = (0..pairs.len()).filter(|at| all.same(*at));
        same.map(|at| all.ends(at)[side]).collect()
    };
    let far = [
        all.sides[0].far_apart(&asked(0)),
        all.sides[1].far_apart(&asked(1)),
    ];
    for (at, told) in told.iter_mut().enumerate() {
        let [old, new] = all.ends(at);
        *told |= all.same(at) && far[0].contains(&old) && far[1].contains(&new);
    }

    let tables = [
        all.sides[0].tables(&prepared.old_index),
        all.sides[1].tables(&prepared.new_index),
    ];
    let slots = [slots_of(&tables[0]), slots_of(&tables[1])];
    // The pair in each slot of the classes whose tables are as long in both
    // builds.
    let rows: Vec<Vec<Option<usize>>> = tables[0]
        .iter()
        .filter_map(|(class, olds)| {
            let news = tables[1]
                .get(class)
                .filter(|news| news.len() == olds.len())?;
            let both = olds.iter().zip(news);
            Some(
                both.map(|(old, new)| all.pair_at.get(&((*old)?, (*new)?)).copied())
                    .collect(),
            )
        })
        .collect();
    // Whether a pair in a slot is a function of some size that no other one
    // of its tables is like.
    let mut alone = vec![false; pairs.len()];
    let in_slots: HashSet<usize> = rows.iter().flatten().flatten().copied().collect();
    for at in in_slots {
        alone[at] = all.same(at)
            && all.sides[0].length[pairs[at].old as usize] >= MIN_LENGTH
            && (0..2).all(|side| {
                let one = all.ends(at)[side];
                let slots = slots[side].get(&one).map_or(&[][..], Vec::as_slice);
                let others: HashSet<u32> = slots
                    .iter()
                    .flat_map(|(class, _)| tables[side][class].iter().flatten().copied())
                    .collect();
                slots.len() <= MAX_TABLES
                    && !others
                        .iter()
                        .any(|other| *other != one && all.sides[side].alike(one, *other))
            });
    }
    // The pairs the functions of a pair refer to, where the same code refers
    // to a pair in each of its places. Where numbers made neighbours of the
    // functions it calls, one place at least does not.
    let reached: Vec<Vec<usize>> = (0..pairs.len())
        .map(|at| {
            if !all.same(at) {
                return Vec::new();
            }
            let functions = |side: usize| -> Vec<u32> {
                let names = all.sides[side].names[all.ends(at)[side] as usize].iter();
                names
                    .filter_map(|name| match name {
                        Name::Function(callee) => Some(*callee),
                        _ => None,
                    })
                    .collect()
            };
            let (olds, news) = (functions(0), functions(1));
            if olds.len() != news.len() {
                return Vec::new();
            }
            olds.into_iter()
                .zip(news)
                .map(|ends| all.pair_at.get(&ends).copied())
                .collect::<Option<Vec<usize>>>()
                .unwrap_or_default()
        })
        .collect();

    let callees = [0, 1].map(|side: usize| {
        let mut callees: HashMap<u32, Vec<u32>> = HashMap::new();
        for (callee, callers) in &all.sides[side].callers {
            for caller in callers {
                callees.entry(*caller).or_default().push(*callee);
            }
        }
        callees
    });
    let against: HashSet<usize> = (0..pairs.len())
        .filter(|at| !own[*at] && all.same(*at) && all.spoken_against(*at, &callees))
        .collect();
    let anchors = all.proven.clone();
    let mut run = |wide: bool| {
        // A pair that a proven one contradicts proves nothing either, so all
        // is built again without it.
        let mut refuted = against.clone();
        loop {
            all.proven.clone_from(&anchors);
            all.proves.clone_from(&anchors);
            let mut told_now = told.clone();
            for at in &refuted {
                told_now[*at] = false;
            }
            for _ in 0..MAX_ROUNDS {
                let mut found: HashSet<usize> = HashSet::new();
                by_content(&all, &mut told_now);
                found.extend((0..pairs.len()).filter(|at| told_now[*at] && all.called_alike(*at)));
                // A caller in the same place.
                for (at, reached) in reached.iter().enumerate() {
                    if all.proves[at] {
                        found.extend(reached.iter().filter(|one| all.same(**one)));
                    }
                }
                by_slot(&all, &rows, &slots, &alone, &mut found);
                by_place(&all, &mut found);
                found.retain(|at| !all.proven[*at] && !refuted.contains(at));
                if found.is_empty() {
                    break;
                }
                for at in found {
                    all.proven[at] = true;
                    all.proves[at] = wide || all.whole(at);
                }
            }
            let wrong: Vec<usize> = (0..pairs.len())
                .filter(|at| all.proven[*at] && !anchors[*at] && all.contradicted(*at))
                .collect();
            if wrong.is_empty() {
                return (all.proven.clone(), told_now, refuted);
            }
            refuted.extend(wrong);
        }
    };
    let (proven, told, refuted) = run(false);
    let (wide, _, _) = run(true);
    let by_marked = (0..pairs.len())
        .map(|at| wide[at] && !proven[at] && all.whole(at))
        .collect();
    let proofs = (0..pairs.len())
        .map(|at| match (proven[at], told[at]) {
            _ if own[at] => Proof::Named,
            _ if refuted.contains(&at) => Proof::Contradicted,
            _ if by_name(&pairs[at]) => Proof::SameName,
            (true, _) => Proof::Proven,
            (false, true) => Proof::OtherCallers,
            _ => Proof::None,
        })
        .collect();
    let unique = pairs
        .iter()
        .map(|pair| all.sides[0].unique(pair.old) && all.sides[1].unique(pair.new))
        .collect();
    Proved {
        proofs,
        by_marked,
        unique,
    }
}

/// Pairs told by what they refer to: no other function of like shape refers
/// to the same, in either build.
fn by_content(all: &Proofs<'_>, told: &mut [bool]) {
    let keys: Vec<Vec<Vec<Name>>> = (0..2)
        .map(|side| {
            let count = all.sides[side].names.len() as u32;
            (0..count).map(|ordinal| all.key(side, ordinal)).collect()
        })
        .collect();
    let mut groups: [HashMap<&[Name], Vec<u32>>; 2] = [HashMap::new(), HashMap::new()];
    for (keys, groups) in keys.iter().zip(&mut groups) {
        for (ordinal, key) in keys.iter().enumerate() {
            if !key.is_empty() {
                groups.entry(key).or_default().push(ordinal as u32);
            }
        }
    }
    for (at, told) in told.iter_mut().enumerate() {
        if *told || !all.same(at) {
            continue;
        }
        let ends = all.ends(at);
        let key = &keys[0][ends[0] as usize];
        // Where a proven one calls both, those that are proven to be others
        // are no question.
        let called = all.called_alike(at) && all.sides[0].callers.contains_key(&ends[0]);
        let settled = |side: usize, other: u32| {
            all.pair_of[side]
                .get(&other)
                .is_some_and(|at| all.proves[*at])
        };
        *told = !key.is_empty()
            && *key == keys[1][ends[1] as usize]
            && (0..2).all(|side| {
                let group = &groups[side][key.as_slice()];
                group.len() <= MAX_ALIKE
                    && !group.iter().any(|other| {
                        *other != ends[side]
                            && !(called && settled(side, *other))
                            && all.sides[side].alike(ends[side], *other)
                    })
            });
    }
}

/// Pairs in the same slot of the same class: between two proven ones or at the
/// end of the table, as of several in a row one may be new and another gone;
/// or where no other function of the table is like it. One that stands in
/// another table too in one build alone is another function.
fn by_slot(
    all: &Proofs<'_>,
    rows: &[Vec<Option<usize>>],
    slots: &[HashMap<u32, Vec<(ClassTable, usize)>>; 2],
    alone: &[bool],
    found: &mut HashSet<usize>,
) {
    let stands =
        |slot: Option<&Option<usize>>| slot.is_none_or(|at| at.is_some_and(|at| all.proves[at]));
    for row in rows {
        for (slot, at) in row.iter().enumerate() {
            if let Some(at) = *at
                && !all.proven[at]
                && all.same(at)
                && (stands(slot.checked_sub(1).and_then(|before| row.get(before)))
                    && stands(row.get(slot + 1))
                    || alone[at])
                && slots[0].get(&all.pairs[at].old) == slots[1].get(&all.pairs[at].new)
            {
                found.insert(at);
            }
        }
    }
}

/// Pairs in the same place of a run between two proven ones, where all the
/// run is the same code in both builds and no function near it is like it:
/// of several, one may be gone and another new in its place.
fn by_place(all: &Proofs<'_>, found: &mut HashSet<usize>) {
    let mut before: Option<[u32; 2]> = None;
    for old in 0..all.sides[0].code.len() as u32 {
        let Some(at) = all.pair_of[0].get(&old).filter(|at| all.proves[**at]) else {
            continue;
        };
        let after = all.ends(*at);
        if let Some(before) = before.replace(after)
            && after[1] > before[1]
            && after[0] - before[0] == after[1] - before[1]
            && (2..=MAX_RUN as u32 + 1).contains(&(after[0] - before[0]))
        {
            let run = (1..after[0] - before[0]).map(|at| (before[0] + at, before[1] + at));
            let code = |side: usize, ordinal: u32| all.sides[side].code[ordinal as usize];
            let settled = |new: &u32| all.pair_of[1].get(new).is_some_and(|at| all.proven[*at]);
            if !run
                .clone()
                .all(|(old, new)| code(0, old) == code(1, new) && !settled(&new))
            {
                continue;
            }
            for (old, new) in run.clone() {
                if let Some(at) = all.pair_at.get(&(old, new))
                    && all.same(*at)
                    && all.called_alike(*at)
                    && [(0, old), (1, new)].into_iter().all(|(side, ordinal)| {
                        let around = ordinal.saturating_sub(MAX_RUN as u32)
                            ..=(ordinal + MAX_RUN as u32)
                                .min(all.sides[side].code.len() as u32 - 1);
                        around
                            .into_iter()
                            .all(|other| other == ordinal || !all.sides[side].alike(ordinal, other))
                    })
                {
                    found.insert(*at);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_a_compiler_makes_are_not_rare() {
        // Divisions by 12, 24, 100 and 7, and exact ones by 12 and 40.
        for value in [
            0xaaaa_aaab_u64,
            0xaaaa_aaaa_aaaa_aaab,
            0x51eb_851f,
            0x9249_2493,
            0x2492_4925,
            0xcccc_cccc_cccc_cccd,
        ] {
            assert!(!rare(value), "{value:#x}");
        }
        for divisor in (3..5000_u64).chain([65521, 99991, 1_000_003]) {
            for shift in 0..16 {
                let magic = (1_u128 << (64 + shift)) / u128::from(divisor) + 1;
                if let Ok(magic) = u64::try_from(magic) {
                    assert!(!rare(magic), "{divisor} {magic:#x}");
                }
                let magic = (1_u128 << (32 + shift)) / u128::from(divisor) + 1;
                if let Ok(magic) = u32::try_from(magic) {
                    assert!(!rare(u64::from(magic)), "{divisor} {magic:#x}");
                }
            }
        }
        // Flags, sizes, masks, and small numbers written together.
        for value in [
            0x4000_0000,
            0x00ff_00ff,
            0xffff_fff0,
            0x0003_0005,
            0x0000_0007_0000_0009,
            0x0403_0201,
            1234,
        ] {
            assert!(!rare(value), "{value:#x}");
        }
        // Hashes and keys.
        for value in [
            0x811c_9dc5,
            0x9e37_79b9_7f4a_7c15,
            0x6745_2301,
            0xefcd_ab89,
            0xcbf2_9ce4_8422_2325,
        ] {
            assert!(rare(value), "{value:#x}");
        }
    }

    #[test]
    fn whole_numbers_and_powers_of_two_are_no_rare_floats() {
        for value in [0.0_f32, 1.0, 0.5, 100.0, -3.0, 0.125, f32::NAN, 1e-30] {
            assert!(!rare_float(&value.to_le_bytes()), "{value}");
        }
        assert!(rare_float(&0.1_f32.to_le_bytes()));
        assert!(rare_float(&std::f64::consts::PI.to_le_bytes()));
        // Two integers read at once.
        assert!(!rare_float(&[7, 0, 0, 0, 9, 0, 0, 0]));
    }

    #[test]
    fn the_distance_counts_insertions_and_removals() {
        assert_eq!(distance(b"abcabc", b"abcabc", 0), Some(0));
        assert_eq!(distance(b"abcabc", b"abxcabc", 3), Some(1));
        assert_eq!(distance(b"abc", b"axc", 3), Some(2));
        assert_eq!(distance(b"abc", b"axc", 1), None);
        assert_eq!(distance(b"", b"ab", 2), Some(2));
        assert_eq!(distance(b"aaaa", b"bbbb", 7), None);
    }
}
