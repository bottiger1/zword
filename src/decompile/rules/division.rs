//! Integer division as C's `/` and `%` (`ValueOp::Divide`): x86 DIV and
//! IDIV whose dividend's high half is proved to extend its low half, the
//! multiply-and-shift sequences compilers emit for division by a constant
//! (each proved for its constants before it is rewritten), signed
//! division by a power of two, the remainder `x - (x / d) * d`, and the
//! halves of a one-operand MUL or IMUL.
//!
//! The proofs follow Granlund and Montgomery, "Division by Invariant
//! Integers using Multiplication" (1994): with `e = m * d - 2^s`,
//! `floor(x * m / 2^s) == floor(x / d)` for every `0 <= x < 2^r` when
//! `0 <= e` and `e * (2^r - 1) < 2^s`, and `floor(x * m / 2^s) + [x < 0]`
//! is `x / d` truncated toward zero for every signed `r`-bit `x` when
//! `0 < e` and `e * 2^(r-1) <= 2^s`.

use crate::ir::{BinaryOp, Effect};
use crate::ssa::Variable;

use super::super::hir::{Class, CondCode, IntrinsicDef, Op, Pred, ValueId, ValueOp, X86Cc};
use super::super::simplify::{Action, Cx};
use super::{const_ext, effect_of, low_mask, read_arg, top_bit, x86_float_source};

/// The low `bits` of a value, named without making a value: the value
/// itself when it is that wide, the value it truncates or extends when that
/// one has those bits, a constant, or the low part of a wider value.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Low {
    Value(ValueId),
    Part(ValueId),
    Constant(u128),
}

pub(super) fn low_part(cx: &mut Cx<'_>, v: ValueId, bits: u16) -> Low {
    let mut v = v;
    for _ in 0..8 {
        if let Op::Const(constant) = cx.op(v)
            && (cx.known(v).is_none() || cx.constant(v).is_some())
        {
            return Low::Constant(constant.get() & low_mask(bits));
        }
        let width = cx.bits(v);
        if width > bits
            && let Some((inner, from)) = sign_extended(cx, v)
            && from >= bits
        {
            v = inner;
            continue;
        }
        match cx.op(v) {
            Op::Extract { lo: 0, v: inner } if cx.bits(inner) >= bits => v = inner,
            Op::Ext { v: inner, .. } if width > bits && cx.bits(inner) >= bits => v = inner,
            _ if width == bits => return Low::Value(v),
            _ => return Low::Part(v),
        }
    }
    if cx.bits(v) == bits {
        Low::Value(v)
    } else {
        Low::Part(v)
    }
}

/// A quotient or remainder of x86 DIV or IDIV as C's `/` or `%`
/// ([`ValueOp::Divide`]) when the high half of the dividend (RDX, EDX)
/// is proved to be the zero extension (DIV) or sign extension (IDIV) of its
/// low half: a constant, or the `cdq`/`cqo` shift of the same value. Then
/// the dividend is the low half's value, which C divides. 32-bit and 64-bit
/// forms only; their results replace the whole register (a 32-bit result
/// clears the upper half).
pub(super) fn x86_divide_value(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let Op::Result { of, index } = cx.op(v) else {
        return None;
    };
    let (effect, reads, writes, args) = effect_of(cx, of)?;
    let Effect::X86Divide {
        divisor,
        bits,
        signed,
    } = effect
    else {
        return None;
    };
    if !matches!(bits, 32 | 64) {
        return None;
    }
    let rax = cx.variable(&Variable::Register { root: "rax".into() })?;
    let rdx = cx.variable(&Variable::Register { root: "rdx".into() })?;
    let written = *writes.get(usize::from(index))?;
    let remainder = if written == rax {
        false
    } else if written == rdx {
        true
    } else {
        return None;
    };
    let result_bits = cx.bits(v);
    if result_bits < bits || cx.class(v) != Class::Int {
        return None;
    }
    let low = low_part(cx, read_arg(&reads, &args, rax)?, bits);
    let high = low_part(cx, read_arg(&reads, &args, rdx)?, bits);
    let extended = match (high, low) {
        (Low::Constant(0), _) if !signed => true,
        (Low::Constant(high), Low::Constant(low)) if signed => {
            high == if top_bit(low, bits) {
                low_mask(bits)
            } else {
                0
            }
        }
        (Low::Value(high), _) if signed => match cx.op(high) {
            Op::Bin(
                BinaryOp::ShiftArithmeticRight | BinaryOp::X86ShiftArithmeticRight,
                x,
                count,
            ) => {
                matches!(cx.op(count), Op::Const(count) if count.get() == u128::from(bits - 1)) && {
                    let shifted = low_part(cx, x, bits);
                    same_low(cx, shifted, low, bits)
                }
            }
            _ => false,
        },
        _ => false,
    };
    if !extended {
        return None;
    }
    let dividend = low_value(cx, low, bits)?;
    let divisor = x86_float_source(cx, &divisor, bits, &reads, &args)?;
    cx.consume(of);
    divide(cx, signed, remainder, dividend, divisor, bits, result_bits)
}

/// Whether two low parts of `bits` are the same bits: the same part, or
/// extensions of one narrower value of the same kind at any widths (the
/// low 32 bits of `(uint64_t)x` and `(uint32_t)x` for a 16-bit `x`).
fn same_low(cx: &mut Cx<'_>, a: Low, b: Low, bits: u16) -> bool {
    if a == b {
        return true;
    }
    let mut narrow = |low: Low| match low {
        Low::Value(v) | Low::Part(v) => match cx.op(v) {
            Op::Ext { signed, v: inner } if cx.bits(inner) < bits => Some((inner, signed)),
            _ => None,
        },
        Low::Constant(_) => None,
    };
    let a = narrow(a);
    a.is_some() && a == narrow(b)
}

/// The value `v` sign-extends and its width: an extension, or the
/// `(zext(x) ^ 2^(n-1)) - 2^(n-1)` form the lifter gives `movsx`/`movsxd`.
pub(super) fn sign_extended(cx: &mut Cx<'_>, v: ValueId) -> Option<(ValueId, u16)> {
    let bits = cx.bits(v);
    match cx.op(v) {
        Op::Ext {
            signed: true,
            v: inner,
        } => Some((inner, cx.bits(inner))),
        Op::Bin(op @ (BinaryOp::Add | BinaryOp::Subtract), left, right) => {
            let subtracted = cx.constant(right)?;
            let Op::Bin(BinaryOp::Xor, a, b) = cx.op(left) else {
                return None;
            };
            let (extended, flipped) = match (cx.constant(a), cx.constant(b)) {
                (None, Some(flipped)) => (a, flipped),
                (Some(flipped), None) => (b, flipped),
                _ => return None,
            };
            let Op::Ext {
                signed: false,
                v: inner,
            } = cx.op(extended)
            else {
                return None;
            };
            let from = cx.bits(inner);
            (from >= 1 && from < bits).then_some(())?;
            let half = 1_u128 << (from - 1);
            let mask = low_mask(bits);
            let subtracted = match op {
                BinaryOp::Subtract => subtracted,
                _ => subtracted.wrapping_neg() & mask,
            };
            (flipped == half && subtracted == half).then_some((inner, from))
        }
        _ => None,
    }
}

/// The value a [`Low`] names, at `bits`.
pub(super) fn low_value(cx: &mut Cx<'_>, low: Low, bits: u16) -> Option<ValueId> {
    match low {
        Low::Value(value) => Some(value),
        Low::Constant(constant) => cx.make_const(constant, bits),
        Low::Part(whole) => cx.make(Op::Extract { lo: 0, v: whole }, bits, Class::Int),
    }
}

/// The rewrite to `dividend / divisor` (or `%`) at `bits`, zero-extended
/// to the rewritten value's `width`.
fn divide(
    cx: &mut Cx<'_>,
    signed: bool,
    remainder: bool,
    dividend: ValueId,
    divisor: ValueId,
    bits: u16,
    width: u16,
) -> Option<Action> {
    let name = cx.value_intrinsic(ValueOp::Divide { signed, remainder })?;
    let op = Op::Intrinsic {
        name,
        args: Box::new([dividend, divisor]),
    };
    if width == bits {
        return Some(Action::Rewrite(op));
    }
    (width > bits).then_some(())?;
    let value = cx.make(op, bits, Class::Int)?;
    Some(Action::Rewrite(Op::Ext {
        signed: false,
        v: value,
    }))
}

/// The rewrite to the quotient of the low `bits` named by `x` and the
/// constant `d`.
fn divide_by(
    cx: &mut Cx<'_>,
    signed: bool,
    x: Low,
    d: u128,
    bits: u16,
    width: u16,
) -> Option<Action> {
    if !matches!(bits, 32 | 64) || matches!(x, Low::Constant(_)) {
        return None;
    }
    let dividend = low_value(cx, x, bits)?;
    let divisor = cx.make_const(d, bits)?;
    divide(cx, signed, false, dividend, divisor, bits, width)
}

fn constant(cx: &mut Cx<'_>, v: ValueId) -> Option<u128> {
    cx.constant(v)
}

/// The two arguments of a value intrinsic.
fn two_args(cx: &mut Cx<'_>, v: ValueId) -> Option<(ValueId, ValueId)> {
    match cx.intrinsic_args(v)?[..] {
        [a, b] => Some((a, b)),
        _ => None,
    }
}

fn signed_value(value: u128, bits: u16) -> i128 {
    let value = value & low_mask(bits);
    if bits < 128 && top_bit(value, bits) {
        value as i128 - (1_i128 << bits)
    } else {
        value as i128
    }
}

fn is_shift_right(op: BinaryOp) -> bool {
    matches!(op, BinaryOp::ShiftRight | BinaryOp::X86ShiftRight)
}

fn is_arithmetic_shift(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::ShiftArithmeticRight | BinaryOp::X86ShiftArithmeticRight
    )
}

/// `a op constant` (either order for a commutative `op`).
fn with_constant(
    cx: &mut Cx<'_>,
    v: ValueId,
    ops: &[BinaryOp],
) -> Option<(BinaryOp, ValueId, u128)> {
    let Op::Bin(op, a, b) = cx.op(v) else {
        return None;
    };
    ops.contains(&op).then_some(())?;
    if let Some(constant) = constant(cx, b) {
        return Some((op, a, constant));
    }
    let commutative = matches!(op, BinaryOp::Multiply | BinaryOp::Add);
    if commutative && let Some(constant) = constant(cx, a) {
        return Some((op, b, constant));
    }
    None
}

/// `floor(x * m / 2^shift)` of an unsigned `x` of `bits` bits whose value
/// is below `2^range`; `pre` is a right shift of the dividend taken
/// before the multiply (`range = bits - pre`).
#[derive(Clone, Copy)]
struct Scaled {
    x: Low,
    bits: u16,
    pre: u16,
    m: u128,
    shift: u32,
}

impl Scaled {
    fn range(&self) -> u16 {
        self.bits - self.pre
    }

    /// Whether every value fits in `width` bits.
    fn fits(&self, width: u16) -> bool {
        let top = (1_u128 << self.range()) - 1;
        let Some(product) = top.checked_mul(self.m) else {
            return false;
        };
        let value = if self.shift >= 128 {
            0
        } else {
            product >> self.shift
        };
        width >= 128 || value >> width == 0
    }
}

/// The dividend of an unsigned multiply: `x` or `x >> pre`, zero-extended.
fn unsigned_operand(cx: &mut Cx<'_>, v: ValueId) -> Option<(Low, u16, u16)> {
    let inner = match cx.op(v) {
        Op::Ext { signed: false, v } => v,
        _ => v,
    };
    let bits = cx.bits(inner);
    matches!(bits, 32 | 64).then_some(())?;
    if let Some((op, x, pre)) =
        with_constant(cx, inner, &[BinaryOp::ShiftRight, BinaryOp::X86ShiftRight])
        && pre > 0
        && pre < u128::from(bits)
        && is_shift_right(op)
    {
        return Some((low_part(cx, x, bits), bits, pre as u16));
    }
    Some((low_part(cx, inner, bits), bits, 0))
}

fn unsigned_scaled(cx: &mut Cx<'_>, v: ValueId, depth: u8) -> Option<Scaled> {
    (depth > 0).then_some(())?;
    let width = cx.bits(v);
    match cx.op(v) {
        Op::Bin(op, a, count) if is_shift_right(op) => {
            let count = u32::try_from(constant(cx, count)?).ok()?;
            (count < u32::from(width)).then_some(())?;
            let mut scaled = match unsigned_scaled(cx, a, depth - 1) {
                Some(scaled) => scaled,
                None => fixup(cx, a, depth - 1)?,
            };
            scaled.shift += count;
            Some(scaled)
        }
        Op::Bin(BinaryOp::Multiply, ..) => {
            let (_, operand, m) = with_constant(cx, v, &[BinaryOp::Multiply])?;
            let (x, bits, pre) = unsigned_operand(cx, operand)?;
            // The product must not wrap at the multiply's width.
            let scaled = Scaled {
                x,
                bits,
                pre,
                m,
                shift: 0,
            };
            (m > 1 && scaled.fits(width)).then_some(scaled)
        }
        Op::Extract { lo, v: inner } => {
            let mut scaled = unsigned_scaled(cx, inner, depth - 1)?;
            scaled.shift += u32::from(lo);
            scaled.fits(width).then_some(scaled)
        }
        Op::Intrinsic { name, .. } => {
            let Some(IntrinsicDef::Value {
                op: ValueOp::MultiplyHigh { signed: false },
            }) = cx.intrinsic(name).cloned()
            else {
                return None;
            };
            let (a, b) = two_args(cx, v)?;
            let (operand, m) = match (constant(cx, a), constant(cx, b)) {
                (None, Some(m)) => (a, m),
                (Some(m), None) => (b, m),
                _ => return None,
            };
            let (x, bits, pre) = unsigned_operand(cx, operand)?;
            (bits == 64).then_some(Scaled {
                x,
                bits,
                pre,
                m,
                shift: 64,
            })
        }
        _ => fixup(cx, v, depth - 1),
    }
}

/// `t + ((x - t) >> 1)` with `t = floor(x * m / 2^bits)`: the
/// `floor(x * (m + 2^bits) / 2^(bits + 1))` of a multiplier one bit wider
/// than `x`.
fn fixup(cx: &mut Cx<'_>, v: ValueId, depth: u8) -> Option<Scaled> {
    (depth > 0).then_some(())?;
    let Op::Bin(BinaryOp::Add, a, b) = cx.op(v) else {
        return None;
    };
    let bits = cx.bits(v);
    for (t, half) in [(a, b), (b, a)] {
        let Some((op, difference, 1)) =
            with_constant(cx, half, &[BinaryOp::ShiftRight, BinaryOp::X86ShiftRight])
        else {
            continue;
        };
        if !is_shift_right(op) {
            continue;
        }
        let Op::Bin(BinaryOp::Subtract, x, t2) = cx.op(difference) else {
            continue;
        };
        if low_part(cx, t2, bits) != low_part(cx, t, bits) {
            continue;
        }
        let Some(scaled) = unsigned_scaled(cx, t, depth - 1) else {
            continue;
        };
        if scaled.bits != bits
            || scaled.pre != 0
            || scaled.shift != u32::from(bits)
            || scaled.m >> bits != 0
            || low_part(cx, x, bits) != scaled.x
        {
            continue;
        }
        return Some(Scaled {
            m: scaled.m + (1_u128 << bits),
            shift: u32::from(bits) + 1,
            ..scaled
        });
    }
    None
}

/// The divisor `d` with `floor(x * m / 2^shift) == floor(x / d)` for
/// every `x` below `2^range`, proved by the bound in the module comment.
fn unsigned_divisor(m: u128, shift: u32, range: u16) -> Option<u128> {
    (m > 0 && shift < 127).then_some(())?;
    let power = 1_u128 << shift;
    let d = power.div_ceil(m);
    let e = m.checked_mul(d)? - power;
    let top = (1_u128 << range) - 1;
    (e.checked_mul(top)? < power).then_some(d)
}

/// The divisor `d` with `floor(x * m / 2^shift) + [x < 0]` equal to `x / d`
/// (truncated) for every signed `bits`-bit `x`.
fn signed_divisor(m: i128, shift: u32, bits: u16) -> Option<u128> {
    (m > 0 && shift < 126).then_some(())?;
    let (m, power) = (m as u128, 1_u128 << shift);
    let d = power.div_ceil(m);
    let e = m.checked_mul(d)? - power;
    (e > 0 && e.checked_mul(1_u128 << (bits - 1))? <= power).then_some(d)
}

/// An unsigned division by a constant: the multiply-high and shift (with
/// or without the add fixup and a shift before the multiply), when the
/// constants are proved to divide every value of the dividend.
pub(super) fn unsigned_constant_division(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let Op::Bin(op, ..) = cx.op(v) else {
        return None;
    };
    (is_shift_right(op) || op == BinaryOp::Add).then_some(())?;
    let width = cx.bits(v);
    let (x, d, bits) = unsigned_quotient(cx, v)?;
    (width >= bits).then_some(())?;
    divide_by(cx, false, x, d, bits, width)
}

/// The dividend, divisor and width of a proved unsigned division by a
/// constant that `v` computes.
fn unsigned_quotient(cx: &mut Cx<'_>, v: ValueId) -> Option<(Low, u128, u16)> {
    let scaled = unsigned_scaled(cx, v, 6)?;
    (scaled.shift > 0).then_some(())?;
    let d = unsigned_divisor(scaled.m, scaled.shift, scaled.range())?;
    let d = d.checked_mul(1_u128 << scaled.pre)?;
    (d >= 2 && d >> scaled.bits == 0).then_some((scaled.x, d, scaled.bits))
}

/// `floor(x * m / 2^shift)` of a signed `bits`-bit `x`, exact as a signed
/// `bits`-bit value.
#[derive(Clone, Copy)]
struct SignedScaled {
    x: Low,
    m: i128,
    shift: u32,
}

fn signed_scaled(cx: &mut Cx<'_>, v: ValueId, bits: u16, depth: u8) -> Option<SignedScaled> {
    (depth > 0).then_some(())?;
    let width = cx.bits(v);
    let exact = |scaled: SignedScaled| {
        (scaled.shift < 126 && scaled.m.unsigned_abs() < 1_u128 << scaled.shift).then_some(scaled)
    };
    // The bits from `lo` of a signed product at least twice as wide.
    let product = |cx: &mut Cx<'_>, product: ValueId, lo: u32, logical: bool| {
        let wide = cx.bits(product);
        let (_, operand, c) = with_constant(cx, product, &[BinaryOp::Multiply])?;
        let (x, from) = sign_extended(cx, operand)?;
        (from == bits && wide >= 2 * bits && wide <= 128).then_some(())?;
        let m = signed_value(c, wide);
        // The product does not wrap, and a logical shift takes bits of it.
        (m.unsigned_abs() < 1_u128 << (wide - bits)).then_some(())?;
        (!logical || lo + u32::from(bits) <= u32::from(wide)).then_some(())?;
        let x = low_part(cx, x, bits);
        exact(SignedScaled { x, m, shift: lo })
    };
    match cx.op(v) {
        Op::Extract { lo: 0, v: inner } => {
            (cx.bits(inner) > bits && width >= bits).then_some(())?;
            signed_scaled(cx, inner, bits, depth - 1)
        }
        Op::Extract { lo, v: inner } if width == bits => product(cx, inner, u32::from(lo), true),
        Op::Bin(op, a, count) if is_shift_right(op) || is_arithmetic_shift(op) => {
            let count = u32::try_from(constant(cx, count)?).ok()?;
            if let Some(scaled) = product(cx, a, count, is_shift_right(op)) {
                return Some(scaled);
            }
            (is_arithmetic_shift(op) && width == bits && count < u32::from(bits)).then_some(())?;
            let scaled = signed_scaled(cx, a, bits, depth - 1)?;
            exact(SignedScaled {
                shift: scaled.shift + count,
                ..scaled
            })
        }
        Op::Bin(BinaryOp::Add, a, b) => {
            for (t, x) in [(a, b), (b, a)] {
                if let Some(scaled) = signed_scaled(cx, t, bits, depth - 1)
                    && low_part(cx, x, bits) == scaled.x
                {
                    return exact(SignedScaled {
                        m: scaled.m + (1_i128 << scaled.shift),
                        ..scaled
                    });
                }
            }
            None
        }
        Op::Intrinsic { name, .. } if bits == 64 => {
            let Some(IntrinsicDef::Value {
                op: ValueOp::MultiplyHigh { signed: true },
            }) = cx.intrinsic(name).cloned()
            else {
                return None;
            };
            let (a, b) = two_args(cx, v)?;
            let (operand, c) = match (constant(cx, a), constant(cx, b)) {
                (None, Some(c)) => (a, c),
                (Some(c), None) => (b, c),
                _ => return None,
            };
            let x = low_part(cx, operand, 64);
            exact(SignedScaled {
                x,
                m: signed_value(c, 64),
                shift: 64,
            })
        }
        _ => None,
    }
}

/// Whether `v` is 1 exactly when the signed `bits`-bit `x` is negative:
/// the sign bit of `x` or of a positive multiple of it.
fn sign_of(cx: &mut Cx<'_>, v: ValueId, x: Low, bits: u16) -> bool {
    let Some((op, y, count)) =
        with_constant(cx, v, &[BinaryOp::ShiftRight, BinaryOp::X86ShiftRight])
    else {
        return false;
    };
    if !is_shift_right(op) || count != u128::from(bits - 1) || cx.bits(v) != bits {
        return false;
    }
    low_part(cx, y, bits) == x
        || signed_scaled(cx, y, bits, 5).is_some_and(|scaled| scaled.x == x && scaled.m > 0)
}

/// A signed division by a constant: a multiply-high and arithmetic shift
/// plus one for a negative dividend, when the constants are proved to
/// divide every value of the dividend.
pub(super) fn signed_constant_division(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let bits = cx.bits(v);
    let (x, d) = signed_quotient(cx, v)?;
    divide_by(cx, true, x, d, bits, bits)
}

/// The dividend and divisor of a proved signed division by a constant
/// that `v` computes at its width.
fn signed_quotient(cx: &mut Cx<'_>, v: ValueId) -> Option<(Low, u128)> {
    let Op::Bin(op, a, b) = cx.op(v) else {
        return None;
    };
    let bits = cx.bits(v);
    matches!(bits, 32 | 64).then_some(())?;
    let (scaled, correction, add) = match op {
        BinaryOp::Add => [(a, b), (b, a)]
            .into_iter()
            .find_map(|(q, c)| Some((signed_scaled(cx, q, bits, 6)?, c, true)))?,
        BinaryOp::Subtract => (signed_scaled(cx, a, bits, 6)?, b, false),
        _ => return None,
    };
    let corrects = if add {
        sign_of(cx, correction, scaled.x, bits)
    } else {
        // `- (x >> (bits - 1))` with an arithmetic shift adds one.
        with_constant(
            cx,
            correction,
            &[
                BinaryOp::ShiftArithmeticRight,
                BinaryOp::X86ShiftArithmeticRight,
            ],
        )
        .is_some_and(|(_, x, count)| {
            count == u128::from(bits - 1) && low_part(cx, x, bits) == scaled.x
        })
    };
    corrects.then_some(())?;
    let d = signed_divisor(scaled.m, scaled.shift, bits)?;
    (d >= 2 && d < 1_u128 << (bits - 1)).then_some((scaled.x, d))
}

/// A signed division by `2^k`: `(x + bias) >> k` (arithmetic) where the
/// bias is `2^k - 1` for a negative `x` and 0 otherwise, as a shift of the
/// sign or a select.
pub(super) fn signed_power_division(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let Op::Bin(op, operand, count) = cx.op(v) else {
        return None;
    };
    is_arithmetic_shift(op).then_some(())?;
    let bits = cx.bits(v);
    matches!(bits, 32 | 64).then_some(())?;
    let k = constant(cx, count)?;
    (k >= 1 && k < u128::from(bits) - 1).then_some(())?;
    let k = k as u16;
    let bias = (1_u128 << k) - 1;
    let x = match cx.op(operand) {
        Op::Bin(BinaryOp::Add, a, b) => [(a, b), (b, a)].into_iter().find_map(|(x, c)| {
            let x = low_part(cx, x, bits);
            (bias_of(cx, c, bits, k) == Some(x)).then_some(x)
        })?,
        // `x - (x >> (bits - 1))` with an arithmetic shift adds one to a
        // negative `x` (`cdq; sub eax, edx; sar eax, 1`).
        Op::Bin(BinaryOp::Subtract, x, sign) if k == 1 => {
            let x = low_part(cx, x, bits);
            (sign_mask_of(cx, sign, bits) == Some(x)).then_some(x)?
        }
        Op::Select { c, t, f } => {
            let (negative, other) = negative_test(cx, c, bits)?;
            let (biased, plain) = if negative { (t, f) } else { (f, t) };
            // Each as a value plus a constant: `x` may be such a sum, and
            // the bias is then folded into its constant.
            let (from, biased) = offset(cx, biased, bits);
            let (base, added) = offset(cx, plain, bits);
            let x = low_part(cx, plain, bits);
            let exact = biased.wrapping_sub(added) & low_mask(bits) == bias;
            (exact && from == base && other == x).then_some(x)?
        }
        _ => return None,
    };
    divide_by(cx, true, x, 1_u128 << k, bits, bits)
}

/// The low `bits` of `v` as those of a value plus a constant.
fn offset(cx: &mut Cx<'_>, v: ValueId, bits: u16) -> (Low, u128) {
    let mut low = low_part(cx, v, bits);
    let mut total = 0_u128;
    for _ in 0..4 {
        let (Low::Value(sum) | Low::Part(sum)) = low else {
            break;
        };
        match with_constant(cx, sum, &[BinaryOp::Add]) {
            Some((_, x, added)) if cx.bits(x) >= bits => {
                low = low_part(cx, x, bits);
                total = total.wrapping_add(added) & low_mask(bits);
            }
            _ => break,
        }
    }
    (low, total)
}

/// The signed `x` whose sign fills `v`: `x >> (bits - 1)`, arithmetic.
pub(super) fn sign_mask_of(cx: &mut Cx<'_>, v: ValueId, bits: u16) -> Option<Low> {
    let (_, x, count) = with_constant(
        cx,
        v,
        &[
            BinaryOp::ShiftArithmeticRight,
            BinaryOp::X86ShiftArithmeticRight,
        ],
    )?;
    (cx.bits(v) == bits && count == u128::from(bits - 1)).then(|| low_part(cx, x, bits))
}

/// The signed `bits`-bit `x` for which `v` is `2^k - 1` when it is negative
/// and 0 otherwise: the sign shifted down or masked, at any width, or taken
/// from the low bits of the sign.
pub(super) fn bias_of(cx: &mut Cx<'_>, v: ValueId, bits: u16, k: u16) -> Option<Low> {
    let mut v = v;
    if let Op::Ext {
        signed: false,
        v: inner,
    } = cx.op(v)
    {
        v = inner;
    }
    let shifts = [BinaryOp::ShiftRight, BinaryOp::X86ShiftRight];
    if let Some((_, y, count)) = with_constant(cx, v, &shifts) {
        // The sign bit (k == 1), or the all-ones sign shifted down.
        (cx.bits(v) == bits && count == u128::from(bits - k)).then_some(())?;
        if let Some(x) = sign_mask_of(cx, y, bits) {
            return Some(x);
        }
        return (k == 1).then(|| low_part(cx, y, bits));
    }
    let (_, mut y, mask) = with_constant(cx, v, &[BinaryOp::And])?;
    (mask == (1_u128 << k) - 1).then_some(())?;
    // Every bit the mask keeps is a copy of the sign.
    for _ in 0..4 {
        y = match cx.op(y) {
            Op::Extract { lo: 0, v: inner } if cx.bits(y) >= k => inner,
            Op::Ext { v: inner, .. } if cx.bits(inner) >= k => inner,
            _ => break,
        };
    }
    sign_mask_of(cx, y, bits)
}

/// The rewrite to the signed remainder of the `bits`-bit `x` by `d`.
pub(super) fn remainder_by(cx: &mut Cx<'_>, x: Low, d: u128, bits: u16) -> Option<Action> {
    if matches!(x, Low::Constant(_)) {
        return None;
    }
    let dividend = low_value(cx, x, bits)?;
    let divisor = cx.make_const(d, bits)?;
    divide(cx, true, true, dividend, divisor, bits, bits)
}

/// A 1-bit test of the sign of a `bits`-bit value against 0: whether it
/// holds for a negative value, and the value.
fn negative_test(cx: &mut Cx<'_>, c: ValueId, bits: u16) -> Option<(bool, Low)> {
    // SF or its negation after `test x, x`, `and x, x` or `cmp x, 0`.
    if let Op::Cond {
        cc: CondCode::X86(cc @ (X86Cc::S | X86Cc::Ns | X86Cc::L | X86Cc::Ge)),
        flags,
    } = cx.op(c)
        && let Op::Flags {
            op,
            a,
            b,
            prev: None,
            ..
        } = cx.op(flags)
        && cx.bits(a) == bits
    {
        let tested = match op {
            BinaryOp::And if a == b => true,
            BinaryOp::Subtract => cx.constant(b) == Some(0),
            _ => false,
        };
        // L and GE read SF != OF, and OF is 0 after both.
        tested.then_some(())?;
        return Some((matches!(cc, X86Cc::S | X86Cc::L), low_part(cx, a, bits)));
    }
    let Op::Cmp { pred, a, b } = cx.op(c) else {
        return None;
    };
    (cx.bits(a) == bits && constant(cx, b)? == 0).then_some(())?;
    // `test x, x` compares `x & x`.
    let a = match cx.op(a) {
        Op::Bin(BinaryOp::And, x, y) if x == y => x,
        _ => a,
    };
    let negative = match pred {
        Pred::Slt => true,
        Pred::Sge => false,
        _ => return None,
    };
    Some((negative, low_part(cx, a, bits)))
}

/// The terms of `v` modulo `2^bits` as a sum of integer multiples of
/// leaves (each the low `bits` of a value); None past `depth`.
fn linear(
    cx: &mut Cx<'_>,
    v: ValueId,
    bits: u16,
    factor: u128,
    depth: u8,
    terms: &mut Vec<(Low, u128)>,
) -> Option<()> {
    (depth > 0 && terms.len() < 8).then_some(())?;
    let mask = low_mask(bits);
    let width = cx.bits(v);
    let leaf = |cx: &mut Cx<'_>, terms: &mut Vec<(Low, u128)>| {
        let (low, factor) = match low_part(cx, v, bits) {
            Low::Constant(constant) => (Low::Constant(1), factor.wrapping_mul(constant) & mask),
            low => (low, factor),
        };
        match terms.iter_mut().find(|(known, _)| *known == low) {
            Some((_, coefficient)) => *coefficient = coefficient.wrapping_add(factor) & mask,
            None => terms.push((low, factor & mask)),
        }
        Some(())
    };
    if width < bits {
        return leaf(cx, terms);
    }
    // Extensions and truncations keep the low bits.
    match low_part(cx, v, bits) {
        Low::Value(inner) | Low::Part(inner) if inner != v => {
            return linear(cx, inner, bits, factor, depth - 1, terms);
        }
        _ => {}
    }
    // A quotient computed with additions is a term of its own.
    if width == bits
        && matches!(cx.op(v), Op::Bin(BinaryOp::Add | BinaryOp::Subtract, ..))
        && signed_quotient(cx, v).is_some()
    {
        return leaf(cx, terms);
    }
    match cx.op(v) {
        Op::Bin(BinaryOp::Add, a, b) => {
            linear(cx, a, bits, factor, depth - 1, terms)?;
            linear(cx, b, bits, factor, depth - 1, terms)
        }
        Op::Bin(BinaryOp::Subtract, a, b) => {
            linear(cx, a, bits, factor, depth - 1, terms)?;
            linear(cx, b, bits, factor.wrapping_neg() & mask, depth - 1, terms)
        }
        Op::Neg(a) => linear(cx, a, bits, factor.wrapping_neg() & mask, depth - 1, terms),
        Op::Bin(BinaryOp::Multiply, ..)
            if with_constant(cx, v, &[BinaryOp::Multiply]).is_some() =>
        {
            let (_, a, c) = with_constant(cx, v, &[BinaryOp::Multiply])?;
            linear(cx, a, bits, factor.wrapping_mul(c) & mask, depth - 1, terms)
        }
        Op::Bin(BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft, a, count)
            if constant(cx, count).is_some_and(|count| count < u128::from(bits)) =>
        {
            let count = constant(cx, count)?;
            linear(
                cx,
                a,
                bits,
                factor.wrapping_shl(count as u32) & mask,
                depth - 1,
                terms,
            )
        }
        Op::Extract { lo: 0, v: inner } => linear(cx, inner, bits, factor, depth - 1, terms),
        _ => leaf(cx, terms),
    }
}

/// The dividend and divisor of the unsigned quotient by a constant that
/// `v` is `2^k` times, computed as a multiple with its low `k` bits cleared,
/// and `k`.
fn cleared_quotient(cx: &mut Cx<'_>, v: ValueId, bits: u16) -> Option<(Low, u128, u32)> {
    let (_, t, clear) = with_constant(cx, v, &[BinaryOp::And])?;
    let low = !clear & low_mask(cx.bits(v));
    (low != 0 && (low + 1).is_power_of_two()).then_some(())?;
    let k = (low + 1).trailing_zeros();
    let mut scaled = unsigned_scaled(cx, t, 6)?;
    scaled.shift += k;
    let d = unsigned_divisor(scaled.m, scaled.shift, scaled.range())?;
    let d = d.checked_mul(1_u128 << scaled.pre)?;
    (scaled.bits == bits && d >= 2 && d >> bits == 0).then_some((scaled.x, d, k))
}

/// `x - (x / d) * d` (in any arrangement of additions and constant
/// multiples) as `x % d`, for a quotient already rewritten to `/`.
pub(super) fn constant_remainder(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let Op::Bin(BinaryOp::Add | BinaryOp::Subtract, ..) = cx.op(v) else {
        return None;
    };
    let bits = cx.bits(v);
    matches!(bits, 32 | 64).then_some(())?;
    let mut terms = Vec::new();
    linear(cx, v, bits, 1, 8, &mut terms)?;
    let mask = low_mask(bits);
    // `t & -2^k` is `(t >> k) << k`: `2^k` times a quotient `t >> k` that
    // is another term.
    for index in 0..terms.len() {
        let (Low::Value(cleared) | Low::Part(cleared), factor) = terms[index] else {
            continue;
        };
        if factor == 0 {
            continue;
        }
        let Some((x, d, k)) = cleared_quotient(cx, cleared, bits) else {
            continue;
        };
        let quotient = (0..terms.len()).find(|&other| {
            let (Low::Value(q) | Low::Part(q)) = terms[other].0 else {
                return false;
            };
            other != index && quotient_of(cx, q, bits) == Some((false, x, d))
        });
        if let Some(quotient) = quotient {
            let added = factor.wrapping_shl(k) & mask;
            terms[quotient].1 = terms[quotient].1.wrapping_add(added) & mask;
            terms[index].1 = 0;
        }
    }
    terms.retain(|(_, coefficient)| *coefficient != 0);
    for index in 0..terms.len() {
        let (q, minus_d) = terms[index];
        let (Low::Value(q) | Low::Part(q)) = q else {
            continue;
        };
        let Some((signed, dividend, d)) = quotient_of(cx, q, bits) else {
            continue;
        };
        if d == 0 || d.wrapping_neg() & mask != minus_d {
            continue;
        }
        // What is left is the dividend: the value itself, or the terms of
        // a sum (`(y + 1) - ((y + 1) / d) * d`).
        let mut rest = terms.clone();
        rest.remove(index);
        if rest[..] != [(dividend, 1)] {
            let (Low::Value(x) | Low::Part(x)) = dividend else {
                continue;
            };
            let mut parts = Vec::new();
            if linear(cx, x, bits, 1, 8, &mut parts).is_none() {
                continue;
            }
            parts.retain(|(_, coefficient)| *coefficient != 0);
            if parts.len() != rest.len() || !parts.iter().all(|part| rest.contains(part)) {
                continue;
            }
        }
        let dividend = low_value(cx, dividend, bits)?;
        let divisor = cx.make_const(d, bits)?;
        return divide(cx, signed, true, dividend, divisor, bits, bits);
    }
    None
}

/// `x / d` by a constant `d` at `bits` that `v` (or its low `bits`)
/// computes: a quotient already rewritten, or one of the proved forms.
fn quotient_of(cx: &mut Cx<'_>, v: ValueId, bits: u16) -> Option<(bool, Low, u128)> {
    if let Op::Intrinsic { name, .. } = cx.op(v)
        && let Some(IntrinsicDef::Value {
            op:
                ValueOp::Divide {
                    signed,
                    remainder: false,
                },
        }) = cx.intrinsic(name).cloned()
    {
        (cx.bits(v) == bits).then_some(())?;
        let (dividend, divisor) = two_args(cx, v)?;
        let d = constant(cx, divisor)?;
        return Some((signed, low_part(cx, dividend, bits), d));
    }
    if let Some((x, d, width)) = unsigned_quotient(cx, v)
        && width == bits
    {
        return Some((false, x, d));
    }
    let (x, d) = signed_quotient(cx, v)?;
    (cx.bits(v) == bits).then_some((true, x, d))
}

/// The 64-bit product of two 32-bit values, a constant factor on the right
/// and extended at once: the division rules read through the product when
/// its high half is first used.
fn wide_product(cx: &mut Cx<'_>, a: ValueId, b: ValueId, signed: bool) -> Option<ValueId> {
    let (a, b) = if cx.constant(a).is_some() {
        (b, a)
    } else {
        (a, b)
    };
    let mut extend = |v: ValueId| match cx.constant(v) {
        Some(constant) => cx.make_const(const_ext(signed, constant, 32, 64), 64),
        None => cx.make(Op::Ext { signed, v }, 64, Class::Int),
    };
    let (a, b) = (extend(a)?, extend(b)?);
    cx.make(Op::Bin(BinaryOp::Multiply, a, b), 64, Class::Int)
}

/// The low or high half of a one-operand MUL or IMUL as values: the low
/// half `a * b` (the same for both signs), the high half of a 64-bit
/// product `__multiply_high` (`ValueOp::MultiplyHigh`), and of a 32-bit
/// product the high 32 bits of the 64-bit product of the extended
/// operands.
pub(super) fn x86_wide_multiply_value(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let Op::Result { of, index } = cx.op(v) else {
        return None;
    };
    let (effect, reads, writes, args) = effect_of(cx, of)?;
    let Effect::X86WideMultiply {
        multiplier,
        bits,
        signed,
    } = effect
    else {
        return None;
    };
    matches!(bits, 32 | 64).then_some(())?;
    let rax = cx.variable(&Variable::Register { root: "rax".into() })?;
    let rdx = cx.variable(&Variable::Register { root: "rdx".into() })?;
    let written = *writes.get(usize::from(index))?;
    let high = if written == rax {
        false
    } else if written == rdx {
        true
    } else {
        return None;
    };
    let width = cx.bits(v);
    (width >= bits && cx.class(v) == Class::Int).then_some(())?;
    let low = low_part(cx, read_arg(&reads, &args, rax)?, bits);
    let a = low_value(cx, low, bits)?;
    let b = x86_float_source(cx, &multiplier, bits, &reads, &args)?;
    cx.consume(of);
    let op = if !high {
        Op::Bin(BinaryOp::Multiply, a, b)
    } else if bits == 64 {
        let name = cx.value_intrinsic(ValueOp::MultiplyHigh { signed })?;
        Op::Intrinsic {
            name,
            args: Box::new([a, b]),
        }
    } else {
        let product = wide_product(cx, a, b, signed)?;
        Op::Extract { lo: 32, v: product }
    };
    if width == bits {
        return Some(Action::Rewrite(op));
    }
    let value = cx.make(op, bits, Class::Int)?;
    Some(Action::Rewrite(Op::Ext {
        signed: false,
        v: value,
    }))
}

/// The carry and overflow flags of a one-operand MUL or IMUL, read by a
/// condition, as the compare they make. MUL sets CF and OF when the high
/// half of the product is not zero, IMUL when it is not the sign extension
/// of the low half: the product does not fit the operand width (Intel SDM,
/// "MUL", "IMUL", Flags Affected). So `o` and `b` are
/// `__multiply_high_64(a, b) != 0` (signed: `!=` the low half's sign) and
/// `no` and `ae` the `==`. Compilers emit this test for a size computed
/// with an overflow check (`new T[n]`, `__builtin_mul_overflow`).
pub(super) fn x86_wide_multiply_flags(cx: &mut Cx<'_>, v: ValueId) -> Option<Action> {
    let Op::Cond {
        cc: CondCode::X86(cc),
        flags,
    } = cx.op(v)
    else {
        return None;
    };
    let pred = match cc {
        X86Cc::O | X86Cc::B => Pred::Ne,
        X86Cc::No | X86Cc::Ae => Pred::Eq,
        _ => return None,
    };
    let flags = cx.find(flags);
    let Op::Result { of, index } = cx.op(flags) else {
        return None;
    };
    let (effect, reads, writes, args) = effect_of(cx, of)?;
    let Effect::X86WideMultiply {
        multiplier,
        bits,
        signed,
    } = effect
    else {
        return None;
    };
    matches!(bits, 32 | 64).then_some(())?;
    let flags_var = cx.variable(&Variable::Flags)?;
    (writes.get(usize::from(index)) == Some(&flags_var)).then_some(())?;
    let rax = cx.variable(&Variable::Register { root: "rax".into() })?;
    let low = low_part(cx, read_arg(&reads, &args, rax)?, bits);
    let a = low_value(cx, low, bits)?;
    let b = x86_float_source(cx, &multiplier, bits, &reads, &args)?;
    let high = if bits == 64 {
        let name = cx.value_intrinsic(ValueOp::MultiplyHigh { signed })?;
        cx.make(
            Op::Intrinsic {
                name,
                args: Box::new([a, b]),
            },
            64,
            Class::Int,
        )?
    } else {
        let product = wide_product(cx, a, b, signed)?;
        cx.make(Op::Extract { lo: 32, v: product }, 32, Class::Int)?
    };
    let fits = if signed {
        let product = cx.make(Op::Bin(BinaryOp::Multiply, a, b), bits, Class::Int)?;
        let shift = cx.make_const(u128::from(bits - 1), bits)?;
        cx.make(
            Op::Bin(BinaryOp::ShiftArithmeticRight, product, shift),
            bits,
            Class::Int,
        )?
    } else {
        cx.make_const(0, bits)?
    };
    cx.consume(flags);
    Some(Action::Rewrite(Op::Cmp {
        pred,
        a: high,
        b: fits,
    }))
}

#[cfg(test)]
mod tests {
    use super::{signed_divisor, unsigned_divisor};

    /// Every candidate the unsigned bound accepts divides every 16-bit
    /// value (and every value below `2^range` with a pre-shift), and
    /// each divisor has the constants compilers choose.
    #[test]
    fn the_unsigned_bound_accepts_only_exact_multipliers() {
        let mut accepted = 0;
        for d in 2_u128..=120 {
            for shift in 16..=34_u32 {
                let ideal = (1_u128 << shift).div_ceil(d);
                for m in [ideal - 1, ideal, ideal + 1] {
                    let Some(found) = unsigned_divisor(m, shift, 16) else {
                        continue;
                    };
                    accepted += 1;
                    for x in 0..1_u128 << 16 {
                        assert_eq!((x * m) >> shift, x / found, "m {m:#x} s {shift} d {found}");
                    }
                }
            }
        }
        assert!(accepted > 200);
        // The 32-bit constants for 10, 7 (the fixup form, 33-bit m), 100
        // and 1000 (64-bit, after a shift by 3).
        assert_eq!(unsigned_divisor(0xcccc_cccd, 35, 32), Some(10));
        assert_eq!(unsigned_divisor(0x1_2492_4925, 35, 32), Some(7));
        assert_eq!(unsigned_divisor(0x51eb_851f, 37, 32), Some(100));
        assert_eq!(unsigned_divisor(0x20c4_9ba5_e353_f7cf, 68, 61), Some(125));
        assert_eq!(
            unsigned_divisor(0x8970_5f31_12a2_8fe5, 93, 64),
            Some(1_000_000_007)
        );
        // One less is not exact for every value.
        assert_eq!(unsigned_divisor(0xcccc_cccc, 35, 32), None);
        assert_eq!(unsigned_divisor(0x2492_4925, 32, 32), None);
    }

    /// Every candidate the signed bound accepts gives the truncated
    /// quotient of every signed 16-bit value.
    #[test]
    fn the_signed_bound_accepts_only_exact_multipliers() {
        let mut accepted = 0;
        for d in 2_i128..=120 {
            for shift in 15..=33_u32 {
                let ideal = (1_i128 << shift) / d + 1;
                for m in [ideal - 1, ideal, ideal + 1] {
                    let Some(found) = signed_divisor(m, shift, 16) else {
                        continue;
                    };
                    accepted += 1;
                    let found = found as i128;
                    for x in -(1_i128 << 15)..1_i128 << 15 {
                        let q = ((x * m) >> shift) + i128::from(x < 0);
                        assert_eq!(q, x / found, "m {m:#x} s {shift} d {found}");
                    }
                }
            }
        }
        assert!(accepted > 200);
        assert_eq!(signed_divisor(0x8888_8889, 37, 32), Some(60));
        assert_eq!(signed_divisor(0x9249_2493, 34, 32), Some(7));
        assert_eq!(signed_divisor(0x1845_c8a0_ce51_2957, 77, 64), Some(86400));
        // A power of two is exact only for values that are not negative.
        assert_eq!(signed_divisor(1 << 30, 32, 32), None);
    }
}
