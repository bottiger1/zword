//! Which place of the new build's data is one of the old build's, for what is
//! saved about it (see [`crate::annotations::carry`]).
//!
//! Data is not matched by what it holds or by where it lies: the bytes of a
//! variable say little, and a new one moves all behind it. What tells is the
//! code that uses it. Where a pair of functions is the same instructions, the
//! operand that names a place in the one names the same thing of the source
//! in the other. So a place is where the uses of all matched functions agree
//! it is, and nothing else of the old build goes there; where one of them says
//! otherwise, something was exchanged, split or joined, and the place needs a
//! look.
//!
//! An address that code only takes, or adds a register to, may be the end of
//! the object before it or lie before the one that is meant (see
//! [`super::places`]). That alone is no proof. What code reads or writes at
//! the very address is.
//!
//! A function that changed is not compared operand by operand, but asked all the
//! same: it may still use the variable that the others left.
//!
//! The virtual table of a class is where the type information of the class
//! says, too, if the name of the class is of listed parts, the class has as many
//! tables as before and their functions are matched. Only a name of its own in both builds (see
//! [`super::own_name`]) carries without a mark, and only where the code agrees.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use super::{
    Prepared,
    carry::MovedMember,
    features::{
        Features, Function, Isa, RefKind, Reference, is_thread_local, locator_material,
        mapped_bytes, type_name,
    },
    listed_name, own_name,
    places::{self, Taken},
    proof::{ClassTable, ClassTables, class_tables},
    shifts,
};
use crate::image::Image;

/// The reason of a place that the functions which use it prove, but no name.
pub(crate) const USES_PROVE_IT: &str = "proven_by_uses";
/// The reason of one with a name of its own in both builds that no use shows.
pub(crate) const NAME_WITHOUT_USE: &str = "name_without_use";
/// The reason of a type of one with a name of its own whose size no file says.
pub(crate) const SIZE_NOT_SHOWN: &str = "size_not_shown";
/// The reason of a virtual table that the name of its class proves.
pub(crate) const CLASS_PROVES_IT: &str = "proven_by_class";

/// Functions whose code is read for what one of them does with an address.
const MAX_READ: usize = 16;
/// Addresses named where the uses do not agree.
const MAX_CANDIDATES: usize = 8;
/// Runs of places before and behind one that are looked at for its order.
const MAX_BESIDE: usize = 16;
/// Relative relocations read for the names of the classes.
const MAX_RELOCATIONS: usize = 1 << 24;
/// Bytes of a class name.
const MAX_NAME: u64 = 4096;
/// What stands before the first slot of a virtual table: the offset to the
/// top and the type information.
const HEADER: u64 = 16;

/// How a use tells where the place is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// Code reads, writes or calls what lies there.
    Exact,
    /// It takes the address, and what it does with it was not read yet.
    Taken,
    /// It adds a register to it.
    Indexed,
}

/// One operand of a pair of functions that names the place.
#[derive(Debug, Clone, Copy)]
struct Seen {
    pair: u32,
    instruction: u32,
    new: u64,
    kind: Use,
}

/// What stands for a place of the old build in the new one.
#[derive(Debug, Clone, Default)]
pub(crate) struct Place {
    /// Why it is not sure; empty where it is.
    pub reason: &'static str,
    pub address: Option<u64>,
    /// Where the uses do not agree: the other places.
    pub candidates: Vec<u64>,
    /// How many functions say what.
    pub uses: Option<Value>,
    /// Whether both files show the same size of the object.
    pub sized: bool,
}

impl Place {
    fn none(reason: &'static str) -> Self {
        Self {
            reason,
            ..Self::default()
        }
    }
}

/// How many functions put a place at one address.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Votes {
    /// By an exact use, of pairs that need no look of their own.
    proven: usize,
    /// By an exact use, of the other pairs.
    marked: usize,
    /// By the address alone.
    taken: usize,
}

/// What the matched functions of a diff say of the data they use.
pub(super) struct Globals {
    uses: HashMap<u64, Vec<Seen>>,
    /// The old place whose uses lead to a new one, `None` for several.
    came: HashMap<u64, Option<u64>>,
    /// Where each place is that any pair uses, however it does.
    order: BTreeMap<u64, Vec<u64>>,
    /// The same in runs of places that moved alike, as the members of an object
    /// do: the first and the last old one, and the first and the last new one.
    runs: Vec<[u64; 4]>,
    /// The places that the pairs which are not compared use, in either build.
    apart: Vec<[Vec<u64>; 2]>,
    /// Those pairs, by the old place and by the new one.
    apart_at: [HashMap<u64, Vec<u32>>; 2],
    /// Whether nothing but a proof is asked of a pair, by pair.
    clean: Vec<bool>,
    tables: [ClassTables; 2],
    /// The classes of the old tables that a name of listed parts, only one table
    /// of that name in each build and the same bases tell.
    classes: HashSet<ClassTable>,
    /// The old function of each matched new one.
    olds: HashMap<u32, u32>,
    /// The slots of virtual tables each function is in.
    slots: [HashMap<u64, BTreeSet<usize>>; 2],
}

fn by_instruction<'a>(
    features: &'a Features,
    function: &Function,
) -> BTreeMap<u32, Vec<&'a Reference>> {
    let mut out: BTreeMap<u32, Vec<&Reference>> = BTreeMap::new();
    for reference in features.references_of(function) {
        out.entry(reference.instruction)
            .or_default()
            .push(reference);
    }
    out
}

/// The use of an operand, `None` where it names a function.
fn use_of(old: &Reference, new: &Reference) -> Option<Use> {
    let alike = old.kind == new.kind
        && old.width == new.width
        && old.through == new.through
        && old.indexed == new.indexed;
    if !alike
        || matches!(old.kind, RefKind::Call | RefKind::Jump)
        || is_thread_local(old.target)
        || is_thread_local(new.target)
    {
        return None;
    }
    Some(if old.indexed {
        Use::Indexed
    } else if old.width != 0 || old.through || old.kind != RefKind::Data {
        Use::Exact
    } else {
        Use::Taken
    })
}

/// The data a function names, in order.
fn data_of(features: &Features, function: &Function) -> Vec<u64> {
    let references = features.references_of(function).iter();
    let mut data: Vec<u64> = references
        .filter(|one| !matches!(one.kind, RefKind::Call | RefKind::Jump))
        .map(|one| one.target)
        .filter(|target| !is_thread_local(*target))
        .collect();
    data.sort_unstable();
    data.dedup();
    data
}

/// How many tables each class has, all that the file holds and not only those the
/// code names, by the address of the class's type information.
fn all_tables(image: &Image, base: u64, pointers: &HashMap<u64, u64>) -> HashMap<u64, usize> {
    let mut tables: HashMap<u64, usize> = HashMap::new();
    if image.info.format == "elf" {
        // A table is the offset to the top, the type information and slots.
        let got = image.elf_got_slots(MAX_RELOCATIONS);
        for (at, info) in pointers.iter().filter(|(at, _)| !got.contains_key(at)) {
            let Some(top) = at.checked_sub(8).filter(|top| !pointers.contains_key(top)) else {
                continue;
            };
            let Ok(top) = <[u8; 8]>::try_from(mapped_bytes(image, top, *at)) else {
                continue;
            };
            let top = i64::from_le_bytes(top);
            if (-(1 << 24)..=0).contains(&top) {
                *tables.entry(*info).or_default() += 1;
            }
        }
    } else {
        // Each has a locator, which says where itself is.
        for (start, end) in image.section_ranges() {
            if image.is_executable_address(start) {
                continue;
            }
            let bytes = mapped_bytes(image, start, end);
            for at in (0..bytes.len().saturating_sub(23)).step_by(4) {
                let word = |field: usize| {
                    let bytes = &bytes[at + field * 4..][..4];
                    u32::from_le_bytes(bytes.try_into().expect("four bytes"))
                };
                let here = start + at as u64;
                if word(0) == 1 && here.checked_sub(base) == Some(u64::from(word(5))) {
                    let info = base.wrapping_add(u64::from(word(3)));
                    *tables.entry(info).or_default() += 1;
                }
            }
        }
    }
    tables
}

/// The classes that have one table in a build, with what says that it is the
/// same class: the name, where it is of listed parts, and where the file has
/// them, its bases. A second table of the name may be that of another base, or
/// of another class.
fn classes(image: &Image, tables: &ClassTables) -> HashMap<ClassTable, Vec<u8>> {
    let elf = image.info.format == "elf";
    let mut pointers = HashMap::new();
    if elf {
        let Ok((relative, false)) = image.elf_relative_relocations(MAX_RELOCATIONS) else {
            return HashMap::new();
        };
        pointers.extend(relative);
        pointers.extend(image.elf_defined_symbol_slots(MAX_RELOCATIONS));
    }
    let base = image.base_and_tls().0;
    // The name that the type information of a class has.
    let name = |info: u64| -> Option<Vec<u8>> {
        if !elf {
            let mut name = type_name(image, info)?;
            name.pop();
            return Some(name);
        }
        let at = *pointers.get(&info.checked_add(8)?)?;
        let mut name = mapped_bytes(image, at, at.checked_add(MAX_NAME)?);
        name.truncate(name.iter().position(|byte| *byte == 0)?);
        Some(name)
    };
    let mut counts: HashMap<Vec<u8>, usize> = HashMap::new();
    for (info, count) in all_tables(image, base, &pointers) {
        if let Some(name) = name(info) {
            *counts.entry(name).or_default() += count;
        }
    }
    let class = |table: u64| -> Option<Vec<u8>> {
        let at = table.checked_sub(8)?;
        if elf {
            let name = name(*pointers.get(&at)?)?;
            let listed = listed_name::itanium_class(std::str::from_utf8(&name).ok()?);
            return (listed && counts.get(&name) == Some(&1)).then_some(name);
        }
        let locator = u64::from_le_bytes(mapped_bytes(image, at, table).try_into().ok()?);
        let info = mapped_bytes(image, locator.checked_add(12)?, locator.checked_add(16)?);
        let info = u32::from_le_bytes(info.try_into().ok()?);
        let name = name(base.checked_add(u64::from(info))?)?;
        let listed = listed_name::msvc_class(std::str::from_utf8(&name).ok()?);
        (listed && counts.get(&name) == Some(&1)).then(|| locator_material(image, base, locator))?
    };
    tables
        .iter()
        .filter_map(|(at, (key, _))| Some((*key, class(*at)?)))
        .collect()
}

impl Globals {
    /// `judged` says of each pair whether it was relied on (`None` where
    /// not), and whether nothing but a proof is asked of it.
    pub fn new(prepared: &Prepared, judged: &[Option<bool>], images: [&Image; 2]) -> Self {
        let features = [&prepared.old_features, &prepared.new_features];
        let mut uses: HashMap<u64, Vec<Seen>> = HashMap::new();
        let mut came: HashMap<u64, Option<u64>> = HashMap::new();
        let mut apart: Vec<[Vec<u64>; 2]> = Vec::new();
        let mut apart_at = [HashMap::new(), HashMap::new()];
        for (at, pair) in prepared.diff.pairs.iter().enumerate() {
            let functions = [
                &features[0].functions[pair.old as usize],
                &features[1].functions[pair.new as usize],
            ];
            // The same instructions, their numbers aside.
            if judged[at].is_none()
                || features[0].loose_of(functions[0]) != features[1].loose_of(functions[1])
            {
                let data = [0, 1].map(|side| data_of(features[side], functions[side]));
                for (at, data) in apart_at.iter_mut().zip(&data) {
                    for place in data {
                        let pairs: &mut Vec<u32> = at.entry(*place).or_default();
                        pairs.push(apart.len() as u32);
                    }
                }
                apart.push(data);
                continue;
            }
            let olds = by_instruction(features[0], functions[0]);
            let news = by_instruction(features[1], functions[1]);
            for (instruction, olds) in &olds {
                let Some(news) = news
                    .get(instruction)
                    .filter(|news| news.len() == olds.len())
                else {
                    continue;
                };
                for (old, new) in olds.iter().zip(news) {
                    let Some(kind) = use_of(old, new) else {
                        continue;
                    };
                    let from = came.entry(new.target).or_insert(Some(old.target));
                    if *from != Some(old.target) {
                        *from = None;
                    }
                    uses.entry(old.target).or_default().push(Seen {
                        pair: at as u32,
                        instruction: *instruction,
                        new: new.target,
                        kind,
                    });
                }
            }
        }
        let clean: Vec<bool> = judged.iter().map(|judged| *judged == Some(true)).collect();
        let order = uses.iter().map(|(old, seen)| {
            let mut news: Vec<u64> = seen.iter().map(|seen| seen.new).collect();
            news.sort_unstable();
            news.dedup();
            (*old, news)
        });
        let order: BTreeMap<u64, Vec<u64>> = order.collect();
        let mut runs: Vec<[u64; 4]> = Vec::new();
        for (old, news) in &order {
            let (first, last) = (news[0], news[news.len() - 1]);
            match runs.last_mut() {
                Some(run)
                    if first == last
                        && run[1] - run[0] == run[3].wrapping_sub(run[2])
                        && first.wrapping_sub(*old) == run[2].wrapping_sub(run[0]) =>
                {
                    (run[1], run[3]) = (*old, first);
                }
                _ => runs.push([*old, *old, first, last]),
            }
        }
        let tables = [0, 1].map(|side| class_tables(images[side], features[side]));
        let named = [0, 1].map(|side| classes(images[side], &tables[side]));
        let same = (named[0].iter()).filter(|(class, says)| named[1].get(class) == Some(says));
        let classes = same.map(|(class, _)| *class).collect();
        let slots = [0, 1].map(|side: usize| {
            let mut slots: HashMap<u64, BTreeSet<usize>> = HashMap::new();
            for (_, functions) in tables[side].values() {
                for (slot, function) in functions.iter().enumerate() {
                    slots.entry(*function).or_default().insert(slot);
                }
            }
            slots
        });
        Self {
            uses,
            came,
            order,
            runs,
            apart,
            apart_at,
            clean,
            tables,
            classes,
            olds: (prepared.diff.pairs.iter())
                .map(|pair| (pair.new, pair.old))
                .collect(),
            slots,
        }
    }

    /// Whether the new function stands in every slot of a virtual table that
    /// the old one stood in. A call through a table names the slot alone.
    pub fn same_slots(&self, old: u64, new: u64) -> bool {
        self.slots[0].get(&old).is_none_or(|olds| {
            let news = self.slots[1].get(&new);
            news.is_some_and(|news| olds.is_subset(news))
        })
    }

    /// Whether the code reads or writes at the very address that the operand
    /// takes, before it adds anything to it.
    fn is_exact(prepared: &Prepared, seen: &Seen, image: &Image) -> bool {
        let Isa::X86 { bits } = prepared.isa else {
            return false;
        };
        let old = prepared.diff.pairs[seen.pair as usize].old;
        let Some(code) = shifts::instructions(image, &prepared.old_features, old, bits) else {
            return false;
        };
        let code = places::unpadded(code);
        let at = seen.instruction as usize;
        at < code.len() && places::followed(&code, at, &|offset| offset == 0, &[]) == Taken::Used
    }

    /// The virtual table of the old build that `address` is of, by its type
    /// information, and where that of the same class is in the new build.
    fn by_class(&self, address: u64, elf: bool) -> Option<u64> {
        let before = if elf { HEADER } else { 0 };
        let at = [address.checked_add(before)?, address];
        let old = at.into_iter().find(|at| self.tables[0].contains_key(at))?;
        let new = self.same_table(old)?;
        new.checked_sub(old - address)
    }

    /// The table of the same class, where each build has one and both have as
    /// many slots.
    fn same_table(&self, old: u64) -> Option<u64> {
        let (class, slots) = self.tables[0].get(&old)?;
        let only = |side: usize| {
            let mut of = self.tables[side]
                .iter()
                .filter(|(_, table)| table.0 == *class);
            of.next().filter(|_| of.next().is_none())
        };
        let new = only(0).and(only(1))?;
        (new.1.1.len() == slots.len()).then_some(*new.0)
    }

    /// Whether a slot of two tables holds a function whose match is not the one
    /// in the slot of the other: a function without a match says nothing.
    fn other_functions(&self, prepared: &Prepared, old: u64, new: u64) -> bool {
        let ordinal = |side: usize, address: u64| {
            let index = [&prepared.old_index, &prepared.new_index][side];
            let function = index.at_entry(address);
            function.map(|function| function.ordinal as u32)
        };
        let pairs = &prepared.diff.pairs;
        let slots = self.tables[0][&old].1.iter().zip(&self.tables[1][&new].1);
        slots.into_iter().any(|(old, new)| {
            if *old == 0 || *new == 0 {
                return old != new;
            }
            let (old, new) = (ordinal(0, *old), ordinal(1, *new));
            let to = old.and_then(|old| pairs.binary_search_by_key(&old, |pair| pair.old).ok());
            to.is_some_and(|at| Some(pairs[at].new) != new)
                || new
                    .and_then(|new| self.olds.get(&new))
                    .is_some_and(|from| Some(*from) != old)
        })
    }

    /// Whether the class proves that a table is that of the other build: by a
    /// name that tells it, and only one table of that name in each.
    fn is_proven(&self, prepared: &Prepared, [old, new]: [u64; 2]) -> bool {
        self.classes.contains(&self.tables[0][&old].0) && !self.other_functions(prepared, old, new)
    }

    /// The group of virtual tables that starts at `start` and is `size` bytes
    /// long: where it starts in the new build, and why that needs a look.
    pub fn table_group(
        &self,
        prepared: &Prepared,
        (start, size): (u64, u64),
        image: &Image,
    ) -> Place {
        let changed = Place::none("class_table_changed");
        let Some(end) = start.checked_add(size) else {
            return changed;
        };
        let mut olds: Vec<u64> = self.tables[0].keys().copied().collect();
        olds.retain(|at| (start..end).contains(at));
        olds.sort_unstable();
        let (Some(first), Some(last)) = (olds.first(), olds.last()) else {
            return Place::none("no_use");
        };
        // The tables fill the group, and nothing stands before the first one.
        if *first != start + HEADER || last + self.tables[0][last].1.len() as u64 * 8 != end {
            return changed;
        }
        let news: Option<Vec<u64>> = olds.iter().map(|old| self.same_table(*old)).collect();
        let Some(news) = news else {
            return changed;
        };
        let moved = news[0].wrapping_sub(*first);
        let together = olds
            .iter()
            .zip(&news)
            .all(|(old, new)| old.wrapping_add(moved) == *new);
        // Another table of the group would follow with its offset to the top.
        let more = image
            .read_mapped_prefix(end.wrapping_add(moved), 8)
            .ok()
            .and_then(|read| <[u8; 8]>::try_from(&read.bytes[..]).ok())
            .is_some_and(|bytes| ((-1_i64 << 24)..0).contains(&i64::from_le_bytes(bytes)));
        if !together || more {
            return changed;
        }
        let same = olds.iter().zip(&news);
        let same = same
            .into_iter()
            .all(|(old, new)| self.is_proven(prepared, [*old, *new]));
        Place {
            reason: if same {
                CLASS_PROVES_IT
            } else {
                "class_table_changed"
            },
            address: Some(start.wrapping_add(moved)),
            ..Place::default()
        }
    }

    /// Whether a place beside it is on the other side of `new`: two functions
    /// that exchanged their variables use one each, as before. One whose uses
    /// do not agree speaks against it only if they all are on the other side.
    fn is_exchanged(&self, old: u64, new: u64) -> bool {
        let before = self.runs.partition_point(|run| run[1] < old);
        let after = self.runs.partition_point(|run| run[0] <= old);
        let beside = self.runs[..before].iter().rev().take(MAX_BESIDE);
        beside.into_iter().any(|run| run[2] > new)
            || (self.runs[after..].iter().take(MAX_BESIDE)).any(|run| run[3] < new)
    }

    /// What the functions that changed say of `old` being at `new`: how many
    /// use it there, how many use another place in its stead, and how many do
    /// not show which.
    fn asked(&self, prepared: &Prepared, old: u64, new: u64) -> [usize; 3] {
        let kind = |side: usize, address: u64| {
            let features = [&prepared.old_features, &prepared.new_features][side];
            let place = features.place_any(address);
            place.map(|place| (place.writable, place.text))
        };
        let alike = |left: Option<(bool, bool)>, right: Option<(bool, bool)>| {
            left.zip(right).is_none_or(|(left, right)| left == right)
        };
        let goes = |old: &u64, news: &[u64]| {
            let there = self.order.get(old);
            there.is_some_and(|there| there.iter().any(|at| news.binary_search(at).is_ok()))
        };
        let this = kind(0, old);
        let [mut here, mut elsewhere, mut unknown] = [0; 3];
        for pair in self.apart_at[0].get(&old).into_iter().flatten() {
            let [olds, news] = &self.apart[*pair as usize];
            if news.binary_search(&new).is_ok() {
                here += 1;
                continue;
            }
            // A place that no other one it used accounts for.
            let instead = news.iter().any(|place| {
                alike(this, kind(1, *place))
                    && !olds.iter().any(|other| {
                        *other != old
                            && self
                                .order
                                .get(other)
                                .is_some_and(|there| there.contains(place))
                    })
            });
            *if instead {
                &mut elsewhere
            } else {
                &mut unknown
            } += 1;
        }
        // Those that use the new place and had another one for it.
        for pair in self.apart_at[1].get(&new).into_iter().flatten() {
            let [olds, news] = &self.apart[*pair as usize];
            if olds.binary_search(&old).is_err()
                && olds
                    .iter()
                    .any(|other| alike(this, kind(0, *other)) && !goes(other, news))
            {
                elsewhere += 1;
            }
        }
        [here, elsewhere, unknown]
    }

    /// Where the place at `address` of the old build is.
    pub fn place(
        &self,
        prepared: &Prepared,
        names: [&own_name::Globals; 2],
        address: u64,
        images: [&Image; 2],
    ) -> Place {
        let seen = self.uses.get(&address).map_or(&[][..], Vec::as_slice);
        // Of each function the best it says of a place.
        let mut said: BTreeMap<(u64, u32), Use> = BTreeMap::new();
        let mut read = 0;
        for one in seen {
            let known = said.get(&(one.new, one.pair)).copied();
            let mut kind = one.kind;
            if kind == Use::Taken && known != Some(Use::Exact) && read < MAX_READ {
                read += 1;
                if Self::is_exact(prepared, one, images[0]) {
                    kind = Use::Exact;
                }
            }
            if known.is_none() || kind == Use::Exact {
                said.insert((one.new, one.pair), kind);
            }
        }
        let mut votes: BTreeMap<u64, Votes> = BTreeMap::new();
        for ((new, pair), kind) in &said {
            let votes = votes.entry(*new).or_default();
            *match (kind, self.clean[*pair as usize]) {
                (Use::Exact, true) => &mut votes.proven,
                (Use::Exact, false) => &mut votes.marked,
                _ => &mut votes.taken,
            } += 1;
        }
        let elf = images[0].info.format == "elf";
        // The table of the class, and whether that proves it.
        let by_class = self.by_class(address, elf);
        let class = by_class.filter(|new| {
            let start = [address, address.wrapping_add(HEADER)];
            let start = start.into_iter().find(|at| self.tables[0].contains_key(at));
            start.is_some_and(|start| {
                let new = new.wrapping_add(start - address);
                self.is_proven(prepared, [start, new])
            })
        });
        let named = own_name::objects(names, address);
        let mut places: BTreeSet<u64> = votes.keys().copied().collect();
        places.extend(class);
        places.extend(named.iter().map(|(new, _)| *new));

        let most = votes.values().max().copied().unwrap_or_default();
        let mut best = votes.iter().filter(|(_, votes)| **votes == most);
        let by_votes = best
            .next()
            .map(|(new, _)| *new)
            .filter(|_| best.next().is_none());
        let by_name = named.first().map(|(new, _)| *new);
        let mut found = by_name.or(class).or(by_votes);
        if votes.is_empty() {
            found = found.or(by_class);
        }
        let asked = found.map_or([0; 3], |new| self.asked(prepared, address, new));
        let uses = (!votes.is_empty() || asked != [0; 3]).then(|| {
            let of = |new: Option<u64>| {
                new.and_then(|new| votes.get(&new))
                    .copied()
                    .unwrap_or_default()
            };
            let (here, all) = (of(found), votes.values());
            let sum = |votes: &Votes| votes.proven + votes.marked + votes.taken;
            json!({
                "functions": all.map(sum).sum::<usize>(),
                "here": sum(&here),
                "reads_or_writes": here.proven + here.marked,
                "changed_functions": {
                    "here": asked[0],
                    "elsewhere": asked[1],
                    "not_readable": asked[2],
                },
            })
        });
        // The new place is that of another old one by name, or of several by
        // their uses: which of them it is now, nothing tells.
        let taken = found.is_some_and(|new| {
            let back = own_name::objects([names[1], names[0]], new);
            let others = !back.is_empty() && back.iter().all(|(old, _)| *old != address);
            others || named.is_empty() && self.came.get(&new) == Some(&None)
        });
        let Some(found) = found.filter(|_| !taken) else {
            let candidates: Vec<u64> = places.iter().copied().take(MAX_CANDIDATES).collect();
            let reason = if candidates.is_empty() {
                "no_use"
            } else {
                "uses_disagree"
            };
            return Place {
                candidates,
                uses,
                ..Place::none(reason)
            };
        };
        let votes = votes.get(&found).copied().unwrap_or_default();
        let other_size = named.iter().any(|(_, same)| *same == Some(false));
        let reason = if places.len() > 1
            || asked[1] > 0
            || (self.came.get(&found)).is_some_and(|from| *from != Some(address))
        {
            "uses_disagree"
        } else if other_size || is_other(prepared, address, found) {
            "global_changed"
        } else if !named.is_empty() && votes.proven + votes.marked > 0 {
            ""
        } else if !named.is_empty() {
            NAME_WITHOUT_USE
        } else if self.is_exchanged(address, found) {
            "order_changed"
        } else if class.is_some() {
            CLASS_PROVES_IT
        } else if votes.proven > 0 {
            USES_PROVE_IT
        } else if votes.marked > 0 {
            "used_by_marked_functions"
        } else if votes.taken > 0 {
            "only_address_taken"
        } else {
            "class_table_changed"
        };
        places.remove(&found);
        Place {
            reason,
            address: Some(found),
            candidates: places.into_iter().take(MAX_CANDIDATES).collect(),
            uses,
            sized: named.iter().any(|(_, same)| *same == Some(true)),
        }
    }

    /// The members of the object of `size` bytes at `old` that code uses at
    /// another offset from `new`.
    pub fn moved_members(&self, old: u64, size: u64, new: u64) -> Vec<MovedMember> {
        // As many lookups as an object has bytes, or as there are places.
        let inside: Vec<u64> = if size < self.uses.len() as u64 {
            (1..size).filter_map(|at| old.checked_add(at)).collect()
        } else {
            let all = self.uses.keys().copied();
            all.filter(|at| at.checked_sub(old).is_some_and(|at| at != 0 && at < size))
                .collect()
        };
        let mut moved: Vec<MovedMember> = Vec::new();
        for address in inside {
            let offset = address - old;
            let seen = self.uses.get(&address).into_iter().flatten();
            // The end of what lies before a member is no member.
            for seen in seen.filter(|seen| seen.kind == Use::Exact) {
                let delta = seen.new.wrapping_sub(new).wrapping_sub(offset) as i64;
                if delta != 0 {
                    moved.push(MovedMember {
                        offset: offset as i64,
                        delta,
                    });
                }
            }
        }
        moved.sort_unstable();
        moved.dedup();
        moved
    }
}

/// Whether what the files say of the two places tells that they are not of one
/// kind: a constant and a variable, or two texts.
fn is_other(prepared: &Prepared, old: u64, new: u64) -> bool {
    let places = (
        prepared.old_features.place_any(old),
        prepared.new_features.place_any(new),
    );
    let (Some(old), Some(new)) = places else {
        return false;
    };
    old.writable != new.writable
        || (old.text || new.text) && !old.writable && old.content != new.content
}
