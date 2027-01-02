//! What a word of the frame holds where the text reads it back.
//!
//! A compiler that runs out of registers keeps a pointer in the frame:
//! `*(uint64_t*)(rsp - 0x80) = v1;` and later
//! `v1 = *(uint64_t*)(rsp - 0x80);`. The second line reads what the first one
//! wrote, or another write of the word, where every way to it passes one and
//! nothing else may write there: all of the text that names bytes of the word
//! reads or writes the whole of it, and no address the text takes in the frame
//! is at the word or below, from where an object may reach up to it.
//!
//! Of an address above the word nothing shows that the object it is of begins
//! there: `&x.link` leads to `x.own` before it (`container_of`, a cast from a
//! second base class). The text then says that it takes it to be so
//! ([`super::flow::BELOW`]).
//!
//! No word is known of a text whose code is entered or left another way: a
//! part, whose frame the code before it shares, and a function that goes on
//! after its handler of an exception, which may write to the frame.

use std::collections::{HashMap, HashSet};

use super::{operand, places::Lines};
use crate::classes::fields::spelling_bytes;

/// The steps all searches of one function may take.
const MAX_STEPS: usize = 1 << 20;

/// What a line does with the frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Seen {
    /// Reads `bytes` at an offset from the stack pointer at entry.
    Read { at: i64, bytes: i64 },
    /// Writes them, as the whole statement.
    Write { at: i64, bytes: i64 },
    /// Does something else there, or not on every run of the line.
    Other { at: i64, bytes: i64 },
    /// Takes the address.
    Address(i64),
    /// Takes one that is not a constant from the stack pointer.
    Computed,
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '$')
}

/// The places `code` names the stack pointer, each with the bytes of the
/// whole expression where it is an access.
pub(super) fn seen(code: &str) -> Vec<(std::ops::Range<usize>, Seen)> {
    let mut found = Vec::new();
    for (at, name) in code.match_indices("rsp") {
        let end = at + name.len();
        if code[..at].ends_with(|c| word(c) || c == '.' || c == '>')
            || code[end..].starts_with(word)
        {
            continue;
        }
        found.push(one(code, at, end).unwrap_or((at..end, Seen::Computed)));
    }
    found
}

fn one(code: &str, at: usize, mut end: usize) -> Option<(std::ops::Range<usize>, Seen)> {
    let mut offset = 0;
    let rest = &code[end..];
    for (sign, by) in [(" + ", 1), (" - ", -1)] {
        if let Some(rest) = rest.strip_prefix(sign) {
            let digits = rest.split(|c| !word(c)).next()?;
            offset = by * i64::try_from(operand::number(digits)?).ok()?;
            end += sign.len() + digits.len();
        }
    }
    let after = &code[end..];
    // Part of a larger sum or product.
    if [" + ", " - ", " * ", " & ", " | ", " ^ ", " << ", " >> "]
        .iter()
        .any(|sign| after.starts_with(sign))
        || [" + ", " - ", " * "]
            .iter()
            .any(|sign| code[..at].ends_with(sign))
    {
        return None;
    }
    // `*(T*)(rsp - 8)`
    let address = (at..end, Seen::Address(offset));
    let Some(before) = code[..at]
        .strip_suffix(")(")
        .filter(|_| after.starts_with(')'))
    else {
        return Some(address);
    };
    let Some(open) = before.rfind('(') else {
        return Some(address);
    };
    let (Some(spelled), Some(start)) = (
        before[open + 1..].strip_suffix('*'),
        code[..open].strip_suffix('*').map(str::len),
    ) else {
        return Some(address);
    };
    let bytes = i64::try_from(spelling_bytes(spelled.trim_end())?).ok()?;
    let whole = start..end + 1;
    let after = &code[whole.end..];
    let lead = &code[..start];
    let what = if lead.ends_with(['&', '+', '-']) {
        Seen::Other { at: offset, bytes }
    } else if after.trim_start().starts_with("= ") {
        if lead.trim().is_empty() {
            Seen::Write { at: offset, bytes }
        } else {
            Seen::Other { at: offset, bytes }
        }
    } else if ["++", "--"].iter().any(|sign| after.starts_with(sign))
        || after
            .split(' ')
            .nth(1)
            .is_some_and(|sign| sign.ends_with('=') && !["==", "!=", "<=", ">="].contains(&sign))
    {
        Seen::Other { at: offset, bytes }
    } else {
        Seen::Read { at: offset, bytes }
    };
    Some((whole, what))
}

/// The word of the frame that `code[range]` is, read as a whole.
pub(super) fn read(code: &str, range: &std::ops::Range<usize>) -> Option<i64> {
    seen(code).into_iter().find_map(|(whole, what)| match what {
        Seen::Read { at, bytes: 8 } if whole == *range => Some(at),
        _ => None,
    })
}

/// The word of the frame that the statement `code` writes, and where the
/// value starts.
pub(super) fn written(code: &str) -> Option<(i64, usize)> {
    seen(code).into_iter().find_map(|(whole, what)| match what {
        Seen::Write { at, bytes: 8 } => Some((at, whole.end + code[whole.end..].find('=')? + 1)),
        _ => None,
    })
}

/// The lines that write a word of the frame, and whether the text takes the
/// address of something above it.
pub(super) type Writers = (Vec<usize>, bool);

/// Whether a line of the text says that it is a part of a function, or that a
/// handler of an exception goes on in it.
pub(super) fn shared(text: &str) -> bool {
    let text = text.trim_start();
    text.starts_with("// inferred: registers it reads before writing hold")
        || text.starts_with("// part of ")
        || text.starts_with("// try region ")
        || text.starts_with("try {")
        || text.contains("__continue_in_body(")
}

/// For each of `reads`, a line and the word it reads, the lines that write
/// the word, where one of them does on every way to it.
pub(super) fn writers(
    codes: &[Option<String>],
    order: &Lines,
    reads: &HashSet<(usize, i64)>,
) -> HashMap<(usize, i64), Writers> {
    let mut all: Vec<(usize, Seen)> = Vec::new();
    for (line, code) in codes.iter().enumerate().skip(order.first()) {
        // A line that is not read may do anything.
        let Some(code) = code else {
            return HashMap::new();
        };
        all.extend(seen(code).into_iter().map(|(_, what)| (line, what)));
    }
    if all.iter().any(|(_, what)| *what == Seen::Computed) {
        return HashMap::new();
    }
    let mut before: Vec<Vec<usize>> = vec![Vec::new(); order.next().len()];
    for (line, next) in order.next().iter().enumerate() {
        for &next in next {
            if let Some(before) = before.get_mut(next) {
                before.push(line);
            }
        }
    }
    // The words nothing but whole reads and writes touches.
    let clean = |word: i64| {
        all.iter().all(|&(_, what)| match what {
            Seen::Read { at, bytes } | Seen::Write { at, bytes } => {
                (at, bytes) == (word, 8) || at >= word + 8 || at + bytes <= word
            }
            Seen::Other { at, bytes } => at >= word + 8 || at + bytes <= word,
            // An object of the function's frame ends below its return
            // address.
            Seen::Address(at) => at >= word + 8 || at < 0 && word >= 0,
            Seen::Computed => false,
        })
    };
    let words: HashSet<i64> = reads.iter().map(|&(_, word)| word).collect();
    let mut left = MAX_STEPS;
    let mut found = HashMap::new();
    for word in words.into_iter().filter(|&word| clean(word)) {
        let writes: HashSet<usize> = all
            .iter()
            .filter(|(_, what)| matches!(what, Seen::Write { at, .. } if *at == word))
            .filter_map(|(line, _)| line.checked_sub(order.first()))
            .collect();
        if writes.is_empty() {
            continue;
        }
        let above = all.iter().any(
            |&(_, what)| matches!(what, Seen::Address(at) if at > word && (at < 0) == (word < 0)),
        );
        for &(line, _) in reads.iter().filter(|&&(_, of)| of == word) {
            if (line.checked_sub(order.first()))
                .is_some_and(|at| written_before(at, &before, &writes, &mut left))
            {
                let mut writers: Vec<usize> = writes.iter().map(|at| at + order.first()).collect();
                writers.sort_unstable();
                found.insert((line, word), (writers, above));
            }
        }
    }
    found
}

/// Whether every way to `line` passes one of `writes`.
fn written_before(
    line: usize,
    before: &[Vec<usize>],
    writes: &HashSet<usize>,
    left: &mut usize,
) -> bool {
    let mut met = HashSet::new();
    let mut work = vec![line];
    while let Some(at) = work.pop() {
        let (Some(before), Some(now)) = (before.get(at), left.checked_sub(1 + before[at].len()))
        else {
            return false;
        };
        *left = now;
        // The first line runs first, whatever else leads to it.
        if at == 0 {
            return false;
        }
        work.extend(
            (before.iter().copied()).filter(|from| met.insert(*from) && !writes.contains(from)),
        );
    }
    true
}

#[cfg(test)]
#[path = "kept_words_tests.rs"]
mod tests;
