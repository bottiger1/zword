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
//! those are the frame's too.
//! The bytes at and above the entry stack pointer are the caller's (the
//! return address, home and argument slots) and keep their spelling. Every pointer the function
//! makes from the stack pointer then points into that one C object, however
//! it is stepped, kept or handed on, so every expression keeps its value
//! whatever the guess: the guess is only how the bytes are grouped and
//! named.
//!
//! The members are guessed from the function's own accesses. Each frame
//! address that is a whole call argument or a whole assigned value starts
//! an object, `obj_<offset>`, which reaches over the bytes the function
//! accesses above it, below the next such address, each less than 8 bytes
//! past the last; objects that overlap are one. An object with accesses is
//! a structure of its own whose members `f_<offset>` are the accesses made
//! at one offset with one type that overlap no other; one without is a
//! byte array up to the next byte the function names. Every other offset
//! accessed with one type, overlapping no other access, is a member
//! `slot_<offset>`; the rest is padding. Both structures are packed, so
//! each member sits at its frame offset, and the frame is aligned as the
//! entry stack pointer is (8 below a multiple of 16).
//!
//! Spellings: an access of a member's type at its offset is the member
//! (`frame.obj_28.f_8`, `frame.slot_18`); any other access is a cast at
//! the byte offset (`*(T*)((uint8_t*)&frame + 0xc)`); a whole address is
//! `&frame.obj_28` (or a member's address) as a call argument and
//! `(uint64_t)&frame.obj_28` or `((uint64_t)&frame + 0x10)` elsewhere; and
//! any other use of the entry stack pointer is `((uint64_t)&frame + N)`,
//! its address relative to the frame. A function with a routine printed
//! after its own that names frame bytes (a landing pad) keeps the default
//! text, as there the frame would be another object.

use std::collections::{BTreeMap, BTreeSet};

use super::guesses::{MARKER, code_ranges, in_code};

/// The largest frame declared, in bytes.
const MAX_FRAME: i64 = 0x10000;
/// Bytes between two accesses of one object (padding before a member
/// aligned to 8) at most, plus one.
const GAP: i64 = 8;

#[derive(Debug, Clone)]
enum Kind {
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
struct Occurrence {
    line: usize,
    span: std::ops::Range<usize>,
    /// From the entry stack pointer.
    offset: i64,
    kind: Kind,
}

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The number at the start of `text` (`0x1c` or `8`) and its length.
fn number(text: &str) -> Option<(i64, usize)> {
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
fn dereference_before(before: &str) -> Option<(usize, String)> {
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

/// Whether the argument starting at `start` and ending at `end` is a whole
/// argument of a call by name.
fn call_argument(code: &str, start: usize, end: usize) -> bool {
    let bytes = code.as_bytes();
    if !code[end..].trim_start().starts_with([',', ')']) {
        return false;
    }
    let mut depth = 0usize;
    let mut first = true;
    let mut at = start;
    while at > 0 {
        at -= 1;
        match bytes[at] {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth > 0 => depth -= 1,
            b'(' => {
                if first && !code[at + 1..start].trim().is_empty() {
                    return false;
                }
                let name = code[..at]
                    .bytes()
                    .rev()
                    .take_while(|&byte| ident_byte(byte) || byte == b':' || byte == b'~')
                    .count();
                let name = &code[at - name..at];
                return !name.is_empty()
                    && !matches!(
                        name,
                        "if" | "while" | "for" | "switch" | "return" | "sizeof"
                    );
            }
            b'[' => return false,
            b',' if depth == 0 => {
                if first && !code[at + 1..start].trim().is_empty() {
                    return false;
                }
                first = false;
            }
            _ => {}
        }
    }
    false
}

/// Whether `rsp - N` between `before` and `after` is a whole operand of
/// the operators around it.
fn whole_operand(before: &str, after: &str) -> bool {
    let before = before.trim_end();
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

/// The uses of `rsp` in the code of `line`.
fn occurrences(index: usize, line: &str, out: &mut Vec<Occurrence>) {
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
            let bytes = crate::classes::fields::spelling_bytes(&spelling)
                .and_then(|bytes| i64::try_from(bytes).ok());
            out.push(Occurrence {
                line: index,
                span: star..stop + 1,
                offset,
                kind: Kind::Access { spelling, bytes },
            });
            continue;
        }
        if !whole_operand(before, &line[stop..]) {
            out.push(register);
            continue;
        }
        let argument = call_argument(line, start, stop);
        out.push(Occurrence {
            line: index,
            span: start..stop,
            offset,
            kind: Kind::Address {
                argument,
                base: argument || assigned(before, &line[stop..]),
                reach: offset + constants_added(&line[stop..]),
            },
        });
    }
}

/// The function's own routine: the lines after its declaration up to its
/// closing brace.
fn routine(lines: &[String], declaration: usize) -> std::ops::Range<usize> {
    let end = lines[declaration + 1..]
        .iter()
        .position(|line| line == "}")
        .map_or(lines.len(), |at| declaration + 1 + at);
    declaration + 1..end
}

/// Whether the code of `lines` names `name`.
fn names(lines: &[String], name: &str) -> bool {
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

fn hex(value: i64) -> String {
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

/// The members among `accesses` (offset, spelling, bytes): one type at the
/// offset, overlapping no other access, inside `[low, high)`.
fn members(accesses: &[(i64, String, i64)], low: i64, high: i64) -> BTreeMap<i64, (String, i64)> {
    let mut at: BTreeMap<i64, BTreeSet<(&str, i64)>> = BTreeMap::new();
    for (offset, spelling, bytes) in accesses {
        at.entry(*offset)
            .or_default()
            .insert((spelling.as_str(), *bytes));
    }
    let mut out = BTreeMap::new();
    for (&offset, spellings) in &at {
        let [(spelling, bytes)] = spellings.iter().copied().collect::<Vec<_>>()[..] else {
            continue;
        };
        let overlaps = at.iter().any(|(&other, spellings)| {
            other != offset
                && spellings
                    .iter()
                    .any(|&(_, width)| other < offset + bytes && offset < other + width)
        });
        if offset >= low && offset + bytes <= high && !overlaps {
            out.insert(offset, (spelling.to_owned(), bytes));
        }
    }
    out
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
fn function_name(line: &str) -> String {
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

/// Render the frame of the function in `lines` (the declaration at
/// `declaration`) as one structure local, given the lowest value the
/// function sets the stack pointer to, from the entry stack pointer
/// ([`super::stack_floor::lowest_stack_pointer`]). Returns 1 when it does.
pub fn apply(
    lines: &mut Vec<String>,
    declaration: usize,
    lowest_stack_pointer: i64,
    private_slots: &[i64],
) -> usize {
    let body = routine(lines, declaration);
    let mut all = Vec::new();
    for index in body.clone() {
        occurrences(index, &lines[index], &mut all);
    }
    // The bytes at and above the entry stack pointer are the caller's
    // (the return address, home and argument slots): they keep their
    // spelling. An access running across it, a use of the register that
    // writes it, or any other use of it beside them leaves the text alone.
    // So does an address made from one side that ends on the other
    // (`rsp - 0x58 + i * 4 + 0x60`, an array in the home space).
    let caller = |occurrence: &Occurrence| {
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
    let registers: Vec<&Occurrence> = all
        .iter()
        .filter(|occurrence| matches!(occurrence.kind, Kind::Register { .. }))
        .collect();
    let written = registers.iter().any(|occurrence| {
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
    });
    if across || written || !registers.is_empty() && all.iter().any(caller) {
        return 0;
    }
    let found: Vec<Occurrence> = all
        .into_iter()
        .filter(|occurrence| !caller(occurrence))
        .collect();
    // Only a function that makes a frame address has frame bytes the
    // default text keeps as memory for want of a bound.
    if found
        .iter()
        .all(|occurrence| matches!(occurrence.kind, Kind::Access { .. }))
    {
        return 0;
    }
    // A routine printed after this one in the same frame would name the
    // bytes another way.
    let mut later = Vec::new();
    for (index, line) in lines.iter().enumerate().skip(body.end) {
        occurrences(index, line, &mut later);
    }
    let structure_name = format!("frame_{}", function_name(&lines[declaration]));
    if !later.is_empty() || names(lines, "frame") || names(lines, &structure_name) {
        return 0;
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
        .chain(std::iter::once(lowest_stack_pointer))
        .min()
        .unwrap_or(-8);
    let top = 0;
    // The frame starts 8 below a multiple of 16 from the entry stack
    // pointer, as the entry stack pointer itself sits.
    let low = lowest.min(-8) - (lowest.min(-8) + 8).rem_euclid(16);
    if top - low > MAX_FRAME {
        return 0;
    }
    let mut accesses: Vec<(i64, i64)> = found
        .iter()
        .filter_map(|occurrence| match &occurrence.kind {
            Kind::Access {
                bytes: Some(bytes), ..
            } => Some((occurrence.offset, *bytes)),
            _ => None,
        })
        .collect();
    accesses.sort_unstable();
    let bases: BTreeSet<i64> = found
        .iter()
        .filter(|occurrence| {
            matches!(occurrence.kind, Kind::Address { base: true, .. }) && occurrence.offset < 0
        })
        .map(|occurrence| occurrence.offset)
        .collect();
    let objects = objects(&bases, &accesses, private_slots, 0);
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
    let object_of = |offset: i64| {
        objects
            .iter()
            .find(|&&(start, end)| offset >= start && offset < end)
            .copied()
    };
    // Members of the objects, and slots: accesses outside every object.
    let mut object_members: BTreeMap<i64, BTreeMap<i64, (String, i64)>> = BTreeMap::new();
    for &(start, end) in &objects {
        let inside: Vec<(i64, String, i64)> = typed
            .iter()
            .filter(|(offset, ..)| *offset >= start && *offset < end)
            .cloned()
            .collect();
        object_members.insert(start, members(&inside, start, end));
    }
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
    let mut definitions = Vec::new();
    let mut fields: Vec<(i64, String, i64)> = Vec::new();
    for &(start, end) in &objects {
        let name = format!("obj_{}", offset_name(start));
        let inner = &object_members[&start];
        if inner.is_empty() {
            fields.push((
                start,
                format!("uint8_t {name}[{}]", hex(end - start)),
                end - start,
            ));
            continue;
        }
        let inner_fields: Vec<(i64, String, i64)> = inner
            .iter()
            .map(|(&offset, (spelling, bytes))| {
                (
                    offset - start,
                    format!("{spelling} f_{:x}", offset - start),
                    *bytes,
                )
            })
            .collect();
        definitions.extend(structure(&name, end - start, &inner_fields));
        fields.push((start, format!("struct {name} {name}"), end - start));
    }
    for (&offset, (spelling, bytes)) in &slots {
        fields.push((
            offset,
            format!("{spelling} slot_{}", offset_name(offset)),
            *bytes,
        ));
    }
    fields.sort_by_key(|field| field.0);
    let taken = objects
        .iter()
        .map(|&(start, _)| format!("obj_{}", offset_name(start)))
        .chain(
            slots
                .keys()
                .map(|&offset| format!("slot_{}", offset_name(offset))),
        )
        .any(|name| names(lines, &name));
    if taken {
        return 0;
    }
    let fields: Vec<(i64, String, i64)> = fields
        .into_iter()
        .map(|(offset, declaration, bytes)| (offset - low, declaration, bytes))
        .collect();
    definitions.extend(structure(&structure_name, top - low, &fields));
    // The spelling of each use.
    let relative = |offset: i64| offset - low;
    let member = |offset: i64| -> Option<(String, &str)> {
        if let Some((start, _)) = object_of(offset) {
            let name = format!("obj_{}", offset_name(start));
            let inner = &object_members[&start];
            if offset == start && inner.is_empty() {
                return Some((format!("frame.{name}"), ""));
            }
            return inner.get(&offset).map(|(spelling, _)| {
                (
                    format!("frame.{name}.f_{:x}", offset - start),
                    spelling.as_str(),
                )
            });
        }
        slots.get(&offset).map(|(spelling, _)| {
            (
                format!("frame.slot_{}", offset_name(offset)),
                spelling.as_str(),
            )
        })
    };
    let mut replacements: Vec<(usize, std::ops::Range<usize>, String)> = Vec::new();
    for occurrence in &found {
        let offset = occurrence.offset;
        let text = match &occurrence.kind {
            Kind::Access { spelling, .. } => match member(offset) {
                Some((path, ty)) if ty == spelling => path,
                _ if relative(offset) == 0 => format!("*({spelling}*)&frame"),
                _ => format!(
                    "*({spelling}*)((uint8_t*)&frame + {})",
                    hex(relative(offset))
                ),
            },
            Kind::Address { argument, base, .. } => {
                // An address used in arithmetic is spelled from the frame,
                // not from a member it happens to start at.
                let whole = base
                    .then(|| object_of(offset))
                    .flatten()
                    .filter(|&(start, _)| start == offset)
                    .map(|(start, _)| format!("frame.obj_{}", offset_name(start)))
                    .or_else(|| base.then(|| member(offset).map(|(path, _)| path)).flatten());
                match (whole, argument) {
                    (Some(path), true) => format!("&{path}"),
                    (Some(path), false) => format!("(uint64_t)&{path}"),
                    (None, true) => format!("(uint8_t*)&frame + {}", hex(relative(offset))),
                    (None, false) => format!("((uint64_t)&frame + {})", hex(relative(offset))),
                }
            }
            Kind::Register { .. } => format!("((uint64_t)&frame + {})", hex(relative(0))),
        };
        replacements.push((occurrence.line, occurrence.span.clone(), text));
    }
    replacements.sort_by_key(|&(line, ref span, _)| std::cmp::Reverse((line, span.start)));
    for (line, span, text) in replacements {
        lines[line].replace_range(span, &text);
    }
    let local = format!(
        "    struct {structure_name} frame __attribute__((aligned(16))) {MARKER}; /*~ {} bytes from rsp - {} */",
        hex(top - low),
        hex(-low)
    );
    lines.insert(declaration + 1, local);
    lines.splice(declaration..declaration, definitions);
    1
}
