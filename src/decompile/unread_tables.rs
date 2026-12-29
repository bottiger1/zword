//! Values nothing reads that name memory but do nothing a program could see
//! by it (the `--readable` view), for `super::unread_text`:
//!
//! - `T *v3 = &v1->list.head;` is an address ([`address_only`]): no memory is
//!   read for it.
//! - `uint64_t *v3 = v1->__vftable;` reads the pointer to the table of an
//!   object the text reads again where it calls through it,
//!   `v1->__vftable->Open(v1)` ([`unread_tables`]). The compiler read it once,
//!   ahead of the call. The first read may go only where leaving it out moves
//!   no fault: where every way to it has read or written the object `v1`
//!   points to since `v1` got its value, or where every way on comes to such a
//!   read before anything is done that is seen outside the function.
//!
//! Any other load without a reader stays: a `volatile` one is made for its
//! own sake, and nothing in the text tells it from the rest.

use super::guesses::{closing, code_ranges, ident_byte, identifier_places, in_code};
use super::text_flow::{Flow, Step};
use super::unread_text::{
    Line, address_taken, computes, divides, loads, mentions, sort_of, unread_value, uses_of,
};
use super::value_groups::Sort;

/// Reads of tables looked at in one function.
const MOST: usize = 256;

const TABLE: &str = "__vftable";

/// The name `text` starts with, and what follows it.
fn name(text: &str) -> Option<(&str, &str)> {
    let end = text
        .bytes()
        .position(|byte| !ident_byte(byte))
        .unwrap_or(text.len());
    let first = *text.as_bytes().first()?;
    (end > 0 && !first.is_ascii_digit()).then(|| text.split_at(end))
}

/// What follows the members `a.b.c` at the start of `text`.
fn members(text: &str) -> Option<&str> {
    let (_, mut rest) = name(text)?;
    while let Some(next) = rest.strip_prefix('.') {
        (_, rest) = name(next)?;
    }
    Some(rest)
}

/// `text` without the pointer casts in front, whatever their types.
pub(super) fn unpointed(mut text: &str) -> &str {
    loop {
        text = text.trim_start();
        let close = (text.starts_with('('))
            .then(|| closing(text, 0, &code_ranges(text)))
            .flatten();
        match close {
            Some(close) if text[..close].ends_with('*') => text = &text[close + 1..],
            _ => return text,
        }
    }
}

/// Whether `word` is a variable of the text's own or one of the parameters
/// `own`: naming it reads no memory.
fn held(word: &str, own: &[String]) -> bool {
    let numbered = word
        .strip_prefix('v')
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
    numbered || own.iter().any(|own| own == word)
}

/// The variable `text` starts with, `v1` or `((struct T *)v1)`, and what
/// follows.
fn object<'t>(text: &'t str, own: &[String]) -> Option<(&'t str, &'t str)> {
    let (word, rest) = if text.starts_with("((") {
        let close = closing(text, 0, &code_ranges(text))?;
        let (word, inner) = name(unpointed(&text[1..close]))?;
        inner.is_empty().then_some(())?;
        (word, &text[close + 1..])
    } else {
        name(text)?
    };
    held(word, own).then_some((word, rest))
}

/// Whether `value` is the address of a place its text reads no memory for:
/// `&v1->a.b`, `&v1[v2 & 3].a`. A member before a bracket may be a pointer,
/// which is read, so `&v1->a[2]` is none.
pub(super) fn address_only(value: &str, own: &[String]) -> bool {
    let Some(place) = unpointed(value.trim()).strip_prefix('&') else {
        return false;
    };
    let Some((_, rest)) = object(place, own) else {
        return false;
    };
    let rest = match rest.strip_prefix("->") {
        Some(path) => members(path),
        None if rest.starts_with('[') => rest
            .find(']')
            .filter(|&close| computes(&rest[1..close]) && !loads(&rest[1..close], own))
            .and_then(|close| match rest[close + 1..].strip_prefix('.') {
                Some(path) => members(path),
                None => Some(&rest[close + 1..]),
            }),
        None => None,
    };
    rest == Some("")
}

/// The variable `v1` of the value `v1->__vftable`.
fn table_of<'t>(value: &'t str, own: &[String]) -> Option<&'t str> {
    let (word, rest) = object(unpointed(value), own)?;
    (rest.trim_end().strip_prefix("->")? == TABLE).then_some(word)
}

/// Whether `line` makes a call other than the one whose bracket opens at `own`
/// and those `at` stands in the arguments of. What follows the first `&&` or
/// `||` of an `if` whose condition starts with the test `at` stands in runs
/// after it.
fn calls_beside(line: &str, at: usize, own: Option<usize>) -> bool {
    let ranges = code_ranges(line);
    let head = line.trim_start().strip_prefix("if (");
    let first = head.is_some_and(|rest| {
        let before = &rest[..at - (line.len() - rest.len())];
        before.bytes().all(|byte| byte == b'!')
    });
    let end = (first.then(|| {
        (at..line.len()).find(|&at| {
            in_code(&ranges, at) && (line[at..].starts_with("&&") || line[at..].starts_with("||"))
        })
    }))
    .flatten()
    .unwrap_or(line.len());
    line[..end].match_indices('(').any(|(open, _)| {
        in_code(&ranges, open)
            && Some(open) != own
            && line[..open]
                .bytes()
                .next_back()
                .is_some_and(|byte| ident_byte(byte) || matches!(byte, b')' | b'>' | b']'))
            && !closing(line, open, &ranges).is_some_and(|close| open < at && at < close)
    })
}

/// Whether running `line` always reads or writes the object `pointer` points
/// to: `v1->__vftable`, a number read as one, or a store to a member. A
/// member that is an array is named for its address, so any other place says
/// nothing. A line that starts with `}` runs its code only on some ways.
/// With `first`, only where no call the line makes may run before that.
fn accesses(line: &str, pointer: &str, first: bool) -> bool {
    let ranges = code_ranges(line);
    let text = line.trim_start();
    let start = line.len() - text.len();
    let head = name(text).map_or("", |(word, _)| word);
    if text.starts_with('}') || matches!(head, "for" | "case" | "goto" | "do" | "else") {
        return false;
    }
    // Only the condition of an `if` always runs.
    let end = match head {
        "if" | "while" | "switch" => match closing(line, start + head.len() + 1, &ranges) {
            Some(close) => close,
            None => return false,
        },
        _ => line.len(),
    };
    identifier_places(line, pointer, &ranges)
        .into_iter()
        .filter(|&at| at < end)
        .any(|at| {
            let mut from = at;
            let mut rest = &line[at + pointer.len()..];
            // `((struct T *)v1)->`
            if let Some(after) = rest.strip_prefix(')') {
                let open = (0..at).rev().find(|&open| {
                    line[open..].starts_with("((")
                        && closing(line, open, &ranges) == Some(at + pointer.len())
                });
                let Some(open) = open else {
                    return false;
                };
                if !unpointed(&line[open + 1..at]).is_empty() {
                    return false;
                }
                (from, rest) = (open, after);
            }
            let Some(path) = rest.strip_prefix("->") else {
                return false;
            };
            let before = &line[start..from];
            // A member of that name.
            if before.ends_with(['.', '>', ':', '~']) {
                return false;
            }
            let sometimes = before.char_indices().any(|(at, c)| {
                in_code(&ranges, start + at)
                    && (c == '?'
                        || before[at..].starts_with("&&")
                        || before[at..].starts_with("||"))
            });
            if sometimes || before.ends_with('&') || before.contains("sizeof") {
                return false;
            }
            if let Some((TABLE, called)) = name(path) {
                // `v1->__vftable->Open(`: the call reads the table first.
                let own = (called.strip_prefix("->").and_then(name))
                    .filter(|(_, rest)| rest.starts_with('('))
                    .map(|(_, rest)| line.len() - rest.len());
                return !first || !calls_beside(line, from, own);
            }
            let Some(after) = members(path) else {
                return false;
            };
            if first && calls_beside(line, from, None) {
                return false;
            }
            let number = [
                "uint32_t", "int32_t", "uint16_t", "int16_t", "uint8_t", "int8_t",
            ]
            .iter()
            .any(|ty| before.ends_with(&format!("({ty})")));
            // Neither is an array the operand of these, or a number's value.
            let operand = [" ^ ", " & ", " | ", " * ", " % "]
                .iter()
                .any(|operator| after.starts_with(operator))
                || (after == ";"
                    && [
                        "uint32_t v",
                        "int32_t v",
                        "uint16_t v",
                        "uint8_t v",
                        "float v",
                    ]
                    .iter()
                    .any(|declared| before.starts_with(declared))
                    && before.ends_with(" = "));
            ((number || operand) && !after.starts_with(['[', '(', '-']))
                || (before.is_empty() && after.starts_with(" = "))
        })
}

/// The names of the objects `body` declares, `struct Point v;`: the function's
/// own, on its frame.
fn objects(body: &[String]) -> Vec<String> {
    (body.iter())
        .filter_map(|line| {
            let (_, declared) = line.trim().strip_prefix("struct ")?.split_once(' ')?;
            let word = declared.strip_suffix(';')?;
            (name(word)?.1.is_empty()).then(|| word.to_owned())
        })
        .collect()
}

/// Whether `place` is one of the function's own frame, or of the home space its
/// caller gives it: `frame.a.b[2]`, `home_8[0]`, `*(uint32_t*)&frame.a`, or of
/// one of its `objects`.
fn framed(place: &str, objects: &[String]) -> bool {
    let place = (place.strip_prefix('*').map(unpointed))
        .map_or(place, |at| at.strip_prefix('&').unwrap_or_default());
    let Some((word, mut rest)) = name(place) else {
        return false;
    };
    let hex =
        |digits: &str| !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    let own = matches!(word, "frame" | "home")
        || word.strip_prefix("home_").is_some_and(hex)
        || word.strip_prefix("local_").is_some_and(hex)
        || objects.iter().any(|object| object == word);
    while !rest.is_empty() {
        let next = if let Some(member) = rest.strip_prefix('.') {
            name(member).map(|(_, rest)| rest)
        } else {
            rest.strip_prefix('[').and_then(|index| {
                let (number, rest) = index.split_once(']')?;
                (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
                    .then_some(rest)
            })
        };
        let Some(next) = next else {
            return false;
        };
        rest = next;
    }
    own
}

/// Whether `line` does nothing that is seen outside the function and faults
/// in no other way than a read of memory does.
fn silent(line: &str, own: &[String], objects: &[String]) -> bool {
    let text = super::guesses::without_notes(line);
    let text = text.trim();
    let quiet = |value: &str| computes(value) && !divides(value);
    if matches!(text, "" | "}" | "} else {" | ";") || text.starts_with("//") {
        return true;
    }
    let test = (text
        .strip_prefix("} else if (")
        .or(text.strip_prefix("if (")))
    .and_then(|rest| rest.strip_suffix(") {"));
    if let Some(test) = test {
        return quiet(test);
    }
    let Some(statement) = text.strip_suffix(';') else {
        return false;
    };
    // `uint64_t v1, *v2;`
    if !statement.contains('=') {
        return !super::tail_copies::declared(text).is_empty()
            && statement
                .bytes()
                .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*' | b','));
    }
    let mut parts: Vec<&str> = statement.split(" = ").collect();
    let value = parts.pop().unwrap_or_default();
    let variable = |place: &str| {
        !place.starts_with('*')
            && place
                .bytes()
                .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*'))
            && place
                .rsplit([' ', '*'])
                .next()
                .is_some_and(|word| held(word, own))
    };
    !parts.is_empty()
        && quiet(unpointed(value))
        && parts
            .iter()
            .all(|place| variable(place) || framed(place, objects))
}

/// Whether every way to line `at` of `body` accesses the object `pointer`
/// points to, after the last value `pointer` got.
fn accessed_before(body: &[String], flow: &Flow, pointer: &str, at: usize) -> bool {
    let sets: Vec<usize> = (0..body.len())
        .filter(|&line| mentions(&body[line], pointer))
        .filter(|&line| !matches!(sort_of(&body[line], pointer), Some(Sort::Reads)))
        .collect();
    let mut reached = false;
    let mut step = |line: usize| {
        if line == at {
            reached = true;
            Step::End
        } else if accesses(&body[line], pointer, false) {
            Step::Stop
        } else {
            Step::On
        }
    };
    if matches!(step(0), Step::On) {
        flow.walk(0, &mut step);
    }
    for set in sets {
        flow.walk(set, &mut step);
    }
    !reached
}

/// Whether every way on from line `at` of `body` accesses the object `pointer`
/// points to before it does anything else that is seen. The last line of
/// `body` is a `return`.
fn accessed_after(body: &[String], flow: &Flow, pointer: &str, at: usize, own: &[String]) -> bool {
    let objects = objects(body);
    let mut always = true;
    flow.walk(at, |line| {
        if accesses(&body[line], pointer, true) {
            return Step::Stop;
        }
        let set = mentions(&body[line], pointer)
            && !matches!(sort_of(&body[line], pointer), Some(Sort::Reads));
        always = !set && silent(&body[line], own, &objects);
        if always { Step::On } else { Step::End }
    });
    always
}

/// The lines `v3 = v1->__vftable;` of `body` whose value nothing reads and
/// that may go; `own` are the names of the function's parameters.
pub(super) fn unread_tables(body: &[String], own: &[String]) -> Vec<usize> {
    let found: Vec<(usize, String, String)> = body
        .iter()
        .enumerate()
        .filter_map(|(at, line)| {
            let (place, value) = line.trim().strip_suffix(';')?.split_once(" = ")?;
            let pointer = table_of(value, own)?;
            let given = place.rsplit([' ', '*']).next()?;
            (held(given, &[])
                && given != pointer
                && place
                    .bytes()
                    .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*'))
                && !place.starts_with('*'))
            .then(|| (at, given.to_owned(), pointer.to_owned()))
        })
        .take(MOST)
        .collect();
    if found.is_empty() {
        return Vec::new();
    }
    // The end of the body is a line of its own, which a run may come to.
    let mut lines = body.to_vec();
    lines.push("return;".to_owned());
    let Some(flow) = Flow::of(&lines) else {
        return Vec::new();
    };
    let mut gone = Vec::new();
    for (at, given, pointer) in found {
        let uses: std::collections::HashMap<usize, Line> = uses_of(&lines, &given);
        if !address_taken(&lines, &given)
            && !address_taken(&lines, &pointer)
            && unread_value(&flow, &uses, at)
            && (accessed_before(&lines, &flow, &pointer, at)
                || accessed_after(&lines, &flow, &pointer, at, own))
        {
            // Two reads must not go for the sake of each other.
            lines[at] = ";".to_owned();
            gone.push(at);
        }
    }
    gone
}

#[cfg(test)]
#[path = "unread_tables_tests.rs"]
mod tests;
