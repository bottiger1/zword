//! The `--readable` view of decompiled text (`zword decompile --readable`,
//! `zword sweep-export --readable`, MCP `decompile` with `readable`).
//!
//! Where the evidence allows more than one rendering, the default text
//! keeps the one that is exact whatever the source was. This view prints
//! the likelier one instead and marks every such guess with [`MARKER`]; a
//! line before the function's declaration gives the count. A guess only
//! picks among renderings the code allows: what a guess replaced is kept
//! in a `/*~ ... */` comment where it would otherwise be lost. It is
//! applied last, to the text every other layer and the quiet view wrote;
//! nothing is stored, and the default text does not change. (Not to be
//! confused with the readable declarations layer, which is part of the
//! stored text.)
//!
//! Candidates made here, from the shown text of a whole function:
//! - likely void: a function declared `uint64_t` that returns on some path
//!   with no value (`return;`: the return register holds its entry value
//!   or an unknown one there) and returns no constant on any other is
//!   declared `void /*~*/`. Its other returns keep their calls; a value
//!   without a call moves into a comment, `return /*~ v1 */;`.
//! - compare without NaNs: `islessgreater(a, b)` (an equality compare
//!   that does not test for unordered operands, as fast floating-point
//!   code compiles `!=`) prints `a != b /*~*/`, and `!islessgreater(a, b)`
//!   prints `a == b /*~*/`, unless the function also tests the same
//!   operands with `isunordered`.
//!
//! Other layers make guesses of their own in this mode (the class layer
//! types parameters and `this`); they hand their counts to [`apply`].

use std::collections::BTreeMap;
use std::ops::Range;

use serde_json::{Value, json};

/// The comment every guess carries.
pub const MARKER: &str = "/*~*/";

/// What the answer's `readable` object says about the marks.
pub const NOTE: &str = "--readable: each /*~*/ marks the likelier of the renderings the code \
     allows, chosen where the default text keeps the one that is exact whatever the source \
     was; /*~ ... */ holds what a guess replaced. Guesses are made on a whole function.";

/// A kind of guess.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Candidate {
    /// `void` for a function returning a value only on some paths.
    LikelyVoid,
    /// `a != b` / `a == b` for an equality compare without NaN checks.
    NoNanCompare,
    /// A parameter typed with the class its callers pass.
    ParameterClass,
    /// `this` of a function that stores one class's vtable in it.
    ConstructorClass,
    /// The first of several classes whose vtables hold the function.
    ClassCandidate,
}

impl Candidate {
    const ALL: [Self; 5] = [
        Self::LikelyVoid,
        Self::NoNanCompare,
        Self::ParameterClass,
        Self::ConstructorClass,
        Self::ClassCandidate,
    ];

    /// The key of the answer's `readable.candidates`.
    pub fn key(self) -> &'static str {
        match self {
            Self::LikelyVoid => "likely_void",
            Self::NoNanCompare => "no_nan_compare",
            Self::ParameterClass => "parameter_class",
            Self::ConstructorClass => "constructor_class",
            Self::ClassCandidate => "class_candidate",
        }
    }

    /// The words of the count line.
    fn label(self) -> &'static str {
        match self {
            Self::LikelyVoid => "likely void",
            Self::NoNanCompare => "compare without NaNs",
            Self::ParameterClass => "parameter class",
            Self::ConstructorClass => "constructor class",
            Self::ClassCandidate => "one of several classes",
        }
    }

    /// The candidate a `readable.candidates` key names.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|candidate| candidate.key() == key)
    }
}

/// The guesses made in one function's text, by kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Guesses {
    counts: BTreeMap<Candidate, usize>,
}

impl Guesses {
    pub fn add(&mut self, candidate: Candidate, count: usize) {
        if count > 0 {
            *self.counts.entry(candidate).or_default() += count;
        }
    }

    pub fn total(&self) -> usize {
        self.counts.values().sum()
    }

    pub fn count(&self, candidate: Candidate) -> usize {
        self.counts.get(&candidate).copied().unwrap_or(0)
    }

    /// The counts a `readable.candidates` (or class layer) object holds.
    pub fn from_json(value: &Value) -> Self {
        let mut guesses = Self::default();
        if let Some(object) = value.as_object() {
            for (key, count) in object {
                if let (Some(candidate), Some(count)) = (Candidate::from_key(key), count.as_u64()) {
                    guesses.add(candidate, count as usize);
                }
            }
        }
        guesses
    }

    /// `{"likely_void": 1, ...}`.
    pub fn candidates_json(&self) -> Value {
        Value::Object(
            self.counts
                .iter()
                .map(|(candidate, count)| (candidate.key().to_owned(), json!(count)))
                .collect(),
        )
    }

    /// The line printed before the declaration: `// guesses: 3 marked
    /// /*~*/ (likely void 1, compare without NaNs 2)`.
    pub fn count_line(&self) -> Option<String> {
        let total = self.total();
        if total == 0 {
            return None;
        }
        let parts: Vec<String> = self
            .counts
            .iter()
            .map(|(candidate, count)| format!("{} {count}", candidate.label()))
            .collect();
        Some(format!(
            "// guesses: {total} marked {MARKER} ({})",
            parts.join(", ")
        ))
    }
}

/// The readable view of a function's shown text `lines` (one entry per
/// line, without newlines). `whole` says the lines are the whole function;
/// guesses are made only then. `prior` are the guesses other layers made
/// in these lines. The count line goes before the declaration.
pub fn apply(lines: &mut Vec<String>, whole: bool, prior: &Guesses) -> Guesses {
    let mut guesses = prior.clone();
    if whole {
        let unordered = unordered_operands(lines);
        let mut compares = 0;
        for line in lines.iter_mut() {
            if let Some((text, count)) = no_nan_compares(line, &unordered) {
                *line = text;
                compares += count;
            }
        }
        guesses.add(Candidate::NoNanCompare, compares);
        guesses.add(Candidate::LikelyVoid, likely_void(lines));
    }
    if let Some(line) = guesses.count_line() {
        let at = declaration(lines).unwrap_or(0);
        lines.insert(at, line);
    }
    guesses
}

/// [`apply`] to the `pseudocode` of a decompile answer, after every other
/// layer: the guesses of the class layer come from `classes.readable`.
/// Adds the answer's `readable` object.
pub fn apply_answer(answer: &mut Value) {
    let Some(text) = answer["pseudocode"].as_str() else {
        return;
    };
    let whole = answer["offset"].as_u64().unwrap_or(0) == 0
        && answer.get("next_offset").is_none_or(Value::is_null)
        && answer["complete_text"] != false;
    let prior = Guesses::from_json(&answer["classes"]["readable"]);
    let mut lines: Vec<String> = text.split_terminator('\n').map(str::to_owned).collect();
    let guesses = apply(&mut lines, whole, &prior);
    if guesses.total() > 0 {
        let mut out = String::with_capacity(text.len() + 64);
        for line in &lines {
            out.push_str(line);
            out.push('\n');
        }
        answer["pseudocode"] = json!(out);
    }
    if answer.is_object() {
        let mut readable = json!({
            "guesses": guesses.total(),
            "candidates": guesses.candidates_json(),
            "marker": MARKER,
            "note": NOTE,
        });
        if !whole {
            readable["page"] = json!(
                "this page is part of a longer function: no guesses are made on it; ask for \
                 the whole function (a larger max_bytes) to see them"
            );
        }
        answer["readable"] = readable;
    }
}

/// The line of the function's declaration: the first line that starts a
/// definition (`T name(...) {`) at the left margin.
fn declaration(lines: &[String]) -> Option<usize> {
    lines.iter().position(|line| {
        !line.starts_with([' ', '\t', '/', '}'])
            && !line.starts_with("struct ")
            && !line.starts_with("union ")
            && !line.starts_with("typedef ")
            && !line.starts_with("extern ")
            && line.ends_with(") {")
            && line.contains('(')
    })
}

/// The byte ranges of `line` that are code: outside string and character
/// literals and comments. A `'` starts a character literal only where one
/// is spelled whole (`'a'`, `'\n'`); otherwise it is part of a name.
fn code_ranges(line: &str) -> Vec<Range<usize>> {
    let bytes = line.as_bytes();
    let mut ranges = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while at < bytes.len() {
        let skip_to = match bytes[at] {
            b'"' => {
                let mut end = at + 1;
                while end < bytes.len() && bytes[end] != b'"' {
                    end += if bytes[end] == b'\\' { 2 } else { 1 };
                }
                Some((end + 1).min(bytes.len()))
            }
            b'\'' => match (bytes.get(at + 1), bytes.get(at + 2), bytes.get(at + 3)) {
                (Some(b'\\'), Some(_), Some(b'\'')) => Some(at + 4),
                (Some(c), Some(b'\''), _) if *c != b'\\' && *c != b'\'' => Some(at + 3),
                _ => None,
            },
            b'/' if bytes.get(at + 1) == Some(&b'*') => Some(
                line[at + 2..]
                    .find("*/")
                    .map_or(bytes.len(), |end| at + 2 + end + 2),
            ),
            b'/' if bytes.get(at + 1) == Some(&b'/') => Some(bytes.len()),
            _ => None,
        };
        match skip_to {
            Some(end) => {
                if start < at {
                    ranges.push(start..at);
                }
                start = end;
                at = end;
            }
            None => at += 1,
        }
    }
    if start < bytes.len() {
        ranges.push(start..bytes.len());
    }
    ranges
}

fn in_code(ranges: &[Range<usize>], at: usize) -> bool {
    ranges.iter().any(|range| range.contains(&at))
}

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The places where the identifier `name` starts in the code of `line`.
fn identifier_places(line: &str, name: &str, ranges: &[Range<usize>]) -> Vec<usize> {
    line.match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| {
            in_code(ranges, at)
                && !line[..at].bytes().next_back().is_some_and(ident_byte)
                && !line[at + name.len()..]
                    .bytes()
                    .next()
                    .is_some_and(ident_byte)
        })
        .collect()
}

/// The index of the `)` that closes the `(` at `open`, skipping literals
/// and comments.
fn closing(line: &str, open: usize, ranges: &[Range<usize>]) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in line.bytes().enumerate().skip(open) {
        if !in_code(ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return (byte == b')').then_some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// The arguments between `open` and `close` (the call's parentheses),
/// split at top-level commas and trimmed.
fn arguments<'l>(
    line: &'l str,
    open: usize,
    close: usize,
    ranges: &[Range<usize>],
) -> Vec<&'l str> {
    let mut parts = Vec::new();
    let mut depth = 0usize;
    let mut start = open + 1;
    for (at, byte) in line.bytes().enumerate().take(close).skip(open + 1) {
        if !in_code(ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                parts.push(line[start..at].trim());
                start = at + 1;
            }
            _ => {}
        }
    }
    parts.push(line[start..close].trim());
    parts
}

/// Whether `text` has, outside brackets and literals, an operator that
/// binds no tighter than `!=` (so it needs parentheses as an operand).
fn loose_operator(text: &str) -> bool {
    let ranges = code_ranges(text);
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    for (at, &byte) in bytes.iter().enumerate() {
        if !in_code(&ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b'-' if bytes.get(at + 1) == Some(&b'>') => {}
            b'>' if at > 0 && bytes[at - 1] == b'-' => {}
            b'?' | b':' | b'=' | b'&' | b'|' | b'^' | b'<' | b'>' | b',' if depth == 0 => {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// The operand pairs (both orders) of every `isunordered(a, b)` in `lines`.
fn unordered_operands(lines: &[String]) -> Vec<(String, String)> {
    let mut pairs = Vec::new();
    for line in lines {
        if !line.contains("isunordered(") {
            continue;
        }
        let ranges = code_ranges(line);
        for at in identifier_places(line, "isunordered", &ranges) {
            let open = at + "isunordered".len();
            if line.as_bytes().get(open) != Some(&b'(') {
                continue;
            }
            let Some(close) = closing(line, open, &ranges) else {
                continue;
            };
            if let [a, b] = arguments(line, open, close, &ranges)[..] {
                pairs.push((a.to_owned(), b.to_owned()));
                pairs.push((b.to_owned(), a.to_owned()));
            }
        }
    }
    pairs
}

/// Whether the expression starting at `start` and ending at `end` of
/// `line` may be replaced by an `==`/`!=` comparison without parentheses.
fn bare_comparison_fits(line: &str, start: usize, end: usize) -> bool {
    let before = line[..start].trim_end();
    let after = line[end..].trim_start();
    let before_fits = before.ends_with('(')
        || before.ends_with("&&")
        || before.ends_with("||")
        || before.ends_with('?')
        || (before.ends_with(':') && !before.ends_with("::"))
        || before.ends_with(',')
        || before.ends_with("return")
        || (before.ends_with('=')
            && !before.ends_with("==")
            && !before.ends_with("!=")
            && !before.ends_with("<=")
            && !before.ends_with(">="));
    let after_fits = after.starts_with(')')
        || after.starts_with(';')
        || after.starts_with(',')
        || after.starts_with("&&")
        || after.starts_with("||")
        || after.starts_with('?')
        || (after.starts_with(':') && !after.starts_with("::"));
    before_fits && after_fits
}

/// `line` with each `islessgreater(a, b)` printed `a != b /*~*/` and each
/// `!islessgreater(a, b)` printed `a == b /*~*/`, and how many changed;
/// `None` when none did. Operands `unordered` tests are left alone.
fn no_nan_compares(line: &str, unordered: &[(String, String)]) -> Option<(String, usize)> {
    const NAME: &str = "islessgreater";
    if !line.contains(NAME) {
        return None;
    }
    let ranges = code_ranges(line);
    let mut text = line.to_owned();
    let mut count = 0;
    // From the last, so earlier places keep their offsets.
    for at in identifier_places(line, NAME, &ranges).into_iter().rev() {
        let open = at + NAME.len();
        if line.as_bytes().get(open) != Some(&b'(') {
            continue;
        }
        let Some(close) = closing(line, open, &ranges) else {
            continue;
        };
        let [a, b] = arguments(line, open, close, &ranges)[..] else {
            continue;
        };
        if a.is_empty() || b.is_empty() || unordered.iter().any(|(x, y)| x == a && y == b) {
            continue;
        }
        let negated = at > 0
            && line.as_bytes()[at - 1] == b'!'
            && !(at > 1 && matches!(line.as_bytes()[at - 2], b'!' | b'='));
        let start = if negated { at - 1 } else { at };
        let operand = |side: &str| {
            if loose_operator(side) {
                format!("({side})")
            } else {
                side.to_owned()
            }
        };
        let operator = if negated { "==" } else { "!=" };
        let comparison = format!("{} {operator} {}", operand(a), operand(b));
        let replacement = if bare_comparison_fits(line, start, close + 1) {
            format!("{comparison} {MARKER}")
        } else {
            format!("({comparison}) {MARKER}")
        };
        text.replace_range(start..close + 1, &replacement);
        count += 1;
    }
    (count > 0).then_some((text, count))
}

/// What a `return` of the body gives back.
enum Returned<'l> {
    Nothing,
    Constant,
    Value(&'l str),
}

/// The `return` statements of `line`: what each returns, and the byte
/// range of its expression.
fn returns(line: &str) -> Vec<(Returned<'_>, Range<usize>)> {
    let ranges = code_ranges(line);
    let mut found = Vec::new();
    for at in identifier_places(line, "return", &ranges) {
        let from = at + "return".len();
        // The statement ends at the first `;` of code outside brackets.
        let mut depth = 0usize;
        let mut end = None;
        for (position, byte) in line.bytes().enumerate().skip(from) {
            if !in_code(&ranges, position) {
                continue;
            }
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.saturating_sub(1),
                b';' if depth == 0 => {
                    end = Some(position);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = end else {
            continue;
        };
        let expression = line[from..end].trim();
        let returned = if expression.is_empty() {
            Returned::Nothing
        } else if constant(expression) {
            Returned::Constant
        } else {
            Returned::Value(expression)
        };
        found.push((returned, from..end));
    }
    found
}

/// Whether `expression` is an integer literal, perhaps cast, negated or
/// in parentheses.
fn constant(expression: &str) -> bool {
    let mut text = expression.trim();
    loop {
        if let Some(inner) = text
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
            && closing(text, 0, &code_ranges(text)) == Some(text.len() - 1)
        {
            text = inner.trim();
            continue;
        }
        // A cast `(T)x`.
        if text.starts_with('(')
            && let Some(end) = text.find(')')
            && text[1..end]
                .bytes()
                .all(|byte| ident_byte(byte) || byte == b' ' || byte == b'*')
            && end + 1 < text.len()
        {
            text = text[end + 1..].trim();
            continue;
        }
        if let Some(rest) = text.strip_prefix('-') {
            text = rest.trim();
            continue;
        }
        break;
    }
    let digits = text.strip_prefix("0x").unwrap_or(text);
    !text.is_empty()
        && if text.starts_with("0x") {
            !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit())
        } else {
            text.bytes().all(|byte| byte.is_ascii_digit())
        }
}

/// Whether `expression` may move into a comment: it calls nothing, writes
/// nothing and holds no comment.
fn commentable(expression: &str) -> bool {
    let bytes = expression.as_bytes();
    let calls = bytes.iter().enumerate().any(|(at, &byte)| {
        byte == b'(' && at > 0 && (ident_byte(bytes[at - 1]) || bytes[at - 1] == b')')
    });
    !calls
        && !expression.contains("/*")
        && !expression.contains("*/")
        && !expression.contains("++")
        && !expression.contains("--")
        && !expression.contains('"')
        && !expression.contains('\'')
        && !expression.match_indices('=').any(|(at, _)| {
            let previous = bytes.get(at.wrapping_sub(1)).copied();
            let next = bytes.get(at + 1).copied();
            !matches!(previous, Some(b'=' | b'!' | b'<' | b'>')) && next != Some(b'=')
        })
}

/// The likely-void guess on the whole function `lines`: 1 when made.
fn likely_void(lines: &mut [String]) -> usize {
    const TYPE: &str = "uint64_t ";
    let Some(at) = declaration(lines) else {
        return 0;
    };
    if !lines[at].starts_with(TYPE) {
        return 0;
    }
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return 0;
    };
    let body = at + 1..at + 1 + end;
    let mut nothing = false;
    for line in &lines[body.clone()] {
        for (returned, _) in returns(line) {
            match returned {
                Returned::Nothing => nothing = true,
                Returned::Constant => return 0,
                Returned::Value(_) => {}
            }
        }
    }
    if !nothing {
        return 0;
    }
    lines[at] = format!("void {MARKER} {}", &lines[at][TYPE.len()..]);
    for line in &mut lines[body] {
        let found = returns(line);
        let mut text = line.clone();
        for (returned, range) in found.into_iter().rev() {
            if let Returned::Value(expression) = returned
                && commentable(expression)
            {
                text.replace_range(range, &format!(" /*~ {expression} */"));
            }
        }
        *line = text;
    }
    1
}
