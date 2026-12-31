//! Where an x86-64 ELF landing pad's routine goes back into the function's
//! body, and what it may leave there.
//!
//! The body is built from its ordinary blocks, which no exception enters. A
//! catch handler that goes on in it (`__continue_in_body(0x12bf);`) comes to
//! an instruction that has other registers then:
//!
//! ```c
//! v = f(a); try { g(1); } catch (int) { v = f(b); } g(2); return v;
//! ```
//!
//! `v` is in `rbx` on both ways to `g(2)`, but the body's own way is the only
//! one its text has. Without a handler's assignment the register still may
//! differ: it holds what it held at the call that threw, which the body may
//! have changed since.
//!
//! The build is told each such place ([`HandlerEntry`]). A register read
//! behind it gets a value of its own there
//! (`hir::IntrinsicDef::Handed`), printed `__handed_rbx(0x12bf, v1)`: what the
//! routine left in `rbx`, or `v1` where the body itself comes there. Where no
//! routine that goes on there writes the register and it holds the body's
//! value at every call whose exception leads there, the text names that value
//! as before (`ssa_build`).
//!
//! `Block::idom` knows only the body's own ways. A value computed behind the
//! call that threw does not exist at such a place although its block may
//! dominate it, so the simplifier asks [`ways`] before it uses one value for
//! another.

use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::FunctionGraph;
use crate::ir::{ControlTarget, Effect, InstructionIr, lift_function_for_schema};

use super::calls::CalleeSource;
use super::hir::{Function, Op, ValueId};
use super::pe_catch::{self, BODY_EXIT_NAME};

/// The registers a System V AMD64 call may leave a result in.
pub(crate) const RESULTS: [&str; 4] = ["rax", "rdx", "xmm0", "xmm1"];

/// The registers the unwinder writes before it enters a landing pad: the
/// exception object and the type selector.
const THROWN: [&str; 2] = ["rax", "rdx"];

/// An instruction of a body at which landing pads' routines go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlerEntry {
    pub address: u64,
    /// The registers that may hold what the routines wrote on the way; `None`
    /// for any, as where one has a jump whose targets are not known. One that
    /// calls do not preserve is here only where it is written behind the last
    /// call that ends it (`Called::clears`), or a call from there on may leave a result in
    /// it; `rax` and `rdx` also where a landing pad goes on there without
    /// such a call.
    pub written: Option<BTreeSet<String>>,
    /// The calls whose exceptions lead there, ascending; `None` when they are
    /// not known.
    pub calls: Option<Vec<u64>>,
}

impl HandlerEntry {
    pub fn writes(&self, root: &str) -> bool {
        self.written
            .as_ref()
            .is_none_or(|written| written.contains(root))
    }
}

/// What is known of a call.
struct Called {
    /// It returns nothing (`__cxa_end_catch`).
    void: bool,
    /// It goes to another image, or to the C++ runtime's `__cxa_end_catch`
    /// in whichever image: the registers that calls do not preserve hold
    /// nothing of the caller's behind it. Any other function of the image
    /// itself may leave some of them alone, and GCC (`-fipa-ra`, on from
    /// `-O2`) then keeps the caller's values there. That takes the two in one
    /// translation unit, which the runtime's are not with a handler. A call
    /// through a register does not say where it goes.
    clears: bool,
}

/// What is known of the call `instruction` makes, if it makes one.
fn call(instruction: &InstructionIr, callees: &dyn CalleeSource) -> Option<Called> {
    instruction.effects.iter().find_map(|effect| match effect {
        Effect::AbiCall { target, .. } => {
            let direct = match target {
                ControlTarget::Direct { address } => Some(*address),
                _ => None,
            };
            let void = direct
                .and_then(|address| callees.name(address))
                .is_some_and(|name| name.starts_with("__cxa_end_catch"));
            Some(Called {
                void,
                clears: void
                    || direct
                        .or_else(|| crate::callee_effects::pointer_slot(target))
                        .is_some_and(|address| callees.unbound_import(address)),
            })
        }
        Effect::Call { .. } => Some(Called {
            void: false,
            clears: false,
        }),
        _ => None,
    })
}

/// Whether calls leave `root` as it was.
fn preserved(root: &str) -> bool {
    super::ssa_build::OBSERVED_PRESERVED.contains(&root)
}

/// A block of a routine, for the registers that calls do not preserve.
struct Step {
    routine: usize,
    start: u64,
    /// Whether it makes a call that ends what was written before
    /// (`Called::clears`).
    clears: bool,
    /// What it may write behind the last such call, the results of calls
    /// included.
    leaves: BTreeSet<String>,
    successors: Vec<u64>,
}

/// Of the registers that calls do not preserve, those that may hold what a
/// routine or the unwinder wrote where a routine goes on in the body at one of
/// `targets`. `entered`: where each routine starts, and whether it is a
/// landing pad; one may go on in another.
fn left_by_calls(
    steps: &[Step],
    entered: &[(u64, bool)],
    targets: &BTreeSet<u64>,
) -> BTreeMap<u64, BTreeSet<String>> {
    let at: BTreeMap<(usize, u64), usize> = (steps.iter().enumerate())
        .map(|(index, step)| ((step.routine, step.start), index))
        .collect();
    let mut before: Vec<BTreeSet<String>> = vec![BTreeSet::new(); steps.len()];
    let mut left: BTreeMap<u64, BTreeSet<String>> = BTreeMap::new();
    for (routine, &(start, pad)) in entered.iter().enumerate() {
        let thrown = THROWN.iter().filter(|_| pad).map(|&root| root.to_owned());
        if let Some(&first) = at.get(&(routine, start)) {
            before[first].extend(thrown);
        } else if targets.contains(&start) {
            // The pad is itself code of the body.
            left.entry(start).or_default().extend(thrown);
        }
    }
    let mut pending: Vec<usize> = (0..steps.len()).collect();
    while let Some(index) = pending.pop() {
        let step = &steps[index];
        let mut after = step.leaves.clone();
        if !step.clears {
            after.extend(before[index].iter().cloned());
        }
        for &next in &step.successors {
            // A place in the body may be where another landing pad starts.
            let own = at.get(&(step.routine, next));
            if own.is_none() && targets.contains(&next) {
                left.entry(next).or_default().extend(after.iter().cloned());
                continue;
            }
            let next_step = own.or_else(|| {
                let routine = entered.iter().position(|&(start, _)| start == next)?;
                at.get(&(routine, next))
            });
            if let Some(&next) = next_step {
                let known = before[next].len();
                before[next].extend(after.iter().cloned());
                if before[next].len() > known {
                    pending.push(next);
                }
            }
        }
    }
    left
}

/// The places of `graph`'s body where the routines of its landing pads go on.
pub(crate) fn of(
    graph: &FunctionGraph,
    ir_schema: u32,
    callees: &dyn CalleeSource,
) -> Vec<HandlerEntry> {
    let sections = pe_catch::elf_sections(graph);
    let exits: Vec<Vec<(u64, String)>> = sections
        .iter()
        .map(|section| match &section.graph {
            Ok(graph) => pe_catch::routine_exits(&graph.warnings),
            Err(_) => Vec::new(),
        })
        .collect();
    let targets: BTreeSet<u64> = exits
        .iter()
        .flatten()
        .filter(|(_, name)| name == BODY_EXIT_NAME)
        .map(|&(target, _)| target)
        .collect();
    if targets.is_empty() {
        return Vec::new();
    }
    // Of each routine, its calls, what its instructions write, and its blocks.
    let mut calls: Vec<BTreeSet<u64>> = Vec::new();
    let mut written: Vec<Option<BTreeSet<String>>> = Vec::new();
    let mut steps: Vec<Step> = Vec::new();
    // Routines that may go on anywhere: not decoded, or with a jump whose
    // targets are not known.
    let mut open: BTreeSet<usize> = BTreeSet::new();
    for (index, section) in sections.iter().enumerate() {
        let mut own_calls = BTreeSet::new();
        let mut own_written = Some(BTreeSet::new());
        if section.graph.is_err() {
            open.insert(index);
        }
        if let Ok(graph) = &section.graph {
            for block in &lift_function_for_schema(graph, ir_schema).blocks {
                let mut step = Step {
                    routine: index,
                    start: block.start,
                    clears: false,
                    leaves: BTreeSet::new(),
                    successors: block.successors.clone(),
                };
                for instruction in &block.instructions {
                    if let Some(called) = call(instruction, callees) {
                        own_calls.insert(instruction.address);
                        if called.clears {
                            step.clears = true;
                            step.leaves.clear();
                        }
                        if !called.void {
                            step.leaves.extend(RESULTS.map(str::to_owned));
                        }
                        continue;
                    }
                    let more = super::ssa_build::written_registers(instruction);
                    if let Some(more) = &more {
                        step.leaves
                            .extend(more.iter().filter(|root| !preserved(root)).cloned());
                    }
                    match (&mut own_written, more) {
                        (Some(all), Some(more)) => {
                            all.extend(more.into_iter().filter(|root| preserved(root)));
                        }
                        (all, _) => *all = None,
                    }
                }
                if block.successors.is_empty()
                    && (block.instructions.last()).is_some_and(super::ssa_build::jumps_indirectly)
                {
                    open.insert(index);
                }
                steps.push(step);
            }
        }
        calls.push(own_calls);
        written.push(own_written.filter(|_| !open.contains(&index)));
    }
    let entered: Vec<(u64, bool)> = (sections.iter())
        .map(|section| (section.address, !section.sites.is_empty()))
        .collect();
    let left = left_by_calls(&steps, &entered, &targets);
    let mut entries = Vec::new();
    for &target in &targets {
        // The routines on some way there: those that go on there, those that
        // go on in one of them, and those one of whose calls throws to one.
        let mut on_way: BTreeSet<usize> = (0..sections.len())
            .filter(|index| {
                open.contains(index) || exits[*index].iter().any(|(at, _)| *at == target)
            })
            .collect();
        let mut pending: Vec<usize> = on_way.iter().copied().collect();
        while let Some(index) = pending.pop() {
            let section = &sections[index];
            for before in 0..sections.len() {
                let leads = open.contains(&before)
                    || exits[before].iter().any(|(at, _)| *at == section.address)
                    || section
                        .sites
                        .iter()
                        .any(|site| calls[before].contains(site));
                if leads && on_way.insert(before) {
                    pending.push(before);
                }
            }
        }
        let mut all: Option<BTreeSet<String>> = Some(BTreeSet::new());
        let mut from = Some(BTreeSet::new());
        for &index in &on_way {
            match (&mut all, &written[index]) {
                (Some(all), Some(own)) => all.extend(own.iter().cloned()),
                (all, _) => *all = None,
            }
            let section = &sections[index];
            if section.graph.is_err() {
                from = None;
            }
            if let Some(from) = &mut from {
                from.extend(section.sites.iter().copied());
            }
        }
        match (&mut all, left.get(&target)) {
            (Some(all), Some(left)) => all.extend(left.iter().cloned()),
            // No block says how its routine comes there.
            (all, _) => *all = None,
        }
        entries.push(HandlerEntry {
            address: target,
            written: all,
            calls: from.map(|from| {
                from.into_iter()
                    .filter(|site| on_way.iter().all(|&index| !calls[index].contains(site)))
                    .collect()
            }),
        });
    }
    entries
}

/// Registers by address.
pub type Reads = BTreeMap<u64, BTreeSet<String>>;

/// The registers a body's text reads as handed over
/// (`__handed_rbx(0x12bf, v1)`), by the address where the routines go on.
fn marks<'a>(lines: impl Iterator<Item = &'a str>) -> Reads {
    let mut reads = Reads::new();
    for line in lines {
        for mark in line.split("__handed_").skip(1) {
            if let Some((root, rest)) = mark.split_once("(0x")
                && let Some((address, _)) = rest.split_once(',')
                && let Ok(address) = u64::from_str_radix(address, 16)
            {
                reads.entry(address).or_default().insert(root.to_owned());
            }
        }
    }
    reads
}

/// What is read of what `routines` (their starts, with their code) leave, by
/// the address where one goes on: in the body, what its text `lines` reads as
/// handed over; in another routine, what that one leaves as it was on some way
/// to such a place.
pub(crate) fn reads<'a>(
    lines: impl Iterator<Item = &'a str>,
    routines: &[(u64, Option<&FunctionGraph>)],
    ir_schema: u32,
    callees: &dyn CalleeSource,
) -> Reads {
    let body = marks(lines);
    if body.is_empty() {
        return body;
    }
    let mut blocks = Vec::new();
    for (routine, (_, graph)) in routines.iter().enumerate() {
        let Some(graph) = graph else {
            continue;
        };
        for block in lift_function_for_schema(graph, ir_schema).blocks {
            let mut ended = Ended::default();
            for instruction in &block.instructions {
                if let Some(called) = call(instruction, callees) {
                    ended.calls |= called.clears;
                    if !called.void {
                        ended.written.extend(RESULTS.map(str::to_owned));
                    }
                } else {
                    // One that may write anything need not write it.
                    ended.written.extend(
                        super::ssa_build::written_registers(instruction)
                            .into_iter()
                            .flatten(),
                    );
                }
            }
            blocks.push(Passed {
                routine,
                start: block.start,
                ended,
                successors: block.successors,
            });
        }
    }
    let starts: Vec<u64> = routines.iter().map(|&(start, _)| start).collect();
    read_behind(body, &starts, &blocks)
}

/// The registers whose value a block ends.
#[derive(Default)]
struct Ended {
    /// It makes a call that ends each that calls do not preserve
    /// (`Called::clears`).
    calls: bool,
    written: BTreeSet<String>,
}

/// A block of a routine, for what it leaves as it was.
struct Passed {
    routine: usize,
    start: u64,
    ended: Ended,
    successors: Vec<u64>,
}

/// `body`, and what is read of what is left at each of `starts`, where the
/// routines of `blocks` start.
fn read_behind(body: Reads, starts: &[u64], blocks: &[Passed]) -> Reads {
    let at: BTreeMap<(usize, u64), usize> = (blocks.iter().enumerate())
        .map(|(index, block)| ((block.routine, block.start), index))
        .collect();
    let mut before: Vec<BTreeSet<String>> = vec![BTreeSet::new(); blocks.len()];
    let mut reads = body.clone();
    loop {
        let mut changed = false;
        for (index, block) in blocks.iter().enumerate().rev() {
            let mut read: BTreeSet<String> = BTreeSet::new();
            for &next in &block.successors {
                // As in `left_by_calls`: a place in the body may be where
                // another landing pad starts.
                read.extend(match at.get(&(block.routine, next)) {
                    Some(&own) => before[own].iter().cloned().collect::<Vec<_>>(),
                    None => (reads.get(&next).into_iter().flatten().cloned()).collect(),
                });
            }
            read.retain(|root| {
                !block.ended.written.contains(root) && !(block.ended.calls && !preserved(root))
            });
            if read.len() > before[index].len() {
                before[index] = read;
                changed = true;
            }
        }
        for (routine, &start) in starts.iter().enumerate() {
            if let Some(&first) = at.get(&(routine, start))
                && !body.contains_key(&start)
                && !before[first].is_empty()
            {
                let known = reads.entry(start).or_default();
                changed |= known.len() < before[first].len();
                known.extend(before[first].iter().cloned());
            }
        }
        if !changed {
            return reads;
        }
    }
}

/// Whether `root` is read where a routine goes on at `target` ([`reads`]).
pub(crate) fn is_read(reads: &Reads, target: u64, root: &str) -> bool {
    reads.get(&target).is_some_and(|roots| roots.contains(root))
}

/// A [`HandlerEntry`] among the blocks and values of a function.
#[derive(Debug)]
pub(crate) struct Way {
    /// The block that begins there.
    pub block: u32,
    /// The calls whose exceptions lead there; `None` where one is not known.
    pub calls: Option<Vec<ValueId>>,
    /// The blocks control may come to from there.
    pub reaches: Vec<bool>,
}

/// The entries of `function` that its blocks have. `block_of` is the block of
/// each value.
pub(crate) fn ways(function: &Function, block_of: &[u32]) -> Vec<Way> {
    if function.handler_entries.is_empty() {
        return Vec::new();
    }
    let mut calls: BTreeMap<u64, ValueId> = BTreeMap::new();
    for (id, value) in function.values.iter().enumerate() {
        if matches!(value.op, Op::Call(_))
            && (block_of[id] as usize) < function.blocks.len()
            && let [insn] = function.origins.members(value.origin)
            && let Some(insn) = function.insns.get(*insn as usize)
        {
            calls.insert(insn.address, id as ValueId);
        }
    }
    let known: BTreeSet<u64> = function.insns.iter().map(|insn| insn.address).collect();
    let mut ways: Vec<Way> = Vec::new();
    for entry in &function.handler_entries {
        let block = (function.blocks.iter()).position(|block| block.start == entry.address);
        let Some(block) = block else {
            continue;
        };
        // (A call the function does not have throws nothing.)
        let calls = entry.calls.as_ref().and_then(|sites| {
            sites
                .iter()
                .filter(|site| known.contains(site))
                .map(|site| calls.get(site).copied())
                .collect()
        });
        ways.push(Way {
            block: block as u32,
            calls,
            reaches: Vec::new(),
        });
    }
    let reaches: Vec<Vec<bool>> = (ways.iter())
        .map(|way| {
            let mut reached = vec![false; function.blocks.len()];
            let mut pending = vec![way.block];
            while let Some(block) = pending.pop() {
                if std::mem::replace(&mut reached[block as usize], true) {
                    continue;
                }
                pending.extend(&function.blocks[block as usize].succs);
                pending.extend(ways.iter().filter_map(|next| {
                    let thrown = next.calls.as_ref().is_none_or(|calls| {
                        (calls.iter()).any(|&call| block_of[call as usize] == block)
                    });
                    thrown.then_some(next.block)
                }));
            }
            reached
        })
        .collect();
    for (way, reaches) in ways.iter_mut().zip(reaches) {
        way.reaches = reaches;
    }
    ways
}

#[cfg(test)]
#[path = "handler_entries_tests.rs"]
mod tests;
