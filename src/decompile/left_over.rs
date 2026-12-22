//! Whether RAX at a Microsoft x64 function's returns looks left over from
//! other work, not set as a result (docs/pseudocode-semantics.md "Return
//! types").
//!
//! An optimizing compiler writes a result to RAX for the return. Where no
//! instruction does (`return_uses::writes_dedicated_result`) and every
//! value RAX may hold at a return is one the function made for something
//! else, the function most likely returns nothing. That is no proof: `int r
//! = f(); g = 1; return r;` leaves RAX as `f(); g = 1;` does. The evidence
//! line of an unknown type says so and the type stays unknown; only the
//! readable view acts on it (`super::guesses`), with its mark. Checked
//! against the debug information of two images MSVC built, about 5,700
//! functions the rule picks: 98 and 99 in 100 are `void`.

use super::calls::{CallTable, entry_stack_offset};
use super::hir::{BlockId, Function, Op, RetLoc, Terminator, ValueId, VarId};
use crate::ir::{BinaryOp, FunctionIr};
use crate::ssa::Variable;

/// What the evidence of an unknown return type adds.
pub(crate) const EVIDENCE: &str = "RAX looks left over from other work";

/// The most values followed from one return, and blocks from one call.
const MAX_FOLLOWED: usize = 256;

/// What a value RAX holds at a return says of the return type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    /// Made for other work: another instruction reads it, a call returned
    /// it and the function went on, or it is an address in the function's
    /// own frame.
    LeftOver,
    /// Says nothing: no value the function made.
    Neutral,
    /// Nothing but the return reads it, or it is the last thing the
    /// function did: it may be the result.
    MayBeResult,
}

/// Whether every value RAX may hold at a return of `function` is a
/// leftover of other work and at least one is known to be. False where a
/// tail call hands on its callee's result, and past the limits.
pub(crate) fn rax_left_over(function: &Function, ir: &FunctionIr, table: &CallTable) -> bool {
    let sp = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
        .and_then(|at| VarId::try_from(at).ok());
    let read = read_values(function);
    let mut left_over = false;
    for block in &function.blocks {
        let values = match &block.term {
            Terminator::Return { values, .. } => values,
            Terminator::TailCall { .. }
            | Terminator::Unrecovered { .. }
            | Terminator::IndirectJump { .. } => return false,
            _ => continue,
        };
        for &(loc, value) in values {
            if !matches!(loc, RetLoc::Integer(_)) {
                continue;
            }
            let mut seen: Vec<ValueId> = Vec::new();
            let mut work = vec![value];
            while let Some(id) = work.pop() {
                if seen.contains(&id) {
                    continue;
                }
                if seen.len() >= MAX_FOLLOWED {
                    return false;
                }
                seen.push(id);
                if let Op::Phi { inputs, .. } = &function.value(id).op {
                    work.extend(inputs.iter().map(|&(_, input)| input));
                    continue;
                }
                match leaf(function, table, id, read[id as usize], sp) {
                    Leaf::LeftOver => left_over = true,
                    Leaf::Neutral => {}
                    Leaf::MayBeResult => return false,
                }
            }
        }
    }
    left_over && !super::return_uses::writes_dedicated_result(ir)
}

/// For each value, whether something other than a join or a return reads
/// it.
fn read_values(function: &Function) -> Vec<bool> {
    let mut read = vec![false; function.values.len()];
    for block in &function.blocks {
        for &id in &block.body {
            let op = &function.value(id).op;
            if !matches!(op, Op::CallResult { .. }) {
                op.for_each_operand(|operand| read[operand as usize] = true);
            }
        }
        if !matches!(block.term, Terminator::Return { .. }) {
            block
                .term
                .for_each_operand(|operand| read[operand as usize] = true);
        }
    }
    read
}

fn leaf(
    function: &Function,
    table: &CallTable,
    id: ValueId,
    read: bool,
    sp: Option<VarId>,
) -> Leaf {
    let in_frame =
        |id: ValueId| sp.is_some_and(|sp| entry_stack_offset(function, id, sp).is_some());
    let either = |left_over: bool| {
        if left_over {
            Leaf::LeftOver
        } else {
            Leaf::MayBeResult
        }
    };
    match &function.value(id).op {
        // No program returns the address of its own frame, nor one mixed
        // with the stack cookie.
        _ if in_frame(id) => Leaf::LeftOver,
        Op::Bin(BinaryOp::Xor, a, b) if in_frame(*a) || in_frame(*b) => Leaf::LeftOver,
        // `p = f(); if (p) return p;`: a result tested and handed on.
        Op::CallResult { call, .. } if ends_the_function(function, table, *call) => {
            if read {
                Leaf::Neutral
            } else {
                Leaf::MayBeResult
            }
        }
        Op::CallResult { .. } => Leaf::LeftOver,
        // `x = p->n; p->n = x + 1;` with the old value still in RAX: a
        // function that returns nothing steps the location, or RAX, in
        // place.
        Op::Load { addr, .. } if old_value(function, id, *addr) => Leaf::MayBeResult,
        Op::Load { .. } | Op::Const(_) | Op::Bin(..) => either(read),
        Op::Unknown { .. } => Leaf::Neutral,
        // A widened value is as often a result as not (`return x->flag;`
        // after a test of the flag): it decides nothing.
        Op::Ext { .. } if read => Leaf::Neutral,
        _ => Leaf::MayBeResult,
    }
}

/// Whether the function stores a value computed from `loaded` where it
/// loaded it from.
fn old_value(function: &Function, loaded: ValueId, address: ValueId) -> bool {
    let place = |id: ValueId| match function.value(id).op {
        Op::Bin(BinaryOp::Add, base, offset) => match function.value(offset).op {
            Op::Const(offset) => (base, offset.get()),
            _ => (id, 0),
        },
        _ => (id, 0),
    };
    let stores = function
        .blocks
        .iter()
        .flat_map(|block| &block.body)
        .filter_map(|&id| match function.value(id).op {
            Op::Store { addr, v, .. } if place(addr) == place(address) => Some(v),
            _ => None,
        });
    let mut work: Vec<ValueId> = stores.collect();
    let mut seen: Vec<ValueId> = Vec::new();
    while let Some(id) = work.pop() {
        if id == loaded {
            return !seen.is_empty();
        }
        if seen.contains(&id) || seen.len() >= MAX_FOLLOWED {
            continue;
        }
        seen.push(id);
        match function.value(id).op {
            Op::Bin(_, a, b) => work.extend([a, b]),
            Op::Ext { v, .. } | Op::Extract { v, .. } => work.push(v),
            _ => {}
        }
    }
    false
}

/// Whether some path from `call` reaches a return with no store and no
/// other call on it: `return f();`, after the registers are restored.
fn ends_the_function(function: &Function, table: &CallTable, call: ValueId) -> bool {
    // The check of the frame's cookie before `ret` is no work of the
    // function's.
    let acts = |id: &ValueId| match &function.value(*id).op {
        Op::Store { .. } => true,
        Op::Call(_) => !table.of_value(*id).is_some_and(|call| call.keeps_result),
        _ => false,
    };
    let Some((block, at)) = function.blocks.iter().find_map(|block| {
        let at = block.body.iter().position(|&id| id == call)?;
        Some((block, at))
    }) else {
        return true;
    };
    if block.body[at + 1..].iter().any(acts) {
        return false;
    }
    let mut seen: Vec<BlockId> = Vec::new();
    let mut work = match &block.term {
        Terminator::Return { .. } => return true,
        term => term.successors(),
    };
    while let Some(next) = work.pop() {
        if seen.contains(&next) {
            continue;
        }
        if seen.len() >= MAX_FOLLOWED {
            return true;
        }
        seen.push(next);
        let block = &function.blocks[next as usize];
        if block.body.iter().any(acts) {
            continue;
        }
        if matches!(block.term, Terminator::Return { .. }) {
            return true;
        }
        work.extend(block.term.successors());
    }
    false
}
