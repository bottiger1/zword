//! The `--readable` guess for a function's stack frame (`guesses`,
//! [`Candidate::StackFrame`](super::guesses::Candidate::StackFrame)).
//!
//! The default text keeps the frame bytes of a function that lets a frame
//! address go as memory, `*(uint64_t*)(rsp - 0x20)`: nothing bounds what a
//! pointer to one of them reaches. This view declares the frame as one
//! structure local instead, `struct frame_f frame /*~*/;`, from the lowest
//! stack pointer the function sets (`super::stack_floor`; lower where it
//! names bytes below it) up to the entry stack pointer, and spells every
//! frame byte the function names through it. A callee given a frame
//! address reaches only bytes above the stack pointer at its call, so
//! those are the frame's too. Every pointer the function
//! makes from the stack pointer then points into that one C object, however
//! it is stepped, kept or handed on, so every expression keeps its value
//! whatever the guess: the guess is only how the bytes are grouped and
//! named. No slot of such a frame is a local of its own: the object at an
//! address that went somewhere may be larger than the bytes this function
//! names, and reach the slot.
//!
//! A frame no address of which is made, and the bytes above the return
//! address (home slots and stack arguments), are variables instead
//! (`super::stack_locals`).
//!
//! The members are guessed from the function's own accesses. Each frame
//! address that is a whole call argument, a whole assigned value or the
//! start of an address computation without a constant starts
//! an object, `obj_<offset>`, which reaches over the bytes the function
//! accesses above it, below the next such address, each less than 8 bytes
//! past the last; objects that overlap are one. An object with accesses is
//! a structure of its own whose members `f_<offset>` are the bytes accessed;
//! one without is a byte array up to the next byte the function names, which
//! the frame's comment says is no proven size. Bytes accessed outside every
//! object are a member `slot_<offset>`; the rest is padding. A member has
//! the type of its accesses, or of the widest where they differ. Both
//! structures are packed, so
//! each member sits at its frame offset, and the frame is aligned as the
//! entry stack pointer is (8 below a multiple of 16).
//!
//! An array the function indexes itself is a member, or a variable, where
//! every value of the index is known (`super::stack_arrays`).
//!
//! An object whose type a callee's prototype gives (`super::stack_types`)
//! is a member of that type instead, `struct Point obj_28`, and its bytes
//! are its own members.
//!
//! Spellings: an access of a member's type at its offset is the member
//! (`frame.obj_28.f_8`, `frame.slot_18`); any other access is a cast of the
//! member (`(uint8_t)frame.slot_18`, `*(float*)&frame.slot_18`); a whole
//! address is
//! `&frame.obj_28` (or a member's address) as a call argument and
//! `(uint64_t)&frame.obj_28` elsewhere; an address with a constant added
//! elsewhere in its expression, which names no object it starts at, is
//! `((uint64_t)&frame + 0x10)`; and
//! any other use of the entry stack pointer is `((uint64_t)&frame + N)`,
//! its address relative to the frame.
//!
//! The landing pads printed after a function run in its frame. Where one
//! names bytes of it, the structure is declared for all of them together
//! (`with_landing_pads`), and each routine that names it says where it is:
//! `struct frame_f &frame = *(struct frame_f *)(rsp - 0x48);`. A function
//! with any other routine behind it that names stack bytes keeps the
//! default text.

use std::collections::{BTreeMap, BTreeSet};

use super::guesses::{MARKER, code_ranges, in_code};
use super::stack_floor::StackFacts;
use super::stack_locals::{self, Edits, Storage, storages};
use super::stack_types::Pointee;

/// The largest frame declared, in bytes.
const MAX_FRAME: i64 = 0x10000;
/// Bytes between two accesses of one object (padding before a member
/// aligned to 8) at most, plus one.
const GAP: i64 = 8;

#[derive(Debug, Clone)]
pub(super) enum Kind {
    /// `*(T*)(rsp - N)`: `bytes` is `None` for a type of unknown size.
    Access {
        spelling: String,
        bytes: Option<i64>,
    },
    /// `rsp - N` as a whole operand: `argument` when it is a whole call
    /// argument, `base` when it may start an object (a call argument or a
    /// whole assigned value).
    /// `reach` is the address plus the constants added to it in the rest
    /// of its expression (`rsp - 8 + i * 4 - 0x20` reaches `rsp - 0x28`).
    Address {
        argument: bool,
        base: bool,
        reach: i64,
    },
    /// Any other use of `rsp`: only the register is replaced. `reach` is
    /// the sum of the constants added to it in the rest of its expression.
    Register { reach: i64 },
}

#[derive(Debug, Clone)]
pub(super) struct Occurrence {
    pub line: usize,
    pub span: std::ops::Range<usize>,
    /// From the entry stack pointer.
    pub offset: i64,
    pub kind: Kind,
}

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The number at the start of `text` (`0x1c` or `8`) and its length.
pub(super) fn number(text: &str) -> Option<(i64, usize)> {
    let (digits, radix, skip) = match text.strip_prefix("0x") {
        Some(rest) => (rest, 16, 2),
        None => (text, 10, 0),
    };
    let length = digits
        .bytes()
        .take_while(|byte| byte.is_ascii_hexdigit())
        .count();
    if length == 0 || radix == 10 && !digits[..length].bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let value = i64::from_str_radix(&digits[..length], radix).ok()?;
    Some((value, skip + length))
}

/// `*(T*)(` ending `before`: the start of the `*` and `T`.
pub(super) fn dereference_before(before: &str) -> Option<(usize, String)> {
    let cast = before.strip_suffix('(')?.strip_suffix(')')?;
    let open = cast.rfind('(')?;
    let spelling = cast[open + 1..].trim();
    if spelling.contains(['(', ')']) {
        return None;
    }
    let star = open.checked_sub(1)?;
    if cast.as_bytes()[star] != b'*' {
        return None;
    }
    let pointee = spelling.strip_suffix('*')?.trim_end();
    (!pointee.is_empty()).then(|| (star, pointee.to_owned()))
}

/// `rest` of a line past the note `/* rcx=v1, r8? */` that ends a call's list:
/// it says what else the call may pass and is no part of the argument before.
fn past_note(rest: &str) -> &str {
    rest.trim_start()
        .strip_prefix("/* ")
        .and_then(|note| note.split_once("*/"))
        .filter(|(note, after)| note.ends_with("? ") && after.starts_with(')'))
        .map_or(rest, |(_, after)| after)
}

/// Whether the argument starting at `start` and ending at `end` is a whole
/// argument of a call, by name or through a pointer (`(*v1)(`).
pub(super) fn call_argument(code: &str, start: usize, end: usize) -> bool {
    argument_list(code, start, end)
        .is_some_and(|(callee, _)| called(callee) || symbolic_name(callee))
}

/// Whether that call names an operator or an instance of a template
/// ([`symbolic_name`]).
pub(super) fn symbolic_argument(code: &str, start: usize, end: usize) -> bool {
    argument_list(code, start, end)
        .is_some_and(|(callee, _)| !called(callee) && symbolic_name(callee))
}

/// Whether the argument at `span` of `line`, a pointer that `fits` the
/// parameters it says, needs no cast to an integer. The arguments of a
/// template's name fix the types of its parameters, so a pointer to anything
/// else does not compile there, and an operator is chosen by the type. A
/// callee whose name is an identifier is handed every address as it is.
pub(super) fn converts(
    line: &str,
    span: &std::ops::Range<usize>,
    facts: &StackFacts,
    fits: &dyn Fn(&Pointee) -> bool,
) -> bool {
    let Some((callee, index)) = argument_list(line, span.start, span.end) else {
        return true;
    };
    if called(callee) || !symbolic_name(callee) {
        return true;
    }
    parameter(callee, index, facts).is_some_and(fits)
}

/// What the parameter `index` of `callee`, the text before an argument list,
/// points to.
fn parameter<'a>(callee: &str, index: usize, facts: &'a StackFacts) -> Option<&'a Pointee> {
    let whole = |name: &str| {
        callee.strip_suffix(name).is_some_and(|before| {
            // `p->f(` is a member that holds a function.
            let part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':' | '.' | '>');
            !before.ends_with(part)
        })
    };
    let known = facts.taken.iter().filter(|(name, _)| whole(name));
    known
        .max_by_key(|(name, _)| name.len())
        .and_then(|(_, taken)| taken.get(index)?.as_ref())
}

/// `address`, the argument at `span` of `line` as it is spelled for a
/// callee whose name is an identifier, converted to the pointer that callee
/// takes where C++ does not do it. `fits`: whether it does. `room`: the bytes
/// known to be the object's from there on.
pub(super) fn given_as(
    address: String,
    line: &str,
    span: &std::ops::Range<usize>,
    facts: &StackFacts,
    fits: &dyn Fn(&Pointee) -> bool,
    room: i64,
) -> String {
    let name = address.strip_prefix('&').unwrap_or(&address);
    let one = |byte: u8| ident_byte(byte) || b".[]".contains(&byte);
    if !name.bytes().all(one) {
        return address;
    }
    let cast = argument_list(line, span.start, span.end)
        .filter(|(callee, _)| called(callee) && !callee.ends_with(')'))
        .and_then(|(callee, index)| parameter(callee, index, facts))
        .filter(|pointee| !fits(pointee))
        .and_then(|pointee| pointee.cast(room));
    cast.unwrap_or_default() + &address
}

/// Whether `callee`, before a `(`, ends with an identifier that is no keyword
/// or with a function pointer.
fn called(callee: &str) -> bool {
    if callee.ends_with(')') {
        return called_pointer(callee);
    }
    let name = callee
        .bytes()
        .rev()
        .take_while(|&byte| ident_byte(byte) || byte == b':' || byte == b'~')
        .count();
    let name = &callee[callee.len() - name..];
    !name.is_empty()
        && !matches!(
            name,
            "if" | "while" | "for" | "switch" | "return" | "sizeof"
        )
        // These take numbers.
        && !name.starts_with("_mm_set")
        && !name.starts_with("_mm_cvt")
}

/// What stands before the parentheses in which `[start, end)` is a whole
/// element of the list, and how many elements are before it: too many where
/// the name of a callee among those may have a comma of its own.
fn argument_list(code: &str, start: usize, end: usize) -> Option<(&str, usize)> {
    let bytes = code.as_bytes();
    if !past_note(&code[end..]).trim_start().starts_with([',', ')']) {
        return None;
    }
    let mut depth = 0usize;
    let (mut first, mut index, mut symbols) = (true, 0, 0);
    let mut at = start;
    while at > 0 {
        at -= 1;
        match bytes[at] {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth > 0 => depth -= 1,
            b'(' => {
                if first && !code[at + 1..start].trim().is_empty() {
                    return None;
                }
                // `name/*~*/(`: a marked name.
                let mut callee = code[..at].trim_end();
                while let Some(open) = callee.ends_with("*/").then(|| callee.rfind("/*")).flatten()
                {
                    callee = callee[..open].trim_end();
                }
                return Some((callee, index + symbols));
            }
            b'[' => return None,
            b'<' | b','
                if depth == 0 && at > 0 && ident_byte(bytes[at - 1]) && {
                    bytes[at] == b'<' || code[..at].ends_with("operator")
                } =>
            {
                if first {
                    return None;
                }
                symbols = usize::MAX / 2;
            }
            b',' if depth == 0 => {
                if first && !code[at + 1..start].trim().is_empty() {
                    return None;
                }
                first = false;
                index += 1;
            }
            _ => {}
        }
    }
    None
}

/// Whether `text` ends with the name of a function that no identifier ends:
/// an operator (`T::operator=`, `T::operator U *`) or an instance of a
/// template (`find<int>`). The printer has a space on each side of a binary
/// operator, so `v1 < v2 > (v3)` is neither.
fn symbolic_name(text: &str) -> bool {
    const OPERATORS: [&str; 38] = [
        "=", "==", "!=", "<", ">", "<=", ">=", "<<", ">>", "+", "-", "*", "/", "%", "&", "|", "^",
        "!", "~", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "&&", "||", "++",
        "--", "->", "->*", ",", "[]", "()",
    ];
    if let Some(at) = text.rfind("operator") {
        let after = &text[at + "operator".len()..];
        let whole = text[..at]
            .bytes()
            .last()
            .is_none_or(|byte| !ident_byte(byte));
        // A conversion: the type it gives, a pointer or a reference.
        let converts = after.starts_with(' ')
            && after.ends_with(['*', '&'])
            && after
                .bytes()
                .all(|byte| ident_byte(byte) || b" :<>,*&".contains(&byte));
        if whole && (OPERATORS.contains(&after) || converts) {
            return true;
        }
    }
    let bytes = text.as_bytes();
    if !text.ends_with('>') {
        return false;
    }
    let mut depth = 0usize;
    for at in (0..bytes.len()).rev() {
        match bytes[at] {
            b'>' => depth += 1,
            b'<' => {
                depth -= 1;
                if depth == 0 {
                    return at > 0 && ident_byte(bytes[at - 1]) && bytes[at + 1] != b' ';
                }
            }
            byte if ident_byte(byte) || b" :,*&".contains(&byte) => {}
            _ => return false,
        }
    }
    false
}

/// Whether `text` ends with a function pointer that is called, `(*v1)` or
/// `(**(uint64_t*)v1)`, and not a cast, which never starts with a `*`.
fn called_pointer(text: &str) -> bool {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate().rev() {
        match byte {
            b')' => depth += 1,
            b'(' => {
                depth -= 1;
                if depth == 0 {
                    return text[at + 1..].starts_with('*');
                }
            }
            _ => {}
        }
    }
    false
}

/// Whether `rsp - N` between `before` and `after` is a whole operand of
/// the operators around it.
fn whole_operand(before: &str, after: &str) -> bool {
    let before = super::guesses::before_mark(before).trim_end();
    let after = after.trim_start();
    let left = before.is_empty()
        || before.ends_with("return")
            && before[..before.len() - 6]
                .bytes()
                .last()
                .is_none_or(|byte| !ident_byte(byte))
        || (before.ends_with(['(', ',', '=', '+', '&', '|', '^', '<', '>', '?', ':', '{'])
            && !before.ends_with("->")
            && !before.ends_with("++"));
    let right = after.is_empty()
        || (after.starts_with([
            ')', ',', ';', '+', '-', '=', '!', '<', '>', '&', '|', '^', '?', ':', ']',
        ]) && !after.starts_with("->")
            && !after.starts_with("++")
            && !after.starts_with("--"));
    left && right
}

/// Whether `rsp - N` is the whole value assigned or initialised:
/// `= rsp - N;`.
fn assigned(before: &str, after: &str) -> bool {
    let before = before.trim_end();
    before.ends_with('=')
        && !["==", "!=", "<=", ">="]
            .iter()
            .any(|operator| before.ends_with(operator))
        && after.trim_start().starts_with(';')
}

/// The sum of the constants `+ N` and `- N` that are whole terms of the
/// expression `rest` continues, up to its end.
fn constants_added(rest: &str) -> i64 {
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut sum = 0i64;
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' | b',' | b';' | b'?' | b':' | b'=' if depth == 0 => break,
            b')' | b']' => depth -= 1,
            b'+' | b'-' if depth == 0 && rest[at + 1..].starts_with(' ') => {
                if let Some((value, length)) = number(&rest[at + 2..]) {
                    let end = rest[at + 2 + length..].trim_start();
                    if end.is_empty() || end.starts_with([')', ']', ',', ';', '+', '-']) {
                        let value = if bytes[at] == b'-' { -value } else { value };
                        sum = sum.saturating_add(value);
                    }
                }
            }
            _ => {}
        }
        at += 1;
    }
    sum
}

/// Where the constants `+ N` and `- N` are that are whole terms of the sum
/// `rest` continues, with their sum: none where something in it binds other
/// than a sum does.
pub(super) fn constant_terms(rest: &str) -> Vec<(std::ops::Range<usize>, i64)> {
    let bytes = rest.as_bytes();
    let mut depth = 0usize;
    let mut found = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth > 0 => depth -= 1,
            b')' | b']' | b',' | b';' => break,
            b'<' | b'>' | b'&' | b'|' | b'^' | b'=' | b'!' | b'?' | b':' | b'"' | b'/'
                if depth == 0 =>
            {
                // `v1->x` is an operand.
                if bytes[at] == b'>' && bytes[at - 1] == b'-' {
                    at += 1;
                    continue;
                }
                return Vec::new();
            }
            b'+' | b'-' if depth == 0 && at > 0 && bytes[at - 1] == b' ' => {
                if let Some(text) = rest[at + 1..].strip_prefix(' ')
                    && let Some((value, length)) = number(text)
                {
                    let end = &text[length..];
                    if end.is_empty() || end.starts_with([')', ']', ',', ';', ' ']) {
                        let next = end.trim_start();
                        if next.is_empty() || next.starts_with([')', ']', ',', ';', '+', '-']) {
                            let value = if bytes[at] == b'-' { -value } else { value };
                            found.push((at - 1..at + 2 + length, value));
                        }
                    }
                }
            }
            _ => {}
        }
        at += 1;
    }
    found
}

/// Whether the operand at `start..end` is a whole argument with conversions
/// to pointers before it: `(struct Tag *)(rsp - 0x18)`.
pub(super) fn converted_argument(line: &str, start: usize, end: usize) -> bool {
    let Some(before) = (line[end..].starts_with(')'))
        .then(|| line[..start].strip_suffix('('))
        .flatten()
    else {
        return false;
    };
    let mut first = before;
    while let Some(cast) = first.strip_suffix("*)") {
        let Some((rest, spelling)) = cast.rsplit_once('(') else {
            return false;
        };
        let word = |byte| ident_byte(byte) || b": *<>,".contains(&byte);
        if !spelling.bytes().all(word) {
            return false;
        }
        first = rest;
    }
    first.len() < before.len() && call_argument(line, first.len(), end + 1)
}

/// The uses of `rsp` in the code of `line`.
pub(super) fn occurrences(index: usize, line: &str, out: &mut Vec<Occurrence>) {
    let ranges = code_ranges(line);
    let bytes = line.as_bytes();
    for (start, _) in line.match_indices("rsp") {
        let end = start + 3;
        if !in_code(&ranges, start)
            || start > 0 && ident_byte(bytes[start - 1])
            || bytes.get(end).is_some_and(|&byte| ident_byte(byte))
        {
            continue;
        }
        let register = Occurrence {
            line: index,
            span: start..end,
            offset: 0,
            kind: Kind::Register {
                reach: constants_added(&line[end..]),
            },
        };
        let after = &line[end..];
        let signed = after
            .strip_prefix(" - ")
            .map(|rest| (-1, rest))
            .or_else(|| after.strip_prefix(" + ").map(|rest| (1, rest)));
        let Some((sign, rest)) = signed else {
            out.push(register);
            continue;
        };
        let Some((value, length)) = number(rest) else {
            out.push(register);
            continue;
        };
        let stop = end + 3 + length;
        if bytes.get(stop).is_some_and(|&byte| ident_byte(byte)) {
            out.push(register);
            continue;
        }
        let offset = sign * value;
        let before = &line[..start];
        if line[stop..].starts_with(')')
            && let Some((star, spelling)) = dereference_before(before)
        {
            // A pointer has one size, whatever it is to.
            let bytes = match spelling.ends_with('*') {
                true => Some(8),
                false => crate::classes::fields::spelling_bytes(&spelling)
                    .and_then(|bytes| i64::try_from(bytes).ok()),
            };
            out.push(Occurrence {
                line: index,
                span: star..stop + 1,
                offset,
                kind: Kind::Access { spelling, bytes },
            });
            continue;
        }
        let rest = past_note(&line[stop..]);
        if !whole_operand(before, rest) {
            out.push(register);
            continue;
        }
        // `(struct Tag *)(rsp - 0x18)` is given as `rsp - 0x18` is.
        let argument = converted_argument(line, start, stop) || call_argument(line, start, stop);
        out.push(Occurrence {
            line: index,
            span: start..stop,
            offset,
            kind: Kind::Address {
                argument,
                base: argument || assigned(before, rest),
                reach: offset + constants_added(rest),
            },
        });
    }
}

/// `line` with a space for each byte of its `/* */` comments.
pub(crate) fn without_comments(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut at = 0;
    for range in code_ranges(line) {
        // Strings are no code either, and stay.
        if line[at..range.start].starts_with("/*") {
            text.extend(std::iter::repeat_n(' ', range.start - at));
        } else {
            text.push_str(&line[at..range.start]);
        }
        text.push_str(&line[range.clone()]);
        at = range.end;
    }
    if line[at..].starts_with("/*") && line[at..].ends_with("*/") {
        text.extend(std::iter::repeat_n(' ', line.len() - at));
    } else {
        text.push_str(&line[at..]);
    }
    text
}

/// The function's own routine: the lines after its declaration up to its
/// closing brace.
pub(super) fn routine(lines: &[String], declaration: usize) -> std::ops::Range<usize> {
    let end = lines[declaration + 1..]
        .iter()
        .position(|line| line == "}")
        .map_or(lines.len(), |at| declaration + 1 + at);
    declaration + 1..end
}

/// Whether the code of `lines` names `name`.
pub(super) fn names(lines: &[String], name: &str) -> bool {
    lines.iter().any(|line| {
        let ranges = code_ranges(line);
        let bytes = line.as_bytes();
        line.match_indices(name).any(|(at, _)| {
            in_code(&ranges, at)
                && (at == 0 || !ident_byte(bytes[at - 1]))
                && bytes
                    .get(at + name.len())
                    .is_none_or(|&byte| !ident_byte(byte))
        })
    })
}

pub(super) fn hex(value: i64) -> String {
    if value < 10 {
        format!("{value}")
    } else {
        format!("{value:#x}")
    }
}

/// A frame offset (negative below the entry stack pointer) as a name part.
fn offset_name(offset: i64) -> String {
    if offset < 0 {
        format!("{:x}", -offset)
    } else {
        format!("p{offset:x}")
    }
}

/// The objects starting at `bases`: each over the accesses above it, below
/// the next base, each less than [`GAP`] past the last; overlapping ones
/// merged. None reaches over one of `private`, the slots only the compiler
/// uses. `[low, high)`.
fn objects(
    bases: &BTreeSet<i64>,
    accesses: &[(i64, i64)],
    private: &[i64],
    top: i64,
) -> Vec<(i64, i64)> {
    let starts: Vec<i64> = bases.iter().copied().collect();
    let mut out: Vec<(i64, i64)> = Vec::new();
    for (index, &low) in starts.iter().enumerate() {
        let next = private
            .iter()
            .copied()
            .filter(|&slot| slot > low)
            .chain(starts.get(index + 1).copied())
            .fold(top, i64::min);
        let mut high = low;
        for &(at, bytes) in accesses {
            if at >= low && at < next && at < high + GAP {
                high = high.max(at + bytes);
            }
        }
        if high == low {
            // No access of its own: up to the next byte the function names.
            high = accesses
                .iter()
                .map(|&(at, _)| at)
                .filter(|&at| at > low)
                .chain(std::iter::once(next))
                .min()
                .unwrap_or(next);
        }
        let high = high.min(top).max(low + 1);
        match out.last_mut() {
            Some(last) if low < last.1 => last.1 = last.1.max(high),
            _ => out.push((low, high)),
        }
    }
    out
}

/// The members the `accesses` (offset, spelling, bytes) inside `[low, high)`
/// make up, by offset.
fn members(accesses: &[(i64, String, i64)], low: i64, high: i64) -> BTreeMap<i64, Storage> {
    let inside: Vec<(i64, String, i64)> = accesses
        .iter()
        .filter(|(offset, _, bytes)| *offset >= low && offset + bytes <= high)
        .cloned()
        .collect();
    storages(&inside)
        .into_iter()
        .map(|member| (member.offset, member))
        .collect()
}

/// The lines of a packed structure `name` of `size` bytes with `fields`
/// (offset from its start, declaration without `;`, bytes) in offset
/// order.
fn structure(name: &str, size: i64, fields: &[(i64, String, i64)]) -> Vec<String> {
    let mut out = vec![format!("struct {name} {{")];
    let mut at = 0;
    for (offset, declaration, bytes) in fields {
        if *offset > at {
            out.push(format!("    uint8_t pad_{at:x}[{}];", hex(offset - at)));
        }
        out.push(format!("    {declaration};"));
        at = offset + bytes;
    }
    if size > at {
        out.push(format!("    uint8_t pad_{at:x}[{}];", hex(size - at)));
    }
    out.push("} __attribute__((packed));".to_owned());
    out
}

/// The name of the function declared on `line`, as identifier characters.
pub(super) fn function_name(line: &str) -> String {
    let before = line.split('(').next().unwrap_or("");
    let name: String = before
        .rsplit(' ')
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let name = name.trim_matches('_');
    if name.is_empty() {
        "f".to_owned()
    } else {
        name.to_owned()
    }
}

/// Whether some use of the bare register writes it, or takes its address.
pub(super) fn register_written(lines: &[String], registers: &[&Occurrence]) -> bool {
    registers.iter().any(|occurrence| {
        let after = lines[occurrence.line][occurrence.span.end..].trim_start();
        let before = lines[occurrence.line][..occurrence.span.start].trim_end();
        after.starts_with('=') && !after.starts_with("==")
            || ["+=", "-=", "&=", "|=", "^=", "++", "--"]
                .iter()
                .any(|operator| after.starts_with(operator))
            || before.ends_with("++")
            || before.ends_with("--")
            || before.strip_suffix('&').is_some_and(|rest| {
                !rest.ends_with('&')
                    && !rest
                        .trim_end()
                        .ends_with(|c: char| c.is_ascii_alphanumeric() || "_)]".contains(c))
            })
    })
}

/// `return rsp;`, as the whole value.
fn returned(lines: &[String], occurrence: &Occurrence) -> bool {
    let line = &lines[occurrence.line];
    let before = line[..occurrence.span.start].trim_end();
    let before = before.strip_suffix("/*?*/").unwrap_or(before).trim_end();
    before.ends_with("return") && line[occurrence.span.end..].starts_with(';')
}

/// Whether the code of `line` names the buffer `name` only as an argument of
/// the library calls that are told how many bytes to use.
fn only_measured(line: &str, name: &str) -> bool {
    let ranges = code_ranges(line);
    super::guesses::identifier_places(line, name, &ranges)
        .into_iter()
        .all(|at| {
            let mut depth = 0;
            let open = line[..at].bytes().rposition(|byte| {
                match byte {
                    b')' => depth += 1,
                    b'(' if depth == 0 => return true,
                    b'(' => depth -= 1,
                    _ => {}
                }
                false
            });
            let declared = line[..at].trim_start() == "uint8_t ";
            declared
                || open.is_some_and(|open| {
                    let before = &line[..open];
                    let start = crate::ident::after_last(before, |c: char| {
                        !(c.is_ascii_alphanumeric() || c == '_')
                    });
                    call_argument(line, at, at + name.len())
                        && matches!(&before[start..], "memset" | "memcpy" | "memmove" | "memcmp")
                })
        })
}

/// The buffers the text declares for its library calls that are parts of the
/// frame other lines use ([`join_buffers`]): line, name, offset.
fn buffers_of_the_frame(lines: &[String], declaration: usize) -> Vec<(usize, String, i64)> {
    let buffers: Vec<(usize, String, i64)> = lines
        .iter()
        .enumerate()
        .skip(declaration)
        .filter_map(|(index, line)| {
            let (name, rest) = line
                .trim_start()
                .strip_prefix("uint8_t ")?
                .split_once('[')?;
            let (_, rest) = rest.split_once("]; /* rsp - ")?;
            let (offset, length) = number(rest)?;
            (rest[length..].starts_with(", inferred: ") && name.bytes().all(ident_byte))
                .then(|| (index, name.to_owned(), -offset))
        })
        .collect();
    if buffers.is_empty() {
        return buffers;
    }
    let mut uses = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(declaration) {
        occurrences(index, line, &mut uses);
    }
    let frame = uses.iter().any(|occurrence| {
        occurrence.offset < 0
            || match occurrence.kind {
                Kind::Address { reach, .. } => reach < 0,
                Kind::Register { .. } => true,
                Kind::Access { .. } => false,
            }
    });
    if let ([(_, name, _)], false) = (&buffers[..], frame)
        && lines
            .iter()
            .skip(declaration)
            .all(|line| only_measured(line, name))
    {
        return Vec::new();
    }
    buffers
}

/// Whether the text declares a buffer whose bytes other lines may reach by
/// another name ([`join_buffers`]). `sp` is the stack pointer's name.
pub(super) fn declares_a_part_of_the_frame<'t>(
    lines: impl Iterator<Item = &'t str>,
    sp: &str,
) -> bool {
    let lines: Vec<String> = lines
        .map(|line| match sp {
            "rsp" => line.to_owned(),
            _ => line.replace(sp, "rsp"),
        })
        .collect();
    let declaration = super::guesses::declaration(&lines).unwrap_or(0);
    !buffers_of_the_frame(&lines, declaration).is_empty()
}

/// Gives the buffers the text declares for its library calls back their
/// addresses (`uint8_t buf_90[0x78]; /* rsp - 0x90, inferred: .. */`,
/// `super::readable_text`), where the text also uses the stack pointer for
/// bytes of the frame: a pointer to those may reach the buffer's, or a
/// pointer computed from one of them be one into it, and as C a buffer of
/// its own is another object. So are two buffers: they may be parts of one
/// array or structure that is passed by the address of the first. And the
/// size is that of one library call, the least the buffer has: a function
/// that is given its address may use more. Only a buffer that nothing but
/// such calls name is one of its own.
pub(super) fn join_buffers(lines: &mut Vec<String>, declaration: usize) {
    let buffers = buffers_of_the_frame(lines, declaration);
    for (_, name, offset) in &buffers {
        for line in lines.iter_mut().skip(declaration) {
            let ranges = code_ranges(line);
            for at in super::guesses::identifier_places(line, name, &ranges)
                .into_iter()
                .rev()
            {
                let mut end = at + name.len();
                let mut offset = *offset;
                if let Some(rest) = line[end..].strip_prefix(" + ")
                    && let Some((added, length)) = number(rest)
                    && whole_operand(&line[..at], &rest[length..])
                {
                    end += 3 + length;
                    offset += added;
                }
                let address = match offset {
                    0 => "rsp".to_owned(),
                    ..0 => format!("rsp - {}", hex(-offset)),
                    _ => format!("rsp + {}", hex(offset)),
                };
                // An operand of its own already: `(buf_90 + 2)`, an argument.
                let whole = line[..at].ends_with(['(', ' '])
                    && !line[..at].ends_with("return ")
                    && line[end..].starts_with([')', ',', ';']);
                let text = if whole {
                    address
                } else {
                    format!("({address})")
                };
                line.replace_range(at..end, &text);
            }
        }
    }
    let mut index = 0;
    lines.retain(|_| {
        index += 1;
        !buffers.iter().any(|&(at, ..)| at == index - 1)
    });
}

/// Render the stack of the function in `lines` (the declaration at
/// `declaration`) as variables, given what its graph says about it
/// ([`super::stack_floor::stack_facts`]).
pub fn apply(
    lines: &mut Vec<String>,
    declaration: usize,
    facts: &StackFacts,
    private_slots: &[i64],
) -> Made {
    let stored = lines;
    let body = routine(stored, declaration);
    // The text as the rules here read it: without the comments between the
    // tokens (`f(/*?*/ rsp - 0x88)`), every other byte where it was.
    let blank: Vec<String> = stored
        .iter()
        .enumerate()
        .map(|(index, line)| {
            if body.contains(&index) && line.contains("rsp") && line.contains("/*") {
                without_comments(line)
            } else {
                line.clone()
            }
        })
        .collect();
    let lines = &blank;
    let mut all = Vec::new();
    for index in body.clone() {
        occurrences(index, &lines[index], &mut all);
    }
    // Something is added to an address of the frame, or may be where it is
    // kept: `(rsp - 8 + i)` is `p.on[i - '0']` of an argument in the slot at
    // 0x28 as well, so no constant says which object an index is into.
    let summed = all.iter().any(|occurrence| {
        let line = &lines[occurrence.line];
        let span = &occurrence.span;
        !matches!(occurrence.kind, Kind::Access { .. })
            && !call_argument(line, span.start, span.end)
            && !stack_locals::compared(line, span.start, span.end)
    });
    // Where a computed allocation starts, which the text keeps as it is:
    // the bytes below are no part of the frame declared. An address there
    // that is a whole call argument is the lowest object's.
    all.retain(|occurrence| {
        !(matches!(
            occurrence.kind,
            Kind::Address {
                argument: false,
                ..
            }
        ) && facts.variable.contains(&occurrence.offset))
    });
    // The bytes at and above the entry stack pointer are the caller's or in
    // its frame (the return address, home and argument slots). An access
    // running across it, a use of the register that
    // writes it, or any other use of it beside them leaves the text alone;
    // so does an address made from one side that ends on the other
    // (`rsp - 0x58 + i * 4 + 0x60`, an array in the home space).
    let above = |occurrence: &Occurrence| {
        !matches!(occurrence.kind, Kind::Register { .. }) && occurrence.offset >= 0
    };
    let across = all.iter().any(|occurrence| match &occurrence.kind {
        Kind::Access { bytes, .. } => {
            occurrence.offset < 0 && occurrence.offset + bytes.unwrap_or(1) > 0
        }
        Kind::Address { reach, .. } => {
            occurrence.offset >= 0 && *reach < 0 || occurrence.offset < 0 && *reach >= 8
        }
        Kind::Register { reach } => *reach >= 8,
    });
    // RAX as the prologue left it, returned where the function has no result
    // (`mov rax, rsp`): a value, which reaches no byte.
    if all.iter().any(above) {
        all.retain(|occurrence| {
            !(matches!(occurrence.kind, Kind::Register { .. }) && returned(lines, occurrence))
        });
    }
    let registers: Vec<&Occurrence> = all
        .iter()
        .filter(|occurrence| matches!(occurrence.kind, Kind::Register { .. }))
        .collect();
    // An array in the home space may be indexed from below the return address
    // (`t[i - 10]`), which looks like an index into the frame.
    let home = 8..0x28;
    let home_object = facts.microsoft
        && (facts.addresses.iter().any(|at| home.contains(at))
            || all.iter().any(|occurrence| {
                matches!(occurrence.kind, Kind::Address { .. }) && home.contains(&occurrence.offset)
            }));
    let whole = |occurrence: &Occurrence| {
        stack_locals::whole_value(
            &lines[occurrence.line],
            occurrence.span.start,
            occurrence.span.end,
        )
    };
    // An index from where another address says that an object starts is one
    // into that object.
    let starts = |at: i64| {
        facts.addresses.contains(&at)
            || all.iter().any(|occurrence| {
                matches!(occurrence.kind, Kind::Address { .. })
                    && occurrence.offset == at
                    && whole(occurrence)
            })
    };
    let indexed = |occurrence: &Occurrence| match occurrence.kind {
        Kind::Address { reach, .. } => {
            occurrence.offset < 0 && !whole(occurrence) && !starts(reach)
        }
        _ => false,
    };
    if across
        || home_object && all.iter().any(indexed)
        || register_written(lines, &registers)
        || !registers.is_empty() && all.iter().any(above)
    {
        return Made::default();
    }
    // A routine printed after this one in the same frame would name the
    // bytes another way.
    let mut later = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(body.end) {
        occurrences(index, line, &mut later);
    }
    if !later.is_empty() || all.is_empty() {
        return Made::default();
    }
    let (upper, lower): (Vec<&Occurrence>, Vec<&Occurrence>) =
        all.iter().partition(|occurrence| above(occurrence));
    let below_reach = lower
        .iter()
        .map(|occurrence| match occurrence.kind {
            Kind::Address { reach, .. } | Kind::Register { reach } => reach,
            Kind::Access { .. } => -1,
        })
        .max()
        .unwrap_or(-1);
    // The slots of a part of a function are the frame of that function,
    // which may have handed any of them on: they keep their addresses.
    let caller = facts
        .entered_by_call
        .then(|| stack_locals::caller(lines, declaration, &upper, (below_reach, summed), facts));
    let (frame, guessed) = if lower.is_empty() {
        (None, 0)
    } else if let Some(edits) = facts
        .entered_by_call
        .then(|| stack_locals::frame(lines, &lower, facts))
        .flatten()
    {
        (Some(edits), 0)
    } else if lower
        .iter()
        .all(|occurrence| matches!(occurrence.kind, Kind::Access { .. }))
        && !facts.addresses.iter().any(|&at| at < 0)
    {
        // An instruction the text does not show may use the bytes.
        (None, 0)
    } else {
        let edits = structure_of(lines, declaration, &lower, facts, private_slots, true);
        let guessed = usize::from(edits.is_some());
        (edits, guessed)
    };
    let structure = frame.as_ref().is_some_and(|edits| edits.structure);
    let variables = (frame.as_ref()).map_or_else(Vec::new, |edits| edits.variables.clone());
    write(
        stored,
        declaration,
        [caller, frame].into_iter().flatten().collect(),
    );
    Made {
        guessed,
        frame: structure,
        variables,
    }
}

/// What the text says of `rsp` in a landing pad's routine whose frame is
/// known (`super::pad_entry::note`).
const SAME_FRAME: &str = "; rsp is this function's entry stack pointer, as above";

/// The lines of the routines behind the body that name `rsp`, from the header
/// on: `None` where the note above one of them does not say that its `rsp`
/// is the function's. A routine can have a name of the symbol table
/// (`f_cold`) in place of `landing_pad_<address>`; the routines of a PE
/// function (`exception_continuation_<address>`) are none of these.
fn landing_pads(lines: &[String], from: usize) -> Option<Vec<std::ops::Range<usize>>> {
    let mut pads = Vec::new();
    let mut same = false;
    let mut at = from;
    while at < lines.len() {
        let line = &lines[at];
        if line.is_empty() || line.starts_with("//") {
            same |= line.starts_with("// inferred: ") && line.ends_with(SAME_FRAME);
            at += 1;
            continue;
        }
        // The structures a routine has declared above it.
        if line.starts_with("struct ") && line.ends_with(" {") && !line.contains('(') {
            let end = (at + 1..lines.len()).find(|&end| lines[end].starts_with('}'))?;
            at = end + 1;
            continue;
        }
        let end = routine(lines, at).end;
        if end == lines.len()
            || !line.ends_with("() {")
            || line.contains(" exception_continuation_")
        {
            return None;
        }
        if names(&lines[at..end], "rsp") {
            if !same {
                return None;
            }
            pads.push(at..end);
        }
        same = false;
        at = end + 1;
    }
    Some(pads)
}

/// The frame structure of a function whose landing pads name bytes of its
/// frame: [`apply`] leaves those alone. The text and its routines name the
/// bytes from one `rsp`, so one structure over what all of them name keeps
/// every address; each routine declares `frame` as a reference to the place
/// it has in the frame. It runs behind the steps that fold and drop values:
/// some of them read the body alone and have to see memory there, which a routine
/// may read after a call that throws. Returns how many guesses that is.
pub(super) fn with_landing_pads(
    lines: &mut Vec<String>,
    declaration: usize,
    facts: &StackFacts,
    private_slots: &[i64],
) -> usize {
    let body = routine(lines, declaration);
    if facts.microsoft || !facts.variable.is_empty() || body.end == lines.len() {
        return 0;
    }
    let Some(pads) = landing_pads(lines, body.end + 1) else {
        return 0;
    };
    if pads.is_empty() {
        return 0;
    }
    let mut all = Vec::new();
    let mut blank = lines.clone();
    for index in body.clone().chain(pads.iter().cloned().flatten()) {
        let line = &mut blank[index];
        if !line.contains("rsp") {
            continue;
        }
        // What a routine hands over stands in a comment:
        // `__continue_in_body(0x1240); // rbx = *(uint64_t*)(rsp - 0x20)`.
        if line.trim_start().starts_with("__continue_in") {
            *line = line.replacen("; // ", ";    ", 1);
        }
        if line.contains("/*") {
            *line = without_comments(line);
        }
        occurrences(index, line, &mut all);
    }
    // The bytes below the return address alone, as in `apply`.
    let below = all.iter().all(|occurrence| match &occurrence.kind {
        Kind::Access { bytes, .. } => {
            occurrence.offset < 0 && occurrence.offset + bytes.unwrap_or(1) <= 0
        }
        Kind::Address { reach, .. } => occurrence.offset < 0 && *reach < 8,
        Kind::Register { reach } => *reach < 8,
    });
    let found: Vec<&Occurrence> = all.iter().collect();
    let registers: Vec<&Occurrence> = (found.iter().copied())
        .filter(|occurrence| matches!(occurrence.kind, Kind::Register { .. }))
        .collect();
    let own = all.iter().any(|occurrence| body.contains(&occurrence.line));
    if !below || !own || register_written(&blank, &registers) {
        return 0;
    }
    let Some(edits) = structure_of(&blank, declaration, &found, facts, private_slots, false) else {
        return 0;
    };
    let Some(reference) = edits.locals.iter().find_map(|(ty, declarator)| {
        let low = declarator
            .split_once(" bytes from rsp - ")?
            .1
            .split([';', ' '])
            .next()?;
        Some(format!("    {ty} &frame = *({ty} *)(rsp - {low});"))
    }) else {
        return 0;
    };
    let heads: Vec<String> = pads.iter().map(|pad| lines[pad.start].clone()).collect();
    write(lines, declaration, vec![edits]);
    let mut at = lines.len();
    for own in heads.iter().rev() {
        let Some(head) = lines[..at].iter().rposition(|line| line == own) else {
            break;
        };
        let end = routine(lines, head).end;
        if names(&lines[head..end], "frame") {
            lines.insert(head + 1, reference.clone());
        }
        at = head;
    }
    1
}

/// What [`apply`] did.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Made {
    /// The guesses: 1 for a frame structure.
    pub guessed: usize,
    /// Whether the variable `frame` of the text is the structure declared
    /// here. A program may have a `frame` of its own, and then none is.
    pub frame: bool,
    /// Where the members of that structure are all variables of the debug
    /// information and nothing asks how they lie to each other: the name and
    /// the declaration of each.
    pub variables: Vec<(String, String)>,
}

/// Declares `variables` ([`Made::variables`]) in place of the structure they
/// are the members of. The last step of the text: what reads it before knows
/// a place in the frame by the name `frame`. Returns whether it did; not
/// where the text has one of the names for something else by now.
pub(super) fn name_variables(lines: &mut Vec<String>, variables: &[(String, String)]) -> bool {
    const FRAME: &str = "frame";
    let declared = |line: &String| {
        line.trim_start().starts_with("struct frame_") && line.contains(" frame __attribute__((")
    };
    let Some(at) = lines.iter().position(declared) else {
        return false;
    };
    let Some(tag) = lines[at].trim_start().strip_prefix("struct ") else {
        return false;
    };
    let head = format!("struct {} {{", tag.split(' ').next().unwrap_or_default());
    let Some(from) = lines.iter().position(|line| *line == head) else {
        return false;
    };
    let Some(length) = lines[from..].iter().position(|line| line.starts_with('}')) else {
        return false;
    };
    let body = from + length + 1;
    if body > at {
        return false;
    }
    // Where each line names a member of the frame.
    let mut members: Vec<(usize, Vec<usize>)> = Vec::new();
    for (index, line) in lines.iter().enumerate() {
        if index == at || (from..body).contains(&index) || line.starts_with("//") {
            continue;
        }
        let ranges = code_ranges(line);
        let mut places = Vec::new();
        let mut start = 0;
        while start < line.len() {
            let Some(found) = line[start..].find(|c: char| c.is_ascii_alphanumeric() || c == '_')
            else {
                break;
            };
            let word = start + found;
            let length = line[word..]
                .bytes()
                .take_while(|&byte| ident_byte(byte))
                .count();
            start = word + length;
            // A note names what the code does, a string does not.
            let note = !in_code(&ranges, word);
            if note
                && !line[..word].rfind("/*").is_some_and(|open| {
                    !line[open..word].contains("*/") && ranges.iter().any(|range| range.end == open)
                })
            {
                continue;
            }
            let member = line[..word].ends_with(['.', '>']);
            let name = &line[word..start];
            if name == FRAME && !member {
                let known = line[start..].strip_prefix('.').is_some_and(|path| {
                    let length = path.bytes().take_while(|&byte| ident_byte(byte)).count();
                    variables.iter().any(|(name, _)| *name == path[..length])
                });
                if known {
                    places.push(word);
                } else if !note {
                    return false;
                }
            } else if !note
                && variables.iter().any(|(own, _)| own == name)
                && !(line[..word].ends_with(".") || line[..word].ends_with("->"))
            {
                return false;
            }
        }
        members.push((index, places));
    }
    for (index, places) in members {
        for place in places.into_iter().rev() {
            lines[index].replace_range(place..place + FRAME.len() + 1, "");
        }
    }
    lines.splice(
        at..=at,
        variables.iter().map(|(_, declaration)| declaration.clone()),
    );
    lines.drain(from..body);
    settle_clauses(lines, &[]);
    true
}

/// Put `edits` in the text.
fn write(lines: &mut Vec<String>, declaration: usize, edits: Vec<Edits>) {
    let mut replacements = Vec::new();
    let mut definitions = Vec::new();
    let mut locals = Vec::new();
    let mut clauses = Vec::new();
    let mut objects = Vec::new();
    for edit in edits {
        if let Some(text) = edit.declaration {
            lines[declaration] = text;
        }
        replacements.extend(edit.replacements);
        definitions.extend(edit.definitions);
        locals.extend(stack_locals::declarations(&edit.locals));
        locals.extend(edit.initial);
        clauses.extend(edit.clauses);
        objects.extend(edit.objects);
    }
    if replacements.is_empty() {
        return;
    }
    replacements.sort_by_key(|&(line, ref span, _)| std::cmp::Reverse((line, span.start)));
    for (line, span, text) in replacements {
        lines[line].replace_range(span, &text);
    }
    lines.splice(declaration + 1..declaration + 1, locals);
    lines.splice(declaration..declaration, definitions);
    super::stack_types::split_constants(lines, &objects);
    super::stack_types::bare_stores(lines, &objects);
    super::stack_types::bare_loads(lines, &objects);
    settle_clauses(lines, &clauses);
}

/// The clause that says what `rsp` is, dropped where no code names it any
/// more (the comment of a frame structure still does).
const STACK_POINTER: &str = "rsp is the stack pointer this code is entered with";

pub(super) fn settle_clauses(lines: &mut Vec<String>, added: &[&str]) {
    const HEAD: &str = "// assumes: ";
    let named = lines.iter().any(|line| {
        !line.starts_with("//") && !line.starts_with("struct ") && {
            line.match_indices("rsp").any(|(at, _)| {
                (at == 0 || !ident_byte(line.as_bytes()[at - 1]))
                    && line
                        .as_bytes()
                        .get(at + 3)
                        .is_none_or(|&byte| !ident_byte(byte))
            })
        }
    });
    let Some(at) = lines.iter().position(|line| line.starts_with(HEAD)) else {
        if !added.is_empty() {
            lines.insert(0, format!("{HEAD}{}", added.join("; ")));
        }
        return;
    };
    let mut clauses: Vec<&str> = lines[at][HEAD.len()..]
        .split("; ")
        .filter(|clause| named || *clause != STACK_POINTER)
        .collect();
    for clause in added {
        if !clauses.contains(clause) {
            clauses.push(clause);
        }
    }
    if clauses.is_empty() {
        lines.remove(at);
    } else {
        lines[at] = format!("{HEAD}{}", clauses.join("; "));
    }
}

/// The one object of a frame, which is a variable of its own.
struct Lone {
    /// What the frame's structure would call it, and what the text does.
    member: String,
    name: String,
    start: i64,
    /// Where the bytes nothing else uses end.
    end: i64,
    /// The declaration of a type a prototype or the debug information gives;
    /// `None` for one the accesses make up.
    declared: Option<String>,
    /// The bytes the accesses show, when they show a structure.
    shown: Option<i64>,
}

/// The only object of the frame, where the function names no byte outside of
/// it: every address it makes is the object's, given whole to a call (an
/// index or a pointer kept in a variable may step out of it). A callee may
/// reach other bytes of an object that is larger than what the function
/// names, on either side (`fill(&a[4])`), so the bytes beside this one have
/// to be known as something else: what the function stores without the text
/// showing it (saved registers, the stack cookie, arguments), or the space
/// its callees own. What is left below has to be less than one more element
/// of a known type, and none where the type is not known. What is left above
/// is part of the variable; one of a known type has none, or less than an
/// element while nothing is known to take more than the type.
fn lone(
    lines: &[String],
    found: &[&Occurrence],
    facts: &StackFacts,
    private_slots: &[i64],
    fields: &[(i64, String, i64)],
    named: &BTreeMap<i64, super::stack_types::ObjectType>,
) -> Option<Lone> {
    let [(start, declaration, bytes)] = fields else {
        return None;
    };
    let object = named.get(start);
    let shown = declaration.starts_with("struct ");
    // A byte array ends where the function names the next byte, or not at
    // all.
    let bytes = if object.is_none() && !shown {
        1
    } else {
        *bytes
    };
    let start = *start;
    // The bytes only the compiler's own code uses.
    let home = if facts.microsoft && facts.calls {
        0x20
    } else {
        0
    };
    let mut own: Vec<(i64, i64)> = facts
        .stored
        .iter()
        .copied()
        .chain(private_slots.iter().map(|&slot| (slot, 8)))
        .chain(std::iter::once((facts.lowest, home)))
        .filter(|&(at, wide)| at + wide <= start || at >= start + bytes)
        .collect();
    own.sort_unstable();
    let end = own
        .iter()
        .map(|&(at, _)| at)
        .find(|&at| at >= start + bytes)
        .unwrap_or(0);
    let mut below = 0;
    let mut reached = facts.lowest;
    for &(at, wide) in own.iter().filter(|&&(at, _)| at < start) {
        below += (at - reached).max(0);
        reached = reached.max(at + wide);
    }
    below += (start - reached).max(0);
    let inside = |at: i64, bytes: i64| at >= start && at + bytes <= end;
    let whole = found.iter().all(|occurrence| match occurrence.kind {
        Kind::Access { bytes: wide, .. } => match wide {
            Some(wide) => inside(occurrence.offset, wide),
            // A structure of a type the text knows.
            None => !named.is_empty() && inside(occurrence.offset, 1),
        },
        Kind::Address {
            argument, reach, ..
        } => argument && reach == occurrence.offset && inside(reach, 1),
        Kind::Register { .. } => false,
    });
    if !whole
        || facts.lowest > start
        || !facts.variable.is_empty()
        || stack_locals::has_opaque(lines)
        || facts
            .addresses
            .iter()
            .any(|&at| at < 0 && !inside(at, 1))
        // A slot of its own is no object: nothing takes its address.
        || declaration.contains(" slot_")
    {
        return None;
    }
    let after = end - start - bytes;
    if let Some(object) = object {
        let room = object.bytes.min(super::stack_types::PADDING);
        let fits = if object.counted {
            below == 0 && after == 0
        } else {
            object.variable.is_some()
                || below < room && (after == 0 || object.settled && after < room)
        };
        if !fits {
            return None;
        }
    } else if below > 0 {
        return None;
    }
    let member = match object {
        Some(object) => object.name(&offset_name(start)),
        None => format!("obj_{}", offset_name(start)),
    };
    let own = object.filter(|object| object.variable.is_some() && !object.counted);
    let name = if own.is_some() {
        member.clone()
    } else {
        format!("local_{}", offset_name(start))
    };
    if names(lines, &name) {
        return None;
    }
    Some(Lone {
        name: name.clone(),
        start,
        end,
        declared: object.map(|object| match own {
            Some(own) => own.declaration(&offset_name(start)),
            None if object.counted => object
                .declaration(&offset_name(start))
                .replace(&member, &name),
            None => format!("{} {name}", object.spelled),
        }),
        shown: shown.then_some(bytes),
        member,
    })
}

impl Lone {
    /// Make the variable of what `edits` say about the frame's member.
    fn declare(&self, edits: &mut Edits, found: &[&Occurrence], lines: &[String]) {
        let path = format!("frame.{}", self.member);
        let bytes = self.end - self.start;
        let array = self.declared.is_none() && self.shown.is_none();
        for (_, _, text) in &mut edits.replacements {
            if array {
                *text = text
                    .replace(&format!("(uint8_t*)&{path}"), &self.name)
                    .replace(&format!("&{path}"), &self.name);
            }
            *text = text.replace(&path, &self.name);
        }
        for (name, _) in &mut edits.objects {
            name.clone_from(&self.name);
        }
        // Vector instructions want the alignment of the frame.
        let vectors = found.iter().any(|occurrence| {
            matches!(occurrence.kind, Kind::Access { bytes, .. } if bytes.is_none_or(|bytes| bytes >= 16))
                && lines[occurrence.line][occurrence.span.clone()].contains("128")
        });
        let aligned = if vectors || self.declared.is_none() && bytes >= 16 {
            " __attribute__((aligned(16)))"
        } else {
            ""
        };
        let declaration = match (&self.declared, self.shown) {
            // The debug information gives the variable.
            (Some(declared), _) if self.member == self.name => format!("{declared}{aligned};"),
            (Some(declared), _) => format!("{declared}{aligned} {MARKER};"),
            (None, Some(shown)) => {
                if bytes > shown
                    && let Some(last) = edits
                        .definitions
                        .iter()
                        .rposition(|line| line.starts_with('}'))
                {
                    let pad = format!("    uint8_t pad_{shown:x}[{}];", hex(bytes - shown));
                    edits.definitions.insert(last, pad);
                }
                format!("struct {} {}{aligned} {MARKER};", self.member, self.name)
            }
            (None, None) => format!(
                "uint8_t {}[{}]{aligned} {MARKER}; /*~ its size is not proven */",
                self.name,
                hex(bytes)
            ),
        };
        if let Some((ty, declarator)) = declaration.split_once(' ') {
            edits.locals.push((ty.to_owned(), declarator.to_owned()));
        }
    }
}

/// Whether the frame needs no structure: all it holds are variables of the
/// debug information, and nothing asks how they lie to each other. So every
/// access is inside one of them, every address is given whole to a call,
/// which the variable's own bytes are for, and the function's stores that the
/// text may not show are inside one of them or of none.
fn variables(
    lines: &[String],
    found: &[&Occurrence],
    facts: &StackFacts,
    fields: usize,
    named: &BTreeMap<i64, super::stack_types::ObjectType>,
) -> bool {
    if fields != named.len()
        || !facts.variable.is_empty()
        || stack_locals::has_opaque(lines)
        || !(named.values()).all(|object| {
            object.variable.is_some() && object.sole && object.bounded && !object.counted
        })
    {
        return false;
    }
    // The bytes from `at` to the end of the variable there.
    let left = |at: i64| {
        let (start, object) = named.range(..=at).next_back()?;
        Some(start + object.bytes - at).filter(|&left| left > 0)
    };
    let inside = |at: i64, bytes: i64| left(at).is_some_and(|left| bytes <= left);
    let outside = |at: i64, bytes: i64| {
        (named.iter()).all(|(&start, object)| at + bytes <= start || at >= start + object.bytes)
    };
    found.iter().all(|occurrence| match &occurrence.kind {
        Kind::Access { spelling, bytes } => match bytes {
            Some(bytes) => inside(occurrence.offset, *bytes),
            // A structure: the variable itself, or a part of it.
            None => (named.range(..=occurrence.offset).next_back())
                .is_some_and(|(start, object)| object.has(occurrence.offset - start, spelling)),
        },
        Kind::Address {
            argument, reach, ..
        } => {
            *argument
                && *reach == occurrence.offset
                && left(*reach).is_some_and(|left| {
                    // `memset(&a, 0, 0x60)` for this variable and the next.
                    let line = &lines[occurrence.line];
                    !constants(line).any(|value| value > left && value <= -*reach)
                        && !["__stos", "__movs"].iter().any(|copy| line.contains(copy))
                })
        }
        Kind::Register { .. } => false,
    }) && (facts.addresses.iter()).all(|&at| {
        // One the text does not show may be given to a callee.
        let shown = found.iter().any(|occurrence| {
            occurrence.offset == at
                && matches!(
                    occurrence.kind,
                    Kind::Address { .. } | Kind::Access { bytes: None, .. }
                )
        });
        at >= 0 || shown && left(at).is_some()
    }) && (facts.stored.iter()).all(|&(at, bytes)| inside(at, bytes) || outside(at, bytes))
}

/// The constants of `line` that are no place in the frame.
fn constants(line: &str) -> impl Iterator<Item = i64> + '_ {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    line.match_indices(word)
        .filter(move |&(at, _)| !line[..at].ends_with(word))
        .filter(move |&(at, _)| {
            !["rsp - ", "rsp + "]
                .iter()
                .any(|before| line[..at].ends_with(before))
        })
        .filter_map(move |(at, _)| {
            // A suffix (`0x20ULL`) is left.
            number(&line[at..]).map(|(value, _)| value)
        })
}

/// The frame bytes `found` names as one structure local. `apart`: whether
/// its members may be variables of their own instead.
fn structure_of(
    lines: &[String],
    declaration: usize,
    found: &[&Occurrence],
    facts: &StackFacts,
    private_slots: &[i64],
    apart: bool,
) -> Option<Edits> {
    let structure_name = format!("frame_{}", function_name(&lines[declaration]));
    if names(lines, "frame") || names(lines, &structure_name) {
        return None;
    }
    // The frame reaches down to the lowest stack pointer the function sets
    // (every byte a callee may reach through a frame address lies above
    // it), the lowest byte it names (a leaf's red zone) and the lowest
    // constant added to a stack address in arithmetic.
    let lowest = found
        .iter()
        .map(|occurrence| match occurrence.kind {
            Kind::Address { reach, .. } => occurrence.offset.min(reach),
            Kind::Register { reach } => reach.min(0),
            Kind::Access { .. } => occurrence.offset,
        })
        .chain(std::iter::once(facts.lowest))
        .min()
        .unwrap_or(-8);
    let top = 0;
    // The frame starts 8 below a multiple of 16 from the entry stack
    // pointer, as the entry stack pointer itself sits.
    let low = lowest.min(-8) - (lowest.min(-8) + 8).rem_euclid(16);
    if top - low > MAX_FRAME {
        return None;
    }
    let typed: Vec<(i64, String, i64)> = found
        .iter()
        .filter_map(|occurrence| match &occurrence.kind {
            Kind::Access {
                spelling,
                bytes: Some(bytes),
            } => Some((occurrence.offset, spelling.clone(), *bytes)),
            _ => None,
        })
        .collect();
    // The objects a loaded type names; what overlaps one is no part of the
    // others.
    let named = super::stack_types::placed(&facts.typed, low, top, private_slots);
    let named_at = |offset: i64| {
        named
            .range(..=offset)
            .next_back()
            .filter(|&(&start, object)| offset < start + object.bytes)
            .map(|(&start, object)| (start, object))
    };
    let clear = |offset: i64, bytes: i64| {
        named
            .iter()
            .all(|(&start, object)| offset + bytes <= start || offset >= start + object.bytes)
    };
    let typed: Vec<(i64, String, i64)> = typed
        .into_iter()
        .filter(|(offset, _, bytes)| clear(*offset, *bytes))
        .collect();
    let mut accesses: Vec<(i64, i64)> = typed.iter().map(|access| (access.0, access.2)).collect();
    accesses.sort_unstable();
    let bases: BTreeSet<i64> = found
        .iter()
        .filter(|occurrence| match occurrence.kind {
            Kind::Address { base, reach, .. } => base || reach == occurrence.offset,
            _ => false,
        })
        .map(|occurrence| occurrence.offset)
        .filter(|&offset| clear(offset, 1))
        .collect();
    let ends: Vec<i64> = private_slots.iter().chain(named.keys()).copied().collect();
    let objects = objects(&bases, &accesses, &ends, top);
    let object_of = |offset: i64| {
        objects
            .iter()
            .find(|&&(start, end)| offset >= start && offset < end)
            .copied()
    };
    // Members of the objects, and slots: accesses outside every object.
    let object_members: BTreeMap<i64, BTreeMap<i64, Storage>> = objects
        .iter()
        .map(|&(start, end)| (start, members(&typed, start, end)))
        .collect();
    let outside: Vec<(i64, String, i64)> = typed
        .iter()
        .filter(|(offset, _, bytes)| {
            objects
                .iter()
                .all(|&(start, end)| offset + bytes <= start || *offset >= end)
        })
        .cloned()
        .collect();
    let slots = members(&outside, low, top);
    let mut edits = Edits::default();
    let mut fields: Vec<(i64, String, i64)> = Vec::new();
    let mut sized = false;
    for &(start, end) in &objects {
        let name = format!("obj_{}", offset_name(start));
        let inner = &object_members[&start];
        if inner.is_empty() {
            sized = true;
            fields.push((
                start,
                format!("uint8_t {name}[{}]", hex(end - start)),
                end - start,
            ));
            continue;
        }
        let inner_fields: Vec<(i64, String, i64)> = inner
            .iter()
            .map(|(&offset, member)| {
                (
                    offset - start,
                    member.declaration(&format!("f_{:x}", offset - start)),
                    member.bytes,
                )
            })
            .collect();
        edits
            .definitions
            .extend(structure(&name, end - start, &inner_fields));
        fields.push((start, format!("struct {name} {name}"), end - start));
    }
    for (&offset, object) in &named {
        fields.push((
            offset,
            object.declaration(&offset_name(offset)),
            object.bytes,
        ));
        edits.objects.push((
            format!("frame.{}", object.name(&offset_name(offset))),
            super::stack_types::ObjectType::clone(object),
        ));
    }
    for (&offset, member) in &slots {
        fields.push((
            offset,
            member.declaration(&format!("slot_{}", offset_name(offset))),
            member.bytes,
        ));
    }
    fields.sort_by_key(|field| field.0);
    let alone = apart
        .then(|| lone(lines, found, facts, private_slots, &fields, &named))
        .flatten();
    let taken = objects
        .iter()
        .map(|&(start, _)| start)
        .map(|start| format!("obj_{}", offset_name(start)))
        .chain(
            named
                .iter()
                .filter(|(_, object)| object.variable.is_none())
                .map(|(&start, object)| object.name(&offset_name(start))),
        )
        .chain(
            slots
                .keys()
                .map(|&offset| format!("slot_{}", offset_name(offset))),
        )
        .any(|name| names(lines, &name));
    if taken {
        return None;
    }
    if alone.is_none() {
        let fields: Vec<(i64, String, i64)> = fields
            .iter()
            .map(|(offset, declaration, bytes)| (offset - low, declaration.clone(), *bytes))
            .collect();
        edits
            .definitions
            .extend(structure(&structure_name, top - low, &fields));
    }
    // The spelling of each use.
    let relative = |offset: i64| offset - low;
    // The member that holds the bytes, and its name.
    let member = |offset: i64, bytes: i64| -> Option<(String, &Storage)> {
        let holding = |members: &'_ BTreeMap<i64, Storage>| {
            members
                .range(..=offset)
                .next_back()
                .filter(|(_, member)| member.holds(offset, bytes))
                .map(|(&at, _)| at)
        };
        if let Some((start, _)) = object_of(offset) {
            let inner = &object_members[&start];
            let at = holding(inner)?;
            return Some((
                format!("frame.obj_{}.f_{:x}", offset_name(start), at - start),
                &inner[&at],
            ));
        }
        let at = holding(&slots)?;
        Some((format!("frame.slot_{}", offset_name(at)), &slots[&at]))
    };
    for occurrence in found {
        // The constants an index is added to belong to the address:
        // `rsp - 0x5f + v1 - 0x69` is `v1` bytes from `rsp - 0xc8`.
        let mut occurrence = (*occurrence).clone();
        if let Kind::Address {
            argument: false,
            base: false,
            reach,
        } = occurrence.kind
            && reach != occurrence.offset
        {
            let terms = constant_terms(&lines[occurrence.line][occurrence.span.end..]);
            let sum: i64 = terms.iter().map(|&(_, value)| value).sum();
            if !terms.is_empty() && occurrence.offset + sum == reach && reach < top {
                for (span, _) in terms {
                    let from = occurrence.span.end;
                    edits.replacements.push((
                        occurrence.line,
                        from + span.start..from + span.end,
                        String::new(),
                    ));
                }
                occurrence.offset = reach;
                // Where nothing of the frame starts, it is a place in it.
                let starts = named.contains_key(&reach)
                    || slots.contains_key(&reach)
                    || objects.iter().any(|&(start, _)| start == reach);
                if !starts {
                    occurrence.kind = Kind::Address {
                        argument: false,
                        base: false,
                        reach: i64::MAX,
                    };
                }
            }
        }
        let occurrence = &occurrence;
        let offset = occurrence.offset;
        let line = &lines[occurrence.line];
        let object = named_at(offset).map(|(start, object)| {
            (
                format!("frame.{}", object.name(&offset_name(start))),
                offset - start,
                object,
            )
        });
        let passed =
            |fits: &dyn Fn(&Pointee) -> bool| converts(line, &occurrence.span, facts, fits);
        let given = |address: String, fits: &dyn Fn(&Pointee) -> bool, room: i64| {
            given_as(address, line, &occurrence.span, facts, fits, room)
        };
        let bytes = |pointee: &Pointee| pointee.takes("uint8_t");
        let text = match &occurrence.kind {
            Kind::Access { spelling, bytes }
                if let Some((path, at, object)) = &object
                    && at + bytes.unwrap_or(1) <= object.bytes =>
            {
                object.access(
                    path,
                    *at,
                    (spelling, *bytes),
                    (&line[..occurrence.span.start], &line[occurrence.span.end..]),
                    stack_locals::needs_place(line, &occurrence.span),
                )
            }
            Kind::Address {
                argument,
                base,
                reach,
            } if let Some((path, at, object)) = &object
                && (*base || *reach == offset) =>
            {
                let fits = |pointee: &Pointee| object.taken_by(*at, pointee);
                let handed = object.address(path, *at, *argument && passed(&fits));
                match argument {
                    true => given(handed, &fits, object.bytes - at),
                    false => handed,
                }
            }
            Kind::Access { spelling, bytes } => match bytes.and_then(|bytes| member(offset, bytes))
            {
                Some((path, storage)) => storage.access(
                    &path,
                    offset,
                    stack_locals::stored_as(storage, spelling, line, &occurrence.span),
                    stack_locals::needs_place(line, &occurrence.span),
                ),
                _ if relative(offset) == 0 => format!("*({spelling}*)&frame"),
                _ => format!(
                    "*({spelling}*)((uint8_t*)&frame + {})",
                    hex(relative(offset))
                ),
            },
            Kind::Address {
                argument,
                base,
                reach,
            } => {
                // An address with a constant added elsewhere is spelled
                // from the frame, not from an object it happens to start at.
                let object = object_of(offset).filter(|_| *base || *reach == offset);
                match (object, member(offset, 1)) {
                    (Some((start, _)), _) if start == offset => {
                        let path = format!("frame.obj_{}", offset_name(start));
                        // An array of bytes, by its own address.
                        let fits = |pointee: &Pointee| pointee.spelled == "void";
                        if *argument && passed(&fits) {
                            let end = objects.iter().find(|object| object.0 == start);
                            let room = end.map_or(0, |&(_, end)| end - start);
                            given(format!("&{path}"), &fits, room)
                        } else {
                            format!("(uint64_t)&{path}")
                        }
                    }
                    (Some(_), Some((path, storage))) => {
                        let fits = |pointee: &Pointee| storage.taken_by(offset, pointee);
                        let handed = storage.address(&path, offset, *argument && passed(&fits));
                        let room = storage.offset + storage.bytes - offset;
                        match argument {
                            true => given(handed, &fits, room),
                            false => handed,
                        }
                    }
                    (Some((start, _)), None) => {
                        let path = format!("frame.obj_{}", offset_name(start));
                        let past = hex(offset - start);
                        if *argument && passed(&bytes) {
                            format!("(uint8_t*)&{path} + {past}")
                        } else {
                            format!("((uint64_t)&{path} + {past})")
                        }
                    }
                    (None, _) if *argument && passed(&bytes) => {
                        format!("(uint8_t*)&frame + {}", hex(relative(offset)))
                    }
                    // A slot an index starts at is what is indexed there.
                    (None, Some((path, storage)))
                        if *reach == offset && slots.contains_key(&offset) =>
                    {
                        storage.address(&path, offset, false)
                    }
                    (None, _) => format!("((uint64_t)&frame + {})", hex(relative(offset))),
                }
            }
            Kind::Register { .. } => format!("((uint64_t)&frame + {})", hex(relative(0))),
        };
        // `(struct Tag *)&frame.obj_28`: one name needs no brackets.
        let mut span = occurrence.span.clone();
        if matches!(occurrence.kind, Kind::Address { argument: true, .. })
            && !text.contains(' ')
            && converted_argument(line, span.start, span.end)
        {
            span = span.start - 1..span.end + 1;
        }
        edits.replacements.push((occurrence.line, span, text));
    }
    if let Some(alone) = alone {
        alone.declare(&mut edits, found, lines);
        return Some(edits);
    }
    if apart && variables(lines, found, facts, fields.len(), &named) {
        edits.variables = (named.iter())
            .map(|(&start, object)| {
                let place = start..start + object.bytes;
                // Vector instructions want the alignment of the frame, here or
                // in a callee: the types do not say which variables have it.
                let whole = object.bytes >= 16 && (start + 8) % 16 == 0;
                let vectors = found.iter().any(|occurrence| {
                    place.contains(&occurrence.offset)
                        && match occurrence.kind {
                            Kind::Access { bytes, .. } => bytes.map_or(whole, |bytes| bytes >= 16),
                            Kind::Address { .. } => whole,
                            Kind::Register { .. } => false,
                        }
                });
                let aligned = match vectors {
                    true => " __attribute__((aligned(16)))",
                    false => "",
                };
                let offset = offset_name(start);
                let declaration = object.declaration(&offset);
                (object.name(&offset), format!("    {declaration}{aligned};"))
            })
            .collect();
    }
    let gaps = if sized {
        "; a byte array ends where the code names the next byte, its size is not proven"
    } else {
        ""
    };
    edits.structure = true;
    edits.locals.push((
        format!("struct {structure_name}"),
        format!(
            "frame __attribute__((aligned(16))) {MARKER}; /*~ {} bytes from rsp - {}{gaps} */",
            hex(top - low),
            hex(-low)
        ),
    ));
    Some(edits)
}
