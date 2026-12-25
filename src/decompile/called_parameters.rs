//! The readable guess that a parameter the function calls is a pointer to a
//! function: `uint64_t f(uint64_t rcx)` with `(*rcx)(a, 3)` in its body is
//! declared `uint64_t f(uint64_t (*rcx)(uint64_t, uint64_t) /*~*/)`.
//!
//! That the parameter is called is no guess: only a parameter without a type
//! of its own is one here, which the function writes nowhere, calls itself
//! (`(*rcx)(...)`, not what it points to), and otherwise only compares,
//! copies or hands on. What the prototype says is one: as many arguments as
//! every such call lists, none where a call has one it does not know (`?`,
//! `/*?*/`) or two calls differ, and the result the function reads.

use super::guesses::{
    MARKER, arguments, closing, code_ranges, declaration, identifier_places, without_notes,
};

/// The registers integer arguments come in: how the text names a parameter
/// nobody named.
const REGISTERS: [&str; 14] = [
    "rcx", "rdx", "r8", "r9", "rdi", "rsi", "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7",
];

/// What the calls of one parameter say of what it points to.
#[derive(Default)]
struct Calls {
    count: usize,
    /// What each call lists; None once two differ or one is not known.
    lists: Option<Vec<&'static str>>,
    result: Option<&'static str>,
}

/// Declares the parameters of the function in `lines` that it calls as
/// pointers to functions: how many there were.
pub(super) fn apply(lines: &mut [String]) -> usize {
    let Some(at) = declaration(lines) else {
        return 0;
    };
    let mut found = 0;
    for name in REGISTERS {
        let declared = format!("uint64_t {name}");
        let ranges = code_ranges(&lines[at]);
        let Some(place) = identifier_places(&lines[at], name, &ranges)
            .into_iter()
            .map(|place| place.wrapping_sub("uint64_t ".len()))
            .find(|&start| {
                lines[at].get(start..).is_some_and(|rest| {
                    rest.strip_prefix(declared.as_str())
                        .is_some_and(|after| after.starts_with([',', ')']))
                }) && lines[at][..start].ends_with(['(', ' '])
                    && !lines[at][..start].ends_with("*/ ")
            })
        else {
            continue;
        };
        let Some(calls) = calls_of(&lines[at + 1..], name) else {
            continue;
        };
        let list = match calls.lists.as_deref() {
            Some([]) => "void".to_owned(),
            Some(list) => list.join(", "),
            None => String::new(),
        };
        let result = calls.result.unwrap_or("void");
        lines[at].replace_range(
            place..place + declared.len(),
            &format!("{result} (*{name})({list}) {MARKER}"),
        );
        found += 1;
    }
    found
}

/// The calls of the parameter `name` in the function's `body`; None where it
/// is not called, or is used as a number or written over.
fn calls_of(body: &[String], name: &str) -> Option<Calls> {
    let mut calls = Calls::default();
    for (index, line) in body.iter().enumerate() {
        if line.trim_start().starts_with("//") {
            continue;
        }
        let ranges = code_ranges(line);
        for start in identifier_places(line, name, &ranges) {
            let end = start + name.len();
            if line[..start].ends_with("(*") && line[end..].starts_with(")(") {
                let close = closing(line, end + 1, &ranges)?;
                let list = listed(line, end + 1, close);
                calls.lists = match calls.count {
                    0 => list,
                    _ => calls.lists.filter(|before| Some(before) == list.as_ref()),
                };
                calls.count += 1;
                let next = body.get(index + 1).map_or("", String::as_str);
                calls.result = calls.result.or(result(line, start - 2, close + 1, next)?
                    .filter(|_| !unread(body, index, &line[..start - 2])));
            } else if !handed(&line[..start], &line[end..]) {
                return None;
            }
        }
    }
    (calls.count > 0).then_some(calls)
}

/// The types of the arguments between `open` and `close`, where the text
/// knows each of them.
fn listed(line: &str, open: usize, close: usize) -> Option<Vec<&'static str>> {
    // `f()` and `f(/*~ no integer arguments */)`.
    if without_notes(&line[open + 1..close]).trim().is_empty() {
        return Some(Vec::new());
    }
    let ranges = code_ranges(line);
    arguments(line, open, close, &ranges)
        .into_iter()
        .map(|argument| {
            if argument.starts_with('?') || argument.starts_with("/*?*/") {
                None
            } else if argument.starts_with("/*float*/") {
                Some("float")
            } else if argument.starts_with("/*double*/") {
                Some("double")
            } else if argument.starts_with("/*xmm") {
                None
            } else {
                Some("uint64_t")
            }
        })
        .collect()
}

/// What the call at `start..end` of `line` gives the function: `Some(None)`
/// where it reads nothing of it, None where it reads what no one type of C is
/// (a second register, a whole vector). `next` is the line after it.
fn result(line: &str, start: usize, end: usize, next: &str) -> Option<Option<&'static str>> {
    let next = next.trim_start();
    if next.contains("__result_") {
        let float = next.contains(" = _mm_cvtss_f32((__m128)__result_xmm0());");
        let double = next.contains(" = _mm_cvtsd_f64((__m128d)__result_xmm0());");
        return (float || double).then_some(Some(if float { "float" } else { "double" }));
    }
    let before = line[..start].trim();
    let statement = line[end..].trim_start().starts_with(';')
        && (before.is_empty() || before == "else" || condition(before));
    if statement {
        return Some(None);
    }
    let marked = line[end..].contains(MARKER) && before.ends_with('=');
    Some(Some(match before.split(' ').next() {
        Some("float") if marked => "float",
        Some("double") if marked => "double",
        _ => "uint64_t",
    }))
}

/// Whether `before`, in front of a call on line `at` of `body`, declares a
/// variable of its result that no code reads.
fn unread(body: &[String], at: usize, before: &str) -> bool {
    let Some(name) = (before.trim().strip_suffix(" ="))
        .and_then(|declared| declared.split_once(' '))
        .map(|(_, name)| name)
        .filter(|name| name.starts_with('v') && !name.contains(' '))
    else {
        return false;
    };
    (body.iter().enumerate())
        .filter(|&(index, _)| index != at)
        .all(|(_, line)| identifier_places(line, name, &code_ranges(line)).is_empty())
}

/// Whether `before` is all of an `if (...)` a statement follows.
fn condition(before: &str) -> bool {
    let before = before.strip_prefix("} ").unwrap_or(before);
    let before = before.strip_prefix("else ").unwrap_or(before);
    before.starts_with("if (")
        && closing(before, "if ".len(), &code_ranges(before)) == Some(before.len() - 1)
}

/// Whether a value between `before` and `after` is only compared, copied or
/// handed on whole.
fn handed(before: &str, after: &str) -> bool {
    let whole_before = [
        "== ", "!= ", "!", "&& ", "|| ", "? ", ": ", ", ", "= ", "return ",
    ]
    .iter()
    .any(|lead| before.ends_with(lead))
        || before
            .strip_suffix('(')
            .is_some_and(|open| !open.ends_with([')', '*', '&', '-', '~']));
    let whole_after = [" == ", " != ", " && ", " || ", " ? ", " : ", ", ", ")", ";"]
        .iter()
        .any(|next| after.starts_with(next));
    whole_before && whole_after
}

#[cfg(test)]
#[path = "called_parameters_tests.rs"]
mod tests;
