//! Two spellings of numbers in the readable view that say what the code says
//! with fewer signs.
//!
//! * [`complements`]: `v1 ^ 0xffffffff` of a `uint32_t v1` is `~v1`, and so
//!   for `uint64_t` and 64 ones. An `int32_t` keeps the long form: `~` gives
//!   an `int` there, which `>>`, `/` and `<` take otherwise.
//! * [`apply`]: a `uint16_t` variable every reader of which takes as signed,
//!   `(int16_t)v2`, is an `int16_t` one, and a `uint16_t *` whose elements are
//!   read so, `(int16_t)v2[3]`, points to `int16_t`. What is stored is the
//!   same 16 bits.

use super::guesses::{code_ranges, declaration, in_code};
use super::tail_copies::{declared, numbered};
use super::unread_text::places;

const CAST: &str = "(int16_t)";

/// The body of the function `lines`.
fn body(lines: &[String]) -> Option<(usize, usize)> {
    let at = declaration(lines)?;
    let end = lines[at + 1..].iter().position(|line| line == "}")?;
    Some((at + 1, at + 1 + end))
}

/// The one line of `lines` that declares `name`, and the text in front of
/// the name there; for `T v1, v2;` that is `T `.
fn declared_as<'t>(lines: &'t [String], name: &str) -> Option<(usize, &'t str)> {
    let mut found = (lines.iter().enumerate()).filter(|(_, line)| {
        !places(line, name).is_empty() && declared(line).contains(&name.into())
    });
    let (at, line) = found.next()?;
    if found.next().is_some() {
        return None;
    }
    let first = places(line, declared(line).first()?).first().copied()?;
    Some((at, line[..first].trim_start()))
}

/// Whether a `(` behind `before` only groups what is in it, as a `(`, an
/// operator, `return` or a conversion to a number before it says. After
/// anything else, `f`, `(*g_5000)`, `(**(uint64_t*)(v2 + 8))`, `v3[1]`, `if`,
/// it may be the list of a call or belong to the statement.
fn groups(before: &str) -> bool {
    const NUMBERS: [&str; 11] = [
        "(uint8_t)",
        "(uint16_t)",
        "(uint32_t)",
        "(uint64_t)",
        "(int8_t)",
        "(int16_t)",
        "(int32_t)",
        "(int64_t)",
        "(bool)",
        "(float)",
        "(double)",
    ];
    let mut before = before;
    while let Some(shorter) = NUMBERS.iter().find_map(|cast| before.strip_suffix(cast)) {
        // `sizeof(uint32_t)(..)`, `(*f)(uint32_t)(..)`: no conversion.
        if shorter.ends_with(|c: char| c.is_alphanumeric() || "_)]>\"".contains(c))
            && !NUMBERS.iter().any(|cast| shorter.ends_with(cast))
        {
            return false;
        }
        before = shorter;
        if before.ends_with([' ', '!', '~', '-', '*', '&']) || before.is_empty() {
            return true;
        }
    }
    before.ends_with(['(', '['])
        || [" = ", "return ", " + ", " - ", " & ", " | ", " * ", ", "]
            .iter()
            .any(|sign| before.ends_with(sign))
}

/// `~x` for `x ^ 0xffffffff`.
pub(super) fn complements(lines: &mut [String]) {
    const ONES: [(&str, &str); 2] = [
        (" ^ 0xffffffff", "uint32_t"),
        (" ^ 0xffffffffffffffff", "uint64_t"),
    ];
    let Some((from, to)) = body(lines) else {
        return;
    };
    for at in from..to {
        if !lines[at].contains(" ^ 0xffffffff") || lines[at].trim_start().starts_with("//") {
            continue;
        }
        for (ones, kind) in ONES {
            let mut search = 0;
            while let Some(sign) = lines[at][search..].find(ones).map(|found| found + search) {
                search = sign + 1;
                let line = &lines[at];
                let end = sign + ones.len();
                let start = line[..sign]
                    .rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .map_or(0, |at| at + 1);
                let name = &line[start..sign];
                let (before, after) = (&line[..start], &line[end..]);
                // Nothing on either side takes a part of it.
                let alone = ["(", ", ", " = ", "return ", " ? ", " : ", " && ", " || "]
                    .iter()
                    .any(|open| before.ends_with(open))
                    && [")", ",", ";", "]", " ? ", " : ", " && ", " || "]
                        .iter()
                        .any(|close| after.starts_with(close));
                if !alone || !in_code(&code_ranges(line), sign) || !numbered(name) {
                    continue;
                }
                let own = declared_as(&lines[from..to], name).is_some_and(|(_, text)| {
                    text.strip_suffix(' ') == Some(kind) && !lines[from - 1].contains(name)
                });
                if !own {
                    continue;
                }
                let name = name.to_owned();
                let wrapped = before.strip_suffix('(').is_some_and(groups)
                    && after.starts_with(')')
                    && !after[1..].starts_with(['[', '(', '.', '-']);
                let range = match wrapped {
                    true => start - 1..end + 1,
                    false => start..end,
                };
                lines[at].replace_range(range, &format!("~{name}"));
            }
        }
    }
}

/// How a line names a variable: the casts to leave out, or `None` where a
/// reader takes it as unsigned or not known.
fn casts(line: &str, name: &str, pointer: bool) -> Option<Vec<usize>> {
    let mut out = Vec::new();
    for at in places(line, name) {
        let (before, after) = (&line[..at], &line[at + name.len()..]);
        if before.ends_with(['.', '>']) && !before.ends_with(" >") {
            return None;
        }
        // (`x(*v1 = y)` is no statement.)
        let first = before.trim().is_empty() || before.ends_with(") ") && line.ends_with(';');
        let zero = [" == 0", " != 0"].iter().any(|test| {
            after
                .strip_prefix(test)
                .is_some_and(|rest| rest.starts_with([')', ' ', ';', ',']))
        });
        if !pointer {
            if let Some(cast) = before.strip_suffix(CAST) {
                if after.starts_with(['[', '.', '(']) || after.starts_with("->") {
                    return None;
                }
                out.push(cast.len());
            } else if !(zero
                || first && after.starts_with(" = ")
                || before.trim_start() == "uint16_t " && after.starts_with(" = "))
            {
                return None;
            }
            continue;
        }
        let star = before.strip_suffix('*');
        let element = after.starts_with('[');
        if let Some(cast) = before
            .strip_suffix(CAST)
            .filter(|_| element)
            .or_else(|| star.filter(|_| !element)?.strip_suffix(CAST))
        {
            out.push(cast.len());
            continue;
        }
        // A store to an element, or what it points to.
        let store = match element {
            true => first && stored(after),
            false => star.is_some_and(|star| star.trim().is_empty()) && after.starts_with(" = "),
        };
        let given = after.strip_prefix(" = ").is_some_and(|value| {
            value.starts_with("(uint16_t *)") && !value.contains(" ? ") || value == "0;"
        });
        let step = first && (after == "++;" || after.starts_with(&format!(" = {name} + ")));
        let own = before.ends_with(&format!("{name} = ")) && after.starts_with(" + ");
        let plain = before.ends_with("(uint64_t)") && !element && !after.starts_with(['.', '-']);
        let kept = store
            || zero
            || plain
            || step
            || own
            || given && (first || before.trim_start() == "uint16_t *");
        if !kept {
            return None;
        }
    }
    Some(out)
}

/// Whether `text`, which starts with `[`, is an element something is stored
/// to: `[2] = `.
fn stored(text: &str) -> bool {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'[' | b'(' => depth += 1,
            b']' | b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return text[at + 1..].starts_with(" = ");
                }
            }
            b'"' | b'\'' => return false,
            _ => {}
        }
    }
    false
}

/// Declare the variables of the function `lines` that are read as signed
/// 16-bit numbers, or point to such, so.
pub(super) fn apply(lines: &mut Vec<String>) {
    let Some((from, to)) = body(lines) else {
        return;
    };
    if !lines[from..to].iter().any(|line| line.contains(CAST)) {
        return;
    }
    let mut names: Vec<String> = (lines[from..to].iter())
        .filter(|line| line.trim_start().starts_with("uint16_t "))
        .flat_map(|line| declared(line))
        .filter(|name| numbered(name))
        .collect();
    names.dedup();
    let mut to = to;
    for name in names {
        let Some((at, kind)) = declared_as(&lines[from..to], &name) else {
            continue;
        };
        let at = from + at;
        let pointer = match kind {
            "uint16_t " => false,
            "uint16_t *" => true,
            _ => continue,
        };
        let kind = if pointer { "uint16_t *" } else { "uint16_t " };
        let given = lines[at].contains(" = ");
        let all = declared(&lines[at]);
        if !given && lines[at].trim_start() != format!("{kind}{};", all.join(", ")) {
            continue;
        }
        let mut changes: Vec<(usize, Vec<usize>)> = Vec::new();
        let known = (from..to).all(|index| {
            if index == at && !given || places(&lines[index], &name).is_empty() {
                return true;
            }
            casts(&lines[index], &name, pointer).is_some_and(|casts| {
                changes.push((index, casts));
                true
            })
        });
        if !known || changes.iter().all(|(_, casts)| casts.is_empty()) {
            continue;
        }
        for (index, casts) in changes {
            for cast in casts.into_iter().rev() {
                lines[index].replace_range(cast..cast + CAST.len(), "");
            }
            if pointer {
                let old = format!("{name} = (uint16_t *)");
                let new = format!("{name} = (int16_t *)");
                lines[index] = lines[index].replace(&old, &new);
            }
        }
        let indent = lines[at].len() - lines[at].trim_start().len();
        if given || all.len() == 1 {
            // `uint16_t v1 = ...;`
            lines[at].remove(indent);
            continue;
        }
        let others: Vec<String> = all.into_iter().filter(|other| *other != name).collect();
        lines[at] = format!("{}{kind}{};", " ".repeat(indent), others.join(", "));
        // Beside the ones this pass has declared.
        let number = |name: &str| name.trim_start_matches('v').parse::<u32>().unwrap_or(0);
        let next = lines[at + 1].trim_start();
        if !pointer
            && next.starts_with("int16_t ")
            && !next.contains(['*', '=', '['])
            && lines[at + 1].len() - next.len() == indent
        {
            let mut beside = declared(&lines[at + 1]);
            beside.push(name);
            beside.sort_by_key(|name| number(name));
            lines[at + 1] = format!("{}int16_t {};", " ".repeat(indent), beside.join(", "));
            continue;
        }
        let star = if pointer { "*" } else { "" };
        let own = format!("{}int16_t {star}{name};", " ".repeat(indent));
        lines.insert(at + 1, own);
        to += 1;
    }
}

#[cfg(test)]
#[path = "signed_halves_tests.rs"]
mod tests;
