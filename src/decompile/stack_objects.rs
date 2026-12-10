//! The `--readable` guess for stack objects (`guesses`,
//! [`Candidate::StackObject`](super::guesses::Candidate::StackObject)).
//!
//! The default text keeps frame bytes a callee may reach as memory,
//! `*(uint64_t*)(rsp - 0x20)`, because nothing bounds the object a callee
//! is given. This view guesses the object instead: every frame address the
//! function's own routine lets go of as a value (`f(rsp - 0x28)`,
//! `v = rsp - 0x28`) starts an object, which reaches over the bytes the
//! function accesses above it, below the next such address, each less than
//! 8 bytes past the last (a parameter's home slot further up is not part
//! of it), and over the bytes a callee given an address in it is seen to
//! touch through that parameter in its own stored text (a negative offset
//! reaches below it). Objects whose
//! extents meet are one object. Each is declared once,
//! `struct obj_28 local_28 /*~*/; /*~ 0x18 bytes from rsp - 0x28 */`,
//! with a structure whose members are the accesses made at one offset with
//! one type, naturally aligned and overlapping no other access, and
//! padding elsewhere; its bytes then print as `local_28.f_8`,
//! `*(T*)((uint8_t*)&local_28 + 0xc)` where no member fits, and its
//! address as `&local_28` (a call argument) or `(uint64_t)&local_28`.
//! Frame bytes outside every object keep their default spelling, and so
//! does an object one of whose bytes the text addresses in a form this
//! cannot rewrite without changing a value. Only the function's own
//! routine is rewritten (a landing pad printed after it keeps the
//! default).

use std::collections::{BTreeMap, BTreeSet};

use super::guesses::{MARKER, code_ranges, in_code};

/// What a callee given a pointer as argument `index` (from 0, in the
/// printed order) is seen to touch through it: the byte offsets from the
/// pointer, `[low, high)`.
pub type CalleeExtent<'a> = &'a dyn Fn(&str, usize) -> Option<(i64, i64)>;

/// Objects of one function.
const MAX_OBJECTS: usize = 64;
/// The largest extent guessed.
const MAX_EXTENT: i64 = 0x10000;
/// Bytes between two accesses of one object (padding before a member
/// aligned to 8) at most, plus one.
const GAP: i64 = 8;

#[derive(Debug, Clone)]
enum Kind {
    /// `*(T*)(rsp - 0xN)`: `bytes` is `None` for a spelling of unknown
    /// size.
    Access {
        spelling: String,
        bytes: Option<i64>,
    },
    /// `rsp - 0xN` as a value: `call` is the callee and argument index
    /// when it is a whole call argument; `safe` says it can be replaced by
    /// one expression of the same value.
    Address {
        call: Option<(String, usize)>,
        argument: bool,
        safe: bool,
    },
}

#[derive(Debug, Clone)]
struct Occurrence {
    line: usize,
    /// The bytes replaced: the whole dereference, or the address.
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
    if length == 0 {
        return None;
    }
    let value = i64::from_str_radix(&digits[..length], radix).ok()?;
    Some((value, skip + length))
}

/// `*(T*)(` ending `before`: the start of the `*` and `T`.
fn dereference_before(before: &str) -> Option<(usize, String)> {
    let cast = before.strip_suffix('(')?;
    let inner_end = cast.len().checked_sub(1)?;
    if !cast.ends_with(')') {
        return None;
    }
    let open = cast[..inner_end].rfind('(')?;
    let spelling = cast[open + 1..inner_end].trim();
    if !spelling.ends_with('*') || spelling.contains(['(', ')']) {
        return None;
    }
    let star = open.checked_sub(1)?;
    if cast.as_bytes()[star] != b'*' {
        return None;
    }
    let pointee = spelling.strip_suffix('*')?.trim_end();
    if pointee.is_empty() {
        return None;
    }
    Some((star, pointee.to_owned()))
}

/// The call whose argument list holds `start` as the start of a whole
/// argument: its name and the argument's index.
fn enclosing_call(code: &str, start: usize, end: usize) -> Option<(Option<String>, usize)> {
    let bytes = code.as_bytes();
    let after = code[end..].trim_start();
    if !after.starts_with([',', ')']) {
        return None;
    }
    let mut depth = 0usize;
    let mut commas = 0usize;
    let mut last_comma = None;
    let mut at = start;
    while at > 0 {
        at -= 1;
        match bytes[at] {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth > 0 => depth -= 1,
            b'(' => {
                let begins = last_comma.unwrap_or(at + 1);
                if !code[begins..start].trim().is_empty() {
                    return None;
                }
                let name_end = at;
                let name_start = code[..name_end]
                    .bytes()
                    .rev()
                    .take_while(|&byte| ident_byte(byte) || byte == b':' || byte == b'~')
                    .count();
                let name = &code[name_end - name_start..name_end];
                let call = (!name.is_empty()
                    && !matches!(
                        name,
                        "if" | "while" | "for" | "switch" | "return" | "sizeof"
                    ))
                .then(|| name.to_owned());
                return Some((call, commas));
            }
            b'[' => return None,
            b',' if depth == 0 => {
                if last_comma.is_none() {
                    last_comma = Some(at + 1);
                }
                commas += 1;
            }
            _ => {}
        }
    }
    None
}

/// Whether `rsp - 0xN` between `before` and `after` is a whole operand
/// of the operators around it, so one parenthesised expression of the same
/// value can take its place.
fn whole_operand(before: &str, after: &str) -> bool {
    let before = before.trim_end();
    let after = after.trim_start();
    let left = before.ends_with("return")
        && before[..before.len() - 6]
            .bytes()
            .last()
            .is_none_or(|byte| !ident_byte(byte))
        || before.is_empty()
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

/// The frame references `rsp - 0xN` in the code of `line`.
fn occurrences(index: usize, line: &str, out: &mut Vec<Occurrence>) {
    let ranges = code_ranges(line);
    let bytes = line.as_bytes();
    let mut from = 0;
    while let Some(found) = line[from..].find("rsp - ") {
        let start = from + found;
        from = start + 6;
        if !in_code(&ranges, start) || start > 0 && ident_byte(bytes[start - 1]) {
            continue;
        }
        let Some((value, length)) = number(&line[start + 6..]) else {
            continue;
        };
        let end = start + 6 + length;
        if bytes.get(end).is_some_and(|&byte| ident_byte(byte)) || value <= 0 {
            continue;
        }
        let offset = -value;
        let before = &line[..start];
        if line[end..].starts_with(')')
            && let Some((star, spelling)) = dereference_before(before)
        {
            let bytes = crate::classes::fields::spelling_bytes(&spelling)
                .and_then(|bytes| i64::try_from(bytes).ok());
            out.push(Occurrence {
                line: index,
                span: star..end + 1,
                offset,
                kind: Kind::Access { spelling, bytes },
            });
            continue;
        }
        let call = enclosing_call(line, start, end)
            .and_then(|(name, index)| name.map(|name| (name, index)));
        out.push(Occurrence {
            line: index,
            span: start..end,
            offset,
            kind: Kind::Address {
                argument: call.is_some(),
                call,
                safe: whole_operand(before, &line[end..]),
            },
        });
    }
}

#[derive(Debug, Clone)]
struct Object {
    low: i64,
    high: i64,
}

/// One member: offset from the object's start, spelling, bytes.
type Member = (i64, String, i64);

fn hex(value: i64) -> String {
    if value < 10 {
        format!("{value}")
    } else {
        format!("{value:#x}")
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

/// The extents of the objects whose start addresses are `bases`: the
/// accesses `accesses` (offset, bytes) above each base up to the next, and
/// the bytes callees given an address in an object are seen to touch
/// (`reached`: the address, and the absolute range), merged where they
/// meet.
fn extents(
    bases: &BTreeSet<i64>,
    accesses: &[(i64, i64)],
    reached: &[(i64, i64, i64)],
) -> Vec<Object> {
    let mut objects: Vec<Object> = bases
        .iter()
        .map(|&base| Object {
            low: base,
            high: base,
        })
        .collect();
    loop {
        let starts: Vec<i64> = objects.iter().map(|object| object.low).collect();
        for (index, object) in objects.iter_mut().enumerate() {
            let next = starts.get(index + 1).copied().unwrap_or(0);
            for &(at, bytes) in accesses {
                if at >= object.low
                    && at < next.max(object.high)
                    && at < object.high.max(object.low) + GAP
                {
                    object.high = object.high.max(at + bytes);
                }
            }
            for &(base, low, high) in reached {
                if base >= object.low && base < object.high.max(object.low + 1) {
                    object.low = object.low.min(low);
                    object.high = object.high.max(high);
                }
            }
            if object.high == object.low {
                object.high = (object.low + 8).min(next);
            }
            object.high = object.high.min(0);
        }
        objects.sort_by_key(|object| object.low);
        let mut merged: Vec<Object> = Vec::with_capacity(objects.len());
        let mut changed = false;
        for object in objects {
            match merged.last_mut() {
                Some(last) if object.low < last.high => {
                    last.high = last.high.max(object.high);
                    changed = true;
                }
                _ => merged.push(object),
            }
        }
        objects = merged;
        if !changed {
            break;
        }
    }
    objects
        .into_iter()
        .filter(|object| object.low < object.high && object.high - object.low <= MAX_EXTENT)
        .collect()
}

/// The members of an object at `low` of `size` bytes from the accesses
/// in it (offset from `low`, spelling, bytes).
fn members(accesses: &[(i64, String, i64)], size: i64) -> Vec<Member> {
    let mut at: BTreeMap<i64, BTreeSet<(&str, i64)>> = BTreeMap::new();
    for (offset, spelling, bytes) in accesses {
        at.entry(*offset)
            .or_default()
            .insert((spelling.as_str(), *bytes));
    }
    let mut out = Vec::new();
    for (&offset, spellings) in &at {
        let [(spelling, bytes)] = spellings.iter().copied().collect::<Vec<_>>()[..] else {
            continue;
        };
        let align = if spelling.ends_with("_u") {
            1
        } else {
            bytes.min(16)
        };
        let overlaps = at.iter().any(|(&other, spellings)| {
            other != offset
                && spellings
                    .iter()
                    .any(|&(_, width)| other < offset + bytes && offset < other + width)
        });
        if offset % align == 0 && offset + bytes <= size && !overlaps {
            out.push((offset, spelling.to_owned(), bytes));
        }
    }
    out
}

fn definition(name: &str, size: i64, members: &[Member]) -> Vec<String> {
    let mut out = vec![format!("struct {name} {{")];
    let mut at = 0;
    for (offset, spelling, bytes) in members {
        if *offset > at {
            out.push(format!("    uint8_t pad_{at:x}[{}];", hex(offset - at)));
        }
        out.push(format!("    {spelling} f_{offset:x};"));
        at = offset + bytes;
    }
    if size > at {
        out.push(format!("    uint8_t pad_{at:x}[{}];", hex(size - at)));
    }
    out.push("};".to_owned());
    out
}

/// Render the stack objects of the function in `lines` (the declaration
/// at `declaration`). Returns the number of objects declared.
pub fn apply(
    lines: &mut Vec<String>,
    declaration: usize,
    callees: Option<CalleeExtent<'_>>,
) -> usize {
    let body = routine(lines, declaration);
    let mut found = Vec::new();
    for index in body.clone() {
        occurrences(index, &lines[index], &mut found);
    }
    let bases: BTreeSet<i64> = found
        .iter()
        .filter(|occurrence| matches!(occurrence.kind, Kind::Address { .. }))
        .map(|occurrence| occurrence.offset)
        .collect();
    if bases.is_empty() || bases.len() > MAX_OBJECTS {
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
    let reached: Vec<(i64, i64, i64)> = found
        .iter()
        .filter_map(|occurrence| match (&occurrence.kind, callees) {
            (
                Kind::Address {
                    call: Some((name, index)),
                    ..
                },
                Some(callees),
            ) => callees(name, *index)
                .filter(|&(low, high)| low < high && high - low <= MAX_EXTENT)
                .map(|(low, high)| {
                    (
                        occurrence.offset,
                        occurrence.offset + low,
                        occurrence.offset + high,
                    )
                }),
            _ => None,
        })
        .collect();
    let objects = extents(&bases, &accesses, &reached);
    let mut declared = Vec::new();
    let mut replacements: Vec<(usize, std::ops::Range<usize>, String)> = Vec::new();
    for object in &objects {
        let inside: Vec<&Occurrence> = found
            .iter()
            .filter(|occurrence| occurrence.offset >= object.low && occurrence.offset < object.high)
            .collect();
        let rewritable = inside.iter().all(|occurrence| match &occurrence.kind {
            Kind::Access { bytes, .. } => {
                bytes.is_some_and(|bytes| occurrence.offset + bytes <= object.high)
            }
            Kind::Address { safe, argument, .. } => *safe || *argument,
        });
        let key = format!("{:x}", -object.low);
        let local = format!("local_{key}");
        let structure = format!("obj_{key}");
        if !rewritable || names(lines, &local) || names(lines, &structure) {
            continue;
        }
        let size = object.high - object.low;
        let typed: Vec<(i64, String, i64)> = inside
            .iter()
            .filter_map(|occurrence| match &occurrence.kind {
                Kind::Access {
                    spelling,
                    bytes: Some(bytes),
                } => Some((occurrence.offset - object.low, spelling.clone(), *bytes)),
                _ => None,
            })
            .collect();
        let members = members(&typed, size);
        for occurrence in inside {
            let offset = occurrence.offset - object.low;
            let member = members
                .iter()
                .find(|(at, ..)| *at == offset)
                .map(|(_, spelling, _)| spelling.as_str());
            let text = match &occurrence.kind {
                Kind::Access { spelling, .. } if member == Some(spelling.as_str()) => {
                    format!("{local}.f_{offset:x}")
                }
                Kind::Access { spelling, .. } if offset == 0 => format!("*({spelling}*)&{local}"),
                Kind::Access { spelling, .. } => {
                    format!("*({spelling}*)((uint8_t*)&{local} + {})", hex(offset))
                }
                Kind::Address { argument: true, .. } if offset == 0 => format!("&{local}"),
                Kind::Address { argument: true, .. } if member.is_some() => {
                    format!("&{local}.f_{offset:x}")
                }
                Kind::Address { argument: true, .. } => {
                    format!("(uint8_t*)&{local} + {}", hex(offset))
                }
                Kind::Address { .. } if offset == 0 => format!("(uint64_t)&{local}"),
                Kind::Address { .. } => format!("((uint64_t)&{local} + {})", hex(offset)),
            };
            replacements.push((occurrence.line, occurrence.span.clone(), text));
        }
        declared.push((
            definition(&structure, size, &members),
            format!(
                "    struct {structure} {local} {MARKER}; /*~ {} bytes from rsp - {} */",
                hex(size),
                hex(-object.low)
            ),
        ));
    }
    if declared.is_empty() {
        return 0;
    }
    replacements.sort_by_key(|&(line, ref span, _)| std::cmp::Reverse((line, span.start)));
    for (line, span, text) in replacements {
        lines[line].replace_range(span, &text);
    }
    let count = declared.len();
    let mut structures = Vec::new();
    let mut locals = Vec::new();
    for (definition, local) in declared {
        structures.extend(definition);
        locals.push(local);
    }
    lines.splice(declaration + 1..declaration + 1, locals);
    lines.splice(declaration..declaration, structures);
    count
}

/// The bytes the function in `lines` (its declaration the first line that
/// opens a definition) reads or writes through its parameter `register`,
/// as `(offset, bytes)`: `*(T*)(r + 0xN)`, `*(T*)(r - 0xN)`, `*(T*)r`,
/// and with `r` declared `T *r`, `*r` and `r[N]`. Other uses add nothing.
pub fn pointer_accesses(lines: &[&str], register: &str) -> Vec<(i64, i64)> {
    let Some(declaration) = lines.iter().position(|line| {
        !line.starts_with([' ', '\t', '/', '}', '#']) && line.ends_with(") {") && line.contains('(')
    }) else {
        return Vec::new();
    };
    let header = lines[declaration];
    let element = header
        .find(&format!("*{register}"))
        .filter(|&at| {
            header[at + 1 + register.len()..].starts_with([',', ')'])
                && header[..at]
                    .ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == ' ')
        })
        .and_then(|at| {
            let before = header[..at].trim_end();
            let start = before.rfind(['(', ',']).map_or(0, |at| at + 1);
            crate::classes::fields::spelling_bytes(before[start..].trim())
                .and_then(|bytes| i64::try_from(bytes).ok())
        });
    let mut out = Vec::new();
    for line in &lines[declaration + 1..] {
        if *line == "}" {
            break;
        }
        let ranges = code_ranges(line);
        let bytes = line.as_bytes();
        for (at, _) in line.match_indices(register) {
            let end = at + register.len();
            if !in_code(&ranges, at)
                || at > 0 && ident_byte(bytes[at - 1])
                || bytes.get(end).is_some_and(|&byte| ident_byte(byte))
            {
                continue;
            }
            let before = &line[..at];
            let after = &line[end..];
            let offset = if after.starts_with(')') {
                Some(0)
            } else if let Some(rest) = after.strip_prefix(" + ") {
                number(rest)
                    .filter(|&(_, length)| rest[length..].starts_with(')'))
                    .map(|(value, _)| value)
            } else if let Some(rest) = after.strip_prefix(" - ") {
                number(rest)
                    .filter(|&(_, length)| rest[length..].starts_with(')'))
                    .map(|(value, _)| -value)
            } else {
                None
            };
            if let (Some(offset), Some((_, spelling))) = (offset, dereference_before(before)) {
                if let Some(size) = crate::classes::fields::spelling_bytes(&spelling) {
                    out.push((offset, size as i64));
                }
                continue;
            }
            if let Some(cast) = before.strip_suffix(')')
                && let Some(open) = cast.rfind("*(")
                && open + 2 <= cast.len()
                && cast[open + 2..].ends_with('*')
                && !cast[open + 2..].contains(['(', ')'])
            {
                let spelling = cast[open + 2..cast.len() - 1].trim_end();
                if let Some(size) = crate::classes::fields::spelling_bytes(spelling) {
                    out.push((0, size as i64));
                }
                continue;
            }
            let Some(element) = element else {
                continue;
            };
            if let Some(subscript) = after.strip_prefix('[')
                && let (sign, digits) = match subscript.strip_prefix('-') {
                    Some(digits) => (-1, digits),
                    None => (1, subscript),
                }
                && let Some((index, length)) = number(digits)
                && digits[length..].starts_with(']')
            {
                out.push((sign * index * element, element));
            } else if before.ends_with('*')
                && !before[..before.len() - 1].ends_with(|c: char| {
                    c.is_ascii_alphanumeric() || c == '_' || c == ')' || c == ']'
                })
            {
                out.push((0, element));
            }
        }
    }
    out
}
