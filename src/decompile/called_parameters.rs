//! The readable guess that a parameter the function calls is a pointer to a
//! function: `uint64_t f(uint64_t rcx)` with `(*rcx)(a, 3)` in its body is
//! declared `uint64_t f(uint64_t (*rcx)(uint64_t, uint64_t) /*~*/)`.
//!
//! That the parameter is called is no guess: only a parameter without a type
//! of its own is one here, which the function writes nowhere, calls itself
//! (`(*rcx)(...)`, not what it points to), and otherwise only compares,
//! copies or hands on. What the prototype says is one: as many arguments as
//! every such call lists, none where a call has one it does not know (`?`,
//! `/*?*/`) or two calls differ, and the result the function reads. Where it ignores
//! that of every call, there is none; where it only hands one back, whole or
//! out of a variable, it is not known (`/*?*/ auto (*rcx)(uint64_t)`): a jump
//! to a function without a result and what one leaves in RAX look the same.

use super::guesses::{
    MARKER, arguments, closing, code_ranges, declaration, identifier_places, without_notes,
};

/// The registers integer arguments come in: how the text names a parameter
/// nobody named.
const REGISTERS: [&str; 14] = [
    "rcx", "rdx", "r8", "r9", "rdi", "rsi", "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7",
];

/// What a function does with the result of a call, the more it says of one
/// the greater.
#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Given {
    /// Nothing reads it.
    #[default]
    Nothing,
    /// It stays where the next `return` or an end of the block finds it.
    Kept,
    Read(&'static str),
}

/// What the calls of one parameter say of what it points to.
#[derive(Default)]
struct Calls {
    count: usize,
    /// What each call lists; None once two differ or one is not known.
    lists: Option<Vec<&'static str>>,
    result: Given,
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
        let result = match calls.result {
            Given::Nothing => "void",
            Given::Kept => "/*?*/ auto",
            Given::Read(ty) => ty,
        };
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
                calls.result = calls.result.max(result(body, index, start - 2, close + 1)?);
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

/// What the function does with the result of the call at `start..end` of line
/// `at` of `body`; None where it reads what no one type of C is (a second
/// register, a whole vector).
fn result(body: &[String], at: usize, start: usize, end: usize) -> Option<Given> {
    let line = &body[at];
    let next = body.get(at + 1).map_or("", |next| next.trim_start());
    if next.contains("__result_") {
        let float = next.contains(" = _mm_cvtss_f32((__m128)__result_xmm0());");
        let double = next.contains(" = _mm_cvtsd_f64((__m128d)__result_xmm0());");
        return (float || double).then_some(Given::Read(if float { "float" } else { "double" }));
    }
    let after = without_notes(&line[end..]);
    let (before, whole) = value_of(&line[..start], after.trim());
    if whole && (before.is_empty() || before == "else" || condition(before)) {
        return Some(Given::Nothing);
    }
    if line[end..].contains(MARKER) && before.ends_with('=') {
        for ty in ["float", "double"] {
            if before.split(' ').next() == Some(ty) {
                return Some(Given::Read(ty));
            }
        }
    }
    Some(match before.strip_suffix('=') {
        _ if !whole => Given::Read("uint64_t"),
        // `if (x) return (*rcx)(rdx);`
        None if before.ends_with("return") => Given::Kept,
        Some(target) if variable(target).is_some() => {
            kept(body, at, variable(target).unwrap_or_default())
        }
        _ => Given::Read("uint64_t"),
    })
}

/// `before` a call without the casts, parentheses and marks between it and
/// what takes the value, and whether that takes it whole, by the text `after`.
fn value_of<'t>(before: &'t str, after: &str) -> (&'t str, bool) {
    let mut before = before.trim();
    let mut open = 0;
    loop {
        before = before.trim_end();
        let shorter = [
            "(uint64_t)",
            "(uint32_t)",
            "(uint16_t)",
            "(uint8_t)",
            "/*?*/",
        ]
        .iter()
        .find_map(|cast| before.strip_suffix(cast));
        if let Some(shorter) = shorter {
            before = shorter;
        } else if let Some(shorter) = before.strip_suffix('(')
            && (shorter.is_empty() || shorter.ends_with([' ', '(', ')']))
            && !shorter.ends_with("if ")
            && !shorter.ends_with("while ")
        {
            open += 1;
            before = shorter;
        } else {
            break;
        }
    }
    let closed = after.bytes().take_while(|&byte| byte == b')').count();
    let whole = closed == open && after[closed..].starts_with(';');
    (before, whole)
}

/// The variable all of `target`, `uint64_t v1` or `if (x) v1`, names before
/// a `=`: no place in memory.
fn variable(target: &str) -> Option<&str> {
    let name = target.trim().rsplit(' ').next()?;
    (name.starts_with('v') && name[1..].bytes().all(|byte| byte.is_ascii_digit())).then_some(name)
}

/// What becomes of the variable `name`, which line `at` of `body` gives the
/// result of a call: whether the lines after it read it as more than a value
/// to return, before another is written and, where others are written
/// somewhere, before the block ends.
fn kept(body: &[String], at: usize, name: &str) -> Given {
    let assigned = format!("{name} = ");
    let several = (body.iter())
        .filter(|line| line.contains(&assigned))
        .nth(1)
        .is_some();
    let mut found = Given::Nothing;
    for (index, line) in body.iter().enumerate() {
        if several && (index <= at) || index == at || line.trim_start().starts_with("//") {
            continue;
        }
        let text = line.trim_start();
        if several && text.starts_with('}') {
            break;
        }
        let places = identifier_places(line, name, &code_ranges(line));
        let returned = |start: usize| {
            let (before, whole) = value_of(&line[..start], &line[start + name.len()..]);
            whole && before.ends_with("return")
        };
        for &start in &places {
            if line[start..].starts_with(&assigned) {
                // What the line itself computes with it is read first.
                if places.len() == 1 && text.starts_with(&assigned) {
                    return Given::Kept;
                }
            } else if line[..start].ends_with("/*?*/ ") || returned(start) {
                found = Given::Kept;
            } else {
                return Given::Read("uint64_t");
            }
        }
    }
    if several { Given::Kept } else { found }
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
