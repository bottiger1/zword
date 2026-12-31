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
const RESULTS: [&str; 4] = ["rax", "rdx", "xmm0", "xmm1"];

/// An instruction of a body at which landing pads' routines go on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandlerEntry {
    pub address: u64,
    /// The registers the routines may write on the way; `None` for any.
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

/// Whether `instruction` calls something, and whether that is known to return
/// nothing (`__cxa_end_catch`).
fn call(instruction: &InstructionIr, callees: &dyn CalleeSource) -> Option<bool> {
    instruction.effects.iter().find_map(|effect| match effect {
        Effect::AbiCall { target, .. } => Some(match target {
            ControlTarget::Direct { address } => callees
                .name(*address)
                .is_some_and(|name| name.starts_with("__cxa_end_catch")),
            _ => false,
        }),
        Effect::Call { .. } => Some(false),
        _ => None,
    })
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
    // Of each routine, its calls, what its instructions write and what its
    // last call may leave where it goes on.
    let mut calls: Vec<BTreeSet<u64>> = Vec::new();
    let mut written: Vec<Option<BTreeSet<String>>> = Vec::new();
    let mut results: BTreeMap<(usize, u64), bool> = BTreeMap::new();
    for (index, section) in sections.iter().enumerate() {
        let mut own_calls = BTreeSet::new();
        let mut own_written = Some(BTreeSet::new());
        if let Ok(graph) = &section.graph {
            for block in &lift_function_for_schema(graph, ir_schema).blocks {
                let mut result = false;
                for instruction in &block.instructions {
                    if let Some(void) = call(instruction, callees) {
                        own_calls.insert(instruction.address);
                        result = !void;
                        continue;
                    }
                    match (
                        &mut own_written,
                        super::ssa_build::written_registers(instruction),
                    ) {
                        (Some(all), Some(more)) => all.extend(more),
                        (all, _) => *all = None,
                    }
                }
                for &target in &block.successors {
                    *results.entry((index, target)).or_default() |= result;
                }
            }
        }
        calls.push(own_calls);
        written.push(own_written);
    }
    let mut entries = Vec::new();
    for &target in &targets {
        // The routines on some way there: those that go on there, those that
        // go on in one of them, and those one of whose calls throws to one.
        let mut on_way: BTreeSet<usize> = (0..sections.len())
            .filter(|&index| exits[index].iter().any(|(at, _)| *at == target))
            .collect();
        let mut pending: Vec<usize> = on_way.iter().copied().collect();
        while let Some(index) = pending.pop() {
            let section = &sections[index];
            for before in 0..sections.len() {
                let leads = exits[before].iter().any(|(at, _)| *at == section.address)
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
            if results.get(&(index, target)).copied().unwrap_or(false)
                && let Some(all) = &mut all
            {
                all.extend(RESULTS.map(str::to_owned));
            }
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
