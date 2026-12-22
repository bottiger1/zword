//! Integer arithmetic a compiler spells with `lea`, shifts and masks, as
//! the arithmetic of the source.
//!
//! Every rule here is an identity modulo `2^bits`, for every input:
//!
//! - `(zext(x) ^ 2^(n-1)) - 2^(n-1)`, the form the lifter gives `movsx`
//!   and `movsxd`, is the sign extension of the `n`-bit `x`;
//! - sums, differences and constant multiples of constant multiples of one
//!   value are one constant multiple of it: `(x + x * 2) << 2` is `x * 12`
//!   (`lea eax, [rax+rax*2]; shl eax, 2`);
//! - an x86 shift reads the low 5 bits of its count (6 for a 64-bit
//!   operand), so an extension or a mask that keeps them changes nothing;
//! - `((x + b) & (2^k - 1)) - b`, `x - ((x + b) & -2^k)` and, for `k` 1,
//!   `((x & 1) ^ s) - s` are the signed `x % 2^k`, where `s` is
//!   `x >> (bits - 1)` (arithmetic) and `b` is `s & (2^k - 1)`.

use crate::ir::BinaryOp;

use super::super::hir::{Class, Op, ValueId};
use super::super::simplify::{Action, Cx};
use super::division::{
    Low, bias_of, low_part, low_value, remainder_by, sign_extended, sign_mask_of,
};
use super::low_mask;

/// The lifter's `(zext(x) ^ 2^(n-1)) - 2^(n-1)` as an extension.
pub(super) fn sign_extension(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let (op, biased, _) = cx.bin(v)?;
    matches!(op, BinaryOp::Add | BinaryOp::Subtract).then_some(())?;
    let (inner, _) = sign_extended(cx, v)?;
    cx.consume(biased);
    Some(Action::Rewrite(Op::Ext {
        signed: true,
        v: inner,
    }))
}

/// The low `bits` of `v` as a constant multiple of the low `bits` of
/// another value, and how many multiplications that took.
fn multiple(cx: &mut Cx<'_>, v: ValueId, bits: u16) -> (Low, u128, u32) {
    let mut factor = 1_u128;
    let mut low = low_part(cx, v, bits);
    for steps in 0..8 {
        let done = (low, factor & low_mask(bits), steps);
        let (Low::Value(value) | Low::Part(value)) = low else {
            return done;
        };
        let Some((op, a, b)) = cx.bin(value) else {
            return done;
        };
        let width = cx.bits(value);
        let by = match (op, cx.constant(b)) {
            (BinaryOp::Multiply, Some(by)) => by,
            (BinaryOp::ShiftLeft, Some(count)) if count < u128::from(width) => 1 << count,
            _ => return done,
        };
        if cx.bits(a) < bits || cx.constant(a).is_some() {
            return done;
        }
        factor = factor.wrapping_mul(by);
        low = low_part(cx, a, bits);
    }
    (low_part(cx, v, bits), 1, 0)
}

/// The low bits of a wide constant multiple, as a multiple at their width.
pub(super) fn narrowed_constant_multiple(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    constant_multiple(cx, v)
}

/// Sums and differences of constant multiples of one value, and constant
/// multiples of constant multiples, as one constant multiple. In an
/// extraction of low bits the arithmetic is at the width extracted. A
/// difference whose factor would be negative stays as it is.
pub(super) fn constant_multiple(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let bits = cx.bits(v);
    matches!(bits, 32 | 64).then_some(())?;
    let (whole, extracted) = match cx.op(v) {
        Op::Extract { lo: 0, v: whole } => (whole, true),
        _ => (v, false),
    };
    let (op, a, b) = cx.bin(whole)?;
    let (x, factor) = match op {
        BinaryOp::Add | BinaryOp::Subtract => {
            (cx.bits(a) >= bits && cx.bits(b) >= bits).then_some(())?;
            let (x, left, _) = multiple(cx, a, bits);
            let (y, right, _) = multiple(cx, b, bits);
            (x == y).then_some(())?;
            let factor = if op == BinaryOp::Add {
                left.wrapping_add(right) & low_mask(bits)
            } else {
                left.checked_sub(right)?
            };
            for operand in [a, b] {
                if cx.bin(operand).is_some() {
                    cx.consume(operand);
                }
            }
            (x, factor)
        }
        BinaryOp::Multiply | BinaryOp::ShiftLeft => {
            let (x, factor, steps) = multiple(cx, whole, bits);
            // One multiplication is what this rule makes; extracted from a
            // wider one it is worth making where its operand is there.
            (steps > 1 || steps == 1 && extracted && matches!(x, Low::Value(_))).then_some(())?;
            if cx.bin(a).is_some() {
                cx.consume(a);
            }
            (x, factor)
        }
        _ => return None,
    };
    if extracted {
        cx.consume(whole);
    }
    if matches!(x, Low::Constant(_)) {
        return None;
    }
    if factor == 0 {
        return Some(Action::Rewrite(Op::constant(0)));
    }
    let x = low_value(cx, x, bits)?;
    if factor == 1 {
        return Some(Action::Forward(x));
    }
    // A shift stays one.
    let (op, constant) = if op == BinaryOp::ShiftLeft && factor.is_power_of_two() {
        (op, factor.trailing_zeros().into())
    } else {
        (BinaryOp::Multiply, factor)
    };
    let constant = cx.make_const(constant, bits)?;
    Some(Action::Rewrite(Op::Bin(op, x, constant)))
}

/// The count of an x86 shift without the extension or mask of bits the
/// shift does not read.
pub(super) fn x86_shift_count(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let (op, a, count) = cx.bin(v)?;
    matches!(
        op,
        BinaryOp::X86ShiftLeft | BinaryOp::X86ShiftRight | BinaryOp::X86ShiftArithmeticRight
    )
    .then_some(())?;
    let bits = cx.bits(v);
    let (read, read_mask) = if bits == 64 { (6, 0x3f) } else { (5, 0x1f) };
    let width = cx.bits(count);
    let mut plain = count;
    for _ in 0..8 {
        plain = match cx.op(plain) {
            Op::Ext { v: inner, .. } if cx.bits(inner) >= read => inner,
            Op::Extract { lo: 0, v: inner } if cx.bits(plain) >= read => inner,
            Op::Bin(BinaryOp::And, x, mask)
                if cx
                    .constant(mask)
                    .is_some_and(|mask| mask & read_mask == read_mask) =>
            {
                x
            }
            _ => break,
        };
    }
    // The same value at the width of the count.
    let plain = match cx.bits(plain) {
        from if from == width => plain,
        from if from > width => match cx.op(count) {
            // Already the low bits of that value.
            Op::Extract { v: whole, .. } if whole == plain => return None,
            _ => cx.make(Op::Extract { lo: 0, v: plain }, width, Class::Int)?,
        },
        _ => match cx.op(count) {
            Op::Ext { v: inner, .. } if inner == plain => return None,
            _ => cx.make(
                Op::Ext {
                    signed: false,
                    v: plain,
                },
                width,
                Class::Int,
            )?,
        },
    };
    if plain == cx.find(count) || cx.class(plain) != Class::Int {
        return None;
    }
    cx.consume(count);
    Some(Action::Rewrite(Op::Bin(op, a, plain)))
}

/// A signed remainder by `2^k` computed with the bias of a negative
/// dividend.
pub(super) fn signed_power_remainder(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let (op, a, b) = cx.bin(v)?;
    (op == BinaryOp::Subtract).then_some(())?;
    let bits = cx.bits(v);
    matches!(bits, 32 | 64).then_some(())?;
    // A mask of a low part, zero-extended or not.
    let masked = |cx: &mut Cx<'_>, v: ValueId| {
        let v = match cx.op(v) {
            Op::Ext { signed: false, v } => v,
            _ => v,
        };
        match cx.bin(v)? {
            (BinaryOp::And, x, mask) => Some((v, x, cx.constant(mask)?)),
            _ => None,
        }
    };
    // Whether the low `k` bits of `sum` are those of `x + bias`.
    let biased = |cx: &mut Cx<'_>, sum: ValueId, x: Low, k: u16| {
        let sum = match cx.op(sum) {
            Op::Extract { lo: 0, v } => v,
            _ => sum,
        };
        let Some((BinaryOp::Add, s, t)) = cx.bin(sum) else {
            return false;
        };
        let width = cx.bits(sum).min(bits);
        width >= k
            && [(s, t), (t, s)]
                .into_iter()
                .any(|(s, t)| same_low_bits(cx, s, x, width) && bias_of(cx, t, bits, k) == Some(x))
    };
    // `((x + bias) & (2^k - 1)) - bias`, and `((x & 1) ^ s) - s`.
    if let Some((_, sum, mask)) = masked(cx, a)
        && mask != 0
        && (mask + 1).is_power_of_two()
    {
        let k = (mask + 1).trailing_zeros() as u16;
        (k < bits).then_some(())?;
        let x = bias_of(cx, b, bits, k)?;
        biased(cx, sum, x, k).then_some(())?;
        cx.consume(a);
        return remainder_by(cx, x, 1 << k, bits);
    }
    if let Some((BinaryOp::Xor, p, q)) = cx.bin(a) {
        for (parity, sign) in [(p, q), (q, p)] {
            if sign != b {
                continue;
            }
            let Some(x) = sign_mask_of(cx, sign, bits) else {
                continue;
            };
            if let Some((_, source, 1)) = masked(cx, parity)
                && same_low_bits(cx, source, x, 1)
            {
                cx.consume(a);
                return remainder_by(cx, x, 2, bits);
            }
        }
        return None;
    }
    // `x - ((x + bias) & -2^k)`.
    let (whole, sum, mask) = masked(cx, b)?;
    (cx.bits(whole) == bits).then_some(())?;
    let low = !mask & low_mask(bits);
    (low != 0 && (low + 1).is_power_of_two()).then_some(())?;
    let k = (low + 1).trailing_zeros() as u16;
    (k < bits).then_some(())?;
    let x = low_part(cx, a, bits);
    let Some((BinaryOp::Add, s, t)) = cx.bin(sum) else {
        return None;
    };
    [(s, t), (t, s)]
        .into_iter()
        .any(|(s, t)| low_part(cx, s, bits) == x && bias_of(cx, t, bits, k) == Some(x))
        .then_some(())?;
    cx.consume(b);
    remainder_by(cx, x, 1 << k, bits)
}

/// Whether the low `width` bits of `v` are those of `x`.
fn same_low_bits(cx: &mut Cx<'_>, v: ValueId, x: Low, width: u16) -> bool {
    let (Low::Value(x) | Low::Part(x)) = x else {
        return false;
    };
    let (mut v, mut x) = (v, x);
    // What is left once the extensions and truncations that keep the bits
    // are taken off.
    let strip = |cx: &mut Cx<'_>, mut v: ValueId| {
        for _ in 0..8 {
            v = match cx.op(v) {
                Op::Extract { lo: 0, v: inner } if cx.bits(v) >= width => inner,
                Op::Ext { v: inner, .. } if cx.bits(inner) >= width => inner,
                _ => break,
            };
        }
        v
    };
    v = strip(cx, v);
    x = strip(cx, x);
    cx.find(v) == cx.find(x)
}
