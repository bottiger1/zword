//! The signed remainder by a power of two that MSVC computes with a branch.
//!
//! For `x % 4` of a signed `x`, MSVC emits
//!
//! ```text
//!     and eax, 0x80000003
//!     jge L
//!     dec eax
//!     or  eax, 0xfffffffc
//!     inc eax
//! L:
//! ```
//!
//! With `v = x & (2^(bits-1) | (2^k - 1))`, the value at `L` is `v` where
//! it is not negative and `((v - 1) | -2^k) + 1` where it is. For `x >= 0`
//! that is `x & (2^k - 1)`. For `x < 0` let `r = x & (2^k - 1)`: with
//! `r > 0` the low `k` bits of `v - 1` are `r - 1` and the result is
//! `r - 2^k`; with `r == 0`, `v - 1` has its low `k` bits set, so the `or`
//! gives all ones and the result is 0. Both are the truncated `x % 2^k`,
//! for every `x`. The join then reads that remainder, and the branch, which
//! chooses between two equal values, always goes to the join (its condition
//! becomes a constant, which constant propagation folds). At the end of a
//! function the two ways may each have a `ret` in place of the join.

use super::hir::{
    BlockId, Class, Function, IntrinsicDef, IntrinsicId, Op, Pred, Terminator, Value, ValueId,
    ValueOp,
};
use super::origin::Basis;
use super::rules::{SIGNED_REMAINDER_JOIN, low_mask};
use crate::ir::BinaryOp;

/// `value op constant` of the width `bits`.
fn with_constant(
    function: &Function,
    id: ValueId,
    op: BinaryOp,
    bits: u16,
) -> Option<(ValueId, u128)> {
    let value = function.value(id);
    let Op::Bin(found, a, b) = value.op else {
        return None;
    };
    let constant = super::address_constants::number(function, b)?;
    (found == op && value.bits == bits && function.value(a).bits == bits)
        .then(|| (a, constant & low_mask(bits)))
}

/// Whether `id` is `of - 1` at the width of `of`, computed there or, as an
/// address, at a greater width.
fn one_less(function: &Function, id: ValueId, of: ValueId) -> bool {
    let bits = function.value(of).bits;
    let (sum, wide) = match function.value(id).op {
        Op::Extract { lo: 0, v } => (v, function.value(v).bits),
        _ => (id, bits),
    };
    let Some((from, constant)) = with_constant(function, sum, BinaryOp::Add, wide) else {
        return false;
    };
    let from = match function.value(from).op {
        Op::Ext { v, .. } if v == of => v,
        _ => from,
    };
    from == of && constant & low_mask(bits) == low_mask(bits)
}

/// The dividend and `2^k` of the remainder that is `masked` where that is
/// not negative and `fixed` where it is.
fn remainder(function: &Function, masked: ValueId, fixed: ValueId) -> Option<(ValueId, u128)> {
    let bits = function.value(masked).bits;
    if !matches!(bits, 32 | 64) || function.value(masked).class != Class::Int {
        return None;
    }
    let (x, mask) = with_constant(function, masked, BinaryOp::And, bits)?;
    let low = mask & !(1 << (bits - 1));
    if low == mask || low == 0 || !(low + 1).is_power_of_two() || low >> (bits - 1) != 0 {
        return None;
    }
    let (filled, 1) = with_constant(function, fixed, BinaryOp::Add, bits)? else {
        return None;
    };
    let (less, high) = with_constant(function, filled, BinaryOp::Or, bits)?;
    let divides = high == !low & low_mask(bits) && one_less(function, less, masked);
    // `2^k` is positive at the width: `k` is at most `bits - 2`.
    (divides && (low + 1) >> (bits - 1) == 0).then_some((x, low + 1))
}

/// Whether running `block` can be skipped: only `from` leads to it, it has
/// no phis, and it computes nothing but plain values and flags.
fn skippable(function: &Function, block: BlockId, from: BlockId) -> bool {
    let block = &function.blocks[block as usize];
    block.preds == [from]
        && block.phis.is_empty()
        && block.body.iter().all(|&id| {
            matches!(
                function.value(id).op,
                Op::Const(_)
                    | Op::Bin(..)
                    | Op::Not(_)
                    | Op::Neg(_)
                    | Op::Ext { .. }
                    | Op::Extract { .. }
                    | Op::Insert { .. }
                    | Op::Flags { .. }
                    | Op::FlagBit { .. }
                    | Op::Cond { .. }
                    | Op::Cmp { .. }
            )
        })
}

/// The value input `phi` has from `block`.
pub(super) fn input_from(function: &Function, phi: ValueId, block: BlockId) -> Option<ValueId> {
    let Op::Phi { inputs, .. } = &function.value(phi).op else {
        return None;
    };
    inputs
        .iter()
        .find(|(from, _)| *from == block)
        .map(|&(_, input)| input)
}

/// A new value `op`, which `rule` makes of `like`.
pub(super) fn add(
    function: &mut Function,
    op: Op,
    bits: u16,
    like: ValueId,
    rule: super::origin::RuleId,
) -> ValueId {
    let id = function.values.len() as ValueId;
    let origin = function.value(like).origin;
    function.values.push(Value {
        op,
        bits,
        class: Class::Int,
        origin,
        basis: Basis::Derived,
        uses: 0,
        tainted: false,
        address: 0,
        for_effect: false,
        pinned: false,
        rule: Some(rule),
    });
    id
}

/// The narrower values two inputs of a join extend in the same way, or the
/// inputs themselves.
fn extended(function: &Function, a: ValueId, b: ValueId) -> (ValueId, ValueId, Option<bool>) {
    match (&function.value(a).op, &function.value(b).op) {
        (
            &Op::Ext { signed, v: x },
            &Op::Ext {
                signed: other,
                v: y,
            },
        ) if signed == other && function.value(x).bits == function.value(y).bits => {
            (x, y, Some(signed))
        }
        _ => (a, b, None),
    }
}

/// Where a value that depends on the way taken is read.
enum Place {
    /// A phi of the join.
    Phi(ValueId),
    /// The value at an index of a return's list.
    Return(usize),
}

/// What the phis of `join` that anything reads have from `a` and from `b`.
fn joined(
    function: &Function,
    join: BlockId,
    a: BlockId,
    b: BlockId,
) -> Option<Vec<(Place, ValueId, ValueId)>> {
    // The flags the arm's `inc` leaves differ, and nothing reads them.
    function.blocks[join as usize]
        .phis
        .iter()
        .filter(|&&phi| function.value(phi).uses != 0)
        .map(|&phi| {
            let from_a = input_from(function, phi, a)?;
            Some((Place::Phi(phi), from_a, input_from(function, phi, b)?))
        })
        .collect()
}

/// What `other` and `b`, which both return, return in each place.
fn returned(
    function: &Function,
    other: BlockId,
    b: BlockId,
) -> Option<Vec<(Place, ValueId, ValueId)>> {
    let Terminator::Return {
        values,
        target,
        stack_pop_bytes,
    } = &function.blocks[other as usize].term
    else {
        return None;
    };
    let Terminator::Return {
        values: b_values,
        target: b_target,
        stack_pop_bytes: b_pop,
    } = &function.blocks[b as usize].term
    else {
        return None;
    };
    // `other` also computes nothing but values, so that what it returns is
    // what the branch chose between.
    let same = target == b_target
        && stack_pop_bytes == b_pop
        && values.len() == b_values.len()
        && values.iter().zip(b_values).all(|(x, y)| x.0 == y.0)
        && function.blocks[other as usize].preds.len() == 1
        && function.blocks[other as usize].phis.is_empty();
    let effects = function.blocks[other as usize].body.iter().any(|&id| {
        !matches!(
            function.value(id).op,
            Op::Const(_) | Op::Bin(..) | Op::Ext { .. } | Op::Extract { .. }
        )
    });
    (same && !effects).then(|| {
        values
            .iter()
            .zip(b_values)
            .enumerate()
            .map(|(index, (x, y))| (Place::Return(index), x.1, y.1))
            .collect()
    })
}

/// Rewrite every such join. Returns whether anything changed.
pub fn run(function: &mut Function) -> bool {
    let candidates = function.blocks.iter().any(|block| {
        matches!(block.term, Terminator::Branch { cond, .. }
            if matches!(function.value(cond).op, Op::Cmp { pred: Pred::Slt | Pred::Sge, .. }))
    });
    if !candidates {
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
            a: tested,
            b: zero,
        } = function.value(cond).op
        else {
            continue;
        };
        if !matches!(function.value(zero).op, Op::Const(constant) if constant.get() == 0) {
            continue;
        }
        // Where control goes for a negative value, and otherwise.
        let (b, other) = match pred {
            Pred::Slt => (then_, else_),
            Pred::Sge => (else_, then_),
            _ => continue,
        };
        if a == b || a == other || b == other || !skippable(function, b, a) {
            continue;
        }
        // The arm joins the other way, or both return.
        let joins = matches!(function.blocks[b as usize].term, Terminator::Jump(to) if to == other);
        let pairs = if joins {
            joined(function, other, a, b)
        } else {
            returned(function, other, b)
        };
        let Some(pairs) = pairs else {
            continue;
        };
        let mut found = None;
        let mut others_equal = true;
        for (place, from_a, from_b) in pairs {
            if from_a == from_b {
                continue;
            }
            let (masked, fixed, extension) = extended(function, from_a, from_b);
            match remainder(function, masked, fixed) {
                Some((x, d)) if masked == tested && found.is_none() => {
                    found = Some((place, from_a, masked, fixed, extension, x, d));
                }
                _ => others_equal = false,
            }
        }
        let Some((place, from_a, masked, fixed, extension, x, d)) = found.filter(|_| others_equal)
        else {
            continue;
        };
        let op = ValueOp::Divide {
            signed: true,
            remainder: true,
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
        let bits = function.value(masked).bits;
        let divisor = add(
            function,
            Op::constant(d),
            bits,
            masked,
            SIGNED_REMAINDER_JOIN,
        );
        let value = add(
            function,
            Op::Intrinsic {
                name,
                args: Box::new([x, divisor]),
            },
            bits,
            masked,
            SIGNED_REMAINDER_JOIN,
        );
        let mut origin = function.value(value).origin;
        for id in [masked, fixed, cond] {
            origin = function.origins.union(origin, function.value(id).origin);
        }
        function.values[value as usize].origin = origin;
        function.blocks[a as usize].body.push(value);
        let value = match extension {
            None => value,
            Some(signed) => {
                let width = function.value(from_a).bits;
                let wide = add(
                    function,
                    Op::Ext { signed, v: value },
                    width,
                    value,
                    SIGNED_REMAINDER_JOIN,
                );
                function.blocks[a as usize].body.push(wide);
                wide
            }
        };
        match place {
            Place::Phi(phi) => {
                if let Op::Phi { inputs, .. } = &mut function.values[phi as usize].op {
                    for (from, input) in inputs.iter_mut() {
                        if *from == a || *from == b {
                            *input = value;
                        }
                    }
                }
            }
            Place::Return(index) => {
                if let Terminator::Return { values, .. } = &mut function.blocks[other as usize].term
                {
                    values[index].1 = value;
                }
            }
        }
        // Past the arm, whichever way the branch names that.
        let always = add(
            function,
            Op::constant(u128::from(other == then_)),
            1,
            cond,
            SIGNED_REMAINDER_JOIN,
        );
        if let Terminator::Branch { cond, .. } = &mut function.blocks[a as usize].term {
            *cond = always;
        }
        changed = true;
    }
    if changed {
        function.recount();
    }
    changed
}

#[cfg(test)]
#[path = "remainder_branches_tests.rs"]
mod tests;
