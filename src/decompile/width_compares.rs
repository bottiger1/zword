//! Comparisons the width of an operand decides.
//!
//! `x > 0xffffffffffffffff` holds for no 64-bit `x`, and neither does
//! `(uint64_t)(uint32_t)x > 0xffffffff` or an unsigned `x < 0`. A compiler
//! that is not asked to optimise, or whose own bound on a size was a constant
//! of a template, leaves such a comparison in the code with a branch nothing
//! can take. The comparison is replaced by its answer; simplification then
//! drops the branch and records its instructions as never executed.
//!
//! A comparison stays where a load or an instruction that may trap would have
//! no reader without it, because it is the only one or because its answer
//! discards what the others compute: the text would not show that the program
//! makes that access. So does one whose operand an indirect jump is
//! computed from: `(x & 3) > 3` before a jump table says how long the table
//! is, and recognising the `switch` reads it there.

use std::collections::HashSet;

use super::hir::{Class, Function, Op, Pred, Terminator, Value, ValueId};
use super::rules::{const_compare, low_mask};
use super::{simplify, unread_loads};
use crate::ir::BinaryOp;

/// How many operations a bound is looked for through.
const DEPTH: u32 = 6;

/// How many comparisons of a function are tried one by one where replacing
/// all of them loses an access.
const MAX_SINGLE: usize = 16;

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

/// The answer `answered` has for the comparison `id`.
fn answer(answered: &[(ValueId, bool)], id: ValueId) -> Option<bool> {
    answered
        .iter()
        .find(|&&(compare, _)| compare == id)
        .map(|&(_, holds)| holds)
}

/// The blocks something still reaches with the comparisons `answered`
/// replaced.
fn reached(function: &Function, answered: &[(ValueId, bool)]) -> Vec<bool> {
    let mut reached = vec![false; function.blocks.len()];
    let mut blocks = vec![0];
    while let Some(block) = blocks.pop() {
        if std::mem::replace(&mut reached[block as usize], true) {
            continue;
        }
        let term = &function.blocks[block as usize].term;
        match *term {
            Terminator::Branch { cond, then_, else_ } => match answer(answered, cond) {
                Some(true) => blocks.push(then_),
                Some(false) => blocks.push(else_),
                None => blocks.extend([then_, else_]),
            },
            _ => blocks.extend(term.successors()),
        }
    }
    reached
}

/// The values the function still computes with the comparisons `answered`
/// replaced, without the blocks nothing then reaches.
fn read(function: &Function, answered: &[(ValueId, bool)]) -> HashSet<ValueId> {
    let reached = reached(function, answered);
    let mut pending = Vec::new();
    for (block, _) in function.blocks.iter().zip(&reached).filter(|(_, on)| **on) {
        let placed = block.phis.iter().chain(&block.body);
        pending.extend(placed.copied().filter(|&id| function.is_root(id)));
        block.term.for_each_operand(|id| pending.push(id));
    }
    let mut live = HashSet::new();
    while let Some(id) = pending.pop() {
        if answer(answered, id).is_some() || !live.insert(id) {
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

/// Whether `op` is a load, but for one from the function's own `frame`, or an
/// operation that may trap.
fn accesses(op: &Op, frame: &[bool]) -> bool {
    match op {
        Op::Load { addr, .. } => !frame[*addr as usize],
        Op::Intrinsic { .. } => true,
        _ => false,
    }
}

/// The instructions of the accesses among the values `live`, in the blocks
/// `reached`.
fn accessing(function: &Function, live: &HashSet<ValueId>, reached: &[bool]) -> HashSet<u32> {
    let frame = unread_loads::frame_addresses(function);
    let mut found = HashSet::new();
    for (block, _) in function.blocks.iter().zip(reached).filter(|(_, on)| **on) {
        for id in block.body.iter().filter(|id| live.contains(id)) {
            let value = function.value(*id);
            if accesses(&value.op, &frame) {
                found.extend(function.origins.members(value.origin));
            }
        }
    }
    found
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
        if accesses(op, frame) {
            return true;
        }
        op.for_each_operand(|operand| pending.push(operand));
    }
    false
}

/// The comparisons a width decides, with their answers.
fn found(function: &Function) -> Vec<(ValueId, bool)> {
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
    answered
}

/// The function with the comparisons `answered` replaced, simplified again,
/// and the totals; `None` where an access of the program is gone with a value
/// the answers leave unread: `x > max ? x : 7` reads `x` twice.
fn folded(
    function: &Function,
    answered: &[(ValueId, bool)],
    options: &simplify::Options,
    stats: &simplify::Stats,
) -> Option<(Function, simplify::Stats)> {
    let before = accessing(function, &read(function, &[]), &reached(function, answered));
    let mut function = function.clone();
    for &(id, holds) in answered {
        function.values[id as usize].op = Op::constant(u128::from(holds));
    }
    let stats = simplify::run_again(&mut function, options, stats.clone());
    if stats.limit.is_some() {
        return None;
    }
    let after = accessing(&function, &read(&function, &[]), &reached(&function, &[]));
    before.is_subset(&after).then_some((function, stats))
}

/// Replaces the comparisons a width decides and simplifies again where there
/// were any.
pub fn run_and_simplify(
    function: &mut Function,
    options: &simplify::Options,
    stats: simplify::Stats,
) -> simplify::Stats {
    if stats.limit.is_some() {
        return stats;
    }
    let mut answered = found(function);
    if answered.is_empty() {
        return stats;
    }
    let mut result = folded(function, &answered, options, &stats);
    if result.is_none() && (2..=MAX_SINGLE).contains(&answered.len()) {
        answered.retain(|&one| folded(function, &[one], options, &stats).is_some());
        if !answered.is_empty() {
            result = folded(function, &answered, options, &stats);
        }
    }
    let Some((changed, stats)) = result else {
        return stats;
    };
    *function = changed;
    stats
}
