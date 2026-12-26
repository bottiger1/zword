//! Comparisons the width of an operand decides.
//!
//! `x > 0xffffffffffffffff` holds for no 64-bit `x`, and neither does
//! `(uint64_t)(uint32_t)x > 0xffffffff` or an unsigned `x < 0`. A compiler
//! that is not asked to optimise, or whose own bound on a size was a constant
//! of a template, leaves such a comparison in the code with a branch nothing
//! can take. The comparison is replaced by its answer; simplification then
//! drops the branch and records its instructions as never executed.
//!
//! A comparison stays where it is the only reader of a load or of an
//! instruction that may trap: the text without it would not show that the
//! program makes that access. So does one whose operand an indirect jump is
//! computed from: `(x & 3) > 3` before a jump table says how long the table
//! is, and recognising the `switch` reads it there.

use std::collections::HashSet;

use super::hir::{Class, Function, Op, Pred, Terminator, Value, ValueId};
use super::rules::{const_compare, low_mask};
use super::{simplify, unread_loads};
use crate::ir::BinaryOp;

/// How many operations a bound is looked for through.
const DEPTH: u32 = 6;

/// The greatest number the bits of `id` can hold, read as unsigned.
fn highest(function: &Function, id: ValueId, depth: u32) -> u128 {
    let value = function.value(id);
    let all = low_mask(value.bits);
    if depth == 0 {
        return all;
    }
    let of = |id| highest(function, id, depth - 1);
    let bound = match value.op {
        Op::Const(constant) => constant.get(),
        Op::Ext { signed: false, v } => of(v),
        Op::Extract { lo, v } => of(v).checked_shr(u32::from(lo)).unwrap_or(0),
        Op::Bin(BinaryOp::And, a, b) => of(a).min(of(b)),
        Op::Bin(BinaryOp::ShiftRight, a, count) => match function.value(count).op {
            Op::Const(count) if count.get() < u128::from(value.bits) => of(a) >> count.get() as u32,
            _ => all,
        },
        Op::Select { t, f, .. } => of(t).max(of(f)),
        _ => all,
    };
    bound.min(all)
}

/// The answer of the comparison `value`, if every number its left operand
/// can hold gives the same one.
fn decided(function: &Function, value: &Value) -> Option<bool> {
    let Op::Cmp { pred, a, b } = value.op else {
        return None;
    };
    let (left, right) = (function.value(a), function.value(b));
    let Op::Const(bound) = right.op else {
        return None;
    };
    // Where the image is loaded decides an address.
    if left.class != Class::Int || !(1..=64).contains(&left.bits) || right.address != 0 {
        return None;
    }
    let (bits, bound) = (left.bits, bound.get() & low_mask(left.bits));
    if matches!(left.op, Op::Const(_)) {
        return None;
    }
    let high = highest(function, a, DEPTH);
    let (least, most) = match pred {
        Pred::Eq | Pred::Ne => return (bound > high).then_some(pred == Pred::Ne),
        Pred::Ult | Pred::Ule | Pred::Ugt | Pred::Uge => (0, high),
        Pred::Slt | Pred::Sle | Pred::Sgt | Pred::Sge => {
            let sign = 1u128 << (bits - 1);
            if high < sign {
                (0, high)
            } else {
                (sign, sign - 1)
            }
        }
    };
    // An order relation with a constant changes its answer at most once from
    // the least number to the greatest.
    let first = const_compare(pred, least, bound, bits);
    (first == const_compare(pred, most, bound, bits)).then_some(first)
}

/// The values an indirect jump finds its target with. A comparison of one is
/// the guard that says how many entries a jump table has.
fn jump_values(function: &Function) -> HashSet<ValueId> {
    let mut found = HashSet::new();
    let mut pending = Vec::new();
    for block in &function.blocks {
        if matches!(
            block.term,
            Terminator::IndirectJump { .. } | Terminator::Unrecovered { .. }
        ) {
            block.term.for_each_operand(|id| pending.push(id));
        }
    }
    while let Some(id) = pending.pop() {
        if found.insert(id) {
            let op = &function.value(id).op;
            op.for_each_operand(|operand| pending.push(operand));
        }
    }
    found
}

/// `id` without the conversions that keep its number or a part of it.
fn converted(function: &Function, mut id: ValueId) -> ValueId {
    while let Op::Ext { v, .. } | Op::Extract { v, .. } = function.value(id).op {
        id = v;
    }
    id
}

/// The values the function still computes with the comparisons `answered`
/// replaced, without the blocks nothing then reaches.
fn read(function: &Function, answered: &[(ValueId, bool)]) -> HashSet<ValueId> {
    let answer = |id: ValueId| {
        answered
            .iter()
            .find(|&&(compare, _)| compare == id)
            .map(|&(_, holds)| holds)
    };
    let mut reached = vec![false; function.blocks.len()];
    let mut blocks = vec![0];
    while let Some(block) = blocks.pop() {
        if std::mem::replace(&mut reached[block as usize], true) {
            continue;
        }
        let term = &function.blocks[block as usize].term;
        match *term {
            Terminator::Branch { cond, then_, else_ } if answer(cond).is_some() => {
                blocks.push(if answer(cond) == Some(true) {
                    then_
                } else {
                    else_
                });
            }
            _ => blocks.extend(term.successors()),
        }
    }
    let mut pending = Vec::new();
    for (block, _) in function.blocks.iter().zip(&reached).filter(|(_, on)| **on) {
        let placed = block.phis.iter().chain(&block.body);
        pending.extend(placed.copied().filter(|&id| function.is_root(id)));
        block.term.for_each_operand(|id| pending.push(id));
    }
    let mut live = HashSet::new();
    while let Some(id) = pending.pop() {
        if answer(id).is_some() || !live.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Phi { inputs, .. } => pending.extend(
                inputs
                    .iter()
                    .filter(|(from, _)| reached[*from as usize])
                    .map(|&(_, input)| input),
            ),
            op => op.for_each_operand(|operand| pending.push(operand)),
        }
    }
    live
}

/// Whether `compare` reads, through whatever computes its operands, an
/// access that is not among the values `live`. A load from the function's own
/// `frame` is none, as in `unread_loads`.
fn sole_reader(
    function: &Function,
    compare: ValueId,
    live: &HashSet<ValueId>,
    frame: &[bool],
) -> bool {
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    function
        .value(compare)
        .op
        .for_each_operand(|operand| pending.push(operand));
    while let Some(id) = pending.pop() {
        if live.contains(&id) || !seen.insert(id) {
            continue;
        }
        let op = &function.value(id).op;
        match op {
            Op::Load { addr, .. } if !frame[*addr as usize] => return true,
            Op::Intrinsic { .. } => return true,
            _ => {}
        }
        op.for_each_operand(|operand| pending.push(operand));
    }
    false
}

/// Replace the comparisons a width decides. Whether there were any.
pub fn run(function: &mut Function) -> bool {
    let mut answered: Vec<(ValueId, bool)> = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            if let Some(holds) = decided(function, function.value(id)) {
                answered.push((id, holds));
            }
        }
    }
    if !answered.is_empty() {
        let guards = jump_values(function);
        answered.retain(|&(id, _)| match function.value(id).op {
            Op::Cmp { a, .. } => !guards.contains(&a) && !guards.contains(&converted(function, a)),
            _ => false,
        });
    }
    let frame = match answered.is_empty() {
        true => Vec::new(),
        false => unread_loads::frame_addresses(function),
    };
    // One that stays keeps what it reads, and the blocks behind it.
    while !answered.is_empty() {
        let live = read(function, &answered);
        let before = answered.len();
        answered.retain(|&(id, _)| !sole_reader(function, id, &live, &frame));
        if answered.len() == before {
            break;
        }
    }
    for &(id, holds) in &answered {
        function.values[id as usize].op = Op::constant(u128::from(holds));
    }
    !answered.is_empty()
}

/// [`run`], then simplification again where it changed anything.
pub fn run_and_simplify(
    function: &mut Function,
    options: &simplify::Options,
    stats: simplify::Stats,
) -> simplify::Stats {
    if stats.limit.is_some() || !run(function) {
        return stats;
    }
    simplify::run_again(function, options, stats)
}
