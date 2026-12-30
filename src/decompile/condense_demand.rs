//! Unknown bits nothing observes.
//!
//! A register a call left unknown is often written in part afterwards and
//! then only read in that part: `mov cl, 1` over what a call left in RCX,
//! with only CL compared or passed on; a call preserving the low half of
//! an AArch64 V8 (D8) and only D8 read again. The merged value then still
//! names the unknown, `(unknown_rcx & ~0xff) | 1`, although no bit of the
//! unknown reaches anything the function computes, stores, compares,
//! returns or passes on.
//!
//! A register's value at entry is read the same way: clang writes `mov ax,
//! 0xffff` and then reads only AX, so the merged value names the caller's
//! RAX, `(rax & ~0xffff) | 0xffff`, although no bit of it reaches anything
//! the function observes, and the text would read a register it never
//! received.
//!
//! This pass computes, for every value, the bits its readers demand,
//! backwards from everything that observes a value whole (a store, a call,
//! a comparison, an exit, an effect intrinsic) through the operations that
//! read only some bits of an operand (a partial insert, an extract, a
//! mask, a low-bit arithmetic result, a join). An unknown or entry value of
//! which no bit is demanded reaches nothing observable: it is replaced by
//! zero, and simplification folds the merges it was part of. One of which
//! some bit is demanded stays as it is. Every value takes part, including
//! values nothing reads any more, so the demand is an over-approximation.
//! Where a return does not list XMM0, the register may still hold the
//! result there: every value as wide as XMM0 is observed whole.

use super::hir::{BlockId, Class, Function, Op, RetLoc, Terminator, ValueId, VarId};
use crate::ir::BinaryOp;
use crate::ssa::Variable;

/// Rounds of demand propagation over the function at most; joins around
/// loops settle in a few.
const MAX_ROUNDS: usize = 64;

fn mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

/// The bits at and below the highest demanded one: what addition,
/// subtraction, multiplication and negation need of their operands.
fn low_fill(demand: u128) -> u128 {
    if demand == 0 {
        0
    } else {
        mask(128 - demand.leading_zeros() as u16)
    }
}

/// Replace every unknown and entry value of which no bit is demanded by
/// zero. Returns whether anything changed.
pub fn run(function: &mut Function) -> bool {
    if !function
        .values
        .iter()
        .any(|value| matches!(value.op, Op::Unknown { .. } | Op::LiveIn(_)))
    {
        return false;
    }
    // Not settled within the bound: change nothing.
    let Some(demand) = demands(function, &unlisted_results(function), &[]) else {
        return false;
    };
    let mut replaced = false;
    for (id, value) in function.values.iter_mut().enumerate() {
        if matches!(value.op, Op::Unknown { .. } | Op::LiveIn(_))
            && value.class == Class::Int
            && demand[id] == 0
            && value.uses > 0
        {
            value.op = Op::constant(0);
            replaced = true;
        }
    }
    replaced
}

/// The values a return may leave the result in without listing it: a
/// return or tail call that does not list XMM0 may still leave the result
/// there (the header's "RAX, or XMM0 ..."), and which value XMM0 holds at
/// it is not recorded, so every value as wide as XMM0 is one. Empty where
/// every exit lists XMM0 or there is none.
pub(crate) fn unlisted_results(function: &Function) -> Vec<ValueId> {
    let Some(xmm0) = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "xmm0"))
        .map(|position| position as VarId)
    else {
        return Vec::new();
    };
    let unlisted = function.blocks.iter().any(|block| match &block.term {
        Terminator::Return { values, .. } | Terminator::TailCall { values, .. } => {
            !values.iter().any(|&(loc, _)| loc == RetLoc::Vector(xmm0))
        }
        _ => false,
    });
    if !unlisted {
        return Vec::new();
    }
    let bits = function.vars[usize::from(xmm0)].bits;
    (0..function.values.len() as ValueId)
        .filter(|&id| {
            let value = &function.values[id as usize];
            value.class == Class::Int && value.bits == bits
        })
        .collect()
}

/// The bits of every value its readers demand, by value, starting from
/// nothing demanded and only growing; `None` where the demand has not
/// settled within [`MAX_ROUNDS`]. Exits, and the values of `whole`,
/// observe their values whole, except the state an indirect jump of a
/// block of `switched` lists (`Terminator::IndirectJump::values`): such a
/// jump is a switch whose cases are all its destinations, so control
/// never leaves the function there and only its target is read.
pub(crate) fn demands(
    function: &Function,
    whole: &[ValueId],
    switched: &[BlockId],
) -> Option<Vec<u128>> {
    demands_where(function, whole, switched, &|_, _| false, &|_, _| false)
}

/// Adds the operands of one place with the bits of each that matter, or says
/// false.
type Observed<'a, Id> = &'a dyn Fn(Id, &mut Vec<(ValueId, u128)>) -> bool;

/// [`demands`], with what some values and exits observe given by the caller:
/// `reads` and `exit` add to the list what a value that is no copy and the end
/// of a block read, with the bits of it that matter, and say true, or say
/// false for what [`demands`] takes.
pub(crate) fn demands_where(
    function: &Function,
    whole: &[ValueId],
    switched: &[BlockId],
    reads: Observed<ValueId>,
    exit: Observed<BlockId>,
) -> Option<Vec<u128>> {
    let count = function.values.len();
    // Every value, placed or not, takes part: a value nothing reads only
    // adds demand, never removes any.
    let all: Vec<ValueId> = (0..count as ValueId).collect();
    let mut demand = vec![0u128; count];
    let bits = |id: ValueId| function.values[id as usize].bits;
    let constant = |id: ValueId| super::address_constants::number(function, id);
    let add = |demand: &mut Vec<u128>, id: ValueId, wanted: u128| -> bool {
        let wanted = wanted & mask(bits(id));
        let slot = &mut demand[id as usize];
        let before = *slot;
        *slot |= wanted;
        *slot != before
    };
    for &id in whole {
        if (id as usize) < count {
            add(&mut demand, id, u128::MAX);
        }
    }
    // Exits observe their values whole.
    for (index, block) in function.blocks.iter().enumerate() {
        if let Terminator::IndirectJump { target, .. } = &block.term
            && switched.contains(&(index as BlockId))
        {
            if (*target as usize) < count {
                add(&mut demand, *target, u128::MAX);
            }
            continue;
        }
        let mut operands = Vec::new();
        if !exit(index as BlockId, &mut operands) {
            operands.clear();
            block
                .term
                .for_each_operand(|operand| operands.push((operand, u128::MAX)));
        }
        for (operand, bits) in operands {
            if (operand as usize) < count {
                add(&mut demand, operand, bits);
            }
        }
    }
    let mut operands = Vec::new();
    for _ in 0..MAX_ROUNDS {
        let mut changed = false;
        for &id in all.iter().rev() {
            let value = &function.values[id as usize];
            let wanted = demand[id as usize];
            operands.clear();
            let given = !matches!(
                value.op,
                Op::Phi { .. } | Op::Insert { .. } | Op::Extract { .. } | Op::Ext { .. }
            ) && reads(id, &mut operands);
            if given {
                for &(operand, bits) in &operands {
                    if (operand as usize) < count {
                        changed |= add(&mut demand, operand, bits);
                    }
                }
                continue;
            }
            match &value.op {
                Op::Phi { inputs, .. } => {
                    for &(_, input) in inputs.iter() {
                        changed |= add(&mut demand, input, wanted);
                    }
                }
                Op::Insert { lo, into, v } => {
                    let field = mask(bits(*v)).checked_shl(u32::from(*lo)).unwrap_or(0);
                    changed |= add(&mut demand, *into, wanted & !field);
                    changed |= add(&mut demand, *v, (wanted & field) >> lo);
                }
                Op::Extract { lo, v } => {
                    let part = (wanted & mask(value.bits))
                        .checked_shl(u32::from(*lo))
                        .unwrap_or(0);
                    changed |= add(&mut demand, *v, part);
                }
                Op::Ext { signed, v } => {
                    let width = bits(*v);
                    let mut part = wanted & mask(width);
                    if *signed && wanted & !mask(width) != 0 && width > 0 {
                        part |= 1u128 << (width - 1);
                    }
                    changed |= add(&mut demand, *v, part);
                }
                Op::Not(v) => changed |= add(&mut demand, *v, wanted),
                Op::Neg(v) => changed |= add(&mut demand, *v, low_fill(wanted)),
                Op::Select { c, t, f } => {
                    changed |= add(&mut demand, *c, u128::MAX);
                    changed |= add(&mut demand, *t, wanted);
                    changed |= add(&mut demand, *f, wanted);
                }
                Op::Bin(op, a, b) => {
                    let (a, b) = (*a, *b);
                    match op {
                        BinaryOp::And => match (constant(a), constant(b)) {
                            (_, Some(c)) => changed |= add(&mut demand, a, wanted & c),
                            (Some(c), _) => changed |= add(&mut demand, b, wanted & c),
                            _ => {
                                changed |= add(&mut demand, a, wanted);
                                changed |= add(&mut demand, b, wanted);
                            }
                        },
                        BinaryOp::Or => match (constant(a), constant(b)) {
                            (_, Some(c)) => changed |= add(&mut demand, a, wanted & !c),
                            (Some(c), _) => changed |= add(&mut demand, b, wanted & !c),
                            _ => {
                                changed |= add(&mut demand, a, wanted);
                                changed |= add(&mut demand, b, wanted);
                            }
                        },
                        BinaryOp::Xor => {
                            changed |= add(&mut demand, a, wanted);
                            changed |= add(&mut demand, b, wanted);
                        }
                        BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply => {
                            changed |= add(&mut demand, a, low_fill(wanted));
                            changed |= add(&mut demand, b, low_fill(wanted));
                        }
                        BinaryOp::ShiftLeft if constant(b).is_some_and(|k| k < 128) => {
                            let k = constant(b).unwrap_or(0) as u32;
                            changed |= add(&mut demand, a, wanted >> k);
                            changed |= add(&mut demand, b, u128::MAX);
                        }
                        BinaryOp::ShiftRight if constant(b).is_some_and(|k| k < 128) => {
                            let k = constant(b).unwrap_or(0) as u32;
                            changed |= add(&mut demand, a, wanted.checked_shl(k).unwrap_or(0));
                            changed |= add(&mut demand, b, u128::MAX);
                        }
                        _ => {
                            changed |= add(&mut demand, a, u128::MAX);
                            changed |= add(&mut demand, b, u128::MAX);
                        }
                    }
                }
                // Everything else reads its operands whole.
                op => {
                    op.for_each_operand(|operand| {
                        if (operand as usize) < count {
                            changed |= add(&mut demand, operand, u128::MAX);
                        }
                    });
                }
            }
        }
        if !changed {
            return Some(demand);
        }
    }
    None
}
