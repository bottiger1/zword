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
//! The virtual table of a class is where the type information of the class
//! says, too. Only a name of its own in both builds (see
//! [`super::own_name`]) carries without a mark, and only where the code agrees.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Value, json};

use super::{
    Prepared,
    carry::MovedMember,
    features::{Features, Function, Isa, RefKind, Reference, is_thread_local},
    own_name,
    places::{self, Taken},
    proof::{ClassTables, class_tables},
    shifts,
};
use crate::image::Image;

/// The reason of a place that the functions which use it prove, but no name.
pub(crate) const USES_PROVE_IT: &str = "proven_by_uses";
/// The reason of one with a name of its own in both builds that no use shows.
pub(crate) const NAME_WITHOUT_USE: &str = "name_without_use";
/// The reason of a virtual table that the name of its class proves.
pub(crate) const CLASS_PROVES_IT: &str = "proven_by_class";

/// Functions whose code is read for what one of them does with an address.
const MAX_READ: usize = 16;
/// Addresses named where the uses do not agree.
const MAX_CANDIDATES: usize = 8;
/// Places before and behind one that are looked at for its order.
const MAX_BESIDE: usize = 8;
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
    /// Where the places are that all pairs which read or write them put at one
    /// address of the new build.
    order: BTreeMap<u64, u64>,
    /// Whether nothing but a proof is asked of a pair, by pair.
    clean: Vec<bool>,
    tables: [ClassTables; 2],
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

impl Globals {
    /// `judged` says of each pair whether it was relied on (`None` where
    /// not), and whether nothing but a proof is asked of it.
    pub fn new(prepared: &Prepared, judged: &[Option<bool>], images: [&Image; 2]) -> Self {
        let features = [&prepared.old_features, &prepared.new_features];
        let mut uses: HashMap<u64, Vec<Seen>> = HashMap::new();
        let mut came: HashMap<u64, Option<u64>> = HashMap::new();
        for (at, pair) in prepared.diff.pairs.iter().enumerate() {
            if judged[at].is_none() {
                continue;
            }
            let functions = [
                &features[0].functions[pair.old as usize],
                &features[1].functions[pair.new as usize],
            ];
            // The same instructions, their numbers aside.
            if features[0].loose_of(functions[0]) != features[1].loose_of(functions[1]) {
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
        let order = uses.iter().filter_map(|(old, seen)| {
            let mut exact = seen
                .iter()
                .filter(|seen| seen.kind == Use::Exact)
                .map(|seen| seen.new);
            let new = exact.next()?;
            exact.all(|other| other == new).then_some((*old, new))
        });
        let order = order.collect();
        let tables = [0, 1].map(|side| class_tables(images[side], features[side]));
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
            clean,
            tables,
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

    /// Whether every slot of two tables holds the two functions of one pair
    /// that was relied on.
    fn same_functions(
        &self,
        prepared: &Prepared,
        old: u64,
        new: u64,
        relied: &dyn Fn(usize) -> bool,
    ) -> bool {
        let ordinal = |side: usize, address: u64| {
            let index = [&prepared.old_index, &prepared.new_index][side];
            index
                .at_entry(address)
                .map(|function| function.ordinal as u32)
        };
        let pairs = &prepared.diff.pairs;
        let slots = self.tables[0][&old].1.iter().zip(&self.tables[1][&new].1);
        slots.into_iter().all(|(old, new)| {
            if (*old, *new) == (0, 0) {
                return true;
            }
            ordinal(0, *old)
                .zip(ordinal(1, *new))
                .is_some_and(|(old, new)| {
                    pairs
                        .binary_search_by_key(&old, |pair| pair.old)
                        .is_ok_and(|at| pairs[at].new == new && relied(at))
                })
        })
    }

    /// [`Self::same_functions`] for what [`Self::by_class`] found.
    fn is_same_table(
        &self,
        prepared: &Prepared,
        old: u64,
        new: u64,
        relied: &dyn Fn(usize) -> bool,
    ) -> bool {
        let before = if self.tables[0].contains_key(&old) {
            0
        } else {
            HEADER
        };
        self.same_functions(prepared, old + before, new + before, relied)
    }

    /// The group of virtual tables that starts at `start` and is `size` bytes
    /// long: where it starts in the new build, and why that needs a look.
    pub fn table_group(
        &self,
        prepared: &Prepared,
        (start, size): (u64, u64),
        relied: &dyn Fn(usize) -> bool,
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
            .all(|(old, new)| self.same_functions(prepared, *old, *new, relied));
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
    /// that exchanged their variables use one each, as before.
    fn is_exchanged(&self, old: u64, new: u64) -> bool {
        let before = self.order.range(..old).rev().take(MAX_BESIDE);
        let after = self.order.range(old..).filter(|(at, _)| **at != old);
        before.into_iter().any(|(_, other)| *other >= new)
            || after.take(MAX_BESIDE).any(|(_, other)| *other <= new)
    }

    /// Where the place at `address` of the old build is.
    pub fn place(
        &self,
        prepared: &Prepared,
        names: [&own_name::Globals; 2],
        address: u64,
        relied: &dyn Fn(usize) -> bool,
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
        let class = self.by_class(address, elf);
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
        let found = named.first().map(|(new, _)| *new).or(class).or(by_votes);
        let uses = (!votes.is_empty()).then(|| {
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
        let reason = if places.len() > 1
            || (self.came.get(&found)).is_some_and(|from| *from != Some(address))
        {
            "uses_disagree"
        } else if named.iter().any(|(_, same)| !same) || is_other(prepared, address, found) {
            "global_changed"
        } else if !named.is_empty() && votes.proven + votes.marked > 0 {
            ""
        } else if !named.is_empty() {
            NAME_WITHOUT_USE
        } else if class.is_some_and(|new| self.is_same_table(prepared, address, new, relied)) {
            CLASS_PROVES_IT
        } else if class.is_none() && votes.proven > 0 && self.is_exchanged(address, found) {
            "order_changed"
        } else if votes.proven > 0 {
            USES_PROVE_IT
        } else if class.is_some() {
            "class_table_changed"
        } else if votes.marked > 0 {
            "used_by_marked_functions"
        } else {
            "only_address_taken"
        };
        places.remove(&found);
        Place {
            reason,
            address: Some(found),
            candidates: places.into_iter().take(MAX_CANDIDATES).collect(),
            uses,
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
