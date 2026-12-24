//! Whether a place of the frame holds one object as long as the function uses
//! it ([`Context::stack_types`]). An optimizer gives objects of two blocks
//! one place, and a call that takes the other one may say no type: a C
//! function, `const void *`, a variadic argument, a pointer to a function. So
//! the class the calls state is that of the place only where
//!
//! - every use of its bytes, and every one that is given its address, runs
//!   after the constructor or the first call that states the class, and not
//!   after the destructor without a constructor in between,
//!   or its bytes come unchanged to the first call that states the class
//!   ([`reaches_claim`]), and
//! - no one is given the address without a type where no destructor shows
//!   when the object ends.
//!
//! Lines no way from the function's start leads to (the parts that only an
//! exception runs) say nothing.

use std::collections::{HashMap, HashSet};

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

#[derive(Debug, Clone)]
pub(super) struct Event {
    pub line: usize,
    /// Where on the line it happens: a call at the end of its arguments, a
    /// store at the end of the statement.
    pub at: usize,
    /// Each run of the line comes to it.
    pub sure: bool,
    pub what: What,
    /// The bytes of the frame it is about, from and to: those read or
    /// written, or those of the object of the type a call states. `None`
    /// where they are not known.
    pub bytes: Option<(i64, i64)>,
    pub access: Option<Access>,
}

/// A load or a store of bytes that are known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Access {
    pub store: bool,
    /// The type it is written with.
    pub ty: String,
}

const UNSEEN: u8 = 1;
const ALIVE: u8 = 2;
const ENDED: u8 = 4;

/// Whether `events`, all of one place, are of one object.
pub(super) fn one_object(place: (i64, i64), events: &mut [Event], order: &Lines) -> bool {
    events.sort_by_key(|event| (event.line, event.at));
    let mut by_line: HashMap<usize, Vec<Event>> = HashMap::new();
    for event in events.iter() {
        by_line.entry(event.line).or_default().push(event.clone());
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
        for (index, event) in events.iter().enumerate() {
            let outside = match event.what {
                What::Loose | What::Uses => UNSEEN | ENDED,
                What::Claims => ENDED,
                What::Begins | What::Ends | What::Base => 0,
            };
            if state & outside & ENDED != 0
                || state & outside != 0 && !reaches_claim(place, (*line, index), &by_line, order)
            {
                return false;
            }
            ends |= event.what == What::Ends;
            loose |= event.what == What::Loose;
            state = after(state, event);
        }
    }
    ends || !loose
}

/// Whether the bytes that the event `from` (its line, and its position among
/// those of the line) reads or writes before the object is known to be there
/// are the object's all the same: on every way on they come, as they are, to
/// a call that states a type they are a part of. The value is then that of
/// the member at the call. Between them no one else is given the place, no
/// other type and no other width reads or writes the bytes, and no
/// constructor runs, which would start with bytes of its own. A store may
/// give way to a later one of the same bytes, which has to come to the call
/// itself. A way out of the function, or round a loop, without the call is
/// none.
fn reaches_claim(
    place: (i64, i64),
    from: (usize, usize),
    by_line: &HashMap<usize, Vec<Event>>,
    order: &Lines,
) -> bool {
    let events = |line: usize| by_line.get(&line).map_or(&[][..], Vec::as_slice);
    let first = &events(from.0)[from.1];
    let (Some(own), Some(bytes)) = (&first.access, first.bytes) else {
        return false;
    };
    if bytes.0 < place.0 || bytes.1 > place.1 {
        return false;
    }
    // `Some(true)` at the call, `Some(false)` where the bytes are not its.
    let run = |events: &[Event]| {
        events.iter().find_map(|event| match event.what {
            What::Claims | What::Ends => {
                let whole = event
                    .bytes
                    .is_some_and(|(start, end)| start <= bytes.0 && bytes.1 <= end);
                (!whole || event.sure).then_some(whole)
            }
            What::Uses | What::Begins if event.access.is_some() => {
                let (start, end) = event.bytes?;
                if end <= bytes.0 || bytes.1 <= start {
                    return None;
                }
                let access = event.access.as_ref()?;
                if (start, end) != bytes || event.what == What::Begins {
                    Some(false)
                } else if access.store {
                    // What was read before is not what the call is given.
                    (!own.store || event.sure).then_some(own.store)
                } else {
                    (access.ty != own.ty).then_some(false)
                }
            }
            What::Uses | What::Begins | What::Base | What::Loose => Some(false),
        })
    };
    match run(&events(from.0)[from.1 + 1..]) {
        Some(found) => return found,
        None if order.ends(from.0) => return false,
        None => {}
    }
    // The lines the bytes come to the start of, each with the number of those
    // it is reached from.
    let mut reached: HashMap<usize, usize> = HashMap::new();
    let mut open: HashSet<usize> = HashSet::new();
    let mut work: Vec<usize> = order.next(from.0).collect();
    while let Some(line) = work.pop() {
        if reached.contains_key(&line) {
            continue;
        }
        reached.insert(line, 0);
        match run(events(line)) {
            Some(true) => {}
            Some(false) => return false,
            None => {
                if order.ends(line) {
                    return false;
                }
                open.insert(line);
                work.extend(order.next(line));
            }
        }
    }
    // Without a loop all of them can be taken away one after the other.
    for &line in &open {
        for next in order.next(line) {
            *reached.entry(next).or_default() += 1;
        }
    }
    let mut ready: Vec<usize> = reached
        .iter()
        .filter(|&(_, &count)| count == 0)
        .map(|(&line, _)| line)
        .collect();
    let mut taken = 0;
    while let Some(line) = ready.pop() {
        taken += 1;
        if !open.contains(&line) {
            continue;
        }
        for next in order.next(line) {
            if let Some(count) = reached.get_mut(&next) {
                *count -= 1;
                if *count == 0 {
                    ready.push(next);
                }
            }
        }
    }
    taken == reached.len()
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
    /// A load or a store of just `bytes` at `offset`.
    pub access: Option<Access>,
}

/// The type of each variable of the frame that `lines` declare, and of each
/// member of one: `local_28`, `local_28.field_8`.
pub(super) fn local_types<'l>(lines: impl Iterator<Item = &'l str>) -> HashMap<String, &'l str> {
    let mut structures: HashMap<&str, Vec<(&str, &str)>> = HashMap::new();
    let mut inside: Option<&str> = None;
    let mut types = HashMap::new();
    for line in lines {
        let line = line.trim();
        if let Some(name) = line.strip_suffix(" {")
            && name.starts_with("struct ")
        {
            inside = Some(name);
            continue;
        }
        if line.starts_with('}') {
            inside = None;
            continue;
        }
        let Some((ty, name)) = line
            .strip_suffix(';')
            .filter(|line| !line.contains([',', '=', '(', '"']))
            .and_then(|line| line.rsplit_once(' '))
        else {
            continue;
        };
        if let Some(structure) = inside {
            structures.entry(structure).or_default().push((ty, name));
        } else if name.starts_with("local_") {
            for (ty, field) in structures.get(ty).into_iter().flatten() {
                types.insert(format!("{name}.{field}"), *ty);
            }
            types.insert(name.to_owned(), ty);
        }
    }
    types
}

/// The mentions of the frame's bytes on `line` of the text: as `rsp - 0x28`,
/// as `local_28`, or by a variable of `held`, which has their address.
/// `types` are those of [`local_types`].
pub(super) fn mentions(
    index: usize,
    line: &SourceLine,
    held: &HashMap<&str, Vec<i64>>,
    types: &HashMap<String, &str>,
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
            let mut add = |offset: i64, end: usize, alone: bool| {
                let size = accessed(text, at, end);
                out.push(Mention {
                    line: index,
                    start: at,
                    at: happens(text, at, end, size.is_some()),
                    offset,
                    bytes: size,
                    reach: size.unwrap_or_else(|| length(text, at, end)),
                    access: alone.then(|| exact(text, at, end)).flatten(),
                });
            };
            if word == "rsp" {
                if let Some((offset, end)) = below(text, end) {
                    // Without an index before the constant.
                    let alone = text[at..end].split(' ').count() == 3;
                    add(offset, end, alone);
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
                    // `*(T*)&local_28` reads or writes a T.
                    let (size, access) = if taken {
                        (accessed(text, at - 1, end), exact(text, at - 1, end))
                    } else {
                        let whole = !text[end..].starts_with(['.', '[', '-']);
                        let ty = types.get(&text[at..end]).filter(|_| whole);
                        let size = ty.and_then(|ty| size(ty));
                        let access = size.zip(ty).map(|(_, ty)| Access {
                            store: stores(&text[end..]),
                            ty: (*ty).to_owned(),
                        });
                        (Some(size.unwrap_or(1)), access)
                    };
                    out.push(Mention {
                        line: index,
                        start: at,
                        at: happens(text, at, end, size.is_some()),
                        offset: within - offset,
                        bytes: size,
                        reach: size.unwrap_or_else(|| length(text, at, end)),
                        access,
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
                // `v1 + 8` is a place of its own.
                let added = text[end..].strip_prefix(" + ").and_then(|rest| {
                    let digits = rest.bytes().take_while(|&b| ident_byte(b)).count();
                    let value = i64::try_from(literal_value(&rest[..digits])?).ok()?;
                    Some((value, end + " + ".len() + digits))
                });
                let (within, end) = added.unwrap_or((0, end));
                for &offset in offsets {
                    add(offset.saturating_add(within), end, offsets.len() == 1);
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
    Some(size(cast[open + 1..].trim()).unwrap_or(1))
}

fn size(ty: &str) -> Option<i64> {
    i64::try_from(crate::classes::fields::spelling_bytes(ty)?).ok()
}

/// The load or store of `*(T*)(rsp - 0x28)` or `*(T*)v1`, the address at
/// `start..end`: only where nothing else is added to the address and the size
/// of the type is known.
fn exact(text: &str, start: usize, end: usize) -> Option<Access> {
    let (before, rest) = match text[..start].strip_suffix('(') {
        Some(before) if !before.ends_with('*') => (before, text[end..].strip_prefix(')')?),
        _ => (&text[..start], &text[end..]),
    };
    if rest.starts_with('[') || rest.starts_with("->") {
        return None;
    }
    let cast = before.strip_suffix("*)")?;
    let open = cast.rfind('(')?;
    let ty = cast[open + 1..].trim();
    if !cast[..open].ends_with('*') || cast[..open].ends_with("**") {
        return None;
    }
    size(ty)?;
    Some(Access {
        store: stores(rest),
        ty: ty.to_owned(),
    })
}

/// Whether what follows a place assigns to it: ` = `, ` += `, not ` == `.
fn stores(rest: &str) -> bool {
    let rest = rest.trim_start_matches(')').trim_start();
    let operator = rest.split(' ').next().unwrap_or_default();
    operator.ends_with('=') && !matches!(operator, "==" | "!=" | "<=" | ">=")
}

/// When the use at `start..end` of `text` happens: a store when the statement
/// ends, what is passed when the arguments end.
fn happens(text: &str, start: usize, end: usize, access: bool) -> usize {
    if access {
        return if stores(&text[end..]) {
            text.len()
        } else {
            start
        };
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
