//! A printed line as tokens, for the rules of the readable view that ask
//! what a line reads, calls and names.
//!
//! String literals, character literals and comments are one opaque token
//! each: a name, a bracket or an operator in one is none of the code. And a
//! `(` is a call's unless it certainly is not: only one that stands where an
//! operand starts (a grouping, a cast), one behind a cast and one of a
//! keyword call nothing. A form this file does not know (`f<int>(x)`,
//! `C::operator-(x)`, `(*v1)(x)`) is a call.

use std::ops::Range;

use super::guesses::code_ranges;
use super::stack_arrays::{is_type, word};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    /// A name or a keyword.
    Word,
    Number,
    /// A string or character literal, with its quotes.
    Literal,
    Comment,
    /// `(` and `[`.
    Open,
    /// `)` and `]`.
    Close,
    /// One byte of anything else.
    Sign,
}

/// Words before a `(` that is their own, or before an operand.
const KEYWORDS: [&str; 10] = [
    "if", "while", "for", "switch", "return", "sizeof", "case", "else", "do", "alignof",
];

/// What the printer writes between two operands, with a space on each side.
const BINARY: [&str; 31] = [
    "+", "-", "*", "/", "%", "&", "|", "^", "<<", ">>", "<", ">", "<=", ">=", "==", "!=", "&&",
    "||", "=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "?", ":",
];

/// Words that do more than compute without a `(` to show it.
const ACTS: [&str; 9] = [
    "new",
    "delete",
    "throw",
    "asm",
    "__asm",
    "__asm__",
    "co_await",
    "co_yield",
    "co_return",
];

/// The tokens of a line, in their order.
pub(crate) struct Scan<'t> {
    text: &'t str,
    tokens: Vec<(Kind, Range<usize>)>,
}

impl<'t> Scan<'t> {
    pub(crate) fn of(text: &'t str) -> Scan<'t> {
        let bytes = text.as_bytes();
        let mut tokens = Vec::new();
        let opaque = |range: Range<usize>| {
            let comment = text[range.clone()].starts_with('/');
            (
                if comment {
                    Kind::Comment
                } else {
                    Kind::Literal
                },
                range,
            )
        };
        let mut done = 0;
        for code in code_ranges(text) {
            let mut at = done;
            // Literals and comments may touch one another.
            while at < code.start {
                let end = opaque_end(text, at).min(code.start);
                tokens.push(opaque(at..end));
                at = end;
            }
            while at < code.end {
                let start = at;
                at = letters_end(bytes, at);
                if at > start {
                    tokens.push((Kind::Word, start..at));
                    continue;
                }
                let kind = match bytes[at] {
                    byte if byte.is_ascii_digit() => {
                        while at < code.end && (word(bytes[at]) || bytes[at] == b'.') {
                            at += 1;
                        }
                        Kind::Number
                    }
                    byte => {
                        at += 1;
                        match byte {
                            b' ' | b'\t' => continue,
                            b'(' | b'[' => Kind::Open,
                            b')' | b']' => Kind::Close,
                            _ => Kind::Sign,
                        }
                    }
                };
                tokens.push((kind, start..at));
            }
            done = code.end;
        }
        let mut at = done;
        while at < text.len() {
            let end = opaque_end(text, at);
            tokens.push(opaque(at..end));
            at = end;
        }
        Scan { text, tokens }
    }

    /// The names and keywords of the code and where each starts.
    pub(crate) fn words(&self) -> impl Iterator<Item = (usize, &'t str)> + '_ {
        self.of_kind(Kind::Word)
            .map(|range| (range.start, &self.text[range]))
    }

    /// Where the comments stand.
    pub(crate) fn comments(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.of_kind(Kind::Comment)
    }

    /// Where the string and character literals stand, quotes included.
    pub(crate) fn literals(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        self.of_kind(Kind::Literal)
    }

    fn of_kind(&self, kind: Kind) -> impl Iterator<Item = Range<usize>> + '_ {
        (self.tokens.iter())
            .filter(move |(found, _)| *found == kind)
            .map(|(_, range)| range.clone())
    }

    /// The text byte for byte, with spaces for its comments and for what is
    /// between the quotes of a literal. A `//` stays, so that its line is
    /// none of code alone.
    pub(crate) fn code(&self) -> String {
        let mut code = self.text.as_bytes().to_vec();
        for (kind, range) in &self.tokens {
            match kind {
                Kind::Comment if self.text[range.clone()].starts_with("//") => {
                    code[range.start + 2..range.end].fill(b' ');
                }
                Kind::Comment => code[range.clone()].fill(b' '),
                Kind::Literal => {
                    code[range.clone()].fill(b' ');
                    code[range.start] = b'"';
                    code[range.end - 1] = b'"';
                }
                _ => {}
            }
        }
        String::from_utf8(code).unwrap_or_default()
    }

    fn shown(&self, token: usize) -> &'t str {
        &self.text[self.tokens[token].1.clone()]
    }

    /// The token before `token`, comments aside.
    fn before(&self, token: usize) -> Option<usize> {
        (0..token)
            .rev()
            .find(|&at| self.tokens[at].0 != Kind::Comment)
    }

    /// The bracket that the one at `token` belongs to.
    fn matching(&self, token: usize) -> Option<usize> {
        let (same, step) = match self.tokens[token].0 {
            Kind::Open => (Kind::Open, 1),
            Kind::Close => (Kind::Close, -1),
            _ => return None,
        };
        let mut depth = 0usize;
        let mut at = token;
        loop {
            match self.tokens.get(at)?.0 {
                kind if kind == same => depth += 1,
                Kind::Open | Kind::Close => {
                    depth -= 1;
                    if depth == 0 {
                        let pair = [self.shown(token), self.shown(at)];
                        let round = pair.iter().any(|bracket| ["(", ")"].contains(bracket));
                        let square = pair.iter().any(|bracket| ["[", "]"].contains(bracket));
                        return (round != square).then_some(at);
                    }
                }
                _ => {}
            }
            at = at.checked_add_signed(step)?;
        }
    }

    /// Whether the word at `token` is a member's name or one in a scope.
    fn of_another(&self, token: usize) -> bool {
        (self.before(token)).is_some_and(|before| {
            [".", ":", ">"].contains(&self.shown(before))
                && self.tokens[before].1.end == self.tokens[token].1.start
        })
    }

    /// Whether the word at `token` is a keyword whose `(` or operand
    /// follows.
    fn keyword(&self, token: usize) -> bool {
        self.tokens[token].0 == Kind::Word
            && KEYWORDS.contains(&self.shown(token))
            && !self.of_another(token)
    }

    /// Whether the brackets that close at `token` are a keyword's condition
    /// or a cast, so that an operand or a statement follows.
    fn leads(&self, token: usize) -> bool {
        let Some(open) = self.matching(token).filter(|_| self.shown(token) == ")") else {
            return false;
        };
        // `sizeof(x)` is an operand itself.
        if let Some(before) = self.before(open)
            && self.keyword(before)
            && !matches!(self.shown(before), "return" | "case" | "else" | "do")
        {
            return !matches!(self.shown(before), "sizeof" | "alignof");
        }
        let inner = self.tokens[open].1.end..self.tokens[token].1.start;
        is_type(self.text[inner].trim()) && self.starts(open)
    }

    /// Whether the name of an operator may end at `token`: `operator` stands
    /// before it in the same brackets. Its name has any sign, `,` too, and
    /// where it ends is not asked.
    fn of_operator(&self, token: usize) -> bool {
        let mut at = token;
        while let Some(before) = self.before(at) {
            match self.tokens[before].0 {
                Kind::Close => match self.matching(before) {
                    Some(open) => at = open,
                    None => return true,
                },
                Kind::Open => return false,
                Kind::Word if self.shown(before) == "operator" => return true,
                _ if self.shown(before) == ";" => return false,
                _ => at = before,
            }
        }
        false
    }

    /// Whether an operand certainly starts at `token`: a `(` there groups or
    /// casts. The printer writes a binary operator between two spaces and a
    /// unary one right before its operand.
    fn starts(&self, token: usize) -> bool {
        !self.of_operator(token) && self.follows_a_sign(token)
    }

    /// Whether what stands before `token` is certainly between two operands
    /// or before one, in code that names no operator.
    fn follows_a_sign(&self, token: usize) -> bool {
        let Some(before) = self.before(token) else {
            return true;
        };
        let (kind, range) = &self.tokens[before];
        match kind {
            Kind::Open => return true,
            Kind::Word => return self.keyword(before),
            Kind::Close => return self.leads(before),
            Kind::Number | Kind::Literal | Kind::Comment => return false,
            Kind::Sign => {}
        }
        if [",", ";", "{"].contains(&self.shown(before)) {
            return true;
        }
        // The signs that touch one another.
        let mut first = before;
        while first > 0
            && self.tokens[first - 1].0 == Kind::Sign
            && self.tokens[first - 1].1.end == self.tokens[first].1.start
        {
            first -= 1;
        }
        let run = &self.text[self.tokens[first].1.start..range.end];
        let apart = |one: usize, two: usize| self.tokens[one].1.end < self.tokens[two].1.start;
        if apart(before, token) {
            // `a + (b)`, or the label `case 1: (`.
            return run == ":" || BINARY.contains(&run) && first > 0 && apart(first - 1, first);
        }
        run.bytes().all(|sign| b"*&-!~+".contains(&sign))
            && !run.contains("++")
            && !run.contains("--")
            && self.follows_a_sign(first)
    }

    /// Where the code calls something, from the name or the pointer called
    /// to the closing bracket: every `(` that is not certainly a grouping's,
    /// a cast's or a keyword's, but for the functions `known`, which do
    /// nothing. `None` where a bracket has no other, or something runs that
    /// no `(` shows.
    pub(crate) fn calls(&self, known: &[&str]) -> Option<Vec<Range<usize>>> {
        let mut found = Vec::new();
        for (token, (kind, range)) in self.tokens.iter().enumerate() {
            match kind {
                Kind::Word if ACTS.contains(&self.shown(token)) => return None,
                Kind::Open => {}
                Kind::Close => {
                    self.matching(token)?;
                    continue;
                }
                _ => continue,
            }
            let close = self.matching(token)?;
            if self.shown(token) != "(" || self.starts(token) {
                continue;
            }
            let before = self.before(token)?;
            let start = match self.tokens[before].0 {
                // The brackets of the name `operator()`.
                Kind::Word if self.shown(before) == "operator" && close == token + 1 => continue,
                Kind::Word => {
                    if !self.of_another(before) && known.contains(&self.shown(before)) {
                        continue;
                    }
                    self.tokens[before].1.start
                }
                Kind::Close => self.tokens[self.matching(before)?].1.start,
                _ => range.start,
            };
            found.push(start..self.tokens[close].1.end);
        }
        Some(found)
    }

    /// Where a `(` opens that is not certainly a grouping's, a cast's or a
    /// keyword's.
    pub(crate) fn lists(&self) -> Vec<usize> {
        (self.tokens.iter().enumerate())
            .filter(|(token, _)| self.shown(*token) == "(" && !self.starts(*token))
            .map(|(_, (_, range))| range.start)
            .collect()
    }

    /// Whether the code calls nothing but the functions `known`, and steps
    /// nothing.
    pub(crate) fn acts_on_nothing(&self, known: &[&str]) -> bool {
        let code = self.code();
        !code.contains("++")
            && !code.contains("--")
            && self.calls(known).is_some_and(|calls| calls.is_empty())
    }
}

/// Where the name that starts at `at` ends, `at` where none does.
fn letters_end(bytes: &[u8], at: usize) -> usize {
    match bytes.get(at) {
        Some(byte) if byte.is_ascii_digit() => at,
        _ => name_end(bytes, at),
    }
}

/// Whether the byte at `at` is one of a name. A letter outside ASCII is,
/// itself or as the `\u{e9}` it is printed as.
pub(crate) fn in_name(bytes: &[u8], at: usize) -> bool {
    let before = &bytes[..at.min(bytes.len())];
    match bytes.get(at) {
        Some(b'\\') => bytes[at..].starts_with(b"\\u{"),
        Some(b'{') => before.ends_with(b"\\u"),
        Some(b'}') => {
            let digits = before.iter().rev().take_while(|b| b.is_ascii_hexdigit());
            before[..before.len() - digits.count()].ends_with(b"\\u{")
        }
        Some(&byte) => word(byte) || !byte.is_ascii(),
        None => false,
    }
}

/// Where the letters and digits of a name end that go on at `at`.
pub(crate) fn name_end(bytes: &[u8], at: usize) -> usize {
    (at..).find(|at| !in_name(bytes, *at)).unwrap_or(at)
}

/// Where the letters and digits of a name begin that end at `at`.
pub(crate) fn name_start(bytes: &[u8], at: usize) -> usize {
    let letters = (0..at).rev().take_while(|at| in_name(bytes, *at));
    at - letters.count()
}

/// Where the literal or comment that starts at `at` ends.
fn opaque_end(text: &str, at: usize) -> usize {
    if let Some(end) = super::guesses::literal_end(text, at) {
        return end;
    }
    let rest = &text[at..];
    match rest.strip_prefix("/*").and_then(|inner| inner.find("*/")) {
        Some(end) => at + 2 + end + 2,
        None => text.len(),
    }
}
