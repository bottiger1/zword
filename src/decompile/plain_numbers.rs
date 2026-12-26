//! Numbers as the source has them (the `--readable` view,
//! [`super::guesses`]).
//!
//! * [`drop_addresses`]: a `float`, `double` or `long double` read from
//!   read-only data prints as its value and, in a comment, the address it was
//!   read from: `v1 * 0.5f /* 0x180002020 */`. This view leaves the comment
//!   out; the default view keeps it.

use super::guesses::{code_ranges, ident_byte};

/// Leave out the comment with the address behind each floating-point literal.
/// Any other comment stays, and so does one behind another expression.
pub(super) fn drop_addresses(line: &mut String) {
    if !line.contains(" /* 0x") || line.trim_start().starts_with("//") {
        return;
    }
    let ranges = code_ranges(line);
    // Each stretch of code ends where a comment or a literal starts.
    for range in ranges.iter().rev() {
        let Some(code) = line[range.clone()].strip_suffix(' ') else {
            continue;
        };
        let Some(length) = address_comment(&line[range.end..]) else {
            continue;
        };
        if ends_in_number(code) {
            line.replace_range(range.end - 1..range.end + length, "");
        }
    }
}

/// The length of the comment `/* 0x<digits> */` that `text` starts with.
fn address_comment(text: &str) -> Option<usize> {
    let rest = text.strip_prefix("/* 0x")?;
    let digits = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
    (digits > 0 && rest[digits..].starts_with(" */"))
        .then_some("/* 0x".len() + digits + " */".len())
}

/// Whether the last token of `code` is a floating-point literal: `0.5f`,
/// `1e-05`, `1.0L`, `0x1p-149f`.
fn ends_in_number(code: &str) -> bool {
    let bytes = code.as_bytes();
    let mut from = code.len();
    while from > 0 {
        let byte = bytes[from - 1];
        let sign = matches!(byte, b'-' | b'+')
            && from >= 2
            && from < code.len()
            && matches!(bytes[from - 2], b'e' | b'E' | b'p' | b'P')
            && bytes[from].is_ascii_digit();
        if !(ident_byte(byte) || byte == b'.' || sign) {
            break;
        }
        from -= 1;
    }
    is_float(&code[from..])
}

/// Whether `token` is one floating-point literal without a sign.
pub(super) fn is_float(token: &str) -> bool {
    let number = token.strip_suffix(['f', 'L']).unwrap_or(token);
    if let Some(hexadecimal) = token.strip_prefix("0x") {
        let Some((mantissa, power)) = hexadecimal.split_once('p') else {
            return false;
        };
        let power = power.strip_suffix(['f', 'L']).unwrap_or(power);
        return !mantissa.is_empty()
            && mantissa.bytes().all(|byte| byte.is_ascii_hexdigit())
            && digits(power.strip_prefix('-').unwrap_or(power));
    }
    let (mantissa, power) = match number.split_once('e') {
        Some((mantissa, power)) => (mantissa, Some(power)),
        None => (number, None),
    };
    let whole = match mantissa.split_once('.') {
        Some((whole, part)) => digits(part) && digits(whole),
        None => power.is_some() && digits(mantissa),
    };
    whole && power.is_none_or(|power| digits(power.strip_prefix(['-', '+']).unwrap_or(power)))
}

fn digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
#[path = "plain_numbers_tests.rs"]
mod tests;
