//! Variables that only a comment of the readable view reads.
//!
//! `v2->__vftable->think(v2 /* rdx=v5? */)` says that the call may pass what
//! `rdx` holds, `v5`. Where nothing but such doubts reads `v5`, its line goes
//! and the doubt says what the value was, or keeps the register alone:
//!
//! - the table a virtual call goes through (`uint64_t *v5 = v2->__vftable;`),
//!   where the next statement loads it first: the program loads it once;
//! - a value computed without reading memory, calling or dividing.
//!
//! Any other value, a load above all, keeps its line.

use std::ops::Range;

use super::guesses::{closing, code_ranges, ident_byte, identifier_places};
use super::truth::{header, masked, opening};

const TABLE: &str = "__vftable";

/// Leaves the variables out of the text `lines`.
pub(super) fn apply(lines: &mut Vec<String>) {
    let Some(header) = header(lines) else {
        return;
    };
    let mut at = header + 1;
    while at < lines.len() {
        if !drop_set_once(lines, header, at) {
            at += 1;
        }
    }
    // One such value may be another's.
    while (header + 1..lines.len()).any(|at| drop_set_often(lines, header, at)) {}
}

/// `v` and a number.
fn numbered(name: &str) -> bool {
    name.strip_prefix('v')
        .is_some_and(|number| !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// A line `T *name = value;` with nothing behind it: the name and the value.
fn declares(line: &str) -> Option<(&str, &str)> {
    let code = masked(line);
    let code = std::str::from_utf8(&code).ok()?;
    let end = line.strip_suffix(';')?.len();
    let at = code.find(" = ")?;
    let start = code[..at].rfind([' ', '*'])? + 1;
    let ty = code[..start].trim();
    let plain = line.starts_with(' ')
        && !ty.is_empty()
        && ty.bytes().next().is_some_and(ident_byte)
        && !matches!(ty, "return" | "else" | "goto" | "case")
        && !ty.contains(['(', '=', '[', '{'])
        && !code[at..end].contains(';')
        && numbered(&line[start..at]);
    plain.then(|| (&line[start..at], &line[at + 3..end]))
}

/// The places of `name` in comments, or None where one says more than that a
/// call may pass it: ` /* rdx=v5, r8=v2? */`. The range is that of `=v5`.
fn doubts(lines: &[String], name: &str) -> Option<Vec<(usize, Range<usize>)>> {
    let mut out = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if !line.contains(name) {
            continue;
        }
        let whole = 0..line.len();
        let code = code_ranges(line);
        for at in identifier_places(line, name, &[whole]) {
            if code.iter().any(|range| range.contains(&at)) {
                continue;
            }
            let end = at + name.len();
            let open = line[..at].rfind("/*")?;
            let close = end + line[end..].find("*/")?;
            // The comment, and no string that looks like one.
            let whole_comment = (code.iter())
                .all(|range| range.end <= open || range.start >= close)
                && code.iter().any(|range| range.end == open);
            let list = line[open + 2..close]
                .strip_prefix(' ')?
                .strip_suffix("? ")?;
            let registers = list.split(", ").all(|item| {
                let register = item.split_once('=').map_or(item, |(register, _)| register);
                (2..=4).contains(&register.len())
                    && register.starts_with(['r', 'x'])
                    && register.bytes().all(|b| b.is_ascii_alphanumeric())
            });
            let equals = at
                .checked_sub(1)
                .filter(|&at| line.as_bytes()[at] == b'=')?;
            let alone = line[end..].starts_with(", ") || line[end..].starts_with("? */");
            if !whole_comment || !registers || !alone {
                return None;
            }
            out.push((index, equals..end));
        }
    }
    Some(out)
}

/// The lines and places of `name` in the code of `lines`.
fn named(lines: &[String], name: &str) -> Vec<(usize, usize)> {
    (lines.iter().enumerate())
        .filter(|(_, line)| line.contains(name))
        .flat_map(|(index, line)| {
            identifier_places(line, name, &code_ranges(line))
                .into_iter()
                .map(move |at| (index, at))
        })
        .collect()
}

/// Takes the line `at` out where it declares a variable that only doubts
/// read, and nothing is lost with it.
fn drop_set_once(lines: &mut Vec<String>, header: usize, at: usize) -> bool {
    let Some((name, value)) = declares(&lines[at]) else {
        return false;
    };
    if named(lines, name).len() != 1 {
        return false;
    }
    let Some(places) = doubts(lines, name) else {
        return false;
    };
    let table = loaded_next(lines, at, value);
    let address = address(value);
    // Never read, or read by a doubt only: it says the same there.
    let same = places.is_empty() || unchanged(lines, header, value);
    let known = (computed(value) || address.is_some()) && !of_program(lines, value);
    if !table && !(known && same) {
        return false;
    }
    let value = address.unwrap_or(value).to_owned();
    for (index, range) in places.into_iter().rev() {
        // Behind the call the object may have another table.
        let text = match !table || index == at + 1 {
            true => format!("={value}"),
            false => String::new(),
        };
        lines[index].replace_range(range, &text);
    }
    lines.remove(at);
    true
}

/// Whether `value` is the table of an object, and the statement after the line
/// `at` loads it before it does anything else.
fn loaded_next(lines: &[String], at: usize, value: &str) -> bool {
    let line = &lines[at];
    let Some(next) = lines.get(at + 1) else {
        return false;
    };
    let indent = line.len() - line.trim_start().len();
    let object = value
        .strip_suffix(TABLE)
        .and_then(|value| value.strip_suffix("->").or_else(|| value.strip_suffix('.')));
    let Some(object) = object else {
        return false;
    };
    if calls(object)
        || !object.bytes().all(|byte| {
            ident_byte(byte)
                || matches!(
                    byte,
                    b'-' | b'>' | b'.' | b'(' | b')' | b' ' | b'*' | b':' | b'[' | b']'
                )
        })
        || next.len() - next.trim_start().len() != indent
        || next.trim_start().starts_with(['}', '/'])
        || next.trim_start().starts_with("else")
        || next.trim_start().starts_with("case ")
        || next.trim_start().starts_with("do ")
    {
        return false;
    }
    let code = masked(next);
    let Ok(code) = std::str::from_utf8(&code) else {
        return false;
    };
    let Some(place) = code.find(&format!("{value}->")) else {
        return false;
    };
    let before = &code[..place];
    // Nothing of a longer path, and no operator that takes part of it.
    let whole = before.ends_with([' ', '(', ')', '!']);
    // What runs before it: a call that is over, one arm of a condition, or a
    // value given within the statement.
    let first = !done_call(before)
        && !["&&", "||", "?", "{", ",", ";"]
            .iter()
            .any(|text| before.contains(text))
        && before.find(" = ").is_none_or(|assign| {
            !before[..assign].contains('(') && !before[assign + 3..].contains(" = ")
        })
        && !before.contains("++")
        && !before.contains("--");
    // `if (v1) v2->__vftable->think(v2);`
    let ranges = code_ranges(before);
    let headed = ["if (", "while (", "switch ("].iter().any(|head| {
        before.trim_start().starts_with(head)
            && closing(
                before,
                before.len() - before.trim_start().len() + head.len() - 1,
                &ranges,
            )
            .is_some()
    });
    whole && first && !headed
}

/// Whether `code` holds a call whose list has ended.
fn done_call(code: &str) -> bool {
    code.bytes().enumerate().any(|(close, byte)| {
        byte == b')'
            && opening(code.as_bytes(), close)
                .and_then(|open| open.checked_sub(1))
                .is_some_and(|last| {
                    let byte = code.as_bytes()[last];
                    (ident_byte(byte) || matches!(byte, b')' | b']' | b'>'))
                        && !code[close + 1..].starts_with(|c: char| {
                            c.is_ascii_alphanumeric() || matches!(c, '_' | '(')
                        })
                })
    })
}

/// Whether `code` calls anything: brackets behind a name or an expression.
fn calls(code: &str) -> bool {
    code.bytes().enumerate().any(|(open, byte)| {
        byte == b'('
            && code[..open]
                .bytes()
                .next_back()
                .is_some_and(|last| ident_byte(last) || matches!(last, b']' | b'>' | b')'))
    })
}

/// `&v3->timer.on /* 0x58 bytes */`: the address of a member of what a
/// variable points to. Nothing but the variable is read for it. The text
/// without the note.
fn address(value: &str) -> Option<&str> {
    let value = value
        .strip_suffix(" bytes */")
        .and_then(|value| value.rsplit_once(" /* 0x"))
        .filter(|(_, size)| size.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .map_or(value, |(value, _)| value);
    let (object, member) = value.strip_prefix('&')?.split_once("->")?;
    let names = member.split('.').all(|name| {
        name.bytes().all(ident_byte) && !name.is_empty() && !name.as_bytes()[0].is_ascii_digit()
    });
    (names && (numbered(object) || object == "this")).then_some(value)
}

/// Whether `value` is computed from numbered variables and constants alone,
/// without memory, a call or a division.
fn computed(value: &str) -> bool {
    let bytes = value.as_bytes();
    let known = |byte: u8| {
        ident_byte(byte)
            || matches!(
                byte,
                b' ' | b'(' | b')' | b'+' | b'-' | b'*' | b'&' | b'|' | b'^' | b'~' | b'<' | b'>'
            )
    };
    if !bytes.iter().all(|&byte| known(byte)) || value.contains("->") {
        return false;
    }
    let words: Vec<Range<usize>> = words(value);
    let casts = |word: &Range<usize>| {
        matches!(
            &value[word.clone()],
            "uint8_t"
                | "uint16_t"
                | "uint32_t"
                | "uint64_t"
                | "int8_t"
                | "int16_t"
                | "int32_t"
                | "int64_t"
        ) && value[..word.start].ends_with('(')
            && value[word.end..].starts_with(')')
    };
    let plain = words.iter().all(|word| {
        let text = &value[word.clone()];
        !value[word.end..].starts_with('(')
            && (casts(word) || numbered(text) || text.as_bytes()[0].is_ascii_digit())
    });
    // `*v1` and `(uint64_t)*v1` read memory, `&v1` names it.
    let unary = value.bytes().enumerate().any(|(at, byte)| {
        matches!(byte, b'*' | b'&')
            && !(value[..at].ends_with(' ') && value[at + 1..].starts_with(' '))
    });
    // `v1 * v2` of a pointer is no C.
    plain && !unary && !words.is_empty()
}

fn words(text: &str) -> Vec<Range<usize>> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let start = at;
        while at < bytes.len() && ident_byte(bytes[at]) {
            at += 1;
        }
        if at > start {
            out.push(start..at);
        } else {
            at += 1;
        }
    }
    out
}

/// Whether `value` names something of the program itself, which may be called
/// `v7` like a variable of the text: reading that is a load.
fn of_program(lines: &[String], value: &str) -> bool {
    words(value).into_iter().any(|word| {
        numbered(&value[word.clone()]) && super::unread_text::of_program(lines, &value[word])
    })
}

/// Whether the variables of `value` have one value in the text: given where
/// they are declared.
fn unchanged(lines: &[String], header: usize, value: &str) -> bool {
    words(value).into_iter().all(|word| {
        let name = &value[word];
        !numbered(name)
            || named(&lines[header + 1..], name)
                .into_iter()
                .filter(|&(index, at)| !read(&lines[header + 1 + index], at, name.len()))
                .map(|(index, _)| declares(&lines[header + 1 + index]).map(|(name, _)| name))
                .eq([Some(name)])
    })
}

/// Whether the variable at `at` is read there and nothing else is done with it.
fn read(line: &str, at: usize, length: usize) -> bool {
    let code = masked(line);
    let after = std::str::from_utf8(&code[at + length..]).unwrap_or(" = ");
    let before = std::str::from_utf8(&code[..at]).unwrap_or("&");
    let operator = after
        .strip_prefix(' ')
        .and_then(|after| after.split(' ').next())
        .unwrap_or("");
    let given = operator.ends_with('=') && !matches!(operator, "==" | "!=" | "<=" | ">=");
    let declared = after.starts_with([';', ',']) && declared_alone(line).is_some();
    !(given
        || declared
        || after.starts_with("++")
        || after.starts_with("--")
        || before.ends_with("++")
        || before.ends_with("--")
        || before.ends_with('&') && !before.ends_with("&&") && !after.starts_with("->"))
}

/// The names a line without a value declares, by their places:
/// `uint64_t v5, *v7;`, with where the `*` of each starts.
fn declared_alone(line: &str) -> Option<Vec<(usize, Range<usize>)>> {
    let end = line.strip_suffix(';')?.len();
    let text = line.trim_start();
    let ty = [
        "uint8_t ",
        "uint16_t ",
        "uint32_t ",
        "uint64_t ",
        "int8_t ",
        "int16_t ",
        "int32_t ",
        "int64_t ",
    ]
    .iter()
    .find(|ty| text.starts_with(*ty))?;
    let mut at = line.len() - text.len() + ty.len();
    let mut out = Vec::new();
    for item in line[at..end].split(", ") {
        let name = item.trim_start_matches('*');
        if name.is_empty() || !name.bytes().all(ident_byte) {
            return None;
        }
        out.push((at, at + item.len() - name.len()..at + item.len()));
        at += item.len() + 2;
    }
    Some(out)
}

/// Takes the variable the line `at` declares without a value out where only
/// doubts read it and each value it is given, on a line of its own, is
/// computed.
fn drop_set_often(lines: &mut Vec<String>, header: usize, at: usize) -> bool {
    let Some(names) = declared_alone(&lines[at]) else {
        return false;
    };
    for (item, (first, place)) in names.iter().enumerate() {
        let name = lines[at][place.clone()].to_owned();
        if !numbered(&name) {
            continue;
        }
        let mut given = Vec::new();
        let only = named(&lines[header + 1..], &name)
            .into_iter()
            .all(|(index, start)| {
                let index = header + 1 + index;
                if (index, start) == (at, place.start) {
                    return true;
                }
                given.push(index);
                let line = &lines[index];
                let value = line[..start]
                    .trim()
                    .is_empty()
                    .then(|| line[start..].strip_prefix(name.as_str()))
                    .flatten()
                    .and_then(|line| line.strip_prefix(" = ")?.strip_suffix(';'));
                // What belongs to the line before stays with it.
                let before = lines[index - 1].trim_end();
                value.is_some_and(|value| computed(value) && !of_program(lines, value))
                    && !before.ends_with([')', ':'])
                    && !before.ends_with("else")
                    && !before.ends_with("do")
            });
        // A block keeps a line of its own.
        let empties = given.iter().any(|index| {
            let kept = |index: &usize| !given.contains(index);
            let before = (0..*index).rev().find(kept).map(|at| lines[at].trim_end());
            let after = (index + 1..lines.len())
                .find(kept)
                .map(|at| lines[at].trim_start());
            before.is_some_and(|line| line.ends_with('{'))
                && after.is_none_or(|line| line.starts_with('}'))
        });
        if !only
            || empties
            || named(lines, &name)
                .iter()
                .any(|&(index, _)| index <= header)
        {
            continue;
        }
        let Some(places) = doubts(lines, &name) else {
            continue;
        };
        for (index, range) in places.into_iter().rev() {
            lines[index].replace_range(range, "");
        }
        let line = &mut lines[at];
        if names.len() == 1 {
            given.push(at);
        } else if item + 1 < names.len() {
            line.replace_range(*first..names[item + 1].0, "");
        } else {
            line.replace_range(names[item - 1].1.end..place.end, "");
        }
        given.sort_unstable();
        given.dedup();
        for index in given.into_iter().rev() {
            lines.remove(index);
        }
        return true;
    }
    false
}
