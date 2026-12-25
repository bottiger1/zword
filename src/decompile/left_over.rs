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
//!
//! What the last call left says nothing on its own (`return f();` and
//! `f(); return;` are the same code), but it is no result where another
//! exit leaves a value that is none ([`Exits::left_over`]).

use super::calls::{CallTable, entry_stack_offset};
use super::hir::{BlockId, Function, Op, Pred, RetLoc, Terminator, ValueId, VarId};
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
    /// What the last call left, which nothing reads: `return f();` and
    /// `f(); return;` are the same code.
    LastCall,
    /// Nothing but the return reads it: it may be the result.
    MayBeResult,
}

/// What a branch on the way to a return says of the call result it tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tested {
    /// The whole result is zero.
    Zero,
    /// Its low byte is zero: the callee returns a `bool`.
    FalseByte,
    /// Its low byte is not zero.
    TrueByte,
}

/// What the exits of a function leave in RAX.
#[derive(Debug, Clone, Copy, Default)]
struct Exits {
    /// A leftover, whether or not a branch tested it ([`Leaf::LeftOver`]).
    any_left_over: bool,
    /// The following, of values no branch on the way tested.
    left_over: bool,
    neutral: bool,
    last_call: bool,
    zero: bool,
    false_byte: bool,
    true_byte: bool,
    tail_call: bool,
}

impl Exits {
    /// Whether the function most likely returns nothing. The shares are
    /// those of `void` among the functions of an image MSVC built whose
    /// debug information gives a type.
    fn left_over(self) -> bool {
        if self.tail_call {
            // A call handed on, beside an exit with a leftover or with what
            // another call left: no value function among 759. `if (ready(q))
            // drain(q);` leaves the false byte of `ready`, as `return
            // ready(q) && drain(q);` does: 122 of 127. With a tested
            // pointer instead it is mostly `p = f(); return p ? g(p) : 0;`.
            let only_false = self.false_byte
                && !(self.left_over || self.neutral || self.last_call)
                && !(self.zero || self.true_byte);
            return self.left_over || self.last_call || only_false;
        }
        if self.last_call {
            // 1,057 of 1,067. Beside a leftover alone only 96 in 100.
            return self.neutral || self.zero || self.false_byte || self.true_byte;
        }
        // Zero at each exit because a branch found the callee's result so:
        // 66 of 66.
        self.any_left_over
            || (self.zero || self.false_byte) && !(self.neutral || self.true_byte || self.left_over)
    }
}

/// Whether every value RAX may hold at a return of `function` is a
/// leftover of other work, or what the last call left on some of several
/// exits. False past the limits.
pub(crate) fn rax_left_over(function: &Function, ir: &FunctionIr, table: &CallTable) -> bool {
    let sp = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
        .and_then(|at| VarId::try_from(at).ok());
    let read = read_values(function);
    let mut exits = Exits::default();
    for (at, block) in function.blocks.iter().enumerate() {
        let values = match &block.term {
            Terminator::Return { values, .. } => values,
            Terminator::TailCall { .. } => {
                exits.tail_call = true;
                continue;
            }
            Terminator::Unrecovered { .. } | Terminator::IndirectJump { .. } => return false,
            _ => continue,
        };
        for &(loc, value) in values {
            if !matches!(loc, RetLoc::Integer(_)) {
                continue;
            }
            let mut seen: Vec<ValueId> = Vec::new();
            // Each value with the edge it comes over: the return's own block
            // for one no join brings.
            let mut work = vec![(value, at as BlockId, None)];
            while let Some((id, from, to)) = work.pop() {
                if seen.contains(&id) {
                    continue;
                }
                if seen.len() >= MAX_FOLLOWED {
                    return false;
                }
                seen.push(id);
                if let Op::Phi { inputs, .. } = &function.value(id).op {
                    let join = function
                        .blocks
                        .iter()
                        .position(|block| block.phis.contains(&id))
                        .map(|join| join as BlockId);
                    work.extend(inputs.iter().map(|&(from, input)| (input, from, join)));
                    continue;
                }
                let leaf = leaf(function, table, id, read[id as usize], sp);
                exits.any_left_over |= leaf == Leaf::LeftOver;
                let tested = matches!(function.value(id).op, Op::CallResult { .. })
                    .then(|| tested(function, id, from, to))
                    .flatten();
                match (tested, leaf) {
                    (_, Leaf::MayBeResult) => return false,
                    (Some(Tested::Zero), _) => exits.zero = true,
                    (Some(Tested::FalseByte), _) => exits.false_byte = true,
                    (Some(Tested::TrueByte), _) => exits.true_byte = true,
                    (None, Leaf::LeftOver) => exits.left_over = true,
                    (None, Leaf::Neutral) => exits.neutral = true,
                    (None, Leaf::LastCall) => exits.last_call = true,
                }
            }
        }
    }
    exits.left_over() && !super::return_uses::writes_dedicated_result(ir)
}

/// What the branch that leads over the edge `from` to `to` (or on the way
/// to `from`) says of the call result `call`.
fn tested(
    function: &Function,
    call: ValueId,
    from: BlockId,
    to: Option<BlockId>,
) -> Option<Tested> {
    /// Blocks followed back, each the only one before the next.
    const MOST: usize = 16;
    let (mut from, mut to) = (from, to);
    for _ in 0..MOST {
        let block = &function.blocks[from as usize];
        if let (Some(to), Terminator::Branch { cond, then_, else_ }) = (to, &block.term)
            && then_ != else_
            && let Op::Cmp { pred, a, b } = function.value(*cond).op
            && matches!(function.value(b).op, Op::Const(zero) if zero.get() == 0)
        {
            let mut value = a;
            while let Op::Extract { lo: 0, v } | Op::Ext { v, .. } = function.value(value).op {
                value = v;
            }
            if value == call {
                let zero = match pred {
                    Pred::Eq => to == *then_,
                    Pred::Ne => to == *else_,
                    _ => return None,
                };
                return match (zero, function.value(a).bits) {
                    (true, 8) => Some(Tested::FalseByte),
                    (true, _) => Some(Tested::Zero),
                    (false, 8) => Some(Tested::TrueByte),
                    (false, _) => None,
                };
            }
        }
        let [before] = block.preds[..] else {
            return None;
        };
        (from, to) = (before, Some(from));
    }
    None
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
                Leaf::LastCall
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
