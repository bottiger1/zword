//! The x87 double extended format (80 bits: sign, 15-bit exponent, explicit
//! integer bit and 63-bit fraction), for the operations IR schema 64 lifts:
//! exact widening from single and double precision, rounding to them,
//! comparison, the sign operations and the remainders (Intel SDM vol. 1
//! §4.2 and §8.2, FLD, FST, FCHS, FABS, FPREM, FPREM1, FUCOMI).
//!
//! Every function is exact or declines: a result the operands do not
//! determine (an incomplete partial remainder, the payload of a NaN an
//! invalid operation makes) or an encoding the processor does not produce
//! from valid operands (pseudo-NaN, pseudo-infinity, unnormal,
//! pseudo-denormal) gives `None`. Nothing goes through the host's floating
//! point.

use std::cmp::Ordering;

use crate::ir::X86FloatOp;

/// The sign bit.
pub const SIGN: u128 = 1 << 79;
/// The integer bit of the significand.
const INTEGER: u64 = 1 << 63;
const BIAS: i32 = 16383;
/// The exponent of the least normal value.
const MIN_EXPONENT: i32 = 1 - BIAS;
const MAX_FIELD: u32 = 0x7fff;

/// The rounding control field of the x87 control word (bits 11:10).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rounding {
    Nearest,
    Down,
    Up,
    Zero,
}

impl Rounding {
    /// The rounding control of a control word.
    pub fn of_control(control: u128) -> Self {
        match (control >> 10) & 3 {
            0 => Self::Nearest,
            1 => Self::Down,
            2 => Self::Up,
            _ => Self::Zero,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Zero,
    /// `mantissa * 2^(exponent - 63)`, the mantissa's top bit set.
    Finite {
        exponent: i32,
        mantissa: u64,
    },
    Infinity,
    Nan,
}

fn sign(raw: u128) -> bool {
    raw & SIGN != 0
}

/// The class of a double extended value, `None` for an encoding the
/// processor treats as invalid.
fn classify(raw: u128) -> Option<Class> {
    let field = ((raw >> 64) & u128::from(MAX_FIELD)) as u32;
    let mantissa = raw as u64;
    Some(match field {
        MAX_FIELD => {
            if mantissa & INTEGER == 0 {
                return None;
            }
            if mantissa << 1 == 0 {
                Class::Infinity
            } else {
                Class::Nan
            }
        }
        0 => {
            if mantissa == 0 {
                Class::Zero
            } else if mantissa & INTEGER != 0 {
                return None;
            } else {
                let shift = mantissa.leading_zeros();
                Class::Finite {
                    exponent: MIN_EXPONENT - shift as i32,
                    mantissa: mantissa << shift,
                }
            }
        }
        _ => {
            if mantissa & INTEGER == 0 {
                return None;
            }
            Class::Finite {
                exponent: field as i32 - BIAS,
                mantissa,
            }
        }
    })
}

fn pack(negative: bool, field: u32, mantissa: u64) -> u128 {
    (u128::from(negative) << 79) | (u128::from(field) << 64) | u128::from(mantissa)
}

/// `mantissa * 2^(exponent - 63)` (top bit set) exactly, `None` when the
/// format cannot hold it.
fn encode(negative: bool, exponent: i32, mantissa: u64) -> Option<u128> {
    if exponent >= MIN_EXPONENT {
        let field = u32::try_from(exponent + BIAS).ok()?;
        (field < MAX_FIELD).then(|| pack(negative, field, mantissa))
    } else {
        let shift = u32::try_from(MIN_EXPONENT - exponent).ok()?;
        (shift < 64 && mantissa.trailing_zeros() >= shift)
            .then(|| pack(negative, 0, mantissa >> shift))
    }
}

/// `value * 2^(exponent - 63)` for a nonzero `value` below 2^64, exactly.
fn encode_scaled(negative: bool, exponent: i32, value: u128) -> Option<u128> {
    let value = u64::try_from(value).ok()?;
    let shift = value.leading_zeros();
    encode(negative, exponent - shift as i32, value << shift)
}

/// The geometry of a binary interchange format of `bits` (32 or 64).
struct Format {
    precision: u32,
    min_exponent: i32,
    max_exponent: i32,
}

fn format(bits: u16) -> Option<Format> {
    match bits {
        32 => Some(Format {
            precision: 24,
            min_exponent: -126,
            max_exponent: 127,
        }),
        64 => Some(Format {
            precision: 53,
            min_exponent: -1022,
            max_exponent: 1023,
        }),
        _ => None,
    }
}

/// A single (32), double (64) or double extended (80) value as the double
/// extended value FLD pushes: exact, a signaling NaN made quiet (an
/// 80-bit operand is copied unchanged).
pub fn extend(raw: u128, bits: u16) -> Option<u128> {
    if bits == 80 {
        return Some(raw & ((1 << 80) - 1));
    }
    let format = format(bits)?;
    let fraction_bits = format.precision - 1;
    let fraction = (raw & ((1 << fraction_bits) - 1)) as u64;
    let field = ((raw >> fraction_bits) & ((1 << (bits as u32 - format.precision)) - 1)) as i32;
    let negative = (raw >> (bits - 1)) & 1 == 1;
    let all_ones = (1 << (bits as u32 - format.precision)) - 1;
    let align = 63 - fraction_bits;
    if field == all_ones {
        return Some(if fraction == 0 {
            pack(negative, MAX_FIELD, INTEGER)
        } else {
            pack(negative, MAX_FIELD, INTEGER | 1 << 62 | fraction << align)
        });
    }
    if field == 0 {
        if fraction == 0 {
            return Some(pack(negative, 0, 0));
        }
        // fraction * 2^(min_exponent - fraction_bits)
        return encode_scaled(
            negative,
            format.min_exponent - fraction_bits as i32 + 63,
            u128::from(fraction),
        );
    }
    let exponent = field - (format.max_exponent);
    encode(negative, exponent, INTEGER | fraction << align)
}

/// A double extended value rounded to `bits` (32, 64 or 80) as FST stores
/// it under `rounding`, whether rounding changed the value and whether it
/// rounded the magnitude up (the C1 an FST leaves).
pub fn round(raw: u128, bits: u16, rounding: Rounding) -> Option<(u128, bool, bool)> {
    if bits == 80 {
        return Some((raw & ((1 << 80) - 1), false, false));
    }
    let format = format(bits)?;
    let fraction_bits = format.precision - 1;
    let exponent_bits = bits as u32 - format.precision;
    let negative = sign(raw);
    let sign_bit = u128::from(negative) << (bits - 1);
    let infinity = sign_bit | (((1u128 << exponent_bits) - 1) << fraction_bits);
    let largest = infinity - 1;
    match classify(raw)? {
        Class::Zero => Some((sign_bit, false, false)),
        Class::Infinity => Some((infinity, false, false)),
        Class::Nan => {
            let mantissa = raw as u64;
            let fraction =
                u128::from(mantissa << 1 >> (64 - fraction_bits)) | 1 << (fraction_bits - 1);
            Some((infinity | fraction, false, false))
        }
        Class::Finite { exponent, mantissa } => {
            // The significand bits the result keeps.
            let keep = if exponent >= format.min_exponent {
                format.precision as i64
            } else {
                format.precision as i64 - i64::from(format.min_exponent - exponent)
            };
            let shift = 64 - keep;
            let wide = u128::from(mantissa);
            let (kept, rest, half) = if shift >= 66 {
                (0, wide, None)
            } else {
                let shift = shift as u32;
                let half = 1u128 << (shift - 1);
                (wide >> shift, wide & ((1 << shift) - 1), Some(half))
            };
            let up = match rounding {
                Rounding::Nearest => match half {
                    Some(half) => rest > half || (rest == half && kept & 1 == 1),
                    None => false,
                },
                Rounding::Down => negative && rest != 0,
                Rounding::Up => !negative && rest != 0,
                Rounding::Zero => false,
            };
            let kept = kept + u128::from(up);
            let inexact = rest != 0;
            let magnitude = if exponent >= format.min_exponent {
                // kept is 2^(precision-1) to 2^precision.
                let field = (exponent - format.min_exponent + 1) as u128;
                (field << fraction_bits) + (kept - (1 << fraction_bits))
            } else {
                kept
            };
            let overflow = magnitude >= (infinity & !sign_bit);
            if overflow {
                let to_infinity = match rounding {
                    Rounding::Nearest => true,
                    Rounding::Zero => false,
                    Rounding::Down => negative,
                    Rounding::Up => !negative,
                };
                let result = if to_infinity {
                    infinity
                } else {
                    sign_bit | (largest & !sign_bit)
                };
                return Some((result, true, to_infinity));
            }
            Some((sign_bit | magnitude, inexact, up))
        }
    }
}

/// FCHS: the sign bit complemented.
pub fn change_sign(raw: u128) -> u128 {
    (raw ^ SIGN) & ((1 << 80) - 1)
}

/// FABS: the sign bit cleared.
pub fn absolute(raw: u128) -> u128 {
    raw & ((1 << 80) - 1) & !SIGN
}

/// The order of two double extended values, `Some(None)` when unordered
/// (a NaN), `None` for an invalid encoding. The two zeros are equal.
pub fn compare(a: u128, b: u128) -> Option<Option<Ordering>> {
    let (class_a, class_b) = (classify(a)?, classify(b)?);
    if class_a == Class::Nan || class_b == Class::Nan {
        return Some(None);
    }
    let ordinal = |raw: u128| -> i128 {
        let magnitude = ((raw >> 64) & u128::from(MAX_FIELD)) << 64 | u128::from(raw as u64);
        if sign(raw) {
            -(magnitude as i128)
        } else {
            magnitude as i128
        }
    };
    Some(Some(ordinal(a).cmp(&ordinal(b))))
}

/// The remainder of `a` by `b` whose quotient is truncated (`ieee` false:
/// C's `fmodl`, the complete FPREM) or rounded to nearest even (`ieee`:
/// `remainderl`, the complete FPREM1), and the quotient's low three bits.
/// `None` for a NaN, an infinite dividend, a zero divisor or an invalid
/// encoding: an invalid operation, whose NaN the text does not model.
pub fn remainder(a: u128, b: u128, ieee: bool) -> Option<(u128, u8)> {
    let (class_a, class_b) = (classify(a)?, classify(b)?);
    let negative = sign(a);
    let (exponent_a, mantissa_a, exponent_b, mantissa_b) = match (class_a, class_b) {
        (Class::Nan, _) | (_, Class::Nan) | (Class::Infinity, _) | (_, Class::Zero) => {
            return None;
        }
        (Class::Zero, _) | (_, Class::Infinity) => return Some((a, 0)),
        (
            Class::Finite {
                exponent: exponent_a,
                mantissa: mantissa_a,
            },
            Class::Finite {
                exponent: exponent_b,
                mantissa: mantissa_b,
            },
        ) => (exponent_a, mantissa_a, exponent_b, mantissa_b),
    };
    let divisor = u128::from(mantissa_b);
    if exponent_a < exponent_b {
        // |a| < |b|: the truncated quotient is 0. Rounded, it is 1 when
        // |a| > |b| / 2, which needs exponent_a = exponent_b - 1.
        if ieee && exponent_a == exponent_b - 1 && mantissa_a > mantissa_b {
            let rest = 2 * divisor - u128::from(mantissa_a);
            return Some((encode_scaled(!negative, exponent_a, rest)?, 1));
        }
        return Some((a, 0));
    }
    let mut rest = u128::from(mantissa_a);
    let mut quotient: u64 = 0;
    if rest >= divisor {
        rest -= divisor;
        quotient = 1;
    }
    for _ in 0..exponent_a - exponent_b {
        rest <<= 1;
        quotient <<= 1;
        if rest >= divisor {
            rest -= divisor;
            quotient |= 1;
        }
    }
    let mut negative = negative;
    if ieee && (2 * rest > divisor || (2 * rest == divisor && quotient & 1 == 1)) {
        rest = divisor - rest;
        negative = !negative;
        quotient = quotient.wrapping_add(1);
    }
    let bits = (quotient & 7) as u8;
    if rest == 0 {
        return Some((u128::from(sign(a)) << 79, bits));
    }
    Some((encode_scaled(negative, exponent_b, rest)?, bits))
}

/// One FPREM (`ieee` false) or FPREM1 step: the remainder and the
/// quotient's low three bits when the reduction completes (the exponents
/// differ by less than 64), `None` when the processor chooses how far an
/// incomplete one reduces, for an invalid operation and for a denormal
/// operand, whose exponent the SDM's difference does not pin down.
pub fn partial_remainder(a: u128, b: u128, ieee: bool) -> Option<(u128, u8)> {
    let field = |raw: u128| ((raw >> 64) & u128::from(MAX_FIELD)) as i32;
    match (classify(a)?, classify(b)?) {
        (Class::Finite { .. }, Class::Finite { .. }) => {
            if field(a) == 0 || field(b) == 0 || field(a) - field(b) >= 64 {
                return None;
            }
            remainder(a, b, ieee)
        }
        _ => remainder(a, b, ieee),
    }
}

/// The value of an x87 operation ([`X86FloatOp::is_x87`]) of `bits` on
/// operands of the given widths, as `Value::X87` and the decompiler's
/// value intrinsics define it; `None` where the operands do not determine
/// it or for a malformed operation.
pub fn evaluate(op: X86FloatOp, bits: u16, operands: &[(u128, u16)]) -> Option<u128> {
    match (op, operands) {
        (X86FloatOp::X87Extend, &[(value, width)]) if bits == 80 => extend(value, width),
        (X86FloatOp::X87Round, &[(value, 80)]) if bits == 80 => Some(value & ((1 << 80) - 1)),
        (X86FloatOp::X87Round, &[(value, 80), (control, 16)]) => {
            round(value, bits, Rounding::of_control(control)).map(|(raw, ..)| raw)
        }
        (X86FloatOp::X87ChangeSign, &[(value, 80)]) if bits == 80 => Some(change_sign(value)),
        (X86FloatOp::X87Absolute, &[(value, 80)]) if bits == 80 => Some(absolute(value)),
        (X86FloatOp::X87PartialRemainder { ieee }, &[(a, 80), (b, 80)]) if bits == 80 => {
            partial_remainder(a, b, ieee).map(|(raw, _)| raw)
        }
        (X86FloatOp::Remainder { ieee }, &[(a, width_a), (b, width_b)])
            if width_a == bits && width_b == bits =>
        {
            // The remainder of two values of a narrower format is exact in
            // it: computed on their double extended values and stored back.
            let (raw, _) = remainder(extend(a, bits)?, extend(b, bits)?, ieee)?;
            round(raw, bits, Rounding::Nearest).map(|(raw, ..)| raw)
        }
        _ => None,
    }
}

#[cfg(test)]
#[path = "x87_float_tests.rs"]
mod tests;
