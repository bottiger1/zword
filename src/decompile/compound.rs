//! `x = x + k;` as `x += k;`, and `x = x + 1;` as `x++;`, in the readable view.
//!
//! C computes the same for both: the assignment converts what `x + k` gives to
//! the type of `x` either way. What differs is how often the place `x` is
//! worked out, so it must have no effect of its own; and what a call in `k`
//! may do to `x` first. Other passes read the long form, so this one is the
//! last over a text.

use std::ops::Range;

use super::guesses::{closing, code_ranges, ident_byte, identifier_places};
use super::truth::{header, masked};

/// Writes the assignments of the text `lines` that change a value by one
/// operation in the short form.
pub(super) fn apply(lines: &mut [String]) {
    let Some(header) = header(lines) else {
        return;
    };
    for index in header + 1..lines.len() {
        if !lines[index].contains(" = ") || lines[index].trim_start().starts_with("//") {
            continue;
        }
        let code = masked(&lines[index]);
        let changes: Vec<(Range<usize>, String)> = statements(&lines[index], &code)
            .into_iter()
            .filter_map(|statement| short(lines, index, &code, statement))
            .collect();
        for (range, text) in changes.into_iter().rev() {
            lines[index].replace_range(range, &text);
        }
    }
}

/// The statements of `line` that end in it, and the steps of its loops, in
/// order: without the `;` and without what decides whether they run.
fn statements(line: &str, code: &[u8]) -> Vec<Range<usize>> {
    let ranges = code_ranges(line);
    let mut out = Vec::new();
    let mut from = 0;
    let mut depth = 0usize;
    for at in 0..code.len() {
        match code[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth = depth.saturating_sub(1);
                // `for (...; ...; step)`.
                if depth == 0
                    && let Some(open) = super::truth::opening(code, at)
                    && code[..open].ends_with(b"for ")
                    && !(open > 4 && ident_byte(code[open - 5]))
                    && let Some(last) = (open..at).rev().find(|&at| code[at] == b';')
                    && code.get(last + 1) == Some(&b' ')
                {
                    out.push(last + 2..at);
                }
            }
            b';' if depth == 0 => {
                if let Some(start) = start(line, code, &ranges, from) {
                    out.push(start..at);
                }
                from = at + 1;
            }
            _ => {}
        }
    }
    out
}

/// Where the statement starts that the text at `from` leads to: behind
/// `} else if (...)`, `case 3:` and labels.
fn start(line: &str, code: &[u8], ranges: &[Range<usize>], mut from: usize) -> Option<usize> {
    loop {
        from += code[from..]
            .iter()
            .take_while(|&&byte| byte == b' ')
            .count();
        let rest = std::str::from_utf8(&code[from..]).ok()?;
        if let Some(word) = ["} ", "{ ", "else ", "do "]
            .into_iter()
            .find(|word| rest.starts_with(word))
        {
            from += word.len();
        } else if let Some(word) = ["if (", "while (", "for ("]
            .into_iter()
            .find(|word| rest.starts_with(word))
        {
            let close = closing(line, from + word.len() - 1, ranges)?;
            if code.get(close + 1) != Some(&b' ') {
                return None;
            }
            from = close + 2;
        } else if rest.starts_with("case ") || rest.starts_with("default:") {
            from += rest.find(": ")? + 2;
        } else {
            return Some(from);
        }
    }
}

/// The short form of the statement `at` of the line `index`, whose code is
/// `code`.
fn short(
    lines: &[String],
    index: usize,
    code: &[u8],
    at: Range<usize>,
) -> Option<(Range<usize>, String)> {
    let line = &lines[index];
    let text = std::str::from_utf8(&code[at.clone()]).ok()?;
    let place = &line[at.start..at.start + text.find(" = ")?];
    let value = at.start + place.len() + 3;
    // The place as the code has it: no note, no literal.
    if place != &text[..place.len()] || !still(place) || of_volatile(lines, place) {
        return None;
    }
    let rest = line[value..at.end].strip_prefix(place)?;
    let (operator, operand) = rest.strip_prefix(' ')?.split_once(' ')?;
    let strength = strength(operator)?;
    if !matches!(operator, "+" | "-" | "*" | "&" | "|" | "^" | "<<" | ">>") {
        return None;
    }
    let from = at.end - operand.len();
    let operand_code = std::str::from_utf8(&code[from..at.end]).ok()?;
    if operand_code.starts_with(' ') || !binds(operand_code, strength) {
        return None;
    }
    if calls(operand_code) && !own(lines, place) {
        return None;
    }
    let step = match (operand, operator) {
        ("1", "+") => Some("++"),
        ("1", "-") => Some("--"),
        // `x + 1u` wraps where `x` is an `int`.
        ("1u", "+") if unsigned(lines, place) => Some("++"),
        ("1u", "-") if unsigned(lines, place) => Some("--"),
        _ => None,
    };
    let text = match step {
        // `*v1++` moves the pointer.
        Some(step) if !place.starts_with(['*', '(']) || place.starts_with("((") => {
            format!("{place}{step}")
        }
        _ => format!("{place} {operator}= {operand}"),
    };
    Some((at, text))
}

/// Whether the text of a place does nothing but say where it is: names,
/// members, elements and casts of pointers.
fn still(place: &str) -> bool {
    let mut depth = 0usize;
    for byte in place.bytes() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth == 0 => return false,
            b')' | b']' => depth -= 1,
            b' ' if depth == 0 => return false,
            b'=' | b'"' | b'\'' | b';' | b'?' | b'!' => return false,
            _ => {}
        }
    }
    depth == 0
        && !place.is_empty()
        && !place.contains("++")
        && !place.contains("--")
        && !calls(place)
}

/// Whether `code` calls anything: a list behind a name, an element or an
/// expression in brackets. A cast is none.
fn calls(code: &str) -> bool {
    let bytes = code.as_bytes();
    (1..bytes.len()).any(|open| {
        bytes[open] == b'('
            && match bytes[open - 1] {
                b')' => super::truth::opening(bytes, open - 1).is_none_or(|start| {
                    let inner = &code[start + 1..open - 1];
                    // `(uint8_t)(x)`, `(uint64_t *)(x)`.
                    let cast = inner
                        .bytes()
                        .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*'))
                        && (inner.ends_with('*')
                            || inner.ends_with("_t")
                            || matches!(
                                inner,
                                "int"
                                    | "char"
                                    | "bool"
                                    | "float"
                                    | "double"
                                    | "short"
                                    | "long"
                                    | "unsigned int"
                                    | "unsigned char"
                                    | "unsigned short"
                                    | "signed char"
                                    | "long long"
                                    | "unsigned long long"
                            ));
                    !cast || start > 0 && (ident_byte(bytes[start - 1]) || bytes[start - 1] == b')')
                }),
                last => ident_byte(last) || matches!(last, b']' | b'>'),
            }
    })
}

/// How strongly a binary operator of C binds.
fn strength(operator: &str) -> Option<u8> {
    Some(match operator {
        "*" | "/" | "%" => 9,
        "+" | "-" => 8,
        "<<" | ">>" => 7,
        "<" | ">" | "<=" | ">=" => 6,
        "==" | "!=" => 5,
        "&" => 4,
        "^" => 3,
        "|" => 2,
        "&&" | "||" => 1,
        _ => return None,
    })
}

/// Whether every operator `code` has outside brackets binds more strongly
/// than one of `strength`: `x - a - b` is not `x -= a - b`.
fn binds(code: &str, least: u8) -> bool {
    let mut depth = 0usize;
    let bytes = code.as_bytes();
    let mut words = Vec::new();
    let mut from = 0;
    for at in 0..=bytes.len() {
        match bytes.get(at) {
            Some(b'(' | b'[') => depth += 1,
            Some(b')' | b']') => {
                if depth == 0 {
                    return false;
                }
                depth -= 1;
            }
            Some(b' ') if depth > 0 => {}
            None | Some(b' ') => {
                words.push(&code[from..at]);
                from = at + 1;
            }
            Some(b',' | b';' | b'?') if depth == 0 => return false,
            _ => {}
        }
    }
    depth == 0
        && !code.is_empty()
        && words.iter().enumerate().all(|(place, word)| {
            // Operand, operator, operand; a note is blank.
            match strength(word) {
                Some(strong) => place > 0 && strong > least,
                None => {
                    word.is_empty()
                        || word.bytes().any(|byte| ident_byte(byte) || byte == b'"')
                            && !matches!(*word, "=" | ":")
                }
            }
        })
}

/// Whether `place` is a variable of the function that nothing else can
/// change: it has no address in the text and is no object of the program.
fn own(lines: &[String], place: &str) -> bool {
    place.bytes().all(ident_byte)
        && place
            .strip_prefix('v')
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
        && !super::unread_text::of_program(lines, place)
        && !lines.iter().any(|line| {
            identifier_places(line, place, &code_ranges(line))
                .into_iter()
                .any(|at| line[..at].ends_with('&') && !line[..at].ends_with("&&"))
        })
}

/// Whether the text declares a name of `place` `volatile`.
fn of_volatile(lines: &[String], place: &str) -> bool {
    place.contains("volatile")
        || lines
            .iter()
            .filter(|line| line.contains("volatile"))
            .any(|line| {
                place
                    .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .filter(|name| !name.is_empty())
                    .any(|name| !identifier_places(line, name, &code_ranges(line)).is_empty())
            })
}

/// Whether the text declares the variable `place` with an unsigned type.
fn unsigned(lines: &[String], place: &str) -> bool {
    let mut types = lines.iter().filter_map(|line| {
        let line = line.strip_prefix("    ")?.trim_start();
        let line = line.strip_prefix("for (").unwrap_or(line);
        let (ty, names) = line.split_once(' ')?;
        let end = names.find([';', '=']).unwrap_or(0);
        let declares = !matches!(ty, "return" | "goto" | "case" | "else" | "extern")
            && ty.bytes().all(ident_byte)
            && names[..end].split(',').any(|name| name.trim() == place);
        declares.then_some(ty)
    });
    let first = types.next();
    first.is_some_and(|ty| matches!(ty, "uint8_t" | "uint16_t" | "uint32_t" | "uint64_t"))
        && types.all(|ty| Some(ty) == first)
}
