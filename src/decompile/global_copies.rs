//! A global read where the code has it, for a variable that holds nothing
//! but what the global does (the `--readable` view).
//!
//! The compiler keeps a global in a register over the lines that change it,
//! and the text has a variable for the register:
//!
//! ```c
//! uint64_t v1 = g_5000;
//! if (g_500c != 0) {
//!     if (v1 != 0) {
//!         free(v1);
//!         g_5000 = 0;
//!         v1 = 0;
//!     }
//! }
//! g_5018 = v1;
//! ```
//!
//! [`apply`] follows the text's own order ([`Flow`]): where at every reader of
//! `v1`, on every way there, the global holds the same value, the readers name
//! the global and `v1` goes. What may change the global in between ends that: a
//! call, a store through a pointer, into an array or to a name whose place is
//! not known, and one that overlaps it. A reader beside a call is only one
//! where the call takes the value.
//!
//! Only a variable with more than one value goes: a single `v1 = g_5000;` is
//! how the source keeps a global, too. No store goes and none moves over
//! another.

use super::guesses::{closing, code_ranges, declaration, ident_byte, in_code};
use super::tail_copies::{declared, numbered};
use super::text_flow::{Flow, code};
use super::unread_text::{
    address_taken, code_behind, drop_unread_values, mentions, parameters, places, remove_statement,
    single_call, sort_of,
};
use super::value_groups::Sort;

/// Variables looked at in one function.
const MOST: usize = 256;

/// The types of a global that are its whole size.
const TYPES: [(&str, u64); 6] = [
    ("uint8_t", 1),
    ("uint16_t", 2),
    ("uint32_t", 4),
    ("uint64_t", 8),
    ("float", 4),
    ("double", 8),
];

struct Global {
    name: String,
    ty: &'static str,
    /// Where it starts and ends, by a name that says so.
    place: Option<(u64, u64)>,
}

/// The globals of `body` whose size its `extern` lines tell.
fn globals(body: &[String]) -> Vec<Global> {
    let mut out: Vec<Global> = Vec::new();
    for line in body {
        let Some(rest) = line.trim().strip_prefix("extern ") else {
            continue;
        };
        let Some((ty, size, names)) = TYPES.iter().find_map(|&(ty, size)| {
            let names = rest.strip_prefix(ty)?.strip_prefix(' ')?;
            Some((ty, size, names.strip_suffix(';')?))
        }) else {
            continue;
        };
        for name in names.split(", ") {
            if !name.bytes().all(ident_byte) {
                continue;
            }
            let from = name
                .strip_prefix("g_")
                .and_then(|digits| u64::from_str_radix(digits, 16).ok());
            out.push(Global {
                name: name.to_owned(),
                ty,
                place: from.map(|from| (from, from.saturating_add(size))),
            });
        }
    }
    out
}

/// What is known where a line starts: whether the variable has what the
/// global has, and the constant each holds.
#[derive(Clone, PartialEq, Eq, Default)]
struct Held {
    same: bool,
    variable: Option<String>,
    global: Option<String>,
}

impl Held {
    /// Two equal constants are one value.
    fn settled(mut self) -> Self {
        self.same |= self.variable.is_some() && self.variable == self.global;
        self
    }

    /// What holds on both ways.
    fn both(&self, other: &Self) -> Self {
        let one = |a: &Option<String>, b: &Option<String>| a.clone().filter(|_| a == b);
        Held {
            same: self.same && other.same,
            variable: one(&self.variable, &other.variable),
            global: one(&self.global, &other.global),
        }
    }

    /// After something that may have changed the global.
    fn changed(mut self) -> Self {
        self.same = false;
        self.global = None;
        self
    }
}

/// A line as it runs: a condition or a value, then a statement.
#[derive(Default)]
struct Run {
    /// Read first; `if (a) s;` runs the statement only where it holds.
    test: Option<String>,
    guarded: bool,
    set: Option<Set>,
    /// It does something not told here.
    other: bool,
}

struct Set {
    place: String,
    value: String,
}

/// The declared or assigned name and the value of `T v = x`, `v = x`.
fn set(statement: &str) -> Option<Set> {
    let (place, value) = statement.split_once(" = ")?;
    let place = place.trim();
    let start = place
        .bytes()
        .rposition(|byte| !ident_byte(byte) && byte != b'.')
        .map_or(0, |at| at + 1);
    let (ty, name) = place.split_at(start);
    // A type in front, no operator: `uint64_t *v1`, not `*v1`.
    let declares = ty.is_empty()
        || ty.starts_with(|c: char| c.is_ascii_alphabetic())
            && !ty.contains(['(', '[', '-', '=', '+'])
            && ty.ends_with([' ', '*']);
    (declares && !name.is_empty()).then(|| Set {
        place: name.to_owned(),
        value: value.trim().to_owned(),
    })
}

impl Run {
    fn of(line: &str) -> Run {
        let text = code(line);
        let other = Run {
            other: true,
            ..Run::default()
        };
        let mut rest = text.as_str();
        rest = rest.strip_prefix('}').unwrap_or(rest).trim_start();
        rest = rest.strip_prefix("else").unwrap_or(rest).trim_start();
        if matches!(rest, "" | "{" | ";" | "do {" | "break;" | "continue;")
            || rest.ends_with(':')
            || rest.starts_with("goto ")
            || rest.starts_with("extern ")
        {
            return Run::default();
        }
        for word in ["if (", "while (", "switch ("] {
            if !rest.starts_with(word) {
                continue;
            }
            let Some(close) = closing(rest, word.len() - 1, &code_ranges(rest)) else {
                return other;
            };
            let after = rest[close + 1..].trim();
            let mut run = match after {
                "{" | ";" => Run::default(),
                _ if word == "if (" => Run::statement(after),
                _ => other,
            };
            // `if (a) return v;` reads two values, neither after a store.
            let test = &rest[word.len()..close];
            run.test = Some(match run.test.take() {
                Some(value) => format!("{test} , {value}"),
                None => test.to_owned(),
            });
            run.guarded = true;
            return run;
        }
        Run::statement(rest)
    }

    fn statement(text: &str) -> Run {
        let other = Run {
            other: true,
            ..Run::default()
        };
        let Some(text) = text.strip_suffix(';') else {
            return other;
        };
        if text.contains([';', '{', '}']) {
            // Declarations alone set nothing.
            return match text.contains(['=', '(', '{', '}', '+', '-']) {
                true => other,
                false => Run::default(),
            };
        }
        if text == "return" || text == "break" || text == "continue" || text.starts_with("goto ") {
            return Run::default();
        }
        if let Some(value) = text.strip_prefix("return ") {
            return Run {
                test: Some(value.to_owned()),
                ..Run::default()
            };
        }
        if let Some(set) = set(text) {
            return Run {
                set: Some(set),
                ..Run::default()
            };
        }
        if let Some((place, value)) = text.split_once(" = ") {
            // What a store writes through is read before it.
            return Run {
                test: Some(format!("{place} , {value}")),
                other: true,
                ..Run::default()
            };
        }
        // A call alone; a declaration alone.
        Run {
            test: Some(text.to_owned()),
            other: calls(text).is_empty() && declared(text).is_empty(),
            ..Run::default()
        }
    }
}

/// Whether `text` gives anything a value: `v2 = v1`, `v1++`, `v1 += 2`.
fn gives(text: &str) -> bool {
    let bytes = text.as_bytes();
    let near = |at: usize| bytes.get(at).copied().unwrap_or(b' ');
    text.contains("++")
        || text.contains("--")
        || (0..bytes.len()).any(|at| {
            bytes[at] == b'='
                && near(at + 1) != b'='
                && (at == 0
                    || !matches!(near(at - 1), b'=' | b'!' | b'<' | b'>')
                    || text[..at].ends_with("<<")
                    || text[..at].ends_with(">>"))
        })
}

/// The brackets of the calls in `text`. A bracket after a name or another
/// bracket is taken for one, but for that of a conversion to a number.
fn calls(text: &str) -> Vec<usize> {
    let ranges = code_ranges(text);
    text.bytes()
        .enumerate()
        .filter(|&(at, byte)| byte == b'(' && in_code(&ranges, at))
        .map(|(at, _)| at)
        .filter(|&at| {
            let before = text[..at].trim_end();
            let cast = before.ends_with("_t)")
                && before.rfind('(').is_some_and(|open| {
                    let ty = &before[open + 1..before.len() - 1];
                    ty.bytes().all(ident_byte)
                        && !before[..open]
                            .ends_with(|c: char| c == ')' || c.is_ascii_alphanumeric())
                });
            !cast
                && before.ends_with(|c: char| {
                    c.is_ascii_alphanumeric() || matches!(c, '_' | ')' | ']' | '>')
                })
        })
        .collect()
}

/// `value` without the conversions to numbers in front.
fn bare(mut value: &str) -> &str {
    while let Some((ty, rest)) = value
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        && ty.ends_with("_t")
        && ty.bytes().all(ident_byte)
    {
        value = rest;
    }
    value
}

/// Whether every place `text` names `name` at is read before anything `text`
/// calls runs: it calls nothing, or is one call that takes the value.
fn before_calls(text: &str, name: &str) -> bool {
    if gives(text) {
        return false;
    }
    let ranges = code_ranges(text);
    match calls(text).as_slice() {
        [] => true,
        [open] => closing(text, *open, &ranges)
            .is_some_and(|close| (places(text, name).iter()).all(|&at| *open < at && at < close)),
        _ => false,
    }
}

fn constant(value: &str) -> bool {
    match value.strip_prefix("0x") {
        Some(digits) => !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()),
        None => !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()),
    }
}

/// One variable and the global it may stand for.
struct Pair<'t> {
    variable: &'t str,
    global: &'t Global,
    globals: &'t [Global],
    own: &'t [String],
}

impl Pair<'_> {
    /// What holds after `run`, and whether every reader of the variable in it
    /// may read the global.
    fn after(&self, run: &Run, held: &Held) -> (Held, bool) {
        let mut now = held.clone();
        let mut right = true;
        if let Some(test) = &run.test {
            let reads = mentions(test, self.variable);
            right &= !reads || held.same && before_calls(test, self.variable);
            if gives(test) || !calls(test).is_empty() {
                now = now.changed();
            }
        }
        if run.other {
            return (now.changed(), right);
        }
        let Some(set) = &run.set else {
            return (now, right);
        };
        let before = now.clone();
        if mentions(&set.value, self.variable) {
            right &= now.same && before_calls(&set.value, self.variable);
        }
        if gives(&set.value) || !calls(&set.value).is_empty() {
            now = now.changed();
        }
        let value = Some(set.value.clone()).filter(|value| constant(value));
        if set.place == self.variable {
            now.same = set.value == self.global.name;
            now.variable = match now.same {
                true => now.global.clone(),
                false => value,
            };
        } else if set.place == self.global.name {
            now.same = set.value == self.variable;
            now.global = match now.same {
                true => now.variable.clone(),
                false => value,
            };
        } else if !self.apart(&set.place) {
            now = now.changed();
        }
        now = now.settled();
        match run.guarded {
            true => (now.both(&before), right),
            false => (now, right),
        }
    }

    /// Whether a store to the place named is none to the global.
    fn apart(&self, place: &str) -> bool {
        if let Some(other) = self.globals.iter().find(|other| other.name == place) {
            return other
                .place
                .zip(self.global.place)
                .is_some_and(|((from, to), (start, end))| to <= start || end <= from);
        }
        place.starts_with("frame.") || numbered(place) || self.own.iter().any(|own| own == place)
    }
}

/// What becomes of a line.
enum Edit {
    Drop,
    /// The value goes to the global on the next line.
    Join(String),
}

/// `line`, `v1 = x;`, joined with `next`, `g = v1;`: `g = x;`.
fn joined(line: &str, next: &str, variable: &str, global: &str) -> Option<String> {
    let to = format!("{global} = {variable};");
    (next.trim() == to).then_some(())?;
    let (_, value) = line.split_once(" = ")?;
    (!mentions(value, variable)).then(|| {
        let indent = &next[..next.len() - next.trim_start().len()];
        format!("{indent}{global} = {value}")
    })
}

/// The body with the readers of `pair`'s variable naming the global.
fn replaced(body: &[String], next: &[Vec<usize>], pair: &Pair<'_>) -> Option<Vec<String>> {
    let (variable, global) = (pair.variable, &pair.global.name);
    let mut edits: Vec<(usize, Edit)> = Vec::new();
    let mut taken = vec![false; body.len()];
    let mut values = 0;
    for (at, line) in body.iter().enumerate() {
        if !mentions(line, variable) {
            continue;
        }
        // A note that names it is no reader to change.
        let named = line
            .match_indices(variable)
            .filter(|&(at, _)| {
                !line[..at].bytes().next_back().is_some_and(ident_byte)
                    && !line[at + variable.len()..]
                        .bytes()
                        .next()
                        .is_some_and(ident_byte)
            })
            .count();
        if named != places(line, variable).len() {
            return None;
        }
        match sort_of(line, variable)? {
            Sort::Declares => {}
            Sort::Reads => continue,
            Sort::Steps | Sort::Sets { always: false } => return None,
            Sort::Sets { always: true } => {
                values += 1;
                let set = Run::of(line).set.filter(|set| set.place == variable)?;
                if !line.trim_end().ends_with(';') {
                    return None;
                }
                if set.value == *global || constant(&set.value) {
                    edits.push((at, Edit::Drop));
                    continue;
                }
                // Nothing else comes to the store.
                let single = next[at] == [at + 1]
                    && next.iter().flatten().filter(|&&to| to == at + 1).count() == 1;
                let whole = calls(&set.value).is_empty() || single_call(bare(&set.value));
                let new = joined(line, body.get(at + 1)?, variable, global)
                    .filter(|_| single && whole && !gives(&set.value))?;
                taken[at + 1] = true;
                edits.push((at, Edit::Join(new)));
            }
        }
    }
    if values < 2 {
        return None;
    }
    let runs: Vec<Run> = body.iter().map(|line| Run::of(line)).collect();
    let mut held: Vec<Option<Held>> = vec![None; body.len()];
    *held.first_mut()? = Some(Held::default());
    let mut work = vec![0];
    while let Some(at) = work.pop() {
        let (after, _) = pair.after(&runs[at], held[at].as_ref()?);
        for &to in &next[at] {
            let new = match &held[to] {
                Some(known) => known.both(&after).settled(),
                None => after.clone(),
            };
            if held[to].as_ref() != Some(&new) {
                held[to] = Some(new);
                work.push(to);
            }
        }
    }
    let mut out = body.to_vec();
    for (at, line) in body.iter().enumerate() {
        if taken[at] || !mentions(line, variable) || sort_of(line, variable) != Some(Sort::Reads) {
            continue;
        }
        if !pair.after(&runs[at], held[at].as_ref()?).1 {
            return None;
        }
        for place in places(line, variable).into_iter().rev() {
            out[at].replace_range(place..place + variable.len(), global);
        }
    }
    for (at, edit) in edits.into_iter().rev() {
        match edit {
            Edit::Drop => remove_statement(&mut out, at, pair.own),
            Edit::Join(new) => {
                out[at + 1] = new;
                out.remove(at);
            }
        }
    }
    Some(out)
}

/// Name the global where a variable has its value: see the module.
pub(super) fn apply(lines: &mut Vec<String>) {
    let Some(at) = declaration(lines) else {
        return;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return;
    };
    if code_behind(&lines[at + 2 + end..]) {
        return;
    }
    let mut body = lines[at + 1..at + 1 + end].to_vec();
    let globals = globals(&body);
    let own = parameters(&lines[at]);
    let mut found: Vec<(String, usize)> = Vec::new();
    for line in &body {
        if let Some(Set { place, value }) = Run::of(line).set
            && numbered(&place)
            && let Some(global) = globals.iter().position(|global| global.name == value)
            && !found.contains(&(place.clone(), global))
        {
            found.push((place, global));
        }
    }
    let mut changed = false;
    for (variable, global) in found.into_iter().take(MOST) {
        let global = &globals[global];
        let mut declaring = (body.iter())
            .filter(|line| declared(line).contains(&variable))
            .peekable();
        let typed = declaring.peek().is_some()
            && declaring.all(|line| declares(line, global.ty, &variable));
        let alone = (globals.iter().filter(|other| other.name == global.name)).count() == 1;
        let noted = lines[..at].iter().any(|line| mentions(line, &variable));
        if !typed || !alone || noted || address_taken(&body, &variable) {
            continue;
        }
        let Some(flow) = Flow::of(&body) else {
            return;
        };
        let pair = Pair {
            variable: &variable,
            global,
            globals: &globals,
            own: &own,
        };
        if let Some(new) = replaced(&body, &flow.into_next(), &pair) {
            body = new;
            changed = true;
        }
    }
    if changed {
        lines.splice(at + 1..at + 1 + end, body);
        // The declarations of what is gone.
        drop_unread_values(lines);
    }
}

/// Whether `line` declares `variable` as a `ty`, alone or with others.
fn declares(line: &str, ty: &str, variable: &str) -> bool {
    (line.trim().strip_prefix(ty))
        .and_then(|rest| rest.strip_prefix(' '))
        .is_some_and(|rest| {
            let names = rest.split([';', '=']).next().unwrap_or_default();
            names.split(',').any(|name| name.trim() == variable)
        })
}

#[cfg(test)]
#[path = "global_copies_tests.rs"]
mod tests;
