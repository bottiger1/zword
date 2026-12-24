//! The conversion of an unsigned 64-bit integer to a floating-point number.
//!
//! CVTSI2SS and CVTSI2SD convert signed integers. For `(float)x` of a
//! `uint64_t x`, GCC and MSVC emit
//!
//! ```text
//!     test     rax, rax
//!     js       L
//!     cvtsi2ss xmm0, rax
//!     ...
//! L:  mov      rcx, rax
//!     and      eax, 1
//!     shr      rcx, 1
//!     or       rcx, rax
//!     cvtsi2ss xmm0, rcx
//!     addss    xmm0, xmm0
//! ```
//!
//! At `L`, `x >= 2^63`. Half of it, `h = (x >> 1) | (x & 1)`, is at least
//! `2^62`, so a `double` leaves out at least 10 of its bits and a `float`
//! more: the lowest one is not the last kept nor the one after it, and
//! having it set exactly when one of the two lowest bits of `x` is makes `h`
//! round as `x / 2` does, in every rounding mode. Doubling that number is
//! exact. The sum is therefore the conversion of `x`, and since a signed
//! conversion of `x < 2^63` is one too, so are both ways of the branch. Where
//! they join, and compute nothing else, the branch always goes one way (its
//! condition becomes a constant, which constant propagation folds).
//!
//! The conversion is that of a signed integer of 128 bits, the
//! zero-extended `x`.

use super::address_constants::number;
use super::hir::{
    BlockId, Function, IntrinsicDef, IntrinsicId, Op, Pred, Terminator, ValueId, ValueOp,
};
use super::remainder_branches::{add, input_from};
use super::rules::UNSIGNED_CONVERSION;
use crate::ir::{BinaryOp, X86FloatOp};

/// The scalar floating-point operation `id` is, with its lane width, the
/// width of the integer it reads and its operands.
fn float_op(
    function: &Function,
    id: ValueId,
) -> Option<(X86FloatOp, u16, Option<u16>, &[ValueId])> {
    let Op::Intrinsic { name, args } = &function.value(id).op else {
        return None;
    };
    match function.intrinsics.get(*name as usize)? {
        IntrinsicDef::Value {
            op:
                ValueOp::X86Float {
                    op,
                    bits,
                    integer_bits,
                },
        } => Some((*op, *bits, *integer_bits, args)),
        _ => None,
    }
}

/// The 64-bit integer `id` is the signed conversion of, and the width of the
/// number.
fn converted(function: &Function, id: ValueId) -> Option<(ValueId, u16)> {
    let (X86FloatOp::FromSigned, bits, Some(64), &[from]) = float_op(function, id)? else {
        return None;
    };
    (function.value(from).bits == 64).then_some((from, bits))
}

/// Whether the 64-bit `id` is the lowest bit of `x`.
fn lowest_bit(function: &Function, id: ValueId, x: ValueId) -> bool {
    let low = |id: ValueId| {
        id == x || matches!(function.value(id).op, Op::Extract { lo: 0, v } if v == x)
    };
    let masked = |id: ValueId, of: &dyn Fn(ValueId) -> bool| {
        matches!(function.value(id).op, Op::Bin(BinaryOp::And, a, one)
            if number(function, one) == Some(1) && of(a))
    };
    match function.value(id).op {
        Op::Ext { signed: false, v } => {
            masked(v, &low) || function.value(v).bits == 1 && v != x && low(v)
        }
        _ => masked(id, &|a| {
            low(a) || matches!(function.value(a).op, Op::Ext { signed: false, v } if low(v))
        }),
    }
}

/// The width of the number `id` is, if it is what the slow way makes of
/// `x`.
fn doubled_half(function: &Function, id: ValueId, x: ValueId) -> Option<u16> {
    let (X86FloatOp::Add, bits, None, &[a, b]) = float_op(function, id)? else {
        return None;
    };
    let (half, from) = converted(function, a)?;
    let Op::Bin(BinaryOp::Or, p, q) = function.value(half).op else {
        return None;
    };
    let shifted = |id: ValueId| {
        matches!(function.value(id).op, Op::Bin(BinaryOp::ShiftRight, of, one)
            if of == x && number(function, one) == Some(1))
    };
    (a == b
        && from == bits
        && (shifted(p) && lowest_bit(function, q, x) || shifted(q) && lowest_bit(function, p, x)))
    .then_some(bits)
}

/// The width of the number `id` is, if an earlier run made it the conversion
/// of the unsigned `x`.
fn rewritten(function: &Function, id: ValueId, x: ValueId) -> Option<u16> {
    let (X86FloatOp::FromSigned, bits, Some(128), &[from]) = float_op(function, id)? else {
        return None;
    };
    matches!(function.value(from).op, Op::Ext { signed: false, v } if v == x).then_some(bits)
}

/// Whether `block`, which only `from` leads to, has no phis and no effect
/// besides the values it computes.
fn plain(function: &Function, block: BlockId, from: BlockId) -> bool {
    let block = &function.blocks[block as usize];
    block.preds == [from]
        && block.phis.is_empty()
        && !block.body.iter().any(|&id| function.is_root(id))
}

/// The lanes `a` and `b` put into one register, or `a` and `b`.
fn lanes(function: &Function, a: ValueId, b: ValueId) -> (ValueId, ValueId) {
    let same = |p: ValueId, q: ValueId| {
        p == q
            || matches!((&function.value(p).op, &function.value(q).op),
                (Op::Const(x), Op::Const(y)) if x.get() == y.get())
    };
    match (&function.value(a).op, &function.value(b).op) {
        (
            &Op::Ext {
                signed: false,
                v: p,
            },
            &Op::Ext {
                signed: false,
                v: q,
            },
        ) => (p, q),
        (
            &Op::Insert {
                lo: 0,
                into: p_into,
                v: p,
            },
            &Op::Insert {
                lo: 0,
                into: q_into,
                v: q,
            },
        ) if same(p_into, q_into) => (p, q),
        _ => (a, b),
    }
}

/// Where the ways through `slow` and `fast` meet, and what each brings to
/// it: the `live` phis, or the values both return.
fn met(
    function: &Function,
    a: BlockId,
    slow: BlockId,
    fast: BlockId,
    live: &[bool],
) -> Option<Vec<(ValueId, ValueId)>> {
    let joined = |join: BlockId, from: BlockId| {
        let pairs: Option<Vec<_>> = function.blocks[join as usize]
            .phis
            .iter()
            .filter(|&&phi| live.get(phi as usize) == Some(&true))
            .map(|&phi| {
                Some((
                    input_from(function, phi, slow)?,
                    input_from(function, phi, from)?,
                ))
            })
            .collect();
        pairs
    };
    match (
        &function.blocks[slow as usize].term,
        &function.blocks[fast as usize].term,
    ) {
        (Terminator::Jump(join), _) if *join == fast => joined(fast, a),
        (Terminator::Jump(join), Terminator::Jump(other)) if join == other => {
            joined(*join, fast).filter(|_| plain(function, fast, a))
        }
        (
            Terminator::Return {
                values,
                target,
                stack_pop_bytes,
            },
            Terminator::Return {
                values: others,
                target: other,
                stack_pop_bytes: popped,
            },
        ) if target == other
            && stack_pop_bytes == popped
            && values.len() == others.len()
            && values.iter().zip(others).all(|(x, y)| x.0 == y.0)
            && plain(function, fast, a) =>
        {
            let pairs = values.iter().zip(others).map(|(x, y)| (x.1, y.1));
            Some(pairs.collect())
        }
        _ => None,
    }
}

/// What the conversion `sum` of `x` was computed from. Its last reader goes
/// with the sum; were that forgotten, a half left in RAX would look like the
/// result of the function (`Function::split_reads`).
fn computed_from(function: &Function, sum: ValueId, x: ValueId) -> Vec<ValueId> {
    let mut found = vec![sum];
    let mut next = 0;
    while let Some(&id) = found.get(next) {
        next += 1;
        function.value(id).op.for_each_operand(|operand| {
            if operand != x && !function.value(operand).op.is_leaf() && !found.contains(&operand) {
                found.push(operand);
            }
        });
    }
    found.swap_remove(0);
    found
}

/// Rewrite every such conversion. Returns whether anything changed.
pub fn run(function: &mut Function) -> bool {
    if !function.intrinsics.iter().any(|def| {
        matches!(
            def,
            IntrinsicDef::Value {
                op: ValueOp::X86Float {
                    op: X86FloatOp::FromSigned,
                    integer_bits: Some(64),
                    ..
                }
            }
        )
    }) {
        return false;
    }
    function.recount();
    let mut changed = false;
    for a in 0..function.blocks.len() as BlockId {
        let Terminator::Branch { cond, then_, else_ } = function.blocks[a as usize].term else {
            continue;
        };
        let Op::Cmp {
            pred,
            a: x,
            b: zero,
        } = function.value(cond).op
        else {
            continue;
        };
        // Where control goes for `x >= 2^63`, and otherwise.
        let (slow, fast) = match pred {
            Pred::Slt => (then_, else_),
            Pred::Sge => (else_, then_),
            _ => continue,
        };
        if number(function, zero) != Some(0)
            || function.value(x).bits != 64
            || slow == fast
            || function.blocks[slow as usize].preds != [a]
        {
            continue;
        }
        let sums: Vec<(ValueId, u16, bool)> = function.blocks[slow as usize]
            .body
            .iter()
            .filter_map(|&id| {
                doubled_half(function, id, x)
                    .map(|bits| (id, bits, false))
                    .or_else(|| Some((id, rewritten(function, id, x)?, true)))
            })
            .collect();
        if sums.is_empty() {
            continue;
        }
        let live = super::dce::live(function);
        for &(sum, bits, done) in &sums {
            let joined = (sums.len() == 1 && plain(function, slow, a))
                .then(|| met(function, a, slow, fast, &live))
                .flatten()
                .and_then(|pairs| {
                    let mut found = None;
                    for (from_slow, from_fast) in pairs {
                        if from_slow == from_fast {
                            continue;
                        }
                        let (own, other) = lanes(function, from_slow, from_fast);
                        if own != sum
                            || converted(function, other) != Some((x, bits))
                            || found.is_some()
                        {
                            return None;
                        }
                        // Nothing else reads it: with the branch gone it is
                        // the unsigned conversion on both ways.
                        if function.value(other).uses != 1 || function.value(from_fast).uses != 1 {
                            return None;
                        }
                        found = Some(other);
                    }
                    found
                });
            if done && joined.is_none() {
                continue;
            }
            let op = ValueOp::X86Float {
                op: X86FloatOp::FromSigned,
                bits,
                integer_bits: Some(128),
            };
            let known = function
                .intrinsics
                .iter()
                .position(|def| matches!(def, IntrinsicDef::Value { op: known } if *known == op));
            let Ok(name) = IntrinsicId::try_from(known.unwrap_or(function.intrinsics.len())) else {
                continue;
            };
            if known.is_none() {
                function.intrinsics.push(IntrinsicDef::Value { op });
            }
            if !done {
                let read = computed_from(function, sum, x);
                function.split_reads.extend(read);
            }
            // The one conversion left where the ways meet is the fast one.
            let (block, id) = match joined {
                Some(fast_one) => {
                    let blocks = [a, fast];
                    let Some(&block) = blocks
                        .iter()
                        .find(|&&block| function.blocks[block as usize].body.contains(&fast_one))
                    else {
                        continue;
                    };
                    (block, fast_one)
                }
                None => (slow, sum),
            };
            let wide = add(
                function,
                Op::Ext {
                    signed: false,
                    v: x,
                },
                128,
                x,
                UNSIGNED_CONVERSION,
            );
            let mut origin = function.value(sum).origin;
            for other in [id, cond] {
                origin = function.origins.union(origin, function.value(other).origin);
            }
            let body = &mut function.blocks[block as usize].body;
            let at = body.iter().position(|&other| other == id).unwrap_or(0);
            body.insert(at, wide);
            let value = &mut function.values[id as usize];
            value.op = Op::Intrinsic {
                name,
                args: Box::new([wide]),
            };
            value.rule = Some(UNSIGNED_CONVERSION);
            value.origin = origin;
            if joined.is_some() {
                let always = add(
                    function,
                    Op::constant(u128::from(fast == then_)),
                    1,
                    cond,
                    UNSIGNED_CONVERSION,
                );
                if let Terminator::Branch { cond, .. } = &mut function.blocks[a as usize].term {
                    *cond = always;
                }
            }
            changed = true;
        }
    }
    if changed {
        function.recount();
    }
    changed
}

#[cfg(test)]
#[path = "unsigned_conversions_tests.rs"]
mod tests;
