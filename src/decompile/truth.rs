//! Values known to be `bool` read as such in the readable view:
//! `if ((uint8_t)f(x) != 0)` is `if (f(x))`, `s->flag == 0` is `!s->flag`,
//! and a variable that only holds such values is one itself.
//!
//! What is known comes from the type layer ([`Bools`]): the callees whose
//! prototype and the members whose declared type say `bool`, by the names the
//! text shows. A declaration in the text says it of a variable. A `BOOL`, an
//! `int` or a `char` is none.
//!
//! The byte of a `bool` in memory may be neither 0 nor 1. Where a condition
//! asks whether it is 0, the `bool` says the same of every byte; any other use
//! (`== 1`, `& 1`, a sum, the byte stored elsewhere) stays as it is. The
//! result of a call is read through its low byte only: a text that reads more
//! of the register keeps it.

use std::collections::BTreeSet;
use std::ops::Range;

use serde_json::{Value, json};

use super::guesses::{
    MARKER, arguments, closing, code_ranges, declaration, ident_byte, identifier_places,
};

/// The names of a text that stand for a `bool`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bools {
    /// Functions called by name.
    pub calls: BTreeSet<String>,
    /// Virtual functions, called through a class's table.
    pub virtuals: BTreeSet<String>,
    /// Members, globals and locals ([`keys`]).
    pub places: BTreeSet<String>,
}

/// The key of the type layer's object that holds the [`Bools`].
pub const BOOLS: &str = "bools";

impl Bools {
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty() && self.virtuals.is_empty() && self.places.is_empty()
    }

    pub fn to_json(&self) -> Value {
        json!({"calls": self.calls, "virtuals": self.virtuals, "places": self.places})
    }

    pub fn from_json(value: &Value) -> Self {
        let names = |key: &str| {
            (value[key].as_array().into_iter().flatten())
                .filter_map(|name| Some(name.as_str()?.to_owned()))
                .collect()
        };
        Self {
            calls: names("calls"),
            virtuals: names("virtuals"),
            places: names("places"),
        }
    }
}

/// What tells the object `place` (`v1->timer.on`) from others whatever comes
/// before it: `.on`, and `.timer.on` where another member holds it, for many
/// classes name one `value`. A name of its own is itself. None where the text
/// is no such path.
pub fn keys(place: &str) -> Option<(String, Option<String>)> {
    let (rest, last) = component(place)?;
    if rest.is_empty() {
        return Some((last, None));
    }
    let one = format!(".{last}");
    let two = component(rest)
        .filter(|(before, _)| !before.is_empty())
        .map(|(_, holder)| format!(".{holder}{one}"));
    Some((one, two))
}

/// The last member of `path` and what stands before its `.` or `->`.
fn component(path: &str) -> Option<(&str, String)> {
    let mut end = path.len();
    let mut indexed = "";
    while path[..end].ends_with(']') {
        let open = opening(path.as_bytes(), end - 1)?;
        (end, indexed) = (open, "[]");
    }
    let start = crate::ident::after_last(&path[..end], |c: char| {
        !(c.is_ascii_alphanumeric() || matches!(c, '_' | ':'))
    });
    let name = &path[start..end];
    if name.is_empty() || name.as_bytes()[0].is_ascii_digit() {
        return None;
    }
    let rest = &path[..start];
    let rest = match rest.strip_suffix("->").or_else(|| rest.strip_suffix('.')) {
        Some(rest) if !rest.is_empty() => rest,
        None if rest.is_empty() => rest,
        _ => return None,
    };
    Some((rest, format!("{name}{indexed}")))
}

/// Where the bracket that `close` closes opens, in text without literals
/// and comments.
pub(super) fn opening(code: &[u8], close: usize) -> Option<usize> {
    let mut depth = 0usize;
    for at in (0..=close).rev() {
        match code[at] {
            b')' | b']' => depth += 1,
            b'(' | b'[' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    let pair = matches!((code[at], code[close]), (b'(', b')') | (b'[', b']'));
                    return pair.then_some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The line that opens the body, also with a note behind it:
/// `void f(void) { /* also the end of g */`.
pub(super) fn header(lines: &[String]) -> Option<usize> {
    declaration(lines).or_else(|| {
        lines.iter().position(|line| {
            !line.starts_with([' ', '\t', '/', '}'])
                && line.ends_with("*/")
                && line.split_once(") { /* ").is_some()
        })
    })
}

/// `line` with its comments blank and its literals filled with quotes, byte
/// for byte as long.
pub(super) fn masked(line: &str) -> Vec<u8> {
    let mut out = line.as_bytes().to_vec();
    let mut last = 0;
    let ranges = code_ranges(line);
    let end = line.len()..line.len();
    for range in ranges.iter().chain([&end]) {
        let mut at = last;
        while at < range.start {
            let comment = matches!(out.get(at + 1), Some(b'/' | b'*')) && out[at] == b'/';
            let until = match comment {
                true if out[at + 1] == b'/' => range.start,
                true => line[at + 2..range.start]
                    .find("*/")
                    .map_or(range.start, |close| at + close + 4),
                false => super::guesses::literal_end(line, at)
                    .filter(|&until| until > at)
                    .map_or(range.start, |until| until.min(range.start)),
            };
            out[at..until].fill(if comment { b' ' } else { b'"' });
            at = until;
        }
        last = range.end;
    }
    out
}

/// A `bool` of the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// The result of a call.
    Call,
    /// A variable or parameter declared as one.
    Variable,
    /// One in memory.
    Place,
}

/// One where the text reads it.
#[derive(Debug, Clone, Copy)]
struct Operand {
    /// With the conversion of it.
    start: usize,
    /// The value alone.
    value: usize,
    end: usize,
    kind: Kind,
    /// Its low byte is read, by a conversion.
    low: bool,
    /// The byte itself is read: `*(uint8_t*)&s->flag`.
    byte: bool,
}

/// What a value is used as.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Use {
    /// A condition asks whether it is 0.
    Truth,
    /// `return value;`
    Returned,
    /// `x = value;`: where the statement of it starts and `x` ends.
    Assigned(usize),
    /// Between the commas of a list.
    Listed,
}

/// A line and what is known of the text it belongs to.
struct Reader<'l> {
    line: &'l str,
    code: Vec<u8>,
    bools: &'l Bools,
    variables: &'l BTreeSet<String>,
}

impl<'l> Reader<'l> {
    fn new(line: &'l str, bools: &'l Bools, variables: &'l BTreeSet<String>) -> Self {
        Self {
            line,
            code: masked(line),
            bools,
            variables,
        }
    }

    /// The code of `range`: comments are blank.
    fn code(&self, range: Range<usize>) -> &str {
        std::str::from_utf8(&self.code[range]).unwrap_or("\u{0}")
    }

    /// Where the code before `at` ends: without blanks and comments.
    fn before(&self, at: usize) -> usize {
        self.code[..at]
            .iter()
            .rposition(|&byte| byte != b' ')
            .map_or(0, |last| last + 1)
    }

    /// The `bool` whose text ends at `end`.
    fn operand(&self, end: usize) -> Option<Operand> {
        let (value, kind) = self.value(end)?;
        let before = self.code(0..value);
        let (start, low, byte) = if before.ends_with("(uint8_t)") {
            (value - "(uint8_t)".len(), true, false)
        } else if before.ends_with("*(uint8_t*)&") && kind == Kind::Place {
            (value - "*(uint8_t*)&".len(), false, true)
        } else {
            (value, false, false)
        };
        // The register holds more than the result.
        if kind == Kind::Call && !low {
            return None;
        }
        Some(Operand {
            start,
            value,
            end,
            kind,
            low,
            byte,
        })
    }

    fn value(&self, end: usize) -> Option<(usize, Kind)> {
        if end == 0 || !self.line.is_char_boundary(end) {
            return None;
        }
        if self.code[end - 1] == b')' {
            let open = opening(&self.code, end - 1)?;
            return self.call(open).map(|start| (start, Kind::Call));
        }
        let start = self.path(end)?;
        let text = self.code(start..end);
        if self.variables.contains(text) {
            return Some((start, Kind::Variable));
        }
        let (one, two) = keys(text)?;
        let known = [Some(one), two];
        known
            .iter()
            .flatten()
            .any(|key| self.bools.places.contains(key))
            .then_some((start, Kind::Place))
    }

    /// Where the call of a function that returns `bool` starts whose
    /// arguments open at `open`.
    fn call(&self, open: usize) -> Option<usize> {
        // The name as the text has it: it may hold any character.
        let head = &self.line[..open];
        let name = (self.bools.calls.iter())
            .filter(|name| head.ends_with(name.as_str()))
            .max_by_key(|name| name.len());
        if let Some(name) = name {
            let start = open - name.len();
            return self.code[start..open]
                .iter()
                .zip(name.as_bytes())
                .all(|(code, name)| code == name)
                .then_some(start)
                .filter(|&start| self.opens(start));
        }
        let start = self.word(open)?;
        let table = self.code(0..start).strip_suffix("__vftable->")?;
        let object = table
            .strip_suffix("->")
            .or_else(|| table.strip_suffix('.'))?;
        self.bools
            .virtuals
            .contains(self.code(start..open))
            .then(|| self.path(object.len()))?
    }

    /// Whether a value may start at `at`: nothing of a longer name or path is
    /// before it.
    fn opens(&self, at: usize) -> bool {
        at.checked_sub(1).is_none_or(|before| {
            matches!(self.code[before], b' ' | b'(' | b')' | b'&' | b'!' | b'[')
        })
    }

    /// Where the word that ends at `end` starts.
    fn word(&self, end: usize) -> Option<usize> {
        let start = self.code[..end]
            .iter()
            .rposition(|&byte| !ident_byte(byte) && byte != b':')
            .map_or(0, |at| at + 1);
        (start < end && !self.code[start].is_ascii_digit()).then_some(start)
    }

    /// Where the object starts whose text ends at `end`: names, members,
    /// elements, and what a call or an expression in brackets gives.
    fn path(&self, mut end: usize) -> Option<usize> {
        loop {
            let start = match *self.code.get(end.checked_sub(1)?)? {
                b']' => {
                    end = opening(&self.code, end - 1)?;
                    continue;
                }
                b')' => {
                    let open = opening(&self.code, end - 1)?;
                    match open.checked_sub(1).map(|at| self.code[at]) {
                        Some(byte) if ident_byte(byte) => self.word(open)?,
                        None | Some(b' ' | b'(' | b'!' | b'&' | b')') => open,
                        _ => return None,
                    }
                }
                _ => self.word(end)?,
            };
            let before = self.code(0..start);
            end = match before
                .strip_suffix("->")
                .or_else(|| before.strip_suffix('.'))
            {
                Some(before) => before.len(),
                None => return self.opens(start).then_some(start),
            };
        }
    }

    /// What the whole of `start..end` is used as. None where another
    /// operator takes it.
    fn used(&self, mut start: usize, mut end: usize) -> Option<Use> {
        loop {
            let left = self.before(start);
            let before = self.code(0..left);
            let gap = left < start;
            let after = self.code(end..self.code.len()).trim_start();
            let spaced = after.len() < self.code.len() - end;
            let opens = before.ends_with('(') && !gap;
            let both = before.ends_with("&&") || before.ends_with("||");
            // `for (; more; next)`.
            let head = before.ends_with(';')
                && before.trim_start().starts_with("for (")
                && after.starts_with(';')
                && opening_of(before) == Some("for ");
            let assigned = before
                .strip_suffix('=')
                .filter(|head| head.ends_with(' ') && gap);
            let returned = before.ends_with("return")
                && gap
                && !before[..left - 6].ends_with(|c: char| c.is_alphanumeric() || c == '_');
            let arm = gap && before.ends_with(['?', ':']) && !before.ends_with("::");
            let listed = gap && before.ends_with(',');
            if !(opens || both && gap || head || assigned.is_some() || returned || arm || listed) {
                return None;
            }
            let joined = spaced && (after.starts_with("&&") || after.starts_with("||"));
            if joined || spaced && after.starts_with("? ") {
                return Some(Use::Truth);
            }
            // What follows ends the value: no other operator takes it.
            let ends = after.is_empty()
                || after.starts_with([')', ';', ','])
                || spaced && after.starts_with(": ");
            if !ends {
                return None;
            }
            if both || head {
                return Some(Use::Truth);
            }
            if after.starts_with(';') {
                if returned {
                    return Some(Use::Returned);
                }
                if let Some(head) = assigned {
                    return Some(Use::Assigned(head.trim_end().len()));
                }
            }
            if !(opens && after.starts_with(')')) {
                return (listed || opens && after.starts_with(',')).then_some(Use::Listed);
            }
            let open = left - 1;
            let close = self.code.len() - after.len();
            let head = self.code(0..open);
            let word = head.trim_end();
            let keyword = ["if", "while"].iter().any(|keyword| {
                word.strip_suffix(keyword)
                    .is_some_and(|rest| !rest.bytes().next_back().is_some_and(ident_byte))
            });
            if keyword || head.ends_with('!') {
                return Some(Use::Truth);
            }
            // `f(value)`, `(*f)(value)`, a template's.
            if head
                .bytes()
                .next_back()
                .is_some_and(|byte| !matches!(byte, b' ' | b'('))
            {
                // `(uint8_t)(value)` computes with it.
                let cast = head.ends_with(')')
                    && opening(&self.code, open - 1)
                        .is_some_and(|at| self.opens(at) && !self.code(at..open).contains('*'));
                return (!cast).then_some(Use::Listed);
            }
            (start, end) = (open, close + 1);
        }
    }

    /// The comparison with 0 at `at` (` == 0`): what reads better, and what
    /// it stands for.
    fn comparison(&self, at: usize, shown: &Shown) -> Option<(Range<usize>, String)> {
        let code = self.code(0..self.code.len());
        let equal = code[at..].starts_with(" == ");
        let zero = at + 4;
        let end = zero
            + code[zero..]
                .bytes()
                .take_while(|&byte| ident_byte(byte))
                .count();
        if !matches!(&code[zero..end], "0" | "0u") {
            return None;
        }
        let operand = self.operand(self.before(at))?;
        let used = self.used(operand.start, end)?;
        let fits = match (used, equal) {
            (Use::Truth, _) => true,
            // The byte in memory is not read as its truth here.
            _ if operand.byte => false,
            (_, true) => true,
            _ if operand.kind == Kind::Place => false,
            (Use::Returned, false) => shown.returns,
            (Use::Assigned(to), false) => self.declared_bool(to),
            (Use::Listed, false) => false,
        };
        if !fits || operand.byte && !shown.assumed {
            return None;
        }
        let value = &self.line[operand.value..operand.end];
        let not = if equal { "!" } else { "" };
        let note = &self.line[operand.end..at];
        let mut range = operand.start..end;
        // `return (f(x) != 0);`
        if self.code(0..range.start).ends_with("return (")
            && self.code(range.end..code.len()).starts_with(");")
        {
            range = range.start - 1..range.end + 1;
        }
        Some((range, format!("{not}{value}{note}")))
    }

    /// Whether what is assigned to ends at `to` and is a `bool` variable.
    fn declared_bool(&self, to: usize) -> bool {
        self.word(to).is_some_and(|start| {
            self.variables.contains(self.code(start..to))
                && !self.code(0..start).ends_with(['.', '>', '*', '&'])
        })
    }

    /// The conversion of a `bool` that starts at `at`, where the place it is
    /// given to is one.
    fn conversion(&self, at: usize, shown: &Shown) -> Option<Range<usize>> {
        let value = at + "(uint8_t)".len();
        let code = self.code(0..self.code.len());
        let until = at + code[at..].find(';')?;
        let operand = self.operand(self.before(until))?;
        if (operand.start, operand.value) != (at, value)
            || !operand.low
            || operand.kind == Kind::Place
        {
            return None;
        }
        match self.used(at, operand.end)? {
            Use::Returned => shown.returns,
            Use::Assigned(to) => self.declared_bool(to),
            Use::Truth | Use::Listed => false,
        }
        .then_some(at..value)
    }
}

/// The word before the bracket that is open at the end of `code`.
fn opening_of(code: &str) -> Option<&str> {
    let mut depth = 0usize;
    for (at, byte) in code.bytes().enumerate().rev() {
        match byte {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth == 0 => {
                let head = &code[..at];
                let start = head.trim_end().rfind(' ').map_or(0, |space| space + 1);
                return Some(&head[start..]);
            }
            b'(' | b'[' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// What the text says of itself.
struct Shown {
    /// Its header returns `bool`.
    returns: bool,
    /// It says that it takes a `bool` that may hold another byte to be one.
    assumed: bool,
}

/// Shows the values of the text `lines` that are `bool` as such.
pub(super) fn apply(lines: &mut [String], bools: &Bools) {
    let Some(at) = header(lines) else {
        return;
    };
    let shown = Shown {
        returns: lines[at].starts_with("bool ")
            && !lines[at].starts_with(&format!("bool {MARKER}")),
        assumed: lines[..at].iter().any(|line| {
            line.starts_with("// ") && line.contains(crate::types::present::BOOL_COVERED)
        }),
    };
    let mut variables = parameters(&lines[at]);
    variables.extend(declared(&lines[at + 1..], "bool"));
    while retype(&mut lines[at + 1..], bools, &mut variables) {}
    if bools.is_empty() && variables.is_empty() {
        return;
    }
    for line in &mut lines[at + 1..] {
        let mut from = 0;
        while let Some((range, text)) = next(line, from, bools, &variables, &shown) {
            from = range.start;
            line.replace_range(range, &text);
        }
    }
}

/// The first change of `line` at or behind `from`.
fn next(
    line: &str,
    from: usize,
    bools: &Bools,
    variables: &BTreeSet<String>,
    shown: &Shown,
) -> Option<(Range<usize>, String)> {
    if !line.starts_with([' ', '}']) || !line.contains("= 0") && !line.contains("(uint8_t)") {
        return None;
    }
    let reader = Reader::new(line, bools, variables);
    let code = reader.code(0..line.len());
    let compared = [" == 0", " != 0"]
        .iter()
        .flat_map(|operator| code.match_indices(operator))
        .filter_map(|(at, _)| reader.comparison(at, shown));
    let converted = code
        .match_indices("(uint8_t)")
        .filter_map(|(at, _)| Some((reader.conversion(at, shown)?, String::new())));
    compared
        .chain(converted)
        .filter(|(range, _)| range.start >= from)
        .min_by_key(|(range, _)| range.start)
}

/// The parameters the header `line` declares as `bool`.
fn parameters(line: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let ranges = code_ranges(line);
    // The list is the last bracket of the line.
    let code = masked(line);
    let Some(close) = code.iter().rposition(|&byte| byte == b')') else {
        return out;
    };
    let Some(open) = opening(&code, close) else {
        return out;
    };
    for parameter in arguments(line, open, close, &ranges) {
        if let Some(name) = parameter.strip_prefix("bool ")
            && !name.is_empty()
            && name.bytes().all(ident_byte)
        {
            out.insert(name.to_owned());
        }
    }
    out
}

/// The type and name a line of a body declares, of one word each, and the value
/// it gives: from its first byte to the `;`. An `extern` is memory and none.
fn declares(line: &str) -> Option<(&str, &str, Option<Range<usize>>)> {
    let code = masked(line);
    let code = std::str::from_utf8(&code).ok()?;
    let text = code.trim();
    let start = code.find(text)?;
    let (ty, rest) = line[start..start + text.len()].split_once(' ')?;
    let length = rest.bytes().take_while(|&byte| ident_byte(byte)).count();
    let (name, rest) = rest.split_at(length);
    if name.is_empty() || !line.starts_with(' ') || !ty.bytes().all(ident_byte) {
        return None;
    }
    let end = start + text.len();
    if rest == ";" {
        return Some((ty, name, None));
    }
    let from = end - rest.strip_prefix(" = ")?.len();
    (code[from..end].find(';') == Some(end - 1 - from)).then_some((ty, name, Some(from..end - 1)))
}

/// The variables of a body whose one declaration gives them the type `ty`.
fn declared(body: &[String], ty: &str) -> BTreeSet<String> {
    let mut once = BTreeSet::new();
    let mut again = BTreeSet::new();
    let mut others = BTreeSet::new();
    for line in body {
        if let Some((declared, name, _)) = declares(line) {
            if matches!(declared, "return" | "goto" | "case" | "else") {
                continue;
            }
            if declared != ty {
                others.insert(name.to_owned());
            } else if !once.insert(name.to_owned()) {
                again.insert(name.to_owned());
            }
        }
    }
    once.into_iter()
        .filter(|name| !again.contains(name) && !others.contains(name))
        .collect()
}

/// Declares a variable that only holds `bool`s as one. Whether any was.
fn retype(body: &mut [String], bools: &Bools, variables: &mut BTreeSet<String>) -> bool {
    let mut any = false;
    for (ty, whole) in [("uint8_t", true), ("uint32_t", false), ("uint64_t", false)] {
        for name in declared(body, ty) {
            if variables.contains(&name) {
                continue;
            }
            let Some(edits) = holds_bools(body, &name, whole, bools, variables) else {
                continue;
            };
            for (index, range, text) in edits.into_iter().rev() {
                body[index].replace_range(range, text);
            }
            for line in body.iter_mut() {
                if declares(line).is_some_and(|(_, declared, _)| declared == name) {
                    *line = line.replacen(ty, "bool", 1);
                }
            }
            variables.insert(name);
            any = true;
        }
    }
    any
}

/// Whether every value `name` is given in `body` is a `bool` and every read
/// of it is of its byte, which `whole` says any is: the edits that give it
/// `true` and `false` for numbers, in the order of the text.
fn holds_bools(
    body: &[String],
    name: &str,
    whole: bool,
    bools: &Bools,
    variables: &BTreeSet<String>,
) -> Option<Vec<(usize, Range<usize>, &'static str)>> {
    let mut edits = Vec::new();
    let mut given = false;
    for (index, line) in body.iter().enumerate() {
        if !line.contains(name) {
            continue;
        }
        let whole_line = 0..line.len();
        let ranges = code_ranges(line);
        let places = identifier_places(line, name, &ranges);
        // A note on it says what the register holds.
        if identifier_places(line, name, &[whole_line]).len() != places.len() {
            return None;
        }
        let reader = Reader::new(line, bools, variables);
        let declared = declares(line).filter(|(_, declared, _)| *declared == name);
        for at in places {
            let end = at + name.len();
            let before = reader.code(0..at);
            let after = reader.code(end..line.len());
            let statement = declared.is_some() || {
                let head = before.trim_end();
                let start = head.is_empty()
                    || head.ends_with(" else")
                    || head.trim_start() == "else"
                    || conditional(head);
                start && before.ends_with(' ')
            };
            if statement && after.starts_with(';') && declared.is_some() {
                continue;
            }
            if let Some(value) = after.strip_prefix(" = ").filter(|_| statement) {
                let from = end + 3;
                let until = from + value.find(';')?;
                let text = reader.code(from..until).trim_end();
                match text {
                    "0" | "0u" => edits.push((index, from..from + text.len(), "false")),
                    "1" | "1u" => edits.push((index, from..from + text.len(), "true")),
                    "true" | "false" => {}
                    _ => {
                        // More of the register than the result goes with
                        // the declaration, and no read is of it.
                        let (value, _) = reader.value(from + text.len())?;
                        let low = reader.code(from..value) == "(uint8_t)";
                        if value != from && !low {
                            return None;
                        }
                        given = true;
                    }
                }
                continue;
            }
            // A read.
            let path = before.ends_with(['.', '>', '&', '*']) && !before.ends_with("&& ")
                || after.starts_with(['.', '[', '('])
                || after.starts_with("->")
                || after.starts_with("++")
                || after.starts_with("--");
            let written = after.strip_prefix(' ').is_some_and(|after| {
                let operator = after.split(' ').next().unwrap_or("");
                operator.ends_with('=') && !matches!(operator, "==" | "!=" | "<=" | ">=")
            });
            if path || written || !whole && !before.ends_with("(uint8_t)") {
                return None;
            }
        }
    }
    given.then_some(edits)
}

/// Whether the value at `from` of the statement `line`, up to its `;`, is the
/// result of a function that returns `bool`.
pub(super) fn gives_bool(line: &str, from: usize, bools: &Bools) -> bool {
    let variables = BTreeSet::new();
    let reader = Reader::new(line, bools, &variables);
    let value = reader.code(from..line.len());
    let Some(length) = value.find(';').map(|end| value[..end].trim_end().len()) else {
        return false;
    };
    reader.value(from + length).is_some_and(|(start, kind)| {
        kind == Kind::Call && (start == from || reader.code(from..start) == "(uint8_t)")
    })
}

/// Whether all of `text` is a member, global or call known to be `bool`.
pub(super) fn is_bool(text: &str, bools: &Bools) -> bool {
    let variables = BTreeSet::new();
    let found = Reader::new(text, bools, &variables).value(text.len());
    found.is_some_and(|(start, _)| start == 0)
}

/// Whether `head` ends with the condition of an `if` that a statement
/// follows on its line.
fn conditional(head: &str) -> bool {
    let ranges = code_ranges(head);
    let line = head.trim_start();
    let line = line.strip_prefix("} ").unwrap_or(line);
    let line = line.strip_prefix("else ").unwrap_or(line);
    let open = head.len() - line.len() + 3;
    line.starts_with("if (") && closing(head, open, &ranges) == Some(head.len() - 1)
}
