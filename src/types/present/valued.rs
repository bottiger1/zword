//! Where the value of an expression of a function's text goes: whether the
//! function only reads what is there, passes it on, or tests it for null.
//!
//! `v1 != 0 ? v1 : ""` is another address than `v1 != 0 ? v1 : &g_5000` where
//! the end of the literal before it is meant. Who reads up to the NUL finds
//! none either way; who compares the two with an address does not.

use super::mirrors::mentions;
use crate::decompile::guesses::{code_ranges, in_code};

/// Variables one value is followed through, at most.
const MAX_VARIABLES: usize = 8;

/// Where a value goes.
#[derive(Debug, PartialEq)]
enum Goes {
    /// It is read through, passed, or tested for null.
    Read,
    /// To the variable of this name.
    Variable(String),
    /// Compared, computed with, stored, returned, or it is not known.
    Other,
}

/// Whether the function of `lines` only reads through, passes on or tests for
/// null what stands at `start..end` of the line `index`, which one of its own
/// variables may hold in between.
pub(super) fn only_read(lines: &[&str], index: usize, (start, end): (usize, usize)) -> bool {
    let mut seen: Vec<String> = Vec::new();
    let taken = |goes: Goes, seen: &mut Vec<String>| match goes {
        Goes::Read => true,
        Goes::Variable(name) => {
            if !seen.contains(&name) {
                seen.push(name);
            }
            seen.len() <= MAX_VARIABLES
        }
        Goes::Other => false,
    };
    if !taken(goes(lines[index], (start, end)), &mut seen) {
        return false;
    }
    let mut next = 0;
    while let Some(name) = seen.get(next).cloned() {
        next += 1;
        for line in lines.iter().filter(|line| line.contains(&name)) {
            let code = code_ranges(line);
            for at in mentions(line, &name) {
                let span = (at, at + name.len());
                if in_code(&code, at) && !written(line, span) && !taken(goes(line, span), &mut seen)
                {
                    return false;
                }
            }
        }
    }
    true
}

/// Whether the variable at `start..end` is declared, assigned to or stepped
/// there, and no more.
fn written(text: &str, (start, end): (usize, usize)) -> bool {
    let (before, after) = (text[..start].trim(), text[end..].trim_start());
    let statement = before.is_empty() || before.ends_with(['{', ';', ')']);
    if statement
        && ["= ", "+= ", "-= ", "++;", "--;"]
            .iter()
            .any(|sign| after.starts_with(sign))
    {
        return true;
    }
    // `uint64_t v1, *v2;`
    let names = |c: char| c.is_ascii_alphanumeric() || "_ *:,".contains(c);
    let list = text.trim().strip_suffix(';');
    if list.is_some_and(|list| list.chars().all(names) && !list.starts_with("return")) {
        return true;
    }
    // `char *v2;`, `uint64_t v2 = 0;`
    let word = |c: char| c.is_ascii_alphanumeric() || "_ *:".contains(c);
    let (first, keyword) = (before.chars().next(), before.starts_with("return"));
    (after.starts_with(';') || after.starts_with("= "))
        && first.is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && !keyword
        && before.chars().all(word)
}

/// `before` without the casts and comments behind it.
fn bared(mut before: &str) -> &str {
    loop {
        before = before.trim_end();
        if before.ends_with("*/")
            && let Some(at) = before.rfind("/*")
        {
            before = &before[..at];
        } else if before.ends_with(')')
            && let Some(at) = before.rfind('(')
            && let kind = &before[at + 1..before.len() - 1]
            && (kind.ends_with('*') || matches!(kind, "uint64_t" | "int64_t"))
            && !before[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        {
            before = &before[..at];
        } else {
            return before;
        }
    }
}

/// `after` without the comments before it.
fn behind(mut after: &str) -> &str {
    loop {
        after = after.trim_start();
        match after
            .strip_prefix("/*")
            .and_then(|rest| rest.split_once("*/"))
        {
            Some((_, rest)) => after = rest,
            None => return after,
        }
    }
}

/// The parentheses or brackets of `text` around `start..end`.
fn around(text: &str, (start, end): (usize, usize)) -> Option<(usize, usize)> {
    let code = code_ranges(text);
    let step = |bytes: &mut dyn Iterator<Item = (usize, u8)>, inner: [u8; 2], outer: [u8; 2]| {
        let mut depth = 0usize;
        for (at, byte) in bytes {
            if !in_code(&code, at) {
                continue;
            }
            if inner.contains(&byte) {
                depth += 1;
            } else if outer.contains(&byte) {
                match depth.checked_sub(1) {
                    Some(less) => depth = less,
                    None => return Some(at),
                }
            }
        }
        None
    };
    let bytes = || text.bytes().enumerate();
    Some((
        step(&mut bytes().take(start).rev(), *b")]", *b"([")?,
        step(&mut bytes().skip(end), *b"([", *b")]")?,
    ))
}

/// The whole of the choice `c ? a : b` around its arm at `start..end`.
fn choice(text: &str, (start, end): (usize, usize)) -> (usize, usize) {
    let (from, to) = match around(text, (start, end)) {
        Some((open, close)) => (open + 1, close),
        None => (0, text.len()),
    };
    let code = code_ranges(text);
    let mut depth = 0i32;
    let (mut left, mut right) = (from, to);
    for (at, byte) in text.bytes().enumerate().take(to).skip(from) {
        if !in_code(&code, at) {
            continue;
        }
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth -= 1,
            b',' | b';' | b'{' if depth == 0 && at < start => left = at + 1,
            b',' | b';' if depth == 0 && at >= end => {
                right = at;
                break;
            }
            b'=' if depth == 0
                && at < start
                && text[..at].ends_with(' ')
                && text[at + 1..].starts_with(' ') =>
            {
                left = at + 1;
            }
            _ => {}
        }
    }
    let part = &text[left..right];
    left += part.len() - part.trim_start().len();
    if text[left..].starts_with("return ") {
        left += "return ".len();
    }
    (left, left.max(text[..right].trim_end().len()))
}

/// Where the value at `start..end` of `text` goes.
fn goes(text: &str, (mut start, mut end): (usize, usize)) -> Goes {
    // Each turn takes in more of the text.
    for _ in 0..16 {
        let (before, after) = (bared(&text[..start]), behind(&text[end..]));
        let zero = ["== 0", "!= 0"].iter().any(|test| {
            (after.strip_prefix(test)).is_some_and(|rest| {
                !rest.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '.')
            })
        });
        if zero || before.ends_with('!') || after.starts_with('[') || after.starts_with("->") {
            return Goes::Read;
        }
        // `*v2`, `*(uint8_t *)v2`; `a * v2` is of no address.
        if before.ends_with('*') {
            return Goes::Read;
        }
        if before.ends_with([':', '?']) || after.starts_with(": ") {
            let whole = choice(text, (start, end));
            if whole == (start, end) {
                return Goes::Other;
            }
            (start, end) = whole;
            continue;
        }
        let tested = |sign: &str| {
            ["&& ", "|| ", "? "]
                .iter()
                .any(|next| sign.starts_with(next))
        };
        if (before.ends_with("&&") || before.ends_with("||") || before.ends_with(['(', '=']))
            && tested(after)
            || (before.ends_with("&&") || before.ends_with("||")) && after.starts_with(')')
        {
            return Goes::Read;
        }
        if let Some(target) = before.strip_suffix(" =") {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let name = &target[target.trim_end_matches(word).len()..];
            let front = &target[..target.len() - name.len()];
            let member = front.ends_with(['.', '>', ']', ')']);
            // `*v2 = ..` stores it; `char *v2 = ..` declares it.
            let stored = front.trim_start().starts_with('*');
            let own = !name.is_empty() && !member && !stored && !name.starts_with("g_");
            return match after.starts_with(';') && own {
                true => Goes::Variable(name.to_owned()),
                false => Goes::Other,
            };
        }
        let Some((open, close)) = around(text, (start, end)) else {
            return Goes::Other;
        };
        let front = bared(&text[..open]);
        let inside = &text[open + 1..close];
        let read = text[open..].starts_with('[')
            || front.ends_with('*') && front.len() < text[..open].trim_end().len();
        // `*(uint8_t *)(v2 + 1)`
        if read
            && !["==", "!=", "<", "> ", ">=", "?", "&&", "||"]
                .iter()
                .any(|sign| inside.contains(sign))
        {
            return Goes::Read;
        }
        if !before.ends_with(['(', ',']) || !after.starts_with([')', ',']) {
            return Goes::Other;
        }
        // `f(v2)`, `(*f)(v2)`, `f/*~*/(v2)`, `if (v2)`; not `(v2)` alone.
        let call = text[..open].trim_end();
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '>';
        if call.ends_with("return") || !(front.ends_with(word) || front.ends_with(')')) {
            if before.len() != open + 1 || after.len() != text.len() - close {
                return Goes::Other;
            }
            (start, end) = (open, close + 1);
            continue;
        }
        return Goes::Read;
    }
    Goes::Other
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whether the value `&g` of the first line is only read.
    fn read(lines: &[&str]) -> bool {
        let start = lines[0].find("&g").unwrap();
        only_read(lines, 0, (start, start + 2))
    }

    #[test]
    fn a_value_that_is_passed_read_or_tested_is_only_read() {
        for line in [
            "    f(1, (p->name != 0 ? p->name : (uint64_t)&g));",
            "    v3 = put(v1 != 0 ? v1 : &g, n) + 1;",
            "    (*(uint64_t *)v9)((v1 == 0 ? &g : v1));",
            "    if (*(uint8_t *)(v1 != 0 ? v1 : &g) == 0) {",
        ] {
            assert!(read(&[line]), "{line}");
        }
        let given = "    v2 = v1 != 0 ? v1 : (uint64_t)&g;";
        for line in [
            "    f(v2, 3);",
            "    char *v2;",
            "    uint64_t v1, v2, *v3;",
            "    v2 = 0;",
            "    v2 = v2 + 1;",
            "    if (v2 != 0) {",
            "    while (*v2 != 0) {",
            "    v5 = *(uint8_t *)(v2 + v4);",
            "    if (v2[3] == v5) {",
            "    v5 = v2->field == v7;",
        ] {
            let more = line == "    v2 = v2 + 1;";
            assert_eq!(read(&[given, line]), !more, "{line}");
        }
        assert!(read(&[given, "    v3 = v2;", "    f(v3);"]));
    }

    #[test]
    fn a_value_that_is_compared_is_not_only_read() {
        for line in [
            "    return (v1 != 0 ? v1 : &g) == v3;",
            "    v4 = v3 - (v1 != 0 ? v1 : &g);",
            "    p->name = v1 != 0 ? v1 : &g;",
            "    *v7 = v1 != 0 ? v1 : &g;",
            "    g_5000 = v1 != 0 ? v1 : &g;",
            "    return v1 != 0 ? v1 : &g;",
        ] {
            assert!(!read(&[line]), "{line}");
        }
        let given = "    v2 = v1 != 0 ? v1 : (uint64_t)&g;";
        for line in [
            "    if (v2 == v3) {",
            "    while (v3 != v2) {",
            "    if (v3 < v2 && v4) {",
            "    v4 = v2 - v3;",
            "    p->end = v2;",
            "    f(&v2);",
            "    f(v2 == v3);",
            "    f(v2 != 0x10);",
            "    return v2;",
            "    v4 = v5 ? v2 : v3;",
        ] {
            let kept = line != "    v4 = v5 ? v2 : v3;";
            assert_eq!(!read(&[given, line]), kept, "{line}");
        }
        assert!(!read(&[given, "    v3 = v2;", "    if (v3 == v4) {"]));
        assert!(!read(&[
            given,
            "    v4 = v5 ? v2 : v3;",
            "    x = v4 != v6;"
        ]));
    }
}
