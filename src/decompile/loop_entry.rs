//! What a condition says about its operands, for the proof that a loop's
//! test holds where the loop starts (`loop_forms`).
//!
//! A condition is written as the operations that compute it ([`Form`]), with
//! constants worked out and widenings undone, and then as a relation of two
//! operands ([`Relation`]). [`implies`] tells whether one gives another: the
//! same relation of the same operands, one of the weaker relations that
//! follow from it, or, against constants, a range within a range.

use super::hir::{CondCode, Flag, Pred, ValueId};
use crate::ir::{BinaryOp, FlagRule};

/// A value as the operations that compute it.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Form {
    Const(u128, u16),
    /// An address of an image the loader moves, 64 bits wide, by its distance
    /// from the image's header: another number wherever it is loaded, but all
    /// addresses of the image move alike. An address less a number may lie
    /// outside the image.
    Address(u64),
    /// A value as it is, and its width.
    Value(ValueId, u16),
    Bin(BinaryOp, u16, Box<Form>, Box<Form>),
    Not(Box<Form>),
    Neg(Box<Form>),
    Ext(bool, u16, Box<Form>),
    Extract(u8, u16, Box<Form>),
    Cmp(Pred, Box<Form>, Box<Form>),
    Flags(FlagRule, BinaryOp, Box<Form>, Box<Form>),
    Cond(CondCode, Box<Form>),
    FlagBit(Flag, Box<Form>),
    /// What `bits` bits of a memory state are at an address.
    Load {
        bits: u16,
        memory: ValueId,
        address: Box<Form>,
    },
}

fn mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

/// The value of the constant's bits as a signed number.
fn signed(value: u128, bits: u16) -> i128 {
    if bits == 0 || bits >= 128 {
        return value as i128;
    }
    let shift = 128 - u32::from(bits);
    ((value << shift) as i128) >> shift
}

impl Form {
    pub(super) fn constant(value: u128, bits: u16) -> Self {
        Self::Const(value & mask(bits), bits)
    }

    /// The width, where the form tells it.
    fn bits(&self) -> Option<u16> {
        Some(match self {
            Self::Const(_, bits)
            | Self::Value(_, bits)
            | Self::Bin(_, bits, ..)
            | Self::Ext(_, bits, _)
            | Self::Extract(_, bits, _)
            | Self::Load { bits, .. } => *bits,
            Self::Address(_) => 64,
            Self::Not(inner) | Self::Neg(inner) => return inner.bits(),
            Self::Cmp(..) | Self::Cond(..) | Self::FlagBit(..) => 1,
            Self::Flags(..) => return None,
        })
    }

    pub(super) fn bin(op: BinaryOp, bits: u16, a: Self, b: Self) -> Self {
        // `x - c` is `x + (-c)`, and `(x + c) + d` is `x + (c + d)`.
        let (op, b) = match (op, b) {
            (BinaryOp::Subtract, Self::Const(c, width)) if width == bits => {
                (BinaryOp::Add, Self::constant(0u128.wrapping_sub(c), bits))
            }
            (op, b) => (op, b),
        };
        let (a, b) = match (op, a, b) {
            (BinaryOp::Add, a @ Self::Const(..), b) if !matches!(b, Self::Const(..)) => (b, a),
            (_, a, b) => (a, b),
        };
        if op == BinaryOp::Add
            && let Self::Const(c, width) = b
            && width == bits
        {
            return match a {
                Self::Const(d, width) if width == bits => Self::constant(c.wrapping_add(d), bits),
                Self::Address(d) if bits == 64 => Self::Address(d.wrapping_add(c as u64)),
                a if c == 0 && a.bits() == Some(bits) => a,
                Self::Bin(BinaryOp::Add, inner, x, d)
                    if inner == bits && matches!(*d, Self::Const(_, width) if width == bits) =>
                {
                    let Self::Const(d, _) = *d else {
                        unreachable!("a constant");
                    };
                    Self::bin(op, bits, *x, Self::constant(c.wrapping_add(d), bits))
                }
                a => Self::Bin(op, bits, Box::new(a), Box::new(b)),
            };
        }
        Self::Bin(op, bits, Box::new(a), Box::new(b))
    }

    pub(super) fn extend(sign: bool, bits: u16, inner: Self) -> Self {
        match inner {
            Self::Const(c, narrow) if sign => Self::constant(signed(c, narrow) as u128, bits),
            Self::Const(c, _) => Self::constant(c, bits),
            // An extension of a zero extension adds zeros.
            Self::Ext(false, wide, x) if x.bits().is_some_and(|narrow| narrow < wide) => {
                Self::Ext(false, bits, x)
            }
            Self::Ext(true, _, x) if sign => Self::Ext(true, bits, x),
            inner if inner.bits() == Some(bits) => inner,
            inner => Self::Ext(sign, bits, Box::new(inner)),
        }
    }

    pub(super) fn extract(lo: u8, bits: u16, inner: Self) -> Self {
        match inner {
            Self::Const(c, _) if u16::from(lo) < 128 => Self::constant(c >> lo, bits),
            inner if lo == 0 && inner.bits() == Some(bits) => inner,
            Self::Ext(sign, wide, x) if lo == 0 => match x.bits() {
                Some(narrow) if narrow == bits => *x,
                Some(narrow) if narrow > bits => Self::extract(0, bits, *x),
                Some(_) => Self::extend(sign, bits, *x),
                None => Self::Extract(lo, bits, Box::new(Self::Ext(sign, wide, x))),
            },
            Self::Extract(from, _, x) if lo.checked_add(from).is_some() => {
                Self::extract(lo + from, bits, *x)
            }
            inner => Self::Extract(lo, bits, Box::new(inner)),
        }
    }
}

/// A condition: a relation of two operands of one width, or a form that is
/// one bit and whether the condition is that it is zero.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Relation {
    Always,
    Of(Pred, Form, Form),
    Bit(Form, bool),
}

/// The relation that holds exactly when `pred` does not.
fn inverse(pred: Pred) -> Pred {
    match pred {
        Pred::Eq => Pred::Ne,
        Pred::Ne => Pred::Eq,
        Pred::Ult => Pred::Uge,
        Pred::Ule => Pred::Ugt,
        Pred::Ugt => Pred::Ule,
        Pred::Uge => Pred::Ult,
        Pred::Slt => Pred::Sge,
        Pred::Sle => Pred::Sgt,
        Pred::Sgt => Pred::Sle,
        Pred::Sge => Pred::Slt,
    }
}

/// The relation of the operands in the other order.
fn swapped(pred: Pred) -> Pred {
    match pred {
        Pred::Eq => Pred::Eq,
        Pred::Ne => Pred::Ne,
        Pred::Ult => Pred::Ugt,
        Pred::Ule => Pred::Uge,
        Pred::Ugt => Pred::Ult,
        Pred::Uge => Pred::Ule,
        Pred::Slt => Pred::Sgt,
        Pred::Sle => Pred::Sge,
        Pred::Sgt => Pred::Slt,
        Pred::Sge => Pred::Sle,
    }
}

/// The unsigned relation of two operands whose sign bits are clear.
fn unsigned(pred: Pred) -> Pred {
    match pred {
        Pred::Slt => Pred::Ult,
        Pred::Sle => Pred::Ule,
        Pred::Sgt => Pred::Ugt,
        Pred::Sge => Pred::Uge,
        pred => pred,
    }
}

fn holds(pred: Pred, a: u128, b: u128, bits: u16) -> bool {
    let (s, t) = (signed(a, bits), signed(b, bits));
    match pred {
        Pred::Eq => a == b,
        Pred::Ne => a != b,
        Pred::Ult => a < b,
        Pred::Ule => a <= b,
        Pred::Ugt => a > b,
        Pred::Uge => a >= b,
        Pred::Slt => s < t,
        Pred::Sle => s <= t,
        Pred::Sgt => s > t,
        Pred::Sge => s >= t,
    }
}

/// More than an image spans: code reaches all of it with a signed 32-bit
/// displacement.
const IMAGE_SPAN: u64 = 1 << 31;

impl Relation {
    /// The condition `form`, or its opposite with `negate`.
    pub(super) fn of(form: Form, negate: bool) -> Self {
        let (mut form, mut negate) = (form, negate);
        while let Form::Not(inner) = form {
            if inner.bits() != Some(1) {
                return Self::Bit(Form::Not(inner), negate);
            }
            (form, negate) = (*inner, !negate);
        }
        let Form::Cmp(pred, a, b) = form else {
            return match form {
                Form::Const(c, 1) if (c == 1) != negate => Self::Always,
                form => Self::Bit(form, negate),
            };
        };
        let (mut pred, mut a, mut b) = (if negate { inverse(pred) } else { pred }, *a, *b);
        // Both operands widened the same way: a widening keeps the order,
        // and of two numbers without a sign the signed one is the other.
        loop {
            let widths = |x: &Form, y: &Form| x.bits().is_some() && x.bits() == y.bits();
            (a, b) = match (a, b) {
                (Form::Ext(s, wide, x), Form::Ext(t, other, y))
                    if s == t && wide == other && widths(&x, &y) && x.bits() < Some(wide) =>
                {
                    if !s {
                        pred = unsigned(pred);
                    }
                    (*x, *y)
                }
                (a @ Form::Const(..), b) if !matches!(b, Form::Const(..)) => {
                    pred = swapped(pred);
                    (b, a)
                }
                (Form::Ext(s, wide, x), Form::Const(c, width)) => {
                    let narrow = x.bits().unwrap_or(0);
                    let part = Form::constant(c, narrow);
                    if wide != width
                        || narrow == 0
                        || narrow >= wide
                        || Form::extend(s, wide, part.clone()) != Form::Const(c, width)
                    {
                        (a, b) = (Form::Ext(s, wide, x), Form::Const(c, width));
                        break;
                    }
                    if !s {
                        pred = unsigned(pred);
                    }
                    (*x, part)
                }
                (x, y) => {
                    (a, b) = (x, y);
                    break;
                }
            };
        }
        match (&a, &b) {
            (&Form::Const(x, bits), &Form::Const(y, width))
                if bits == width && holds(pred, x, y, bits) =>
            {
                Self::Always
            }
            // Equal ones are equal wherever the image is loaded. Their order is
            // that of their distances inside the image only: one before the
            // header, or far past the end, may wrap round.
            (&Form::Address(x), &Form::Address(y))
                if (matches!(pred, Pred::Eq | Pred::Ne) || x.max(y) < IMAGE_SPAN)
                    && holds(pred, x.into(), y.into(), 64) =>
            {
                Self::Always
            }
            (x, y)
                if x == y
                    && matches!(
                        pred,
                        Pred::Eq | Pred::Ule | Pred::Uge | Pred::Sle | Pred::Sge
                    ) =>
            {
                Self::Always
            }
            _ => Self::Of(pred, a, b),
        }
    }

    /// Whether it holds whatever the operands are.
    pub(super) fn always(&self) -> bool {
        matches!(self, Self::Always)
    }
}

/// The values `x pred c` allows, as one range of unsigned (`false`) or
/// signed numbers of `bits` bits; `None` where they are not one range, or
/// none.
fn range(pred: Pred, c: u128, bits: u16) -> Option<(bool, i128, i128)> {
    // Unsigned 128-bit numbers do not fit; none wider than 64 is looked at.
    if bits == 0 || bits > 64 {
        return None;
    }
    let (value, most) = (c as i128, mask(bits) as i128);
    let (number, top) = (signed(c, bits), most >> 1);
    let least = -top - 1;
    let (sign, low, high) = match pred {
        Pred::Eq => (false, value, value),
        Pred::Ne if value == 0 => (false, 1, most),
        Pred::Ne if value == most => (false, 0, most - 1),
        Pred::Ne => return None,
        Pred::Ult => (false, 0, value - 1),
        Pred::Ule => (false, 0, value),
        Pred::Ugt => (false, value + 1, most),
        Pred::Uge => (false, value, most),
        Pred::Slt => (true, least, number - 1),
        Pred::Sle => (true, least, number),
        Pred::Sgt => (true, number + 1, top),
        Pred::Sge => (true, number, top),
    };
    (low <= high).then_some((sign, low, high))
}

/// Whether `a` holding gives that `b` holds.
pub(super) fn implies(a: &Relation, b: &Relation) -> bool {
    if a == b || b.always() {
        return true;
    }
    let (Relation::Of(p, x, y), Relation::Of(q, s, t)) = (a, b) else {
        return false;
    };
    for (q, s, t) in [(*q, s, t), (swapped(*q), t, s)] {
        if x != s {
            continue;
        }
        if y == t {
            let gives: &[Pred] = match p {
                Pred::Eq => &[Pred::Ule, Pred::Uge, Pred::Sle, Pred::Sge],
                Pred::Ult => &[Pred::Ule, Pred::Ne],
                Pred::Ugt => &[Pred::Uge, Pred::Ne],
                Pred::Slt => &[Pred::Sle, Pred::Ne],
                Pred::Sgt => &[Pred::Sge, Pred::Ne],
                _ => &[],
            };
            if *p == q || gives.contains(&q) {
                return true;
            }
        }
        let (&Form::Const(c, bits), &Form::Const(d, width)) = (y, t) else {
            continue;
        };
        if bits != width {
            continue;
        }
        let Some((sign, mut low, mut high)) = range(*p, c, bits) else {
            continue;
        };
        if q == Pred::Ne {
            let d = if sign { signed(d, bits) } else { d as i128 };
            if d < low || d > high {
                return true;
            }
        }
        let Some((other, least, most)) = range(q, d, bits) else {
            continue;
        };
        if sign != other {
            // The numbers both readings give the same.
            let top = (mask(bits) >> 1) as i128;
            if low < 0 || high > top {
                // All negative, or all above: one shifted from the other.
                let turn = mask(bits) as i128 + 1;
                if sign && high < 0 {
                    (low, high) = (low + turn, high + turn);
                } else if !sign && low > top {
                    (low, high) = (low - turn, high - turn);
                } else {
                    continue;
                }
            }
        }
        if least <= low && high <= most {
            return true;
        }
    }
    false
}

#[cfg(test)]
#[path = "loop_entry_tests.rs"]
mod tests;
