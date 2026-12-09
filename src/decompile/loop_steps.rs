//! Loop steps computed where the loop tests them.
//!
//! A compiler steps an induction variable wherever its register allocator
//! liked, often at the top of the body (`lea rax, [rbx+0x10]` early, the
//! compare at the end). In SSA the step is a value `next = p + c` of the
//! header's join `p = phi(init, next)`. Where `next` is defined, `p` is
//! often still read by the rest of the body, so the two cannot share a
//! variable and the text copies `v2 = v3` on the back edge, which forces
//! `while (true)`.
//!
//! [`sink_steps`] moves such a step down to the latch: just before its
//! first reader there, or to the end of the latch's body. The step is a
//! pure addition or subtraction, so where it is computed changes nothing
//! but which values are live at the same time: the join and its step can
//! then share a variable (`emit::coalesce`, which decides that from the
//! liveness it computes itself), printed as `p = p + c` at the latch.
//!
//! The move is a valid SSA reordering. The step's operands are the join,
//! which the loop header defines and so dominates the latch, and a value
//! that dominated the step's old position, which dominates the latch
//! because the step flows into the join from the latch. Every reader of
//! the step other than that join input is in the latch at or after the new
//! position.

use std::collections::{HashMap, HashSet};

use super::hir::{Function, Op, ValueId};
use crate::ir::BinaryOp;

/// Steps moved per function at most.
const MAX_STEPS: usize = 256;

/// Where a value is read: by a value of a block's body (block, position),
/// by a block's terminator, or by a join as its input from a block.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reader {
    Body(u32, usize),
    Term(u32),
    Phi(ValueId, u32),
}

/// Values followed from a join through the values computed from it.
const MAX_FOLLOWED: usize = 64;

/// Whether `phi`, or a value computed from it (through at most
/// [`MAX_FOLLOWED`] values, any not followed counting as read late), is
/// read at or after position `target` of `latch` or by its terminator.
fn read_late(
    function: &Function,
    readers: &HashMap<ValueId, Vec<Reader>>,
    phi: ValueId,
    latch: u32,
    target: usize,
) -> bool {
    let mut work = vec![phi];
    let mut seen = HashSet::new();
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > MAX_FOLLOWED {
            return true;
        }
        for reader in readers.get(&id).map(Vec::as_slice).unwrap_or(&[]) {
            match *reader {
                Reader::Term(at) if at == latch => return true,
                Reader::Body(at, index) if at == latch && index >= target => return true,
                Reader::Body(at, index) => {
                    let user = function.blocks[at as usize].body[index];
                    // The step itself reads the join.
                    if !user_is_step(function, user, phi) {
                        work.push(user);
                    }
                }
                _ => {}
            }
        }
    }
    false
}

/// Whether `user` is a step `phi + c` or `phi - c` that flows into `phi`.
fn user_is_step(function: &Function, user: ValueId, phi: ValueId) -> bool {
    let Op::Phi { inputs, .. } = &function.value(phi).op else {
        return false;
    };
    inputs.iter().any(|&(_, input)| input == user)
        && matches!(
            function.value(user).op,
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, _) if a == phi
        )
}

/// Move each loop step whose only readers are the loop's join and values
/// of its latch to the latch, just before its first reader there.
pub(crate) fn sink_steps(function: &mut Function) {
    // Where each value is defined, and who reads it.
    let mut defined: HashMap<ValueId, (u32, usize)> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for (position, &id) in block.body.iter().enumerate() {
            defined.insert(id, (index as u32, position));
        }
    }
    let mut readers: HashMap<ValueId, Vec<Reader>> = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &phi in &block.phis {
            if let Op::Phi { inputs, .. } = &function.value(phi).op {
                for &(pred, input) in inputs.iter() {
                    readers
                        .entry(input)
                        .or_default()
                        .push(Reader::Phi(phi, pred));
                }
            }
        }
        for (position, &id) in block.body.iter().enumerate() {
            function.value(id).op.for_each_operand(|operand| {
                readers
                    .entry(operand)
                    .or_default()
                    .push(Reader::Body(index as u32, position))
            });
        }
        block.term.for_each_operand(|operand| {
            readers
                .entry(operand)
                .or_default()
                .push(Reader::Term(index as u32))
        });
    }
    let mut moves: Vec<(ValueId, u32, usize)> = Vec::new();
    for block in &function.blocks {
        for &phi in &block.phis {
            let Op::Phi { inputs, .. } = &function.value(phi).op else {
                continue;
            };
            for &(latch, next) in inputs.iter() {
                if moves.len() >= MAX_STEPS {
                    break;
                }
                let value = function.value(next);
                let Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, _) = value.op else {
                    continue;
                };
                if a != phi || value.bits != function.value(phi).bits {
                    continue;
                }
                let Some(&(home, position)) = defined.get(&next) else {
                    continue;
                };
                let Some(list) = readers.get(&next) else {
                    continue;
                };
                // The join's input from the latch, once; everything else
                // in the latch.
                let mut first = usize::MAX;
                let mut joins = 0;
                let ok = list.iter().all(|reader| match *reader {
                    Reader::Phi(other, pred) => {
                        joins += 1;
                        other == phi && pred == latch
                    }
                    Reader::Body(at, index) => {
                        if at == latch {
                            first = first.min(index);
                            true
                        } else {
                            false
                        }
                    }
                    Reader::Term(at) => at == latch,
                });
                if !ok || joins != 1 {
                    continue;
                }
                let target = if first == usize::MAX {
                    function.blocks[latch as usize].body.len()
                } else {
                    first
                };
                // Already where it would go.
                if home == latch && (position + 1 == target || position == target) {
                    continue;
                }
                if home == latch && position > target {
                    continue;
                }
                // The join must not be needed where the step would go: no
                // reader of it, or of a value computed from it, at or after
                // that place or in the latch's test, where a value read
                // in place would be printed after the step.
                if read_late(function, &readers, phi, latch, target) {
                    continue;
                }
                moves.push((next, latch, target));
            }
        }
    }
    // Each step goes before the value that stands at its target now
    // (its anchor), or to the end of the latch. A step whose anchor moves
    // itself stays.
    let anchors: Vec<(ValueId, u32, Option<ValueId>)> = moves
        .iter()
        .map(|&(next, latch, target)| {
            (
                next,
                latch,
                function.blocks[latch as usize].body.get(target).copied(),
            )
        })
        .collect();
    let candidates: HashSet<ValueId> = anchors.iter().map(|&(next, ..)| next).collect();
    let anchors: Vec<_> = anchors
        .into_iter()
        .filter(|&(_, _, anchor)| anchor.is_none_or(|anchor| !candidates.contains(&anchor)))
        .collect();
    if anchors.is_empty() {
        return;
    }
    let moving: HashSet<ValueId> = anchors.iter().map(|&(next, ..)| next).collect();
    for block in &mut function.blocks {
        block.body.retain(|id| !moving.contains(id));
    }
    for (next, latch, anchor) in anchors {
        let body = &mut function.blocks[latch as usize].body;
        let at = anchor
            .and_then(|anchor| body.iter().position(|&id| id == anchor))
            .unwrap_or(body.len());
        body.insert(at, next);
    }
}
