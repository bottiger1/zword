//! Arrays on the stack that the function indexes itself, for the readable
//! view of a frame (`super::stack_objects`).
//!
//! `*(float*)(rsp - 0x5f + (uint64_t)i * 4 - 0x59)` in a loop that runs `i`
//! from 0 to 2 is an element of the three floats at `rsp - 0xb8`. An index
//! says nothing of the array it is for; only the values it can take do. So an
//! access is an array's here where all of them are known: from the loop
//! around it, from a choice of two constants, from a mask. The bytes they
//! cover are the array, and those of accesses that overlap are one. Its
//! elements are what the accesses read or write, and every other access of
//! the text to those bytes has to lie inside.
//!
//! With the index accesses gone, a frame may have no address left that
//! anything takes: then its arrays and slots are variables. Else they are
//! members of the frame's structure.

use std::collections::{BTreeMap, BTreeSet};

use super::scan::Scan;
use super::stack_floor::StackFacts;
use super::stack_locals;
use super::stack_objects::{self, Kind, hex};
use super::stack_types::{ObjectType, Scalar};
use crate::classes::fields::spelling_bytes;

/// The largest value a signed 32-bit integer has: up to it an integer keeps
/// its value whatever width and sign the text gives it.
const LARGEST: i64 = i32::MAX as i64;
/// The most bytes and lines looked at.
const MAX_ARRAY: i64 = 0x1000;
const MAX_LINES: usize = 4000;
/// What an array is called before the frame it is a member of is made.
const INDEXED: &str = "indexed_";
/// Definitions followed from one index at most.
const DEPTH: usize = 12;

/// One operand of a sum.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Term {
    /// `text * by`, the values of `text` from and up to.
    Scaled {
        text: String,
        by: i64,
        range: Option<(i64, i64)>,
        /// What every value of it is a multiple of.
        unit: i64,
        /// Whether `text` has to be in parentheses beside an operator.
        compound: bool,
    },
    /// `condition ? a : b`.
    Choice { condition: String, a: i64, b: i64 },
}

/// What an expression of the text is: a sum.
#[derive(Debug, Clone, Default)]
struct Value {
    terms: Vec<Term>,
    constant: i64,
    /// Whether the entry stack pointer is in the sum.
    stack: bool,
    /// Whether its type has 64 bits.
    wide: bool,
    /// For a pointer, the size of what it points at.
    step: Option<i64>,
    /// The variables that hold a stack address it is made of.
    through: BTreeSet<String>,
    /// The constant part of the stack addresses on the way.
    addresses: BTreeSet<i64>,
}

impl Term {
    fn range(&self) -> Option<(i64, i64)> {
        match self {
            Term::Scaled { by, range, .. } => {
                let (low, high) = (*range)?;
                let (low, high) = (low.checked_mul(*by)?, high.checked_mul(*by)?);
                Some((low.min(high), low.max(high)))
            }
            Term::Choice { a, b, .. } => Some((*a.min(b), *a.max(b))),
        }
    }

    fn times(&mut self, by: i64) -> Option<()> {
        match self {
            Term::Scaled { by: known, .. } => *known = known.checked_mul(by)?,
            Term::Choice { a, b, .. } => {
                *a = a.checked_mul(by)?;
                *b = b.checked_mul(by)?;
            }
        }
        Some(())
    }

    fn text(&self) -> &str {
        match self {
            Term::Scaled { text, .. } => text,
            Term::Choice { condition, .. } => condition,
        }
    }
}

impl Value {
    fn constant(constant: i64) -> Value {
        Value {
            constant,
            ..Value::default()
        }
    }

    fn of(term: Term) -> Value {
        Value {
            terms: vec![term],
            ..Value::default()
        }
    }

    /// The values of the sum beside the stack pointer.
    fn range(&self) -> Option<(i64, i64)> {
        let mut range = (self.constant, self.constant);
        for term in &self.terms {
            let (low, high) = term.range()?;
            range = (range.0.checked_add(low)?, range.1.checked_add(high)?);
        }
        Some(range)
    }

    /// What every value of the sum beside the stack pointer is a multiple of.
    fn unit(&self) -> i64 {
        self.terms
            .iter()
            .fold(self.constant, |unit, term| match term {
                Term::Scaled { by, unit: each, .. } => common(unit, by.saturating_mul(*each)),
                Term::Choice { a, b, .. } => common(common(unit, *a), *b),
            })
            .max(1)
    }

    /// The value, unless it is one its type may not hold as it is.
    fn settled(self) -> Option<Value> {
        (self.wide || self.within(LARGEST)).then_some(self)
    }

    fn within(&self, largest: i64) -> bool {
        self.range()
            .is_some_and(|(low, high)| low >= 0 && high <= largest)
    }

    fn times(mut self, by: i64) -> Option<Value> {
        if self.stack {
            return None;
        }
        self.constant = self.constant.checked_mul(by)?;
        for term in &mut self.terms {
            term.times(by)?;
        }
        Some(self)
    }

    fn plus(mut self, other: Value) -> Option<Value> {
        if self.stack && other.stack || self.step.is_some() && other.step.is_some() {
            return None;
        }
        self.constant = self.constant.checked_add(other.constant)?;
        for term in other.terms {
            let same = self
                .terms
                .iter_mut()
                .find_map(|known| match (known, &term) {
                    (
                        Term::Scaled { text, by, .. },
                        Term::Scaled {
                            text: other,
                            by: more,
                            ..
                        },
                    ) if text == other => Some((by, *more)),
                    _ => None,
                });
            match same {
                Some((by, more)) => *by = by.checked_add(more)?,
                None => self.terms.push(term),
            }
        }
        self.terms
            .retain(|term| !matches!(term, Term::Scaled { by: 0, .. }));
        self.stack |= other.stack;
        self.wide |= other.wide;
        self.step = self.step.or(other.step);
        self.through.extend(other.through);
        self.addresses.extend(other.addresses);
        if self.stack {
            self.addresses.insert(self.constant);
        }
        Some(self)
    }
}

/// The body of the function as the rules here read it.
pub(super) struct Body<'l> {
    /// Its lines without comments and what literals spell ([`Scan::code`]).
    pub code: Vec<String>,
    lines: &'l [String],
    /// The line of the `{` each line is inside, for the lines of the body.
    pub inside: Vec<Option<usize>>,
    /// The line of the `}` of each `{`.
    close: BTreeMap<usize, usize>,
    /// The identifiers whose address is taken.
    pub addressed: BTreeSet<String>,
    /// The types the declarations give the variables.
    pub types: BTreeMap<String, String>,
    /// The variables the body declares, which are the text's own. A name of
    /// the same form that is none of them is an object of the program: a
    /// global (`extern`), or what a parameter refers to.
    pub locals: BTreeSet<String>,
    /// The parameters that are no references.
    values: BTreeSet<String>,
    /// The members of the structures the text defines: offset and type.
    members: BTreeMap<String, BTreeMap<String, (i64, String)>>,
}

pub(super) fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The identifiers of `code` and where each starts.
pub(super) fn words(code: &str) -> impl Iterator<Item = (usize, &str)> {
    let bytes = code.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() {
            let start = at;
            while at < bytes.len() && word(bytes[at]) {
                at += 1;
            }
            if at > start {
                if !bytes[start].is_ascii_digit() {
                    return Some((start, &code[start..at]));
                }
            } else {
                at += 1;
            }
        }
        None
    })
}

/// The end of the bracket that opens at `open`.
pub(super) fn matching(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

fn constant(text: &str) -> Option<i64> {
    // `i + 1u` of an `int32_t` counter.
    let text = text.strip_suffix('u').unwrap_or(text);
    match text.strip_prefix("0x") {
        Some(digits) => i64::from_str_radix(digits, 16).ok(),
        None if text.bytes().next()?.is_ascii_digit() => text.parse().ok(),
        None => None,
    }
}

/// A type a cast or a declaration names.
pub(super) fn is_type(text: &str) -> bool {
    let statement = ["return", "goto", "else", "case"]
        .iter()
        .any(|word| text.split(' ').next() == Some(word));
    if statement {
        return false;
    }
    spelling_bytes(text).is_some()
        // `*v1 = 2;` declares nothing.
        || text.ends_with('*')
            && text.starts_with(char::is_alphabetic)
            && text
                .trim_end_matches(['*', ' '])
                .bytes()
                .all(|byte| word(byte) || byte == b' ' || byte == b':')
}

/// The size of what a pointer of type `text` points at.
fn pointee(text: &str) -> Option<i64> {
    let to = text.strip_suffix('*')?.trim_end();
    i64::try_from(spelling_bytes(to)?).ok()
}

/// The operators between spaces at the top level of `text`: where each
/// starts, itself, and how loosely it binds.
pub(super) fn operators(text: &str) -> Option<Vec<(usize, &str, u8)>> {
    let mut found = Vec::new();
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' => at = matching(text, at)?,
            b'"' | b'\'' | b')' | b']' | b',' | b';' | b'{' => return None,
            b' ' => {
                let end = text[at + 1..].find(' ').map(|end| at + 1 + end);
                let operator = end.map_or("", |end| &text[at + 1..end]);
                let binds = match operator {
                    "?" | ":" => 0,
                    "||" => 1,
                    "&&" => 2,
                    "|" => 3,
                    "^" => 4,
                    "&" => 5,
                    "==" | "!=" => 6,
                    "<" | ">" | "<=" | ">=" => 7,
                    "<<" | ">>" => 8,
                    "+" | "-" => 9,
                    "*" | "/" | "%" => 10,
                    _ if operator.contains('=') => return None,
                    _ => u8::MAX,
                };
                if binds != u8::MAX {
                    found.push((at + 1, operator, binds));
                    at += operator.len();
                }
            }
            _ => {}
        }
        at += 1;
    }
    Some(found)
}

/// Whether the value of `text` depends on nothing but its variables.
fn plain(text: &str) -> bool {
    !text.contains(['*', '[', '.', '"', '\''])
        && !text.contains("->")
        && words(text).all(|(at, name)| !text[at + name.len()..].starts_with('('))
}

impl<'l> Body<'l> {
    pub fn of(lines: &'l [String], declaration: usize) -> Option<Body<'l>> {
        let range = stack_objects::routine(lines, declaration);
        if range.end >= lines.len() || range.len() > MAX_LINES {
            return None;
        }
        let mut code = vec![String::new(); lines.len()];
        for at in range.clone() {
            code[at] = Scan::of(&lines[at]).code();
        }
        let mut inside = vec![None; lines.len()];
        let mut close = BTreeMap::new();
        let mut open: Vec<usize> = Vec::new();
        for at in range.clone() {
            let text = code[at].trim();
            if text.starts_with('}') {
                close.insert(open.pop()?, at);
            }
            inside[at] = open.last().copied();
            if text.ends_with('{') {
                open.push(at);
            }
        }
        if !open.is_empty() {
            return None;
        }
        let mut addressed = BTreeSet::new();
        for text in &code[range.clone()] {
            for (at, name) in words(text) {
                if text[..at].ends_with('&') {
                    addressed.insert(name.to_owned());
                }
            }
        }
        let mut body = Body {
            code,
            lines,
            inside,
            close,
            addressed,
            types: BTreeMap::new(),
            locals: BTreeSet::new(),
            values: BTreeSet::new(),
            members: BTreeMap::new(),
        };
        body.declared(declaration, range);
        body.structures(declaration);
        Some(body)
    }

    /// Reads the types of the parameters and the variables.
    fn declared(&mut self, declaration: usize, range: std::ops::Range<usize>) {
        let head = Scan::of(&self.lines[declaration]).code();
        if let (Some(open), Some(end)) = (head.find('('), head.rfind(')')) {
            for parameter in head[open + 1..end.max(open + 1)].split(',') {
                let parameter = parameter.trim();
                if self.declare(parameter).is_some()
                    && !parameter.contains('&')
                    && let Some((_, name)) = words(parameter).last()
                {
                    self.values.insert(name.to_owned());
                }
            }
        }
        for at in range {
            let text = self.code[at].trim().to_owned();
            let text = text.strip_prefix("for (").unwrap_or(&text);
            let declarator = text.split([';', '=']).next().unwrap_or("").trim_end();
            // `extern float *v5;` and `*v5 = 1.0f;` declare no variable.
            let own = !text.starts_with("extern ") && declarator.starts_with(char::is_alphabetic);
            let mut names = declarator.split(", ");
            let first = names.next().unwrap_or("");
            if let Some(spelled) = self.declare(first) {
                let base = spelled.trim_end_matches(['*', ' ']).to_owned();
                for name in names {
                    self.declare(&format!("{base} {name}"));
                }
                if own {
                    let declared = declarator.split(", ").filter_map(|name| words(name).last());
                    self.locals
                        .extend(declared.map(|(_, name)| name.to_owned()));
                }
            }
        }
    }

    /// Takes `T name` or `T *name` in, and gives the type.
    fn declare(&mut self, text: &str) -> Option<String> {
        let length = text.bytes().rev().take_while(|&byte| word(byte)).count();
        let (spelled, name) = text.split_at(text.len() - length);
        let spelled = spelled.trim_end();
        if name.is_empty() || !is_type(spelled) {
            return None;
        }
        // Two variables of one name are none of one type.
        let known = self
            .types
            .entry(name.to_owned())
            .or_insert_with(|| spelled.to_owned());
        if known != spelled {
            known.clear();
        }
        Some(spelled.to_owned())
    }

    /// Reads the structures whose members are named by their offsets.
    fn structures(&mut self, declaration: usize) {
        let mut open: Option<String> = None;
        for line in &self.lines[..declaration] {
            if line.starts_with("struct s_") && line.ends_with(" {") {
                open = Some(line.trim_end_matches(" {").to_owned());
            } else if line.starts_with('}') {
                open = None;
            } else if let Some(name) = &open
                && let Some(member) = line.trim().strip_suffix(';')
                && let Some((spelled, field)) = member.rsplit_once(' ')
            {
                let stars = field.len() - field.trim_start_matches('*').len();
                let (stars, field) = field.split_at(stars);
                let spelled = if stars.is_empty() {
                    spelled.to_owned()
                } else {
                    format!("{spelled} {stars}")
                };
                if let Some(offset) = field
                    .strip_prefix("field_")
                    .and_then(|offset| i64::from_str_radix(offset, 16).ok())
                {
                    self.members
                        .entry(name.clone())
                        .or_default()
                        .insert(field.to_owned(), (offset, spelled));
                }
            }
        }
    }

    fn encloses(&self, block: usize, line: usize) -> bool {
        block < line && self.close.get(&block).is_some_and(|&end| line < end)
    }

    /// Whether `block` starts a loop.
    fn repeats(&self, block: usize) -> bool {
        let text = self.code[block].trim();
        ["for (", "while (", "do {"]
            .iter()
            .any(|start| text.starts_with(start))
    }

    /// Whether `line` writes `name`.
    pub fn writes(&self, line: usize, name: &str) -> bool {
        let text = &self.code[line];
        words(text).any(|(at, found)| {
            let after = text[at + found.len()..].trim_start();
            found == name
                && (after.starts_with('=') && !after.starts_with("==")
                    || after.starts_with("++")
                    || after.starts_with("--")
                    || text[..at].ends_with("++")
                    || text[..at].ends_with("--")
                    || after.get(1..2) == Some("=")
                        && after.starts_with(['+', '-', '*', '/', '%', '&', '|', '^'])
                    || after.starts_with("<<=")
                    || after.starts_with(">>="))
        })
    }

    /// Whether other lines can jump to `line`.
    fn label(&self, line: usize) -> bool {
        self.code[line].trim_end().ends_with(':')
    }

    /// Whether `name` is what it was at the end of `from` when `to`, which
    /// runs after it, starts: nothing between writes it, and nothing in a
    /// loop that is around `to` alone.
    fn unchanged(&self, name: &str, from: usize, to: usize) -> bool {
        let mut end = to;
        let mut block = self.inside[to];
        while let Some(at) = block.filter(|&at| at > from) {
            if self.repeats(at) {
                end = self.close[&at] + 1;
            }
            block = self.inside[at];
        }
        !self.addressed.contains(name)
            && (from + 1..end).all(|line| !self.writes(line, name) && !self.label(line))
    }

    /// The line that gives `name` the value it has when `line` starts, and
    /// the expression.
    fn definition(&self, name: &str, line: usize) -> Option<(usize, &str)> {
        let at = (0..line).rev().find(|&at| self.writes(at, name))?;
        let around = match self.inside[at] {
            Some(block) => self.encloses(block, line),
            None => true,
        };
        if !around || !self.unchanged(name, at, line) {
            return None;
        }
        Some((at, self.given(at, name)?))
    }

    /// Whether only the statements that name the variable `name` write it:
    /// one the text declares, whose address nothing has. A global is written
    /// by calls and through pointers too.
    fn keeps(&self, name: &str) -> bool {
        (self.locals.contains(name) || self.values.contains(name)) && !self.addressed.contains(name)
    }

    /// What `line` gives `name` whenever it runs, and it alone.
    fn given(&self, line: usize, name: &str) -> Option<&str> {
        if !self.keeps(name) {
            return None;
        }
        let (left, right) = self.code[line].trim().split_once(" = ")?;
        let length = left.bytes().rev().take_while(|&byte| word(byte)).count();
        let (before, target) = left.split_at(left.len() - length);
        (target == name && (before.is_empty() || is_type(before.trim_end())))
            .then(|| right.strip_suffix(';'))?
    }

    /// The values `name` takes at `line` as the counter of a loop around it:
    /// from and up to, and what all are a multiple of.
    fn counter(&self, name: &str, line: usize) -> Option<(i64, i64, i64)> {
        let mut block = self.inside[line];
        while let Some(at) = block {
            let text = self.code[at].trim();
            let close = *self.close.get(&at)?;
            if !self.keeps(name) || (at..=close).any(|line| self.label(line)) {
                return None;
            }
            if text.starts_with("for (") && self.writes(at, name) {
                return (at + 1..=close)
                    .all(|line| !self.writes(line, name))
                    .then(|| self.for_range(text, name))
                    .flatten();
            }
            if (at + 1..close).any(|line| self.writes(line, name)) {
                return self.turned(at, close, name, line);
            }
            block = self.inside[at];
        }
        None
    }

    /// `for (i = 0; (int32_t)i < 3; i = i + 1) {`.
    fn for_range(&self, text: &str, name: &str) -> Option<(i64, i64, i64)> {
        let head = text.strip_prefix("for (")?.strip_suffix(") {")?;
        let mut parts = head.split(';').map(str::trim);
        let (start, test, step) = (parts.next()?, parts.next()?, parts.next()?);
        let (target, first) = start.split_once(" = ")?;
        if target.rsplit(' ').next()? != name {
            return None;
        }
        let first = constant(first)?;
        let step = step.strip_prefix(name)?.strip_prefix(" = ")?;
        let step = step.strip_prefix(name)?;
        let up = match step.strip_prefix(" + ") {
            Some(by) => constant(by)?,
            None => -constant(step.strip_prefix(" - ")?)?,
        };
        let (tested, operator, last) = test_of(test)?;
        let signed = tested.starts_with('(')
            || self
                .types
                .get(name)
                .is_some_and(|spelled| spelled == "int32_t");
        if tested.trim_start_matches("(int32_t)") != name
            || parts.next().is_some()
            || !(0..=LARGEST).contains(&first)
            || !(0..=LARGEST - 0x10000).contains(&last)
            || up.abs() > 0x10000
        {
            return None;
        }
        let (low, high) = match operator {
            "<" if up > 0 && first < last => Some((first, last - 1)),
            "<=" if up > 0 && first <= last => Some((first, last)),
            "!=" if up == 1 && first < last => Some((first, last - 1)),
            // Below zero an unsigned number is a large one.
            ">" if up == -1 && first > last => Some((last + 1, first)),
            ">=" if up == -1 && first >= last && (signed || last > 0) => Some((last, first)),
            "!=" if up == -1 && first > last => Some((last + 1, first)),
            _ => None,
        }?;
        Some((low, high, common(first, up)))
    }

    /// The only line of the loop `at..close` that writes `name`, in none of
    /// its inner blocks, and what it writes.
    fn step(&self, at: usize, close: usize, name: &str) -> Option<(usize, &str)> {
        let mut lines = (at + 1..close).filter(|&line| self.writes(line, name));
        let line = lines.next().filter(|&line| self.inside[line] == Some(at))?;
        if lines.next().is_some() {
            return None;
        }
        Some((line, self.given(line, name)?))
    }

    /// What each turn of the loop `at..close` adds to `name`, and the line
    /// that does.
    fn counts(&self, at: usize, close: usize, name: &str) -> Option<(usize, i64)> {
        let (line, value) = self.step(at, close, name)?;
        if let Some((from, by)) = stepped(value) {
            return (from == name).then_some((line, by));
        }
        // Through another variable, `v4 = v2 + 1; ...; v2 = v4;`.
        let (before, next) = self.step(at, close, value)?;
        let (from, by) = stepped(next)?;
        (before < line && from == name).then_some((line, by))
    }

    /// The values `name` takes at `line` in the loop `at..close`, each turn
    /// of which adds the same to it: `do { ...; v = v + 1; } while
    /// ((int32_t)v < 3);` or `while (true) { ...; v = v + 4; if (w == 1)
    /// break; w = w - 1; }`.
    fn turned(&self, at: usize, close: usize, name: &str, line: usize) -> Option<(i64, i64, i64)> {
        // What follows a `continue` is skipped.
        if (at + 1..close).any(|line| self.code[line].contains("continue;")) {
            return None;
        }
        let (at_step, by) = self.counts(at, close, name)?;
        let first = |name: &str| {
            let (_, value) = self.definition_before(at, name)?;
            constant(value).filter(|value| (0..=LARGEST / 2).contains(value))
        };
        let start = first(name)?;
        // The turns after the first, by one test in the loop's own block
        // that ends it.
        let turns = match self.code[at].trim() {
            "do {" => {
                let test = self.code[close].trim();
                let test = test.strip_prefix("} while (")?.strip_suffix(");")?;
                self.turns(at, close, close, test, true, &first)
            }
            "while (true) {" => (at + 1..close)
                .filter(|&line| self.inside[line] == Some(at))
                .find_map(|line| {
                    let test = self.code[line].trim();
                    let test = test.strip_prefix("if (")?.strip_suffix(") break;")?;
                    self.turns(at, close, line, test, false, &first)
                }),
            _ => None,
        }?;
        let start = if line > at_step { start + by } else { start };
        let end = turns.checked_mul(by)?.checked_add(start)?;
        let (low, high) = (start.min(end), start.max(end));
        (low >= 0 && high <= LARGEST).then(|| (low, high, common(start, by)))
    }

    /// How often the loop `at..close` turns again at most, where `test` at
    /// `line` is what it goes on for (`on`) or ends at.
    fn turns(
        &self,
        at: usize,
        close: usize,
        line: usize,
        test: &str,
        on: bool,
        first: &dyn Fn(&str) -> Option<i64>,
    ) -> Option<i64> {
        let (tested, operator, last) = test_of(test)?;
        let tested = tested.trim_start_matches("(int32_t)");
        if !(0..=0x10000).contains(&last) {
            return None;
        }
        // Its value at the first test and what each turn adds.
        let (value, by) = match self.counts(at, close, tested) {
            Some((step, by)) => (first(tested)? + if step < line { by } else { 0 }, by),
            // A variable given the counter's next value.
            None => {
                let (given, value) = self.step(at, close, tested)?;
                let (counter, more) = stepped(value)?;
                let (step, by) = self.counts(at, close, counter)?;
                if given > line {
                    return None;
                }
                let passed = if step < given { by } else { 0 };
                (first(counter)? + more + passed, by)
            }
        };
        if value < 0 {
            return None;
        }
        match (operator, on) {
            ("<", true) if by > 0 => Some(((last - value).max(0) + by - 1) / by),
            ("!=", true) | ("==", false) => {
                let left = last - value;
                (left % by == 0 && left / by >= 0).then_some(left / by)
            }
            _ => None,
        }
    }

    /// What `name` is when the loop at `at` starts.
    fn definition_before(&self, at: usize, name: &str) -> Option<(usize, &str)> {
        let from = (0..at).rev().find(|&line| self.writes(line, name))?;
        let around = match self.inside[from] {
            Some(block) => self.encloses(block, at),
            None => true,
        };
        let mut block = self.inside[at];
        while let Some(outer) = block.filter(|&outer| outer > from) {
            if self.repeats(outer) {
                return None;
            }
            block = self.inside[outer];
        }
        if !around || (from + 1..at).any(|line| self.label(line)) {
            return None;
        }
        Some((from, self.given(from, name)?))
    }

    /// What the variable `name` is when `line` starts.
    fn variable(&self, name: &str, line: usize, depth: usize) -> Option<Value> {
        let spelled = self.types.get(name).map(String::as_str);
        let pointer = spelled.is_some_and(|spelled| spelled.ends_with('*'));
        let wide = pointer || spelled.and_then(spelling_bytes) == Some(8);
        let known = |range, unit| Value {
            wide,
            step: spelled.and_then(pointee),
            ..Value::of(Term::Scaled {
                text: name.to_owned(),
                by: 1,
                range,
                unit,
                compound: false,
            })
        };
        if let Some((low, high, unit)) = self.counter(name, line) {
            return Some(known(Some((low, high)), unit));
        }
        let followed = (depth < DEPTH)
            .then(|| self.definition(name, line))
            .flatten()
            .and_then(|(at, text)| {
                let value = self.value(text, at, depth + 1)?;
                // A name the text does not declare is memory, which a call or
                // a store may change (`v1 = g_4028 & 3; f(); a[v1] = 9;`).
                let moves = value.terms.iter().all(|term| {
                    plain(term.text())
                        && words(term.text()).all(|(_, name)| {
                            is_type(name) || self.keeps(name) && self.unchanged(name, at, line)
                        })
                });
                let value = self.convert(value, spelled?)?;
                if moves {
                    return Some(value);
                }
                // The variable has the values all the same.
                let (range, unit) = (value.range()?, value.unit());
                (!value.stack).then(|| known(Some(range), unit))
            })
            .filter(|value| value.stack || value.range().is_some());
        match followed {
            Some(mut value) => {
                if value.stack {
                    value.through.insert(name.to_owned());
                }
                Some(value)
            }
            None => Some(known(None, 1)),
        }
    }

    /// `value` as the type `spelled`.
    fn convert(&self, mut value: Value, spelled: &str) -> Option<Value> {
        let pointer = spelled.ends_with('*');
        let bytes = if pointer {
            8
        } else {
            spelling_bytes(spelled).filter(|&bytes| bytes <= 8)?
        };
        if matches!(spelled, "float" | "double" | "bool") {
            return None;
        }
        value.step = None;
        if bytes == 8 {
            // Up to its largest value a 32-bit number keeps it.
            if !value.wide && !value.within(LARGEST) {
                return None;
            }
            value.wide = true;
            value.step = pointee(spelled);
            return Some(value);
        }
        value.wide = false;
        let largest = [0x7f, 0x7fff, 0, LARGEST][bytes as usize - 1];
        (!value.stack && value.within(largest)).then_some(value)
    }

    /// The sum `text` is when `line` starts; `None` where it is something
    /// else or nothing is known of it.
    fn value(&self, text: &str, line: usize, depth: usize) -> Option<Value> {
        let text = text.trim();
        // What it spells is not in `code`.
        if text.contains('"') {
            return None;
        }
        let operators = operators(text)?;
        let Some(loosest) = operators.iter().map(|&(_, _, binds)| binds).min() else {
            return self.operand(text, line, depth);
        };
        let split: Vec<(usize, &str)> = operators
            .iter()
            .filter(|&&(_, _, binds)| binds == loosest)
            .map(|&(at, operator, _)| (at, operator))
            .collect();
        let whole = |text: &str| self.value(text, line, depth);
        match (loosest, split.as_slice()) {
            (0, [(question, "?"), (colon, ":")]) => {
                let a = whole(&text[question + 1..*colon])?;
                let b = whole(&text[colon + 1..])?;
                if !a.terms.is_empty() || !b.terms.is_empty() || a.stack || b.stack {
                    return None;
                }
                Value {
                    wide: a.wide || b.wide,
                    ..Value::of(Term::Choice {
                        condition: text[..*question].trim().to_owned(),
                        a: a.constant,
                        b: b.constant,
                    })
                }
                .settled()
            }
            (5, [(at, _)]) => {
                let mask = constant(text[at + 1..].trim())?;
                let masked = text[..*at].trim();
                if !(0..=0x10000).contains(&mask) || words(masked).any(|(_, name)| name == "rsp") {
                    return None;
                }
                Some(Value::of(Term::Scaled {
                    text: text.split_whitespace().collect::<Vec<_>>().join(" "),
                    by: 1,
                    range: Some((0, mask)),
                    unit: 1 << mask.trailing_zeros().min(16),
                    compound: true,
                }))
            }
            (8, [(at, "<<")]) => {
                let by = constant(text[at + 2..].trim()).filter(|by| (0..16).contains(by))?;
                let value = whole(&text[..*at])?;
                Value {
                    step: None,
                    ..value.times(1 << by)?
                }
                .settled()
            }
            (9, _) => {
                let mut sum = whole(&text[..split[0].0])?;
                for (index, &(at, operator)) in split.iter().enumerate() {
                    let end = split.get(index + 1).map_or(text.len(), |&(at, _)| at);
                    let mut value = whole(&text[at + 1..end])?;
                    if operator == "-" {
                        if value.step.is_some() {
                            return None;
                        }
                        value = value.times(-1)?;
                    }
                    match (sum.step, value.step) {
                        (Some(step), None) => value = value.times(step)?,
                        (None, Some(step)) => sum = sum.times(step)?,
                        (None, None) => {
                            // Address arithmetic is in bytes.
                        }
                        _ => return None,
                    }
                    sum = sum.plus(value)?.settled()?;
                }
                Some(sum)
            }
            (10, _) if split.iter().all(|&(_, operator)| operator == "*") => {
                let mut product = whole(&text[..split[0].0])?;
                for (index, &(at, _)) in split.iter().enumerate() {
                    let end = split.get(index + 1).map_or(text.len(), |&(at, _)| at);
                    let value = whole(&text[at + 1..end])?;
                    let wide = product.wide || value.wide;
                    product = if value.terms.is_empty() && !value.stack {
                        product.times(value.constant)?
                    } else if product.terms.is_empty() && !product.stack {
                        value.times(product.constant)?
                    } else {
                        return None;
                    };
                    product.wide = wide;
                    product = product.settled()?;
                }
                Some(product)
            }
            _ => None,
        }
    }

    /// One operand: a cast, parentheses, a number or a variable.
    fn operand(&self, text: &str, line: usize, depth: usize) -> Option<Value> {
        if text.starts_with('(') {
            let close = matching(text, 0)?;
            let inner = &text[1..close];
            if close + 1 == text.len() {
                return self.value(inner, line, depth);
            }
            if !is_type(inner) {
                return None;
            }
            let value = self.operand(text[close + 1..].trim_start(), line, depth)?;
            return self.convert(value, inner);
        }
        if let Some(value) = text.strip_prefix('-').and_then(constant) {
            return (value <= LARGEST).then(|| Value::constant(-value));
        }
        if let Some(value) = constant(text) {
            return (value <= LARGEST).then(|| Value::constant(value));
        }
        if text == "rsp" {
            return Some(Value {
                stack: true,
                wide: true,
                ..Value::default()
            });
        }
        let name = !text.is_empty() && text.bytes().all(word);
        name.then(|| self.variable(text, line, depth))?
    }
}

/// The largest number both are a multiple of.
fn common(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.abs(), b.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.max(1)
}

/// `v + 4` or `v - 1`: the variable and what is added.
fn stepped(text: &str) -> Option<(&str, i64)> {
    let (name, by) = match text.split_once(" + ") {
        Some((name, by)) => (name, constant(by)?),
        None => {
            let (name, by) = text.split_once(" - ")?;
            (name, -constant(by)?)
        }
    };
    let whole = by != 0 && by.abs() <= 0x10000 && name.bytes().all(word);
    whole.then_some((name, by))
}

/// `(int32_t)i < 3`: the counter, the operator and the number.
fn test_of(test: &str) -> Option<(&str, &str, i64)> {
    let mut parts = test.split_whitespace();
    let found = (parts.next()?, parts.next()?, constant(parts.next()?)?);
    parts.next().is_none().then_some(found)
}

/// An access through an index.
#[derive(Debug, Clone)]
struct Site {
    line: usize,
    span: std::ops::Range<usize>,
    spelling: String,
    bytes: i64,
    value: Value,
    /// From the entry stack pointer: the first byte and the one past the
    /// last.
    start: i64,
    end: i64,
}

/// An array: its bytes, elements and name.
#[derive(Debug, Clone)]
struct Array {
    start: i64,
    end: i64,
    bytes: i64,
    object: ObjectType,
    /// Where the object starts, which the debug information may know better.
    at: i64,
}

/// The index `value` is in elements of `bytes` from `start`.
fn index(value: &Value, start: i64, bytes: i64) -> Option<String> {
    let exact = |number: i64| (number % bytes == 0).then(|| number / bytes);
    let mut constant = exact(value.constant - start)?;
    let mut added = Vec::new();
    let mut taken = Vec::new();
    for term in &value.terms {
        match term {
            Term::Scaled {
                text,
                by,
                unit,
                compound,
                ..
            } => {
                // `v1 / 4` for a variable that counts bytes.
                if by % bytes != 0 {
                    let parts = bytes / by.abs();
                    if bytes % by != 0 || unit % parts != 0 {
                        return None;
                    }
                    let text = if *compound {
                        format!("({text})")
                    } else {
                        text.clone()
                    };
                    let list = if *by > 0 { &mut added } else { &mut taken };
                    list.push(format!("{text} / {}", hex(parts)));
                    continue;
                }
                let by = exact(*by)?;
                let alone = value.terms.len() == 1 && by == 1 && constant == 0;
                let text = if *compound && !alone {
                    format!("({text})")
                } else {
                    text.clone()
                };
                let text = if by.abs() == 1 {
                    text
                } else {
                    format!("{text} * {}", hex(by.abs()))
                };
                if by > 0 { &mut added } else { &mut taken }.push(text);
            }
            Term::Choice { condition, a, b } => {
                let (mut a, mut b) = (exact(*a)?, exact(*b)?);
                if value.terms.len() == 1 {
                    a += constant;
                    b += constant;
                    constant = 0;
                    if a < 0 || b < 0 {
                        return None;
                    }
                    added.push(format!("{condition} ? {} : {}", hex(a), hex(b)));
                } else {
                    let least = a.min(b).min(0);
                    constant += least;
                    added.push(format!(
                        "({condition} ? {} : {})",
                        hex(a - least),
                        hex(b - least)
                    ));
                }
            }
        }
    }
    if constant > 0 {
        added.push(hex(constant));
    } else if constant < 0 {
        taken.push(hex(-constant));
    }
    if added.is_empty() {
        return taken.is_empty().then(|| "0".to_owned());
    }
    let mut text = added.join(" + ");
    for part in taken {
        text.push_str(" - ");
        text.push_str(&part);
    }
    Some(text)
}

impl Body<'_> {
    /// The accesses of `line` through an address made from the stack
    /// pointer that is no constant distance from it, or is in a variable.
    fn sites(&self, line: usize, out: &mut Vec<Site>) {
        let code = &self.code[line];
        let mut add = |span: std::ops::Range<usize>, spelling: &str, value: Value| {
            let Some(bytes) = spelling_bytes(spelling).and_then(|bytes| i64::try_from(bytes).ok())
            else {
                return;
            };
            let named = |term: &Term| words(term.text()).any(|(_, name)| name == "rsp");
            if !value.stack
                || value.terms.is_empty() && value.through.is_empty()
                || value.terms.iter().any(named)
            {
                return;
            }
            if let Some((low, high)) = value.range() {
                out.push(Site {
                    line,
                    span,
                    spelling: spelling.to_owned(),
                    bytes,
                    value,
                    start: low,
                    end: high.saturating_add(bytes),
                });
            }
        };
        for (star, _) in code.match_indices("*(") {
            let Some(close) = matching(code, star + 1) else {
                continue;
            };
            let Some(to) = code[star + 2..close].strip_suffix('*') else {
                continue;
            };
            let rest = &code[close + 1..];
            let (end, address) = if rest.starts_with('(') {
                let Some(end) = matching(code, close + 1) else {
                    continue;
                };
                (end + 1, &code[close + 2..end])
            } else {
                let length = rest.bytes().take_while(|&byte| word(byte)).count();
                (close + 1 + length, &rest[..length])
            };
            // `*(T*)p[1]` and `*(T*)p->x` are not of `p`.
            if code[end..].starts_with(['[', '.', '(']) || code[end..].starts_with("->") {
                continue;
            }
            if let Some(value) = self.value(address, line, 0) {
                add(star..end, to.trim_end(), value);
            }
        }
        for (at, name) in words(code) {
            let Some(spelled) = self
                .types
                .get(name)
                .filter(|spelled| spelled.ends_with('*'))
            else {
                continue;
            };
            let before = &code[..at];
            let after = &code[at + name.len()..];
            let to = spelled[..spelled.len() - 1].trim_end();
            // Any other sign before it is a cast's or a declaration's.
            let read = before.ends_with(['(', ' ', '!', '-', '~', ')', '[', '*']);
            if !read || self.definition(name, line).is_none() {
                continue;
            }
            if after.starts_with('[') && !before.ends_with('*') {
                let open = at + name.len();
                let value = matching(code, open).and_then(|close| {
                    let base = self.variable(name, line, 0)?;
                    let step = base.step?;
                    let index = self.value(&code[open + 1..close], line, 0)?;
                    Some((close + 1, base.plus(index.times(step)?)?))
                });
                if let Some((end, value)) = value {
                    add(at..end, to, value);
                }
            } else if let Some(member) = after.strip_prefix("->") {
                let length = member.bytes().take_while(|&byte| word(byte)).count();
                let end = at + name.len() + 2 + length;
                let field = self
                    .members
                    .get(to)
                    .and_then(|members| members.get(&member[..length]));
                if let Some((offset, spelled)) = field
                    && !code[end..].starts_with(['[', '.'])
                    && !before.ends_with('&')
                    && let Some(value) = self
                        .variable(name, line, 0)
                        .and_then(|value| value.plus(Value::constant(*offset)))
                {
                    add(at..end, spelled, value);
                }
            } else if before.ends_with('*')
                && !after.starts_with(['[', '.', '('])
                && (before.len() == 1 || before[..before.len() - 1].ends_with(['(', ' ', '!', '-']))
                && !self.is_declaration(line, at)
                && let Some(value) = self.variable(name, line, 0)
            {
                add(at - 1..at + name.len(), to, value);
            }
        }
    }

    /// Whether the name at `at` of `line` is the one the line declares.
    fn is_declaration(&self, line: usize, at: usize) -> bool {
        let before = self.code[line][..at].trim();
        !before.is_empty() && is_type(before) && before != "*"
    }

    /// The variables that hold a stack address, and the lines that give it
    /// to them.
    fn holders(&self) -> BTreeMap<String, BTreeSet<usize>> {
        let mut holders: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();
        let names: Vec<&String> = self.types.keys().collect();
        for name in names {
            for line in (0..self.code.len()).filter(|&line| self.writes(line, name)) {
                let Some((_, right)) = self.code[line].trim().split_once(" = ") else {
                    continue;
                };
                let value = right
                    .strip_suffix(';')
                    .and_then(|right| self.value(right, line, 0));
                if value.is_some_and(|value| value.stack) {
                    holders.entry(name.clone()).or_default().insert(line);
                }
            }
        }
        holders
    }
}

/// The arrays the accesses `sites` make up, each with its sites.
fn grouped(sites: &[Site]) -> Vec<(i64, i64, Vec<usize>)> {
    let mut order: Vec<usize> = (0..sites.len()).collect();
    order.sort_by_key(|&at| (sites[at].start, sites[at].end));
    let mut groups: Vec<(i64, i64, Vec<usize>)> = Vec::new();
    for at in order {
        let site = &sites[at];
        match groups.last_mut() {
            Some((_, end, members)) if site.start < *end => {
                *end = (*end).max(site.end);
                members.push(at);
            }
            _ => groups.push((site.start, site.end, vec![at])),
        }
    }
    groups
}

/// The array over `start..end` that `sites` access, if it agrees with
/// everything else the text says of its bytes.
fn array(
    start: i64,
    end: i64,
    sites: &[&Site],
    text: &Text,
    facts: &StackFacts,
    private_slots: &[i64],
) -> Option<Array> {
    let bytes = sites[0].bytes;
    if end > 0
        || end - start > MAX_ARRAY
        || end - start < 2 * bytes
        || private_slots
            .iter()
            .any(|&slot| slot + 8 > start && slot < end)
        || sites.iter().any(|site| {
            site.bytes != bytes
                || (site.start - start) % bytes != 0
                || index(&site.value, start, bytes).is_none()
        })
    {
        return None;
    }
    // Another access runs over no edge of it, and no address starts inside.
    let agrees = text.others.iter().all(|other| match &other.kind {
        Kind::Access { bytes, .. } => {
            let wide = bytes.unwrap_or(i64::MAX / 2);
            other.offset + wide <= start
                || other.offset >= end
                || other.offset >= start && other.offset + wide <= end
        }
        Kind::Address { reach, .. } => *reach <= start || *reach >= end,
        Kind::Register { .. } => true,
    });
    if !agrees {
        return None;
    }
    let near = facts
        .typed
        .range(..end)
        .next_back()
        .filter(|&(&at, object)| at + object.bytes > start);
    if let Some((&at, object)) = near {
        // The debug information's own array.
        let elements = object.variable.is_some()
            && at <= start
            && at + object.bytes >= end
            && (start - at) % bytes == 0
            && object.bytes % bytes == 0
            && (0..object.bytes / bytes).all(|element| {
                object
                    .scalars
                    .get(&(element * bytes))
                    .is_some_and(|scalar| {
                        scalar.bytes == bytes && scalar.path == format!("[{element}]")
                    })
            });
        return elements.then(|| Array {
            start,
            end,
            bytes,
            object: object.clone(),
            at,
        });
    }
    // The type most accesses have; of two a floating-point one, which no
    // copy of the bits has.
    let mut types: BTreeMap<&str, usize> = BTreeMap::new();
    for site in sites {
        *types.entry(&site.spelling).or_default() += 1;
    }
    for other in &text.others {
        if let Kind::Access {
            spelling,
            bytes: Some(wide),
        } = &other.kind
            && *wide == bytes
            && other.offset >= start
            && other.offset < end
        {
            *types.entry(spelling).or_default() += 1;
        }
    }
    let (spelled, _) = types
        .iter()
        .max_by_key(|&(spelled, count)| (*count, matches!(*spelled, "float" | "double")))?;
    let spelled = (*spelled).to_owned();
    let count = (end - start) / bytes;
    let name = format!("arr_{:x}", -start);
    let space = if spelled.ends_with('*') { "" } else { " " };
    let object = ObjectType {
        spelled: format!("{spelled} [{count}]"),
        bytes: end - start,
        scalars: (0..count)
            .map(|element| {
                (
                    element * bytes,
                    Scalar {
                        path: format!("[{}]", hex(element)),
                        spelled: spelled.clone(),
                        declared: None,
                        bytes,
                        enumeration: false,
                        qualified: false,
                        constants: Default::default(),
                    },
                )
            })
            .collect(),
        shared: Vec::new(),
        parts: Vec::new(),
        settled: false,
        variable: Some((
            name.clone(),
            format!("{spelled}{space}{name}[{}]", hex(count)),
        )),
        sole: false,
        bounded: false,
        counted: true,
        fixed: false,
    };
    Some(Array {
        start,
        end,
        bytes,
        object,
        at: start,
    })
}

/// The stack as the text names it beside the accesses found.
struct Text {
    others: Vec<stack_objects::Occurrence>,
}

/// `lines` with `sites` out of it and the variables of `dropped` too: the
/// accesses left.
fn others(
    body: &Body,
    declaration: usize,
    sites: &[Site],
    dropped: &BTreeSet<usize>,
) -> Vec<stack_objects::Occurrence> {
    let mut all = Vec::new();
    for line in stack_objects::routine(body.lines, declaration) {
        if !dropped.contains(&line) {
            stack_objects::occurrences(line, &body.code[line], &mut all);
        }
    }
    all.retain(|occurrence| {
        !sites
            .iter()
            .any(|site| site.line == occurrence.line && site.span.contains(&occurrence.span.start))
    });
    all
}

/// The arrays of the function in `lines`, what accesses them and the lines
/// that only make the addresses for it.
fn find(
    body: &Body,
    declaration: usize,
    facts: &StackFacts,
    private_slots: &[i64],
) -> Option<(Vec<Array>, Vec<Site>, BTreeSet<usize>, Text)> {
    let mut sites = Vec::new();
    for line in stack_objects::routine(body.lines, declaration) {
        body.sites(line, &mut sites);
    }
    if sites.is_empty() {
        return None;
    }
    // One inside another stays: its text goes with the outer one's index.
    let inner = |site: &Site| {
        sites.iter().any(|other| {
            other.line == site.line
                && other.span != site.span
                && other.span.start <= site.span.start
                && other.span.end >= site.span.end
        })
    };
    let mut kept: Vec<Site> = sites.iter().filter(|site| !inner(site)).cloned().collect();
    let holders = body.holders();
    loop {
        // A variable every use of which is one of the accesses goes; one
        // with another use stays, and so does every access through it.
        let mut gone: BTreeSet<&String> = kept
            .iter()
            .flat_map(|site| &site.value.through)
            .filter(|name| holders.contains_key(*name))
            .collect();
        loop {
            let lines: BTreeSet<usize> = gone
                .iter()
                .flat_map(|name| &holders[*name])
                .copied()
                .collect();
            let before = gone.len();
            gone.retain(|name| {
                (0..body.code.len()).all(|line| {
                    let text = &body.code[line];
                    lines.contains(&line)
                        || words(text).filter(|(_, found)| found == name).all(|(at, _)| {
                            text.trim_end().ends_with(';') && text[..at].trim().bytes().all(|byte| byte != b'(' && byte != b'=') && !body.writes(line, name) && body.is_declaration(line, at)
                                || kept
                                    .iter()
                                    .any(|site| site.line == line && site.span.contains(&at) && site.value.through.contains(*name))
                        })
                })
                // Nothing else is given to it.
                && (0..body.code.len()).all(|line| !body.writes(line, name) || holders[*name].contains(&line))
            });
            if gone.len() == before {
                break;
            }
        }
        let dropped: BTreeSet<usize> = gone
            .iter()
            .flat_map(|name| &holders[*name])
            .copied()
            .collect();
        let gone: BTreeSet<String> = gone.into_iter().cloned().collect();
        let count = kept.len();
        kept.retain(|site| site.value.through.iter().all(|name| gone.contains(name)));
        let text = Text {
            others: others(body, declaration, &kept, &dropped),
        };
        let mut arrays = Vec::new();
        let mut stays = BTreeSet::new();
        for (start, end, members) in grouped(&kept) {
            let inside: Vec<&Site> = members.iter().map(|&at| &kept[at]).collect();
            match array(start, end, &inside, &text, facts, private_slots) {
                Some(array) => arrays.push(array),
                None => stays.extend(members),
            }
        }
        if kept.is_empty() {
            return None;
        }
        if stays.is_empty() && kept.len() == count {
            return Some((arrays, kept, dropped, text));
        }
        let mut at = 0;
        kept.retain(|_| {
            at += 1;
            !stays.contains(&(at - 1))
        });
    }
}

/// [`stack_objects::apply`] with the arrays of the frame.
pub(super) fn apply(
    lines: &mut Vec<String>,
    declaration: usize,
    facts: &StackFacts,
    private_slots: &[i64],
) -> stack_objects::Made {
    if lines.iter().any(|line| line.contains("rsp"))
        && let Some((text, made)) = with_arrays(lines, declaration, facts, private_slots)
    {
        *lines = text;
        return made;
    }
    stack_objects::apply(lines, declaration, facts, private_slots)
}

/// The saves of registers the unwind data names, by their line, with their
/// slots, and the registers. The function's own accesses all lie in arrays
/// or in slots, and what it hands on are whole objects, so nothing else
/// reads them but the return.
fn saves(
    body: &Body,
    sites: &[Site],
    text: &Text,
    facts: &StackFacts,
) -> (BTreeMap<usize, i64>, Vec<String>) {
    let mut found = BTreeMap::new();
    let mut registers = Vec::new();
    let known = text.others.iter().all(|other| match other.kind {
        Kind::Address {
            argument,
            base,
            reach,
        } => (argument || base) && reach == other.offset,
        Kind::Access { .. } => true,
        Kind::Register { .. } => false,
    });
    if !known {
        return (found, registers);
    }
    for (at, other) in text.others.iter().enumerate() {
        let Kind::Access {
            bytes: Some(bytes), ..
        } = other.kind
        else {
            continue;
        };
        let code = body.code[other.line].trim();
        let start = body.code[other.line].len() - body.code[other.line].trim_start().len();
        let Some(register) = body.code[other.line][other.span.end..]
            .trim_end()
            .strip_prefix(" = ")
            .and_then(|value| value.strip_suffix(';'))
            .filter(|_| other.span.start == start && !code.is_empty())
        else {
            continue;
        };
        let end = other.offset + bytes;
        let beside = |start: i64, stop: i64| stop <= other.offset || start >= end;
        let alone = text.others.iter().enumerate().all(|(index, one)| {
            index == at
                || match one.kind {
                    Kind::Access { bytes, .. } => {
                        beside(one.offset, one.offset + bytes.unwrap_or(i64::MAX / 2))
                    }
                    _ => beside(one.offset, one.offset + 1),
                }
        }) && sites.iter().all(|site| beside(site.start, site.end));
        // An address in it is where an index starts or an object does.
        let named = facts.addresses.range(other.offset..end).all(|address| {
            sites
                .iter()
                .any(|site| site.value.addresses.contains(address))
        });
        if alone
            && named
            && !body.types.contains_key(register)
            && facts.unwound.contains(&(other.offset, register.to_owned()))
        {
            found.insert(other.line, other.offset);
            registers.push(register.to_owned());
        }
    }
    (found, registers)
}

fn with_arrays(
    lines: &[String],
    declaration: usize,
    facts: &StackFacts,
    private_slots: &[i64],
) -> Option<(Vec<String>, stack_objects::Made)> {
    let body = Body::of(lines, declaration)?;
    let range = stack_objects::routine(lines, declaration);
    let elsewhere = lines[range.end..]
        .iter()
        .any(|line| words(line).any(|(_, name)| name == "rsp"));
    if elsewhere || !facts.variable.is_empty() {
        return None;
    }
    let (arrays, sites, mut dropped, text) = find(&body, declaration, facts, private_slots)?;
    // Whether every address made is one of the accesses': no other object
    // of the frame can reach a slot or be reached.
    let named: BTreeSet<i64> = sites
        .iter()
        .flat_map(|site| &site.value.addresses)
        .copied()
        .collect();
    let alone = facts.entered_by_call
        && !stack_locals::has_opaque(lines)
        && facts
            .addresses
            .iter()
            .all(|at| *at >= 0 || named.contains(at))
        && text.others.iter().all(|other| {
            matches!(other.kind, Kind::Access { bytes: Some(_), .. })
                && !(other.offset < 0
                    && stack_locals::address_taken(&body.code[other.line][..other.span.start]))
                || other.offset > 0 && !matches!(other.kind, Kind::Register { .. })
        });
    let (saves, registers) = saves(&body, &sites, &text, facts);
    dropped.extend(saves.keys());
    let private_slots: Vec<i64> = private_slots
        .iter()
        .copied()
        .chain(saves.into_values())
        .collect();
    let mut facts = facts.clone();
    let mut edits: Vec<(usize, std::ops::Range<usize>, String)> = Vec::new();
    let mut declared = Vec::new();
    let mut paths = Vec::new();
    for array in &arrays {
        let own = !array.object.counted;
        let name = array.object.name("");
        let (path, declaration) = if alone {
            let name = if own {
                name.clone()
            } else {
                format!("local_{:x}", -array.start)
            };
            let declaration = array
                .object
                .declaration("")
                .replace(&format!("{}[", array.object.name("")), &format!("{name}["));
            (name, declaration)
        } else {
            // Until the frame is there.
            (format!("{INDEXED}{:x}", -array.at), String::new())
        };
        if stack_objects::names(lines, &path) || !own && stack_objects::names(lines, &name) {
            return None;
        }
        for site in sites
            .iter()
            .filter(|site| site.start >= array.start && site.end <= array.end)
        {
            let index = index(&site.value, array.at, array.bytes)?;
            let element = format!("{path}[{index}]");
            let kept = array.object.scalars.get(&(array.start - array.at))?;
            let line = &lines[site.line];
            let text = if kept.spelled.replace(' ', "") == site.spelling.replace(' ', "") {
                element
            } else {
                format!("*({}*)&{element}", site.spelling)
            };
            // The index stands for itself: an access in it, or a note.
            if line.len() != body.code[site.line].len() {
                return None;
            }
            edits.push((site.line, site.span.clone(), text));
        }
        if alone {
            let mut vectors = false;
            for other in &text.others {
                let Kind::Access {
                    spelling,
                    bytes: Some(bytes),
                } = &other.kind
                else {
                    continue;
                };
                if other.offset < array.at || other.offset >= array.at + array.object.bytes {
                    continue;
                }
                if other.offset + bytes > array.at + array.object.bytes {
                    return None;
                }
                vectors |= *bytes >= 16;
                let line = &body.code[other.line];
                edits.push((
                    other.line,
                    other.span.clone(),
                    array.object.access(
                        &path,
                        other.offset - array.at,
                        (spelling, Some(*bytes)),
                        (&line[..other.span.start], &line[other.span.end..]),
                        stack_locals::needs_place(line, &other.span),
                    ),
                ));
            }
            let aligned = if vectors {
                " __attribute__((aligned(16)))"
            } else {
                ""
            };
            declared.push(format!("    {declaration}{aligned};"));
        } else {
            facts.typed.insert(array.at, array.object.clone());
            let local = if own {
                name.clone()
            } else {
                format!("local_{:x}", -array.start)
            };
            paths.push((path, name, local));
        }
    }
    edits.sort_by_key(|(line, span, _)| std::cmp::Reverse((*line, span.start)));
    if edits
        .windows(2)
        .any(|pair| pair[0].0 == pair[1].0 && pair[1].1.end > pair[0].1.start)
    {
        return None;
    }
    let mut out = lines.to_vec();
    for (line, span, text) in edits {
        out[line].replace_range(span, &text);
    }
    if alone {
        facts.addresses.retain(|&at| at >= 0);
    }
    for &line in dropped.iter().rev() {
        out.remove(line);
    }
    let mut made = stack_objects::apply(&mut out, declaration, &facts, &private_slots);
    if !alone {
        // An index may start from another variable's bytes.
        made.variables.clear();
    }
    let declaration = super::guesses::declaration(&out)?;
    let say = |out: &mut Vec<String>| {
        if !registers.is_empty()
            && let Some(at) = super::guesses::declaration(out)
        {
            super::private_stores::say_saved(out, at, &registers);
        }
    };
    if alone {
        for text in declared.into_iter().rev() {
            out.insert(declaration + 1, text);
        }
        stack_objects::settle_clauses(&mut out, &[]);
        say(&mut out);
        return Some((out, made));
    }
    // The frame has to be there, or its only object for it.
    if made.guessed == 0 {
        return None;
    }
    for (path, name, local) in paths {
        let to = if made.frame {
            format!("frame.{name}[")
        } else {
            format!("{local}[")
        };
        for line in &mut out[declaration..] {
            *line = line.replace(&format!("{path}["), &to);
        }
    }
    say(&mut out);
    Some((out, made))
}

#[cfg(test)]
#[path = "stack_arrays_tests.rs"]
mod tests;
