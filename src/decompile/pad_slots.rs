//! Which bytes of an x86-64 ELF function's frame carry a value between the
//! function's body and the routines of its landing pads.
//!
//! The body and each routine are decompiled on their own (`pe_catch`), and
//! each names the frame slots it stores before it reads `local_<offset>`
//! (`inferred_types`), a variable of its own text:
//!
//! ```c
//! Ret r; u64 q = 1; try { r = make(x); } catch (int v) { q = v + 5; } use(q);
//! ```
//!
//! The handler's store to `q` is read by nothing in the handler, and by the
//! body behind `__continue_in_body(...)`. As `local_40 = v1 + 5;` it would be
//! lost, since the body reads `*(uint64_t*)(rsp - 0x40)`, or a `local_40` of
//! its own. [`shared`] finds such bytes: one routine may store them and
//! another may read that value. Each of the two leaves them as memory, which
//! both texts address from the one `rsp`, and where debug information places a
//! variable there, both have its name instead (`types::present`). Where no
//! value goes from one to the other, a slot stays a variable of each text that
//! uses it.
//!
//! It is a liveness analysis over the body and all routines: behind each
//! store, which routines may still read the bytes. Control goes from a
//! protected call to its landing pad, and from a routine to where it goes on
//! (`pe_catch::routine_exits`). Whatever is not known counts as a read and a
//! store: a callee may do either with the object at a frame address any of
//! the routines hands on, up to the next such address; an address with an
//! index may be any byte of the frame. Code that no routine shows (a jump to
//! it prints `__jump_unrecovered`, and the function is partial) is not looked
//! at: a slot that only such code reads stays a variable.
//!
//! A routine whose stack pointer has no known place in the frame (the
//! function calls `alloca` or realigns its frame, or the depth differs
//! between two ways in) names the slots below its own `rsp` `local_8`,
//! `local_10`. They are what it pushes, below everything the function has in
//! the frame, so they are none of these bytes, and it keeps its variables:
//! `*(uint64_t*)(rsp - 0x10)` would read as a slot of the function. What it
//! reads or stores from its `rsp` up may be any byte of the frame.

use std::collections::{BTreeMap, BTreeSet};

use super::calls::entry_stack_offset_through;
use super::frame_values::FrameValues;
use super::hir::{ArgLoc, Function, IntrinsicDef, Op, Terminator, ValueId, VarId};
use super::pad_entry::{Entry, Held};
use crate::ssa::Variable;

/// The body of a function or one of its routines.
pub(crate) struct Routine<'a> {
    /// Where the routine starts; `None` for the body.
    pub address: Option<u64>,
    pub function: &'a Function,
    /// The calls whose exceptions go to it.
    pub sites: &'a [u64],
    /// What it was built to start with.
    pub entry: Option<&'a Entry>,
}

/// Bytes of the frame, by their offsets from the entry stack pointer.
pub(crate) type Bytes = (i64, i64);

/// The whole frame, below the return address.
pub(crate) const FRAME: Bytes = (i64::MIN, 0);

/// Blocks times cells looked at; above it every byte counts as shared.
const MAX_WORK: usize = 4_000_000;

/// The registers the convention preserves, without the stack pointer.
const PRESERVED: [&str; 6] = ["rbx", "rbp", "r12", "r13", "r14", "r15"];

/// Sets of routines: a bit each, the last ones in one bit together.
type Set = u128;
/// Code no routine shows.
const UNSEEN: usize = 127;
const POOLED: usize = 126;

fn bit(routine: usize) -> Set {
    1 << routine
}

/// The routines other than `routine`.
fn others(routine: usize) -> Set {
    if routine >= POOLED {
        Set::MAX
    } else {
        !bit(routine)
    }
}

/// What a value of a block does with the frame.
enum Event {
    Read(Bytes),
    /// The bytes, and whether it writes all of them.
    Write(Bytes, bool),
    /// Code that may read and write every object handed on.
    Callee,
    /// The exceptions of the call before it in the block go to this routine.
    Throws(usize),
}

/// A frame address a routine hands on.
struct HandedOn {
    routine: usize,
    at: Option<i64>,
}

/// Where control leaves a routine's blocks for another routine's: its index,
/// and the instruction it goes on at in the body.
type Exit = (usize, Option<u64>);

struct Scanned {
    /// The events of each block, in order.
    blocks: Vec<Vec<Event>>,
    exits: Vec<Vec<Exit>>,
}

fn root(function: &Function, var: VarId) -> Option<&str> {
    match &function.vars.get(usize::from(var))?.variable {
        Variable::Register { root } => Some(root),
        _ => None,
    }
}

fn stack_pointer(function: &Function) -> Option<VarId> {
    (0..function.vars.len())
        .filter_map(|index| VarId::try_from(index).ok())
        .find(|&var| root(function, var) == Some("rsp"))
}

/// Whether the routine's frame accesses count from the function's entry
/// stack pointer.
fn placed(routine: &Routine<'_>) -> bool {
    routine.address.is_none() || super::pad_entry::placed(routine.entry)
}

/// The addresses of the instructions `id` stands for.
fn instructions(function: &Function, id: ValueId) -> impl Iterator<Item = u64> + '_ {
    (function.origins.members(function.value(id).origin).iter())
        .filter_map(|&instruction| function.insns.get(instruction as usize))
        .map(|instruction| instruction.address)
}

/// The values that may hold a frame address in a routine entered with one in
/// the registers `seeds`.
fn frame_values(function: &Function, seeds: &BTreeSet<String>) -> FrameValues {
    // A function that never names the stack pointer computes no address
    // from it.
    let sp = stack_pointer(function).unwrap_or(VarId::MAX);
    let known = (function.values.iter().enumerate())
        .filter(|(_, value)| {
            matches!(value.op, Op::LiveIn(var)
                if root(function, var).is_some_and(|root| seeds.contains(root)))
        })
        .map(|(id, _)| (id as ValueId, Vec::new()))
        .collect();
    FrameValues::new(function, sp, &known)
}

/// The registers that may hold a frame address where a routine starts and
/// that it was not built to start with, for each routine: the code before it
/// left one there, and the routine reads the register by its name.
fn seeds(routines: &[Routine<'_>], starts: &BTreeMap<u64, usize>) -> Vec<BTreeSet<String>> {
    let mut seeds: Vec<BTreeSet<String>> = vec![BTreeSet::new(); routines.len()];
    let mut pending: BTreeSet<usize> = (0..routines.len()).collect();
    while let Some(from) = pending.pop_first() {
        let function = routines[from].function;
        let values = frame_values(function, &seeds[from]);
        let mut found: Vec<(usize, String)> = Vec::new();
        let mut enter =
            |to: usize, removed: bool, held: &mut dyn Iterator<Item = (VarId, ValueId)>| {
                let mut named = BTreeSet::new();
                for (var, value) in held {
                    let Some(root) = root(function, var) else {
                        continue;
                    };
                    named.insert(root);
                    if root != "rsp" && values.contains(value) {
                        found.push((to, root.to_owned()));
                    }
                }
                // One of the others may have held a frame address.
                if removed {
                    (PRESERVED.iter().filter(|root| !named.contains(**root)))
                        .for_each(|&root| found.push((to, root.to_owned())));
                }
                // A register the routine never names holds what it did.
                for root in &seeds[from] {
                    if !named.contains(root.as_str()) {
                        found.push((to, root.clone()));
                    }
                }
            };
        for (id, value) in function.values.iter().enumerate() {
            let Op::Call(site) = &value.op else {
                continue;
            };
            for address in instructions(function, id as ValueId) {
                for (to, routine) in routines.iter().enumerate() {
                    if routine.sites.binary_search(&address).is_ok() {
                        enter(
                            to,
                            site.preserved.iter().count() < site.preserved.recorded(),
                            &mut site.preserved.iter().map(|arg| {
                                let ArgLoc::Register(var) = arg.loc;
                                (var, arg.value)
                            }),
                        );
                    }
                }
            }
        }
        for block in &function.blocks {
            if let Terminator::Unrecovered {
                target: Some(target),
                values: left,
                ..
            } = &block.term
                && let Some(&to) = starts.get(target)
            {
                enter(
                    to,
                    false,
                    &mut left.iter().map(|&(loc, value)| (loc.var(), value)),
                );
            }
        }
        for (to, root) in found {
            let given = routines[to].entry.is_some_and(|entry| {
                (entry.registers.iter()).any(|(name, held)| *name == root && *held != Held::Written)
            });
            if !given && seeds[to].insert(root) {
                pending.insert(to);
            }
        }
    }
    seeds
}

/// The events of `routines[index]`, and the frame addresses it hands on.
fn scan(
    routines: &[Routine<'_>],
    index: usize,
    seeds: &BTreeSet<String>,
    starts: &BTreeMap<u64, usize>,
    handed: &mut Vec<HandedOn>,
) -> Scanned {
    let routine = &routines[index];
    let function = routine.function;
    let sp = stack_pointer(function).unwrap_or(VarId::MAX);
    let values = frame_values(function, seeds);
    let placed = placed(routine);
    let from_sp = |id: ValueId| entry_stack_offset_through(function, id, sp);
    let offset = |id: ValueId| from_sp(id).filter(|_| placed);
    // What a routine with no known place pushes.
    let pushed = |id: ValueId, bytes: i64| {
        !placed && from_sp(id).is_some_and(|at| at < 0 && at.saturating_add(bytes) <= 0)
    };
    let hand = |handed: &mut Vec<HandedOn>, id: ValueId| {
        if values.contains(id) && !pushed(id, 0) {
            handed.push(HandedOn {
                routine: index,
                at: offset(id),
            });
        }
    };
    // The bytes an access at `addr` takes: none where it is no address in the
    // frame, unless a callee could have given it.
    let bytes = |addr: ValueId, bits: u16| {
        let size = i64::from(bits.div_ceil(8));
        match offset(addr) {
            Some(at) => Some(((at, at.saturating_add(size)), true)),
            None if pushed(addr, size) => Some(((0, 0), false)),
            None => values.contains(addr).then_some((FRAME, false)),
        }
    };
    let mut blocks = Vec::with_capacity(function.blocks.len());
    let mut exits = Vec::with_capacity(function.blocks.len());
    for block in &function.blocks {
        let mut events = Vec::new();
        for &id in &block.body {
            let value = function.value(id);
            match &value.op {
                Op::Load { addr, .. } => events.push(match bytes(*addr, value.bits) {
                    Some((bytes, _)) => Event::Read(bytes),
                    None => Event::Callee,
                }),
                Op::Store { addr, v, .. } => {
                    events.push(match bytes(*addr, function.value(*v).bits) {
                        Some((bytes, whole)) => Event::Write(bytes, whole),
                        None => Event::Callee,
                    });
                    hand(handed, *v);
                }
                Op::Call(site) => {
                    let stack = ArgLoc::Register(sp);
                    (site.args.iter().filter(|arg| arg.loc != stack))
                        .for_each(|arg| hand(handed, arg.value));
                    site.stack.iter().for_each(|&value| hand(handed, value));
                    events.push(Event::Callee);
                    let sites: BTreeSet<u64> = instructions(function, id).collect();
                    for (to, other) in routines.iter().enumerate() {
                        if sites
                            .iter()
                            .any(|site| other.sites.binary_search(site).is_ok())
                        {
                            events.push(Event::Throws(to));
                        }
                    }
                }
                Op::Intrinsic { name, args } => {
                    args.iter().for_each(|&arg| hand(handed, arg));
                    if !matches!(
                        function.intrinsics.get(*name as usize),
                        Some(IntrinsicDef::Handed { .. })
                    ) {
                        events.push(Event::Callee);
                    }
                }
                Op::OpaqueEffect { memory: true, .. } => {
                    handed.push(HandedOn {
                        routine: UNSEEN,
                        at: None,
                    });
                    events.push(Event::Callee);
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        match &block.term {
            Terminator::Unrecovered {
                target: Some(target),
                values: left,
                ..
            } => match starts.get(target) {
                Some(&to) => out.push((to, None)),
                None => {
                    out.push((0, Some(*target)));
                    // The body reads what a register is left holding as
                    // `__handed_rbx(..)`, whose value it knows nothing of.
                    for &(loc, value) in left {
                        let Some(root) = root(function, loc.var()) else {
                            continue;
                        };
                        let as_entered = routine.entry.is_some_and(|entry| {
                            entry.registers.iter().any(|(name, held)| {
                                name == root
                                    && matches!(held, Held::Frame(at) if offset(value) == Some(*at))
                            })
                        });
                        if root != "rsp" && !as_entered && values.contains(value) {
                            handed.push(HandedOn {
                                routine: UNSEEN,
                                at: offset(value),
                            });
                        }
                    }
                }
            },
            // It may go on anywhere.
            Terminator::Unrecovered { target: None, .. } => {
                out.extend((0..routines.len()).map(|to| (to, None)));
            }
            Terminator::IndirectJump { targets, .. } if targets.is_empty() => {
                out.extend((0..routines.len()).map(|to| (to, None)));
            }
            _ => {}
        }
        blocks.push(events);
        exits.push(out);
    }
    Scanned { blocks, exits }
}

/// For the body and each routine in `routines` (the body first), the bytes of
/// the frame that carry a value between it and another one; none for a routine
/// whose stack pointer has no known place in the frame, as no name in its text
/// stands for a byte of it.
pub(crate) fn shared(routines: &[Routine<'_>]) -> Vec<Vec<Bytes>> {
    let starts: BTreeMap<u64, usize> = (routines.iter().enumerate())
        .filter_map(|(index, routine)| Some((routine.address?, index)))
        .collect();
    let seeds = seeds(routines, &starts);
    let mut handed = Vec::new();
    let scanned: Vec<Scanned> = (0..routines.len())
        .map(|index| scan(routines, index, &seeds[index], &starts, &mut handed))
        .collect();
    // The object at each address handed on reaches up to the next one.
    let places: BTreeSet<i64> = handed.iter().filter_map(|one| one.at).collect();
    let objects: BTreeSet<(Bytes, usize)> = handed
        .iter()
        .map(|one| {
            let bytes = one.at.map_or(FRAME, |at| {
                let end = places.range(at.saturating_add(1)..).next();
                (at, end.copied().unwrap_or(0))
            });
            (
                bytes,
                one.routine.min(if one.routine == UNSEEN {
                    UNSEEN
                } else {
                    POOLED
                }),
            )
        })
        .collect();
    // Cells between all the ends.
    let mut ends: BTreeSet<i64> = BTreeSet::new();
    let events = || scanned.iter().flat_map(|one| one.blocks.iter().flatten());
    for bytes in events()
        .filter_map(|event| match event {
            Event::Read(bytes) | Event::Write(bytes, _) => Some(*bytes),
            _ => None,
        })
        .chain(objects.iter().map(|(bytes, _)| *bytes))
    {
        ends.extend([bytes.0, bytes.1].into_iter().filter(|&end| end < 0));
    }
    ends.insert(0);
    let ends: Vec<i64> = ends.into_iter().collect();
    let cells = ends.len() - 1;
    let blocks: usize = scanned.iter().map(|one| one.blocks.len()).sum();
    if cells == 0 {
        return vec![Vec::new(); routines.len()];
    }
    if cells.saturating_mul(blocks) > MAX_WORK {
        return (routines.iter())
            .map(|routine| placed(routine).then_some(FRAME).into_iter().collect())
            .collect();
    }
    let within = |bytes: Bytes| {
        let from = ends.partition_point(|&end| end < bytes.0);
        let to = ends.partition_point(|&end| end < bytes.1);
        from..to.min(cells).max(from)
    };
    let objects: Vec<(std::ops::Range<usize>, usize)> = (objects.iter())
        .map(|&(bytes, routine)| (within(bytes), routine))
        .collect();
    let number = |routine: usize| routine.min(POOLED);
    // Which routines may read each cell from the start of each block on.
    let mut live: Vec<Vec<Vec<Set>>> = (scanned.iter())
        .map(|one| vec![vec![0; cells]; one.blocks.len()])
        .collect();
    // The blocks of the body that start at, or hold, an instruction.
    let holds = |target: u64| -> (Vec<usize>, bool) {
        let body = routines[0].function;
        if let Some(at) = body.blocks.iter().position(|block| block.start == target) {
            return (vec![at], true);
        }
        let held: Vec<usize> = (body.blocks.iter().enumerate())
            .filter(|(_, block)| {
                let first = block.first_insn as usize;
                (body.insns.get(first..first + block.insn_count as usize))
                    .is_some_and(|insns| insns.iter().any(|insn| insn.address == target))
            })
            .map(|(at, _)| at)
            .collect();
        if held.is_empty() {
            ((0..body.blocks.len()).collect(), false)
        } else {
            (held, false)
        }
    };
    let join = |into: &mut Vec<Set>, from: &[Set]| {
        into.iter_mut()
            .zip(from)
            .for_each(|(into, from)| *into |= from);
    };
    let mut pairs: Vec<Vec<bool>> = vec![vec![false; cells]; routines.len()];
    // A value stored by `from` in `cell` that the routines `readers` may read.
    let note = |pairs: &mut Vec<Vec<bool>>, from: usize, cell: usize, readers: Set| {
        let readers = readers & others(from);
        if readers == 0 {
            return;
        }
        for (routine, cells) in pairs.iter_mut().enumerate() {
            let own = number(routine);
            if own == from || readers & bit(own) != 0 {
                cells[cell] = true;
            }
        }
    };
    let mut last = false;
    loop {
        let mut changed = false;
        for index in 0..routines.len() {
            let function = routines[index].function;
            let own = number(index);
            for at in (0..function.blocks.len()).rev() {
                let mut state: Vec<Set> = vec![0; cells];
                for &next in &function.blocks[at].succs {
                    join(&mut state, &live[index][next as usize]);
                }
                for &(to, target) in &scanned[index].exits[at] {
                    let Some(target) = target else {
                        // The start of a routine is its first block.
                        if let Some(first) = live[to].first() {
                            join(&mut state, first);
                        }
                        continue;
                    };
                    let (held, start) = holds(target);
                    for block in held {
                        join(&mut state, &live[to][block]);
                        if start {
                            continue;
                        }
                        // Somewhere in the block: whatever it reads.
                        for event in &scanned[to].blocks[block] {
                            if let Event::Read(bytes) = event {
                                within(*bytes).for_each(|cell| state[cell] |= bit(number(to)));
                            }
                        }
                        for (range, owner) in &objects {
                            range.clone().for_each(|cell| state[cell] |= bit(*owner));
                        }
                    }
                }
                for event in scanned[index].blocks[at].iter().rev() {
                    match event {
                        Event::Read(bytes) => {
                            within(*bytes).for_each(|cell| state[cell] |= bit(own));
                        }
                        Event::Write(bytes, whole) => {
                            for cell in within(*bytes) {
                                if last {
                                    note(&mut pairs, own, cell, state[cell]);
                                }
                                if *whole {
                                    state[cell] = 0;
                                }
                            }
                        }
                        Event::Throws(to) => {
                            if let Some(first) = live[*to].first() {
                                join(&mut state, first);
                            }
                        }
                        Event::Callee => {
                            if last {
                                for (range, owner) in &objects {
                                    for cell in range.clone() {
                                        note(&mut pairs, *owner, cell, state[cell]);
                                    }
                                }
                            }
                            for (range, owner) in &objects {
                                range.clone().for_each(|cell| state[cell] |= bit(*owner));
                            }
                        }
                    }
                }
                if live[index][at] != state {
                    live[index][at] = state;
                    changed = true;
                }
            }
        }
        if last {
            break;
        }
        last = !changed;
    }
    (pairs.into_iter().zip(routines))
        .map(|(cells, routine)| {
            let mut found: Vec<Bytes> = Vec::new();
            if !placed(routine) {
                return found;
            }
            for (cell, _) in cells.into_iter().enumerate().filter(|(_, shared)| *shared) {
                let (low, high) = (ends[cell], ends[cell + 1]);
                match found.last_mut() {
                    Some(known) if known.1 == low => known.1 = high,
                    _ => found.push((low, high)),
                }
            }
            found
        })
        .collect()
}

#[cfg(test)]
#[path = "pad_slots_tests.rs"]
mod tests;
