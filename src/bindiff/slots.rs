//! Virtual functions that one build's classes have and the other's lack,
//! and the changed pairs they explain.
//!
//! A virtual function added to a class moves the slots of all behind it, so
//! every function that calls one of those through a table reads as changed.
//! The tables of the classes in both builds say which slot went where: a
//! table whose slots all have their function in the other build's table of
//! the class, in the same order, and that has more slots, had some added.
//!
//! What a pair is told of is `likely`, never proven: the call names a slot
//! and not the class. That every difference of the two functions is such a
//! move is read from their instructions.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, HashMap},
};

use iced_x86::{Instruction, OpKind};
use serde_json::{Value, json};

use super::{
    Diff,
    contents::Contents,
    features::{Features, VTable},
    function_ref,
    matcher::{Pair, change, observed_name, thunk_import},
    operands, places,
    shifts::{self, Kind, hex},
    weak::whole,
};
use crate::function_index::FunctionIndex;

/// Additions named for one pair or shift.
const MAX_NAMED: usize = 4;

pub(super) const NOTE: &str = "explained_by virtual_slots_moved: the two functions have the same instructions, padding aside, and every number in them that differs is the slot of a call through a table that an object points to. slots has each old slot and the new one. added names the functions that classes of the new build have in slots which the old build's lack (classes: in how many classes); with them each virtual function of slots that was at old is at new. More than one entry in added: any of them would do. all_but, where it is there, names the kinds of change that this says nothing of: those listed for the row, and what an instruction refers to other than in the old build (two arguments that changed places). not_proven names what of the functions could not be shown to be the same: data where an address lies inside an object and may be counted from another one that lies near, or texts where two are equal up to their first zero byte and other bytes follow, which may be of the text (one of 16-bit letters, a list of texts) or of something else. Only a row without all_but and without not_proven has nothing else that differs. It is likely and not proven: the code does not say of which class the called object is, nor that the table is one of a class and not a structure of function pointers, so a call that was changed to another function whose slot lies as far off would read the same.";

/// One build's tables.
#[derive(Clone, Copy)]
pub(super) struct Side<'a> {
    pub index: &'a FunctionIndex,
    pub features: &'a Features,
}

/// The same additions at the same slots, in one class or several.
struct Added {
    /// The slots, and a function of the new build in each.
    slots: Vec<(i64, u32)>,
    classes: usize,
    /// The slots that moved: old, then new.
    moved: BTreeMap<i64, i64>,
}

pub(super) struct Slots<'a> {
    new: Side<'a>,
    added: Vec<Added>,
}

/// The member function a symbol names without its class: `f(int) const` of
/// `A::f(int) const`. An override has that of what it overrides.
fn member(symbol: &str) -> Option<String> {
    let text = crate::demangle_display::demangle(whole(symbol))?;
    let mut depth = 0_i32;
    let mut start = None;
    let bytes = text.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        match byte {
            b'(' if depth == 0 && start.is_some() && at != start? => break,
            b'<' | b'(' => depth += 1,
            b'>' | b')' => depth -= 1,
            b':' if depth == 0 && bytes.get(at + 1) == Some(&b':') => start = Some(at + 2),
            _ => {}
        }
    }
    let name = text.get(start?..)?;
    // A destructor is named after its class.
    let name = if name.starts_with('~') {
        // The two that a table holds have slots of their own.
        let kind = if symbol.contains("D0Ev") {
            "deleting"
        } else {
            ""
        };
        format!("~{kind}")
    } else {
        name.to_owned()
    };
    Some(name).filter(|name| !name.is_empty())
}

/// What the slots of one table are compared by.
struct Members<'a> {
    side: Side<'a>,
    known: RefCell<HashMap<u32, Option<String>>>,
}

impl Members<'_> {
    fn of(&self, ordinal: u32) -> Option<String> {
        self.known
            .borrow_mut()
            .entry(ordinal)
            .or_insert_with(|| {
                let ordinal = ordinal as usize;
                if thunk_import(self.side.index, ordinal).is_some() {
                    return None;
                }
                member(observed_name(self.side.index, ordinal)?)
            })
            .clone()
    }
}

/// Which slots of `right` have no slot of `left`, where all of `left` are
/// found in `right` in their order. `None` otherwise, and where the order
/// allows more than one answer.
fn inserted(left: usize, right: usize, same: &dyn Fn(usize, usize) -> bool) -> Option<Vec<usize>> {
    let more = right.checked_sub(left).filter(|more| *more > 0)?;
    // The earliest place of each slot, and the latest: where the two are one
    // there is one answer.
    let mut early = Vec::with_capacity(left);
    let mut at = 0;
    for slot in 0..left {
        while at < right && !same(slot, at) {
            at += 1;
        }
        (at < right).then_some(())?;
        early.push(at);
        at += 1;
    }
    let mut at = right;
    for slot in (0..left).rev() {
        loop {
            at = at.checked_sub(1)?;
            if same(slot, at) {
                break;
            }
        }
        if early[slot] != at {
            return None;
        }
    }
    let taken: BTreeSet<usize> = early.into_iter().collect();
    let out: Vec<usize> = (0..right).filter(|at| !taken.contains(at)).collect();
    (out.len() == more).then_some(out)
}

/// What an instruction has beside its operands.
fn prefixes(one: &Instruction) -> [u32; 7] {
    [
        u32::from(one.has_lock_prefix()),
        u32::from(one.has_rep_prefix()),
        u32::from(one.has_repne_prefix()),
        u32::from(one.is_broadcast()),
        u32::from(one.zeroing_masking()),
        one.op_mask() as u32,
        one.rounding_control() as u32 | u32::from(one.suppress_all_exceptions()) << 8,
    ]
}

/// The slots of virtual calls that moved between two functions, old and new,
/// where nothing else differs in their instructions; `None` where something
/// does or none moved. Where the code goes to outside, and what data it
/// takes, is not compared here (see [`operands::rest`]). The listings are
/// without padding: a slot that takes more bytes moves it.
fn moves(left: &[Instruction], right: &[Instruction]) -> Option<BTreeSet<(i64, i64)>> {
    if left.len() != right.len() {
        return None;
    }
    let mut moves = BTreeSet::new();
    for (at, (old, new)) in left.iter().zip(right).enumerate() {
        let (changes, other) = shifts::moved(old, new);
        let near = |one: &Instruction| {
            matches!(
                one.op0_kind(),
                OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
            )
        };
        if other
            || prefixes(old) != prefixes(new)
            || near(old)
                && shifts::place_of(left, old.near_branch_target())
                    != shifts::place_of(right, new.near_branch_target())
        {
            return None;
        }
        for (kind, from, delta) in changes {
            let slot = [left, right].iter().all(|code| {
                (kind == Kind::Slot || kind == Kind::Member && shifts::loads_callee(code, at))
                    && shifts::is_in_table(code, at)
            });
            if !slot {
                return None;
            }
            moves.insert((from, from.wrapping_add(delta)));
        }
    }
    (!moves.is_empty()).then_some(moves)
}

impl<'a> Slots<'a> {
    pub fn new(diff: &Diff, old: Side<'a>, new: Side<'a>, slot_bytes: i64) -> Self {
        let mut partner: HashMap<u32, u32> = HashMap::new();
        for pair in &diff.pairs {
            partner.insert(pair.old, pair.new);
        }
        let members = [old, new].map(|side| Members {
            side,
            known: RefCell::default(),
        });
        let tables = |side: Side<'a>| {
            let mut map: BTreeMap<(u64, i64), Vec<&'a VTable>> = BTreeMap::new();
            for table in &side.features.vtables {
                map.entry((table.class, table.offset_to_top))
                    .or_default()
                    .push(table);
            }
            map
        };
        let news = tables(new);
        // By the slots and the members added there and the slots that moved.
        type Key = (Vec<(i64, String)>, BTreeMap<i64, i64>);
        let mut found: BTreeMap<Key, BTreeMap<Vec<u32>, usize>> = BTreeMap::new();
        for (key, olds) in &tables(old) {
            let (Some([right]), [left]) = (news.get(key).map(Vec::as_slice), olds.as_slice())
            else {
                continue;
            };
            if right.slot_count <= left.slot_count {
                continue;
            }
            let functions = |side: Side<'a>, table: &VTable| -> Vec<Option<u32>> {
                side.features
                    .slots_of(table)
                    .iter()
                    .map(|address| {
                        let function = side.index.at_entry(*address)?;
                        Some(function.ordinal as u32)
                    })
                    .collect()
            };
            let (left, right) = (functions(old, left), functions(new, right));
            let same = |l: usize, r: usize| match (left[l], right[r]) {
                (Some(l), Some(r)) => {
                    partner.get(&l) == Some(&r)
                        || matches!(
                            (members[0].of(l), members[1].of(r)),
                            (Some(left), Some(right)) if left == right
                        )
                }
                (None, None) => true,
                _ => false,
            };
            let Some(places) = inserted(left.len(), right.len(), &same) else {
                continue;
            };
            let named: Option<Vec<(i64, String, u32)>> = places
                .iter()
                .map(|at| {
                    let ordinal = right[*at]?;
                    Some((*at as i64 * slot_bytes, members[1].of(ordinal)?, ordinal))
                })
                .collect();
            let Some(named) = named else { continue };
            let mut moved = BTreeMap::new();
            let mut ahead = 0;
            for at in 0..left.len() {
                while places.contains(&(at + ahead)) {
                    ahead += 1;
                }
                if ahead != 0 {
                    let (from, to) = (at as i64, (at + ahead) as i64);
                    moved.insert(from * slot_bytes, to * slot_bytes);
                }
            }
            let ordinals = named.iter().map(|slot| slot.2).collect();
            let slots = named.into_iter().map(|slot| (slot.0, slot.1)).collect();
            *found
                .entry((slots, moved))
                .or_default()
                .entry(ordinals)
                .or_default() += 1;
        }
        // Classes of one family differ in how many slots they have: their
        // additions are one where the slots and members are.
        type Family = (BTreeMap<Vec<u32>, usize>, BTreeMap<i64, i64>);
        let mut families: BTreeMap<Vec<(i64, String)>, Family> = BTreeMap::new();
        for ((slots, moved), functions) in found {
            let family = families.entry(slots).or_default();
            for (ordinals, classes) in functions {
                *family.0.entry(ordinals).or_default() += classes;
            }
            family.1.extend(moved);
        }
        let mut added: Vec<Added> = families
            .into_iter()
            .filter_map(|(slots, (functions, moved))| {
                let classes = functions.values().sum();
                // The one most classes have is the one that is inherited.
                let (ordinals, _) = functions.into_iter().max_by_key(|(ordinals, count)| {
                    (*count, std::cmp::Reverse(ordinals.clone()))
                })?;
                Some(Added {
                    slots: slots.iter().map(|slot| slot.0).zip(ordinals).collect(),
                    classes,
                    moved,
                })
            })
            .collect();
        added.sort_by_key(|added| std::cmp::Reverse(added.classes));
        Self { new, added }
    }

    fn json(&self, added: &[&Added]) -> Value {
        let mut out: Vec<Value> = added
            .iter()
            .take(MAX_NAMED)
            .map(|added| {
                let functions: Vec<Value> = added
                    .slots
                    .iter()
                    .map(|(slot, ordinal)| {
                        let mut function = function_ref(self.new.index, *ordinal, false);
                        function["slot"] = json!(hex(*slot));
                        function
                    })
                    .collect();
                json!({ "functions": functions, "classes": added.classes })
            })
            .collect();
        if added.len() > MAX_NAMED {
            out.push(json!(format!("and {} more", added.len() - MAX_NAMED)));
        }
        json!(out)
    }

    /// The additions that move each of `moves` (old slot, new slot).
    fn that_move(&self, moves: &BTreeSet<(i64, i64)>) -> Vec<&Added> {
        self.added
            .iter()
            .filter(|added| {
                moves
                    .iter()
                    .all(|(from, to)| added.moved.get(from) == Some(to))
            })
            .collect()
    }

    /// What moved one slot, for a change of a number that is one.
    pub fn of_move(&self, from: i64, to: i64) -> Option<Value> {
        let added = self.that_move(&BTreeSet::from([(from, to)]));
        (!added.is_empty()).then(|| self.json(&added))
    }

    /// The additions that move a slot in `from..=to` by `delta`.
    pub fn of_shift(&self, delta: i64, from: i64, to: i64) -> Option<Value> {
        let added: Vec<&Added> = self
            .added
            .iter()
            .filter(|added| {
                added
                    .moved
                    .range(from..=to)
                    .any(|(old, new)| new - old == delta)
            })
            .collect();
        (!added.is_empty()).then(|| self.json(&added))
    }

    /// Whether the tables of some class say that what was in the slot `from`
    /// is in `to`.
    pub fn is_move(&self, from: i64, to: i64) -> bool {
        self.added
            .iter()
            .any(|added| added.moved.get(&from) == Some(&to))
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
    }

    /// Whether the kinds of a pair's changes are those of a moved slot, whose
    /// instruction may take more bytes.
    pub fn may_explain(pair: &Pair) -> bool {
        pair.changes & change::OPERANDS != 0 && pair.changes & change::INSTRUCTIONS == 0
    }

    /// Whether every number that differs in a changed pair is a slot that one
    /// set of additions moves, and which; and what else differs or may.
    pub fn explains(&self, pair: &Pair, contents: &Contents<'_, '_>) -> Option<Value> {
        if self.added.is_empty() || !Self::may_explain(pair) {
            return None;
        }
        let sides = contents.sides;
        let code = |side: usize, ordinal: u32| {
            let build = sides[side];
            let code = shifts::instructions(&build.image, build.features, ordinal, 64)?;
            let code = places::unpadded(code);
            // All of it, as the references count it.
            let function = &build.features.functions[ordinal as usize];
            (code.len() == function.token_count as usize).then_some(code)
        };
        let (left, right) = (code(0, pair.old)?, code(1, pair.new)?);
        let moves = moves(&left, &right)?;
        let added = self.that_move(&moves);
        if added.is_empty() {
            return None;
        }
        let slots: Vec<Value> = moves
            .iter()
            .map(|(from, to)| json!({ "old": hex(*from), "new": hex(*to) }))
            .collect();
        let mut out = json!({
            "kind": "virtual_slots_moved",
            "status": "likely",
            "unproven": "the class of the object that is called",
            "slots": slots,
            "added": self.json(&added),
        });
        let rest = operands::rest(pair, sides, [&left, &right], contents);
        let differ = rest.differ | pair.changes & !(change::OPERANDS | change::SIZE);
        if differ != 0 {
            let mut kinds = change::names(differ);
            // How a name is bound is a kind that no bit of these says.
            let binding = pair.kinds().into_iter();
            kinds.extend(binding.filter(|kind| kind.starts_with("symbol_binding")));
            out["all_but"] = json!(kinds);
        }
        if !rest.unproven.is_empty() {
            out["not_proven"] = json!(rest.unproven);
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn places(left: &str, right: &str) -> Option<Vec<usize>> {
        let (left, right) = (left.as_bytes(), right.as_bytes());
        inserted(left.len(), right.len(), &|l, r| left[l] == right[r])
    }

    fn code(bytes: &[u8]) -> Vec<Instruction> {
        let code = iced_x86::Decoder::with_ip(64, bytes, 0x1000, 0);
        places::unpadded(code.into_iter().collect())
    }

    #[test]
    fn only_slots_of_a_table_that_moved_are_moves() {
        // mov rax,[rdi]; call [rax+8]; ret
        let old = [0x48, 0x8b, 0x07, 0xff, 0x50, 0x08, 0xc3];
        let new = [0x48, 0x8b, 0x07, 0xff, 0x50, 0x10, 0xc3];
        let slot = Some(BTreeSet::from([(8, 16)]));
        assert_eq!(moves(&code(&old), &code(&new)), slot);
        assert_eq!(moves(&code(&old), &code(&old)), None);
        // The same with a slot that takes four bytes, and padding.
        let far = [0x48, 0x8b, 0x07, 0xff, 0x90, 0x80, 0, 0, 0, 0x90, 0xc3];
        assert_eq!(
            moves(&code(&old), &code(&far)),
            Some(BTreeSet::from([(8, 128)]))
        );
        // call [rdi+8]: a pointer in a structure the function was given.
        let (old, new) = ([0xff, 0x57, 0x08, 0xc3], [0xff, 0x57, 0x10, 0xc3]);
        assert_eq!(moves(&code(&old), &code(&new)), None);
        // mov rax,[rdi]; mov rax,[rax+8]; ret: read and not called.
        let old = [0x48, 0x8b, 0x07, 0x48, 0x8b, 0x40, 0x08, 0xc3];
        let new = [0x48, 0x8b, 0x07, 0x48, 0x8b, 0x40, 0x10, 0xc3];
        assert_eq!(moves(&code(&old), &code(&new)), None);
    }

    #[test]
    fn a_branch_that_goes_elsewhere_is_no_moved_slot() {
        // mov rax,[rdi]; test esi,esi; je X; call [rax+8]; inc eax; ret
        let build = |slot: u8, over: u8| {
            code(&[
                0x48, 0x8b, 0x07, 0x85, 0xf6, 0x74, over, 0xff, 0x50, slot, 0xff, 0xc0, 0xc3,
            ])
        };
        assert!(moves(&build(8, 3), &build(16, 3)).is_some());
        assert_eq!(moves(&build(8, 3), &build(16, 5)), None);
    }

    #[test]
    fn the_added_slots_of_a_table() {
        assert_eq!(places("abcd", "abxcd"), Some(vec![2]));
        assert_eq!(places("abcd", "xabcyd"), Some(vec![0, 4]));
        assert_eq!(places("ab", "abx"), Some(vec![2]));
        // One is gone or another, or two changed places.
        assert_eq!(places("abcd", "abxyd"), None);
        assert_eq!(places("abcd", "acxbd"), None);
        assert_eq!(places("abcd", "abcd"), None);
        // Which of the three is new cannot be told.
        assert_eq!(places("app", "appp"), None);
    }

    #[test]
    fn an_override_has_the_member_of_what_it_overrides() {
        assert_eq!(member("_ZN1A1fEi").as_deref(), Some("f(int)"));
        assert_eq!(member("_ZN1A1fEi"), member("_ZN2ns3BoxI1CE1fEi"));
        assert_ne!(member("_ZN1A1fEi"), member("_ZN1A1fEl"));
        assert_ne!(member("_ZN1AD0Ev"), member("_ZN1AD1Ev"));
        assert_eq!(member("_ZN1AD0Ev"), member("_ZN1BD0Ev"));
        assert_eq!(member("plain"), None);
    }
}
