//! What a test of numbers comes to where the values of its variables are known
//! (the `--readable` view, [`super::tests_again`]).
//!
//! Read as C reads it: a value takes the type of its variable, a cast that of
//! the cast, and the two sides of a comparison are made one type. Whatever is
//! no literal, no variable with a value and no cast of one is not known, and a
//! pointer is known where it is null.

use super::jump_tests::{compared, outcome, whole};

/// A whole number of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Number {
    value: i128,
    bits: u32,
    signed: bool,
}

/// The type of a variable and the text of its value.
type Value<'a> = (String, &'a str);

/// What the condition `test` comes to, `values` giving what its variables hold.
/// None where a test C makes reads anything else.
pub(super) fn decided<'a>(test: &str, values: &dyn Fn(&str) -> Option<Value<'a>>) -> Option<bool> {
    outcome(test, &|text| {
        let plain = text.trim_start_matches('!');
        let turned = (text.len() - plain.len()) % 2 == 1;
        let holds = match compared(text) {
            Some((left, sign, right)) => {
                return compare(operand(left, values)?, sign, operand(right, values)?);
            }
            None => operand(plain, values)?.value != 0,
        };
        Some(holds != turned)
    })
}

fn compare(left: Number, sign: &str, right: Number) -> Option<bool> {
    let (left, right) = (left.promoted(), right.promoted());
    let bits = left.bits.max(right.bits);
    // (Of two types of one size the unsigned one, else the larger.)
    let signed = (left.bits < bits || left.signed) && (right.bits < bits || right.signed);
    let left = left.as_type(bits, signed).value;
    let right = right.as_type(bits, signed).value;
    Some(match sign {
        "==" => left == right,
        "!=" => left != right,
        "<" => left < right,
        "<=" => left <= right,
        ">" => left > right,
        ">=" => left >= right,
        _ => return None,
    })
}

impl Number {
    fn as_type(self, bits: u32, signed: bool) -> Self {
        let low = self.value.rem_euclid(1 << bits);
        let value = match signed && low >> (bits - 1) == 1 {
            true => low - (1 << bits),
            false => low,
        };
        Self {
            value,
            bits,
            signed,
        }
    }

    /// As C reads a number smaller than `int`.
    fn promoted(self) -> Self {
        match self.bits < 32 {
            true => self.as_type(32, true),
            false => self,
        }
    }

    /// As a value of the type `kind`.
    fn of_kind(self, kind: &str) -> Option<Self> {
        let (bits, signed) = match kind {
            "bool" => {
                return Some(Self {
                    value: i128::from(self.value != 0),
                    bits: 8,
                    signed: false,
                });
            }
            "int8_t" => (8, true),
            "int16_t" | "short" => (16, true),
            "int32_t" | "int" => (32, true),
            "int64_t" => (64, true),
            "uint8_t" => (8, false),
            "uint16_t" => (16, false),
            "uint32_t" => (32, false),
            "uint64_t" | "size_t" | "uintptr_t" => (64, false),
            _ if kind.ends_with('*') && self.value == 0 => (64, false),
            _ => return None,
        };
        Some(self.as_type(bits, signed))
    }
}

fn operand<'a>(text: &str, values: &dyn Fn(&str) -> Option<Value<'a>>) -> Option<Number> {
    if let Some(inner) = whole(text) {
        return operand(inner, values);
    }
    if let Some(rest) = text.strip_prefix('(') {
        let (kind, rest) = rest.split_once(')')?;
        return operand(rest, values)?.of_kind(kind);
    }
    if let Some(number) = literal(text) {
        return Some(number);
    }
    let (kind, value) = values(text)?;
    // (`0xffffffff /* -1 */`)
    let value = value.split(" /*").next()?;
    operand(value, &|_| None)?.of_kind(&kind)
}

/// A literal with the type C gives it.
fn literal(text: &str) -> Option<Number> {
    if let Some(rest) = text.strip_prefix('-') {
        let number = literal(rest).filter(|_| !rest.starts_with('-'))?;
        let value = -number.value;
        return Some(Number { value, ..number }.as_type(number.bits, number.signed));
    }
    let value = match text {
        "false" => 0,
        "true" => 1,
        _ => -1,
    };
    if value >= 0 {
        return Some(Number {
            value,
            bits: 8,
            signed: false,
        });
    }
    let (digits, unsigned) = match text.strip_suffix('u') {
        Some(digits) => (digits, true),
        None => (text, false),
    };
    if !digits.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let (value, hex) = match digits.strip_prefix("0x") {
        Some(digits) => (u64::from_str_radix(digits, 16).ok()?, true),
        // (`010` is eight.)
        None if digits.len() > 1 && digits.starts_with('0') => return None,
        None => (digits.parse().ok()?, false),
    };
    let fits = |bits: u32| value >> (bits - 1) == 0;
    let (bits, signed) = match () {
        () if fits(32) && !unsigned => (32, true),
        () if value >> 32 == 0 && (hex || unsigned) => (32, false),
        () if fits(64) && !unsigned => (64, true),
        () => (64, false),
    };
    Some(Number {
        value: i128::from(value),
        bits,
        signed,
    })
}

#[cfg(test)]
#[path = "outcomes_tests.rs"]
mod tests;
