//! The quiet view of stored pseudocode: the comments that repeat on almost
//! every function are left out when the text is shown, and the stored text,
//! its tokens and its metadata stay as they are.
//!
//! Left out: `/* arguments inferred */` after a call, the address comment
//! after a string literal, and the clauses of the `// assumes:` header that
//! nearly every function carries (the calling convention of calls with
//! inferred arguments, saves not shown, folded argument stores, stores
//! overwritten before a read, an intact stack cookie or canary). The
//! header keeps any other clause and is left out when none is left. Kept:
//! the per-argument marker `/*?*/`, `/* tail call */`, `/* forwarded */`
//! and every comment not named here. Comments are found beside the tokens
//! of a line, never inside a string literal.

use std::{borrow::Cow, ops::Range};

use super::{SourceLine, Unknown, tokens::TokenKind};

const ASSUMES: &str = "// assumes: ";
const ARGUMENTS_INFERRED: &str = " /* arguments inferred */";

/// A 64-bit value with only its low byte replaced, `(v1 & ~0xff) | 1`.
const LOW_BYTE_WRITTEN: &str = " & 0xffffffffffffff00) | ";

/// What the quiet view prints for one stored line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QuietLine {
    /// The line with these byte ranges left out (sorted, disjoint; empty
    /// when the line is shown as stored).
    Cut(Vec<Range<usize>>),
    /// The `// assumes:` header with only its unusual clauses, or `None`
    /// when every clause is a standard one and the line is left out.
    Header(Option<String>),
}

/// The quiet view of one stored line.
pub fn line(line: &SourceLine) -> QuietLine {
    match line.text.strip_prefix(ASSUMES) {
        Some(clauses) => QuietLine::Header(unusual(clauses)),
        None => QuietLine::Cut(cuts(line)),
    }
}

/// The `// assumes:` header with the clauses of `clauses` that are not
/// standard ones; `None` when none is left.
fn unusual(clauses: &str) -> Option<String> {
    let kept: Vec<&str> = clauses
        .split("; ")
        .filter(|clause| !clause.trim().is_empty() && !standard_clause(clause))
        .collect();
    (!kept.is_empty()).then(|| format!("{ASSUMES}{}", kept.join("; ")))
}

/// The quiet view of a stored line printed as stored (a sweep export):
/// `None` when the line is left out.
pub fn stored(line: &SourceLine) -> Option<Cow<'_, str>> {
    let cuts = match self::line(line) {
        QuietLine::Header(header) => return header.map(Cow::Owned),
        QuietLine::Cut(cuts) if cuts.is_empty() => return Some(Cow::Borrowed(&line.text)),
        QuietLine::Cut(cuts) => cuts,
    };
    let mut out = String::with_capacity(line.text.len());
    let mut last = 0;
    for cut in cuts {
        out.push_str(&line.text[last..cut.start]);
        last = cut.end;
    }
    out.push_str(&line.text[last..]);
    Some(Cow::Owned(out))
}

/// The quiet view of `shown`, the text another layer (annotations, types,
/// classes) made of the stored line `stored`; `None` when the line is left
/// out. Those layers replace names and types but never a comment, so each
/// comment left out is found in `shown` as the same occurrence of the same
/// text as in the stored line. A header is made of the clauses `shown` has:
/// a layer adds what its own text rests on, and drops what it no longer
/// does.
pub fn project(stored: &SourceLine, shown: &str) -> Option<String> {
    let cuts = match line(stored) {
        QuietLine::Header(_) => {
            return match shown.strip_prefix(ASSUMES.trim_end()) {
                Some(clauses) => unusual(clauses.trim_start()),
                None => Some(shown.to_owned()),
            };
        }
        QuietLine::Cut(cuts) => cuts,
    };
    let mut out = shown.to_owned();
    // From the last, so the earlier occurrences keep their places.
    for cut in cuts.iter().rev() {
        let comment = &stored.text[cut.clone()];
        let nth = stored.text[..cut.start].matches(comment).count();
        if let Some((at, _)) = out.match_indices(comment).nth(nth) {
            out.replace_range(at..at + comment.len(), "");
        }
    }
    Some(out)
}

/// What the `// partial:` line of a floating-point return value adds.
const LEFT_OUT: &str = "any code that only computes it is left out";

/// The comment in an arm that shows nothing below such a line.
const EMPTY_ARM: &str = "/* may compute the result left out, see `partial` */";

/// Say in each empty arm of the readable text `lines` whose `// partial:`
/// line says that code is left out that the arm may be such code:
/// `if (x > 0.0f) {`, `}`.
pub(super) fn mark_empty_arms(lines: &mut Vec<String>) {
    let left_out = |line: &String| line.starts_with("// partial: ") && line.contains(LEFT_OUT);
    let Some(header) = super::truth::header(lines) else {
        return;
    };
    if !lines[..header].iter().any(left_out) {
        return;
    }
    let mut at = header + 1;
    while at + 1 < lines.len() {
        let indent = lines[at].len() - lines[at].trim_start().len();
        if lines[at].ends_with('{')
            && lines[at + 1].trim_start().starts_with('}')
            && lines[at + 1].len() - lines[at + 1].trim_start().len() == indent
        {
            at += 1;
            lines.insert(at, format!("{}{EMPTY_ARM}", " ".repeat(indent + 4)));
        }
        at += 1;
    }
}

/// The line `// partial: <reason>` the quiet view prints first for a
/// partial decompilation: the first recorded reason, where it is, and how
/// many more reasons there are.
pub fn partial_line(first: &Unknown, more: usize) -> String {
    let reason = first.reason.lines().next().unwrap_or_default();
    let mut text = format!("// partial: {reason}");
    if let Some(address) = first.address {
        text.push_str(&format!(" (at {address:#x})"));
    }
    // What the text leaves out with it: nothing shown needs the code that
    // only computes the value, so that code is not shown either.
    if first.reason == super::listing::issue_reason(super::hir::IssueKind::FloatReturnNotRendered) {
        text.push_str("; ");
        text.push_str(LEFT_OUT);
    }
    if more > 0 {
        text.push_str(&format!("; {more} more"));
    }
    text
}

/// Whether a clause of the `// assumes:` header is one nearly every
/// function of a stripped binary carries.
fn standard_clause(clause: &str) -> bool {
    clause.ends_with(" with inferred arguments")
        || (clause.starts_with("saves of ")
            && clause
                .ends_with(" not shown, assuming each call reaches only the objects it is handed"))
        || clause.ends_with(" shown only as the arguments of their calls")
        || clause.ends_with(" overwritten before any read not shown")
        || clause.starts_with("the stack cookie is intact: ")
        || clause.starts_with("the stack canary at fs:0x28 is intact")
        || clause == super::emit_text::DIRECTION_CLEAR
}

/// The comments of a line the quiet view leaves out, found in the text
/// between one token and the next.
fn cuts(line: &SourceLine) -> Vec<Range<usize>> {
    let text = line.text.as_str();
    let mut tokens: Vec<_> = line.tokens.iter().collect();
    tokens.sort_by_key(|token| token.start);
    let mut out = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        let start = token.start as usize;
        let end = start + usize::from(token.len);
        let next = tokens
            .get(index + 1)
            .map_or(text.len(), |next| next.start as usize);
        let Some(gap) = text.get(end..next.max(end)) else {
            continue;
        };
        let cut = match token.kind {
            // The readable view reads the note where a call passes a register
            // with only its low byte written (`guesses::byte_arguments`).
            TokenKind::Punct
                if text.get(start..end) == Some(")") && !text[..end].contains(LOW_BYTE_WRITTEN) =>
            {
                gap.starts_with(ARGUMENTS_INFERRED)
                    .then_some(ARGUMENTS_INFERRED.len())
            }
            TokenKind::String => address_comment(gap),
            _ => None,
        };
        if let Some(length) = cut {
            out.push(end..end + length);
        }
    }
    out
}

/// The length of ` /* 0x<hex> */` at the start of `gap`.
fn address_comment(gap: &str) -> Option<usize> {
    let rest = gap.strip_prefix(" /* 0x")?;
    let digits = rest.find(|c: char| !c.is_ascii_hexdigit())?;
    (digits > 0 && rest[digits..].starts_with(" */")).then(|| " /* 0x".len() + digits + " */".len())
}
