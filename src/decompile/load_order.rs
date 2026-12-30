//! Plain loads the text shows in another order than the code runs them.
//!
//! `uint32_t v1 = p->value; if (p->state == 2) return v1;` may stand for
//! code that reads `state` first: a load read once is printed at its reader,
//! past other loads. In one thread the order of two loads cannot be seen.
//! Another thread that writes both places can see it, and nothing tells a
//! load of such a place from another: an acquire load of x86-64 is a plain
//! MOV. The text says so ([`CLAUSE`]) where the function also has an atomic
//! instruction, or waits in a loop for what another thread writes; the
//! documentation says it of every function.
//!
//! A pair counts only when both loads stand in one block and the text shows
//! them in different lines, the later one first. Loads of two blocks that run
//! one after the other do not count, although the text may show them in the
//! other order as well. In one expression C leaves the order open. A load in the part of the frame whose address the function
//! keeps to itself is no other thread's. The readable view moves loads as
//! well (`fold_loads`); what it moves counts by the text alone.

use std::collections::HashMap;

use super::condense_alias::Aliasing;
use super::emit::writes_memory;
use super::hir::{BlockId, Function, IntrinsicDef, Op};
use super::origin::{InsnIx, OriginId};
use crate::ir::{CallConvention, Effect, X86SystemOp};

/// The most blocks of a loop that is looked at as one that waits.
const MAX_WAIT_BLOCKS: usize = 8;

/// The `// assumes:` clause of a function with such a pair.
pub(super) const CLAUSE: &str =
    "no other thread writes what plain loads read: they may stand in another order than they run";

/// Whether the text of `function` needs [`CLAUSE`], with the last line that
/// prints an access of memory of each origin.
pub(super) fn matters(
    function: &Function,
    convention: Option<CallConvention>,
    shown: &HashMap<OriginId, usize>,
) -> bool {
    (has_atomic(function) || waits(function)) && reordered(function, convention, shown)
}

/// Whether an instruction of `function` is there for other threads: a
/// locked one, an exchange with memory, an exclusive store or a full fence.
fn has_atomic(function: &Function) -> bool {
    function.insns.iter().any(|insn| insn.atomic)
        || function.values.iter().any(|value| match &value.op {
            Op::OpaqueEffect { reason, .. } => (function.symbols.get(*reason as usize))
                .is_some_and(|reason| reason.contains("atomic")),
            Op::Intrinsic { name, .. } => matches!(
                function.intrinsics.get(*name as usize),
                Some(IntrinsicDef::Effect { effect, .. })
                    if matches!(
                        **effect,
                        Effect::X86System { op: X86SystemOp::MemoryFence, .. }
                            | Effect::Aarch64StoreExclusive { .. }
                    )
            ),
            _ => false,
        })
}

/// Whether a loop of `function` can end only by what another thread writes:
/// it loads, writes no memory, and no value changes from one round to the
/// next.
fn waits(function: &Function) -> bool {
    (0..function.blocks.len() as BlockId).any(|header| {
        let latches: Vec<BlockId> = (function.blocks[header as usize].preds.iter().copied())
            .filter(|&latch| dominates(function, header, latch))
            .collect();
        if latches.is_empty() {
            return false;
        }
        let mut within = vec![header];
        let mut open = latches;
        while let Some(block) = open.pop() {
            if !within.contains(&block) {
                if within.len() == MAX_WAIT_BLOCKS {
                    return false;
                }
                within.push(block);
                open.extend(&function.blocks[block as usize].preds);
            }
        }
        let mut loads = false;
        for &block in &within {
            let block = &function.blocks[block as usize];
            if block.phis.iter().any(|&phi| function.value(phi).uses > 0) {
                return false;
            }
            for &id in &block.body {
                match function.value(id).op {
                    Op::Load { .. } => loads = true,
                    _ if writes_memory(function, id) => return false,
                    _ => {}
                }
            }
        }
        loads
    })
}

/// Whether every path to `block` runs `by`.
fn dominates(function: &Function, by: BlockId, mut block: BlockId) -> bool {
    loop {
        if block == by {
            return true;
        }
        let above = function.blocks[block as usize].idom;
        if above == block {
            return false;
        }
        block = above;
    }
}

/// Whether the text shows two loads of one block in the other order.
fn reordered(
    function: &Function,
    convention: Option<CallConvention>,
    shown: &HashMap<OriginId, usize>,
) -> bool {
    let aliasing = Aliasing::new(function, convention);
    function.blocks.iter().any(|block| {
        let mut loads: Vec<(InsnIx, usize)> = (block.body.iter())
            .filter(|&&id| matches!(function.value(id).op, Op::Load { .. }))
            .filter(|&&id| !aliasing.private_stack_access(function, id))
            .filter_map(|&id| {
                let origin = function.value(id).origin;
                let &first = function.origins.members(origin).first()?;
                Some((first, *shown.get(&origin)?))
            })
            .collect();
        loads.sort_unstable();
        let mut furthest = 0;
        loads.iter().any(|&(_, at)| {
            let before = at < furthest;
            furthest = furthest.max(at);
            before
        })
    })
}

/// Whether the text says by a name that `function` has an atomic operation,
/// or shows a loop that only waits.
pub(super) fn shows_threads(lines: &[String]) -> bool {
    let atomic = ["__atomic_", "__sync_", "_Interlocked"];
    (lines.iter()).any(|line| atomic.iter().any(|name| line.contains(name)))
        || lines
            .windows(2)
            .any(|pair| pair[0].trim_start().starts_with("while (") && pair[1].trim() == "}")
}
