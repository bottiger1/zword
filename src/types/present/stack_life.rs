//! Whether a place of the frame holds one object as long as the function uses
//! it ([`Context::stack_types`]). An optimizer gives objects of two blocks
//! one place, and a call that takes the other one may say no type: a C
//! function, `const void *`, a variadic argument, a pointer to a function. So
//! the class the calls state is that of the place only where
//!
//! - every use of its bytes, and every one that is given its address, runs
//!   after the constructor or the first call that states the class, and not
//!   after the destructor without a constructor in between, and
//! - no one is given the address without a type where no destructor shows
//!   when the object ends.
//!
//! Lines no way from the function's start leads to (the parts that only an
//! exception runs) say nothing.

use std::collections::HashMap;

use super::stack::{stack_address, without_casts};
use super::{SourceLine, literal_value};
use crate::decompile::guesses::code_ranges;
use crate::types::places::{Lines, runs_whole};

/// What a line does with a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum What {
    /// The object starts there: its constructor, its table, or a call that
    /// returns it into the place.
    Begins,
    /// The address goes to a parameter of the class.
    Claims,
    /// Its destructor.
    Ends,
    /// The table of a base is stored: the start of an object, or what is left
    /// of one.
    Base,
    /// The address goes to where no type is stated.
    Loose,
    /// Bytes are read or written, or a member's address goes to a parameter
    /// of the member's type.
    Uses,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Event {
    pub line: usize,
    /// Where on the line it happens: a call at the end of its arguments, a
    /// store at the end of the statement.
    pub at: usize,
    /// Each run of the line comes to it.
    pub sure: bool,
    pub what: What,
}

const UNSEEN: u8 = 1;
const ALIVE: u8 = 2;
const ENDED: u8 = 4;

/// Whether `events`, all of one place, are of one object.
pub(super) fn one_object(events: &mut [Event], order: &Lines) -> bool {
    events.sort_by_key(|event| (event.line, event.at));
    let mut by_line: HashMap<usize, Vec<Event>> = HashMap::new();
    for event in events.iter() {
        by_line.entry(event.line).or_default().push(*event);
    }
    let Some(first) = order.first() else {
        return false;
    };
    // What the object may be as a run comes to each line.
    let mut before: HashMap<usize, u8> = HashMap::from([(first, UNSEEN)]);
    let mut work = vec![first];
    while let Some(line) = work.pop() {
        let mut state = before[&line];
        for event in by_line.get(&line).into_iter().flatten() {
            state = after(state, event);
        }
        for next in order.next(line) {
            let known = before.entry(next).or_default();
            if *known | state != *known {
                *known |= state;
                work.push(next);
            }
        }
    }
    let (mut ends, mut loose) = (false, false);
    for (line, events) in &by_line {
        let Some(&(mut state)) = before.get(line) else {
            continue;
        };
        for event in events {
            let outside = match event.what {
                What::Loose | What::Uses => UNSEEN | ENDED,
                What::Claims => ENDED,
                What::Begins | What::Ends | What::Base => 0,
            };
            if state & outside != 0 {
                return false;
            }
            ends |= event.what == What::Ends;
            loose |= event.what == What::Loose;
            state = after(state, event);
        }
    }
    ends || !loose
}

fn after(state: u8, event: &Event) -> u8 {
    let new = match event.what {
        What::Begins | What::Claims => ALIVE,
        What::Ends => ENDED,
        What::Base if state & ALIVE != 0 => ENDED,
        What::Base => ALIVE,
        What::Loose | What::Uses => return state,
    };
    if event.sure { new } else { state | new }
}

/// One mention of a place of the frame in the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Mention {
    pub line: usize,
    /// Where it starts in the line.
    pub start: usize,
    /// When it happens ([`Event::at`]).
    pub at: usize,
    pub offset: i64,
    /// The bytes read or written, `None` where the address goes on.
    pub bytes: Option<i64>,
    /// How many bytes from the offset on it is about at least: those, or the
    /// length the call is given with the address.
    pub reach: i64,
}

/// The mentions of the frame's bytes on `line` of the text: as `rsp - 0x28`,
/// as `local_28`, or by a variable of `held`, which has their address.
pub(super) fn mentions(
    index: usize,
    line: &SourceLine,
    held: &HashMap<&str, Vec<i64>>,
    out: &mut Vec<Mention>,
) {
    let text = line.text.as_str();
    let bytes = text.as_bytes();
    // The variable's uses are the address's.
    if let Some((target, value)) = text
        .trim()
        .strip_suffix(';')
        .and_then(|text| text.split_once(" = "))
        && !target.starts_with('*')
        && target
            .rsplit([' ', '*', ')'])
            .next()
            .is_some_and(|name| held.contains_key(name))
        && stack_address(without_casts(value)).is_some()
    {
        return;
    }
    for range in code_ranges(text) {
        let mut at = range.start;
        while at < range.end {
            if !ident_byte(bytes[at]) {
                at += 1;
                continue;
            }
            let end = (at..range.end)
                .find(|&end| !ident_byte(bytes[end]))
                .unwrap_or(range.end);
            let word = &text[at..end];
            let mut add = |offset: i64, end: usize| {
                let size = accessed(text, at, end);
                out.push(Mention {
                    line: index,
                    start: at,
                    at: happens(text, at, end, size.is_some()),
                    offset,
                    bytes: size,
                    reach: size.unwrap_or_else(|| length(text, at, end)),
                });
            };
            if word == "rsp" {
                if let Some((offset, end)) = below(text, end) {
                    add(offset, end);
                }
            } else if let Some(digits) = word.strip_prefix("local_")
                && let Ok(offset) = i64::from_str_radix(digits, 16)
            {
                let rest = &text[end..];
                let field = rest.strip_prefix(".field_").map(|rest| {
                    let length = rest.bytes().take_while(u8::is_ascii_hexdigit).count();
                    (
                        i64::from_str_radix(&rest[..length], 16).unwrap_or(0),
                        length,
                    )
                });
                let (within, end) = field.map_or((0, end), |(within, length)| {
                    (within, end + ".field_".len() + length)
                });
                let taken = at > 0 && bytes[at - 1] == b'&';
                let declared = !taken && text[end..].starts_with(';') && declares(text, at);
                if !declared {
                    out.push(Mention {
                        line: index,
                        start: at,
                        at: happens(text, at, end, !taken),
                        offset: within - offset,
                        bytes: (!taken).then_some(1),
                        reach: if taken { length(text, at, end) } else { 1 },
                    });
                }
            } else if let Some(offsets) = held.get(word)
                && !(text[end..].starts_with(" = ")
                    || text[end..].starts_with(';') && declares(text, at))
                && ![" == 0", " != 0"]
                    .iter()
                    .any(|test| text[end..].starts_with(test))
                && !(at > 0 && bytes[at - 1] == b'.')
            {
                for &offset in offsets {
                    add(offset, end);
                }
            }
            at = end;
        }
    }
}

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether what stands before `at` is only a type: `uint64_t v1;`.
fn declares(text: &str, at: usize) -> bool {
    let before = text[..at].trim();
    !before.is_empty()
        && before != "return"
        && before
            .bytes()
            .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*' | b':' | b','))
}

/// The offset `rsp` at the end `end` of the word is taken with, and where
/// that ends: the first constant subtracted from it, with an index before it
/// or not. `None` at or above the entry's.
fn below(text: &str, end: usize) -> Option<(i64, usize)> {
    let mut depth = 0i32;
    let rest = &text[end..];
    for (at, byte) in rest.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' | b';' if depth == 0 => return None,
            b'-' if depth == 0 && rest[..at].ends_with(' ') => {
                let digits = rest[at + 1..].trim_start();
                let length = digits.bytes().take_while(|&b| ident_byte(b)).count();
                let from = end + rest.len() - digits.len();
                return literal_value(&digits[..length])
                    .and_then(|value| i64::try_from(value).ok())
                    .map(|value| (-value, from + length));
            }
            _ => {}
        }
        if depth < 0 {
            return None;
        }
    }
    None
}

/// The bytes of `*(T*)(rsp - 0x28)`, `*(T*)v1` or `v1->x`, the address at
/// `start..end`; 1 where the size is not known.
fn accessed(text: &str, start: usize, end: usize) -> Option<i64> {
    if text[end..].starts_with("->") || text[end..].starts_with('[') {
        return Some(1);
    }
    let before = text[..start].strip_suffix('(').unwrap_or(&text[..start]);
    let cast = before.strip_suffix("*)")?;
    let open = cast.rfind('(')?;
    if !cast[..open].ends_with('*') {
        return None;
    }
    let bytes = crate::classes::fields::spelling_bytes(cast[open + 1..].trim());
    Some(
        bytes
            .and_then(|bytes| i64::try_from(bytes).ok())
            .unwrap_or(1),
    )
}

/// When the use at `start..end` of `text` happens: a store when the statement
/// ends, what is passed when the arguments end.
fn happens(text: &str, start: usize, end: usize, access: bool) -> usize {
    if access {
        let rest = text[end..].trim_start_matches(')');
        let rest = rest.trim_start();
        let stored = rest.starts_with("= ") || rest.get(1..3) == Some("= ");
        return if stored { text.len() } else { start };
    }
    call_end(text, end)
}

/// The length passed with the address at `start..end` of `text`: the literal
/// after it, or the last argument of `memcpy` and its like. 1 without one.
fn length(text: &str, start: usize, end: usize) -> i64 {
    let given = || {
        let (open, _) = call_around(text, end)?;
        let spans = super::call_arguments(text, open)?;
        let position = spans
            .iter()
            .position(|&(from, to)| from <= start && start < to)?;
        let copies = ["memcpy", "memmove", "memset"]
            .iter()
            .any(|name| text[..open].ends_with(name));
        let &(from, to) = spans.get(if copies { 2 } else { position + 1 })?;
        i64::try_from(literal_value(text[from..to].trim())?).ok()
    };
    given().unwrap_or(1).max(1)
}

/// The end of the arguments `at` lies among, the innermost ones.
pub(super) fn call_end(text: &str, at: usize) -> usize {
    call_around(text, at).map_or(text.len(), |(_, close)| close)
}

/// The parentheses of the innermost call `at` lies among the arguments of.
fn call_around(text: &str, at: usize) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    let mut from = at;
    loop {
        let mut depth = 0;
        let close = (from..bytes.len()).find(|&at| {
            match bytes[at] {
                b'(' => depth += 1,
                b')' if depth == 0 => return true,
                b')' => depth -= 1,
                _ => {}
            }
            false
        })?;
        depth = 0;
        let open = (0..close).rev().find(|&at| {
            match bytes[at] {
                b')' => depth += 1,
                b'(' if depth == 0 => return true,
                b'(' => depth -= 1,
                _ => {}
            }
            false
        });
        match open {
            Some(open) if calls(&text[..open]) => {
                return Some((open, close));
            }
            _ => from = close + 1,
        }
    }
}

/// Whether a parenthesis after `before` opens the arguments of a call: after
/// a name or `(*f)`, not after a cast.
fn calls(before: &str) -> bool {
    let Some(group) = before.strip_suffix(')') else {
        return before.bytes().next_back().is_some_and(ident_byte);
    };
    let Some(open) = group.rfind('(') else {
        return true;
    };
    let inner = &group[open + 1..];
    inner.starts_with('*')
        || !inner
            .bytes()
            .all(|byte| ident_byte(byte) || matches!(byte, b' ' | b'*' | b':'))
}

/// Whether each run of `text` comes to `at`.
pub(super) fn sure(text: &str, at: usize) -> bool {
    if runs_whole(text) {
        return true;
    }
    let code = text.trim_start();
    let Some(open) = ["if (", "while (", "} else if ("]
        .iter()
        .find(|word| code.starts_with(**word))
        .map(|word| text.len() - code.len() + word.len())
    else {
        return false;
    };
    let mut depth = 0;
    let close = text.as_bytes()[open..].iter().position(|byte| {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => return true,
            b')' => depth -= 1,
            _ => {}
        }
        false
    });
    close.is_some_and(|close| {
        let condition = &text[open..open + close];
        at <= open + close
            && !["&&", "||", " ? "]
                .iter()
                .any(|word| condition.contains(word))
    })
}

#[cfg(test)]
#[path = "stack_life_tests.rs"]
mod tests;
