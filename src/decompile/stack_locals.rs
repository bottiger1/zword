//! Stack slots of the `--readable` view as variables of their own, where
//! nothing else can reach them (`stack_objects` keeps the rest of the frame
//! in one structure).
//!
//! The default text keeps a slot as memory, `*(uint32_t*)(rsp + 0x10)`, when
//! it is used at two types or an address in the stack goes somewhere. Three
//! kinds become variables here, named by the offset from the entry stack
//! pointer:
//!
//! - `local_<hex>`: the frame of a function that makes no address in it,
//!   neither in the text nor in its instructions ([`StackFacts::addresses`]).
//! - `home_<hex>`: the 32 bytes above the return address, which the
//!   Microsoft x64 convention gives to the function. An object of the frame
//!   cannot reach them, the return address lies between. MSVC places only
//!   objects of up to 8 bytes there, each in a slot of its own; the text
//!   says so ([`HOME`]) where the address of one is used. Such a slot is
//!   declared 8 bytes wide, whatever part of it the function names. A
//!   slot whose address is used and the one below it, whose end that may be,
//!   are members of one structure, unless the one below only saves a register
//!   ([`StackFacts::saved`]) or every callee takes the slot by
//!   reference, which is to an object. Where the function uses the slot below in a way
//!   the text does not show (a spill the header names), both keep their
//!   addresses. So does a slot whose value at entry may be read, and
//!   the slots from which a variable argument list may start.
//! - `stack_<hex>`: a stack argument the declaration lists, or a slot of one
//!   the function writes before it reads it; where the declaration names the
//!   parameter, its loads have that name. One whose address is used keeps
//!   it, as the address may be the end of the argument below, which the
//!   caller filled; so does that argument. One the function stores in before
//!   a tail call keeps its address too: the store is an argument of that
//!   call ([`StackFacts::handed`]).
//!
//! A variable has the type of the slot's accesses when they agree. Bytes
//! used at several types are one variable of the widest access's type, and
//! the other accesses are casts of it. Live ranges are told apart only for a
//! stack argument whose slot the function uses again (`stack_arguments`):
//! what is read before any store is the parameter.
//!
//! An instruction that is not lifted and touches memory may use any slot, so
//! a text with one keeps the addresses.
//!
//! All of this holds where the code is entered by a call and the stack
//! pointer is at the return address ([`StackFacts::entered_by_call`]). A
//! part of a function starts in the frame of that function, which may have
//! handed on any address in it: it names no slot (`stack_objects`).

use std::collections::BTreeSet;
use std::ops::Range;

use super::guesses::{code_ranges, ident_byte, in_code};
use super::stack_arguments::{Phase, Received, Use, declares, mentions, parameters, phases};
use super::stack_floor::StackFacts;
use super::stack_objects::{
    Kind, Occurrence, call_argument, converts, given_as, hex, names, symbolic_argument,
};
use super::stack_types::Pointee;
use crate::classes::fields::{canonical, spelling_bytes};

/// The `// assumes:` clause of home slots whose address is used.
pub(super) const HOME: &str = "each 8-byte slot of the home space (rsp + 8 to rsp + 0x27) taken \
     as an object of its own, as MSVC lays it out";

/// The end of the home space.
const HOME_END: i64 = 0x28;

/// Bytes declared as one variable or structure member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Storage {
    pub offset: i64,
    pub bytes: i64,
    /// The type of the variable, or of its elements.
    pub spelling: String,
    /// The elements of an array.
    pub elements: Option<i64>,
}

fn unsigned(bytes: i64) -> Option<&'static str> {
    Some(match bytes {
        1 => "uint8_t",
        2 => "uint16_t",
        4 => "uint32_t",
        8 => "uint64_t",
        16 => "uint128_t",
        _ => return None,
    })
}

pub(super) fn integral(spelling: &str) -> bool {
    matches!(
        spelling,
        "uint8_t"
            | "int8_t"
            | "uint16_t"
            | "int16_t"
            | "uint32_t"
            | "int32_t"
            | "uint64_t"
            | "int64_t"
            | "uint128_t"
    )
}

fn same(left: &str, right: &str) -> bool {
    left == right || canonical(left).is_some_and(|left| Some(left) == canonical(right))
}

/// The one type of `accesses`, or the number most of them read or write, or
/// the unsigned integer of their width.
fn agreed(accesses: &[&(i64, String, i64)]) -> Option<String> {
    let (_, first, bytes) = accesses.first()?;
    if accesses
        .iter()
        .all(|(_, spelling, _)| same(first, spelling))
    {
        return Some(first.clone());
    }
    // The others name its bits, `*(uint32_t*)&x`.
    for number in ["float", "double"] {
        let own = accesses.iter().filter(|access| access.1 == number).count();
        if own * 2 > accesses.len() {
            return Some(number.to_owned());
        }
    }
    unsigned(*bytes).map(str::to_owned)
}

/// The numbers the bytes `[low, high)` hold, with their size: all but the
/// `accesses` of more than one are of the size of a `float` or a `double`,
/// at multiples of it, and most of these read or write it. They are at least
/// as many as the wider ones.
fn numbers(accesses: &[(i64, String, i64)], low: i64, high: i64) -> Option<(&'static str, i64)> {
    [("float", 4), ("double", 8)]
        .into_iter()
        .find(|&(number, lane)| {
            let count = |wanted: &dyn Fn(&str, i64) -> bool| {
                let wanted = accesses
                    .iter()
                    .filter(|(_, own, bytes)| wanted(own, *bytes));
                wanted.count()
            };
            let wide = count(&|_, bytes| bytes > lane);
            let own = count(&|spelling, _| spelling == number);
            let other = accesses.len() - wide - own;
            wide > 0
                && own >= wide
                && own > other
                && (high - low) % lane == 0
                && accesses.iter().all(|(offset, _, bytes)| {
                    *bytes > lane || *bytes == lane && (offset - low) % lane == 0
                })
        })
}

impl Storage {
    /// The variable of the bytes `[low, high)`, which `accesses` (offset,
    /// type, bytes) make up.
    fn over(accesses: &[(i64, String, i64)], low: i64, high: i64) -> Self {
        if let Some((spelling, lane)) = numbers(accesses, low, high) {
            return Self {
                offset: low,
                bytes: high - low,
                spelling: spelling.to_owned(),
                elements: Some((high - low) / lane),
            };
        }
        let whole: Vec<_> = accesses
            .iter()
            .filter(|(offset, _, bytes)| *offset == low && offset + bytes == high)
            .collect();
        match agreed(&whole) {
            Some(spelling) => Self {
                offset: low,
                bytes: high - low,
                spelling,
                elements: None,
            },
            None => Self {
                offset: low,
                bytes: high - low,
                spelling: "uint8_t".to_owned(),
                elements: Some(high - low),
            },
        }
    }

    /// The whole 8-byte slot at `offset`, whose address goes somewhere.
    fn slot(accesses: &[(i64, String, i64)], offset: i64) -> Self {
        let widest = accesses
            .iter()
            .filter(|access| access.0 == offset)
            .map(|access| access.2)
            .max();
        let whole: Vec<_> = accesses
            .iter()
            .filter(|access| access.0 == offset && Some(access.2) == widest)
            .collect();
        let bytes = widest.unwrap_or(1);
        Self {
            offset,
            bytes: 8,
            spelling: agreed(&whole).unwrap_or_else(|| "uint8_t".to_owned()),
            elements: (bytes < 8).then(|| 8 / bytes),
        }
    }

    pub fn holds(&self, offset: i64, bytes: i64) -> bool {
        offset >= self.offset && offset + bytes <= self.offset + self.bytes
    }

    /// The type and the declarator: `T` and `name`, `*name` or `name[N]`.
    fn local(&self, name: &str) -> (String, String) {
        let base = self.spelling.trim_end_matches(['*', ' ']);
        let stars = self.spelling[base.len()..].replace(' ', "");
        let count = self
            .elements
            .map_or(String::new(), |count| format!("[{}]", hex(count)));
        // The casts read it as 16-byte vectors.
        let aligned = if self.elements.is_some() && self.bytes >= 16 {
            " __attribute__((aligned(16)))"
        } else {
            ""
        };
        (base.to_owned(), format!("{stars}{name}{count}{aligned}"))
    }

    /// The declaration as a structure member.
    pub fn declaration(&self, name: &str) -> String {
        match self.elements {
            Some(count) => format!("{} {name}[{}]", self.spelling, hex(count)),
            None => format!("{} {name}", self.spelling),
        }
    }

    /// The spelling of `*(spelling*)` at `offset`, inside the variable
    /// `path` names; `stored` when it is written or has its address taken.
    pub fn access(&self, path: &str, offset: i64, spelling: &str, stored: bool) -> String {
        let at = offset - self.offset;
        let element = match self.elements {
            Some(count) => self.bytes / count,
            None => self.bytes,
        };
        let part = match self.elements {
            Some(_) if at % element == 0 => Some(format!("{path}[{}]", hex(at / element))),
            None if at == 0 => Some(path.to_owned()),
            _ => None,
        };
        if let Some(part) = &part {
            if same(spelling, &self.spelling) {
                return part.clone();
            }
            let pointer = |text: &str| text.ends_with('*');
            let width = spelling_bytes(spelling).and_then(|bytes| i64::try_from(bytes).ok());
            let converts = integral(&self.spelling)
                && (integral(spelling) && width.is_some_and(|width| width <= element)
                    || pointer(spelling) && element == 8)
                || pointer(&self.spelling)
                    && (pointer(spelling) || integral(spelling) && width == Some(8));
            if !stored && converts {
                return format!("({spelling}){part}");
            }
        }
        let name = match self.elements {
            Some(_) => path.to_owned(),
            None => format!("&{path}"),
        };
        if at == 0 {
            format!("*({spelling}*){name}")
        } else {
            format!("*({spelling}*)((uint8_t*){name} + {})", hex(at))
        }
    }

    /// Whether C++ converts that address, as [`Self::address`] spells it for a
    /// call, to a pointer to `pointee`.
    pub fn taken_by(&self, offset: i64, pointee: &Pointee) -> bool {
        let at = offset - self.offset;
        let element = self.elements.map(|count| self.bytes / count);
        let inside = at == 0 || element.is_some_and(|element| at % element == 0);
        pointee.takes(if inside { &self.spelling } else { "uint8_t" })
    }

    /// The spelling of the address `offset`, as a call argument or as an
    /// integer.
    pub fn address(&self, path: &str, offset: i64, argument: bool) -> String {
        let at = offset - self.offset;
        let element = self.elements.map(|count| self.bytes / count);
        let name = match element {
            Some(element) if at != 0 && at % element == 0 => {
                format!("&{path}[{}]", hex(at / element))
            }
            Some(_) => path.to_owned(),
            None => format!("&{path}"),
        };
        let inside = at == 0 || element.is_some_and(|element| at % element == 0);
        match (inside, argument) {
            (true, true) => name,
            (true, false) => format!("(uint64_t){name}"),
            (false, true) => format!("(uint8_t*){name} + {}", hex(at)),
            (false, false) => format!("((uint64_t){name} + {})", hex(at)),
        }
    }
}

/// The type the access at `span` of `line` has as a part of `storage`: a
/// zero stored to a number of its size is that number, the same bits.
pub(super) fn stored_as<'a>(
    storage: &'a Storage,
    spelling: &'a str,
    line: &str,
    span: &Range<usize>,
) -> &'a str {
    let element = storage.bytes / storage.elements.unwrap_or(1);
    let number = matches!(storage.spelling.as_str(), "float" | "double");
    // `x = 0;`, also as a part of `x = y = 0;`.
    let (before, after) = (line[..span.start].trim(), &line[span.end..]);
    // Eight bytes of zeros in a chain may be those of a pointer, which
    // assigns to no number.
    let zero = (after == " = 0;" || element == 4 && after.starts_with(" = "))
        && after.ends_with(" = 0;")
        && !after.contains(['?', ','])
        && (before.is_empty() || before.ends_with(" ="));
    let fits = integral(spelling)
        && spelling_bytes(spelling).and_then(|bytes| i64::try_from(bytes).ok()) == Some(element);
    if number && zero && fits {
        &storage.spelling
    } else {
        spelling
    }
}

/// The variables of `accesses`: those that overlap share one.
pub(super) fn storages(accesses: &[(i64, String, i64)]) -> Vec<Storage> {
    let mut sorted = accesses.to_vec();
    sorted.sort_by_key(|&(offset, _, bytes)| (offset, bytes));
    let mut runs: Vec<(i64, i64, usize)> = Vec::new();
    for (index, (offset, _, bytes)) in sorted.iter().enumerate() {
        match runs.last_mut() {
            Some((_, high, _)) if offset < high => *high = (*high).max(offset + bytes),
            _ => runs.push((*offset, offset + bytes, index)),
        }
    }
    let ends: Vec<usize> = runs
        .iter()
        .skip(1)
        .map(|run| run.2)
        .chain(std::iter::once(sorted.len()))
        .collect();
    runs.iter()
        .zip(ends)
        .map(|(&(low, high, start), end)| Storage::over(&sorted[start..end], low, high))
        .collect()
}

/// Whether the access between `before` and `after` is written, or its
/// address taken.
pub(super) fn stored(before: &str, after: &str) -> bool {
    let after = after.trim_start();
    after.starts_with('=') && !after.starts_with("==")
        || [
            "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>=", "++", "--",
        ]
        .iter()
        .any(|operator| after.starts_with(operator))
        || before.ends_with("++")
        || before.ends_with("--")
        || address_taken(before)
}

/// Whether the access at `span` of `line` has to name the bytes: it is
/// written, has its address taken, or is what a callee takes by reference,
/// `f(*(int64_t *)(rsp - 0x10))` as the prototype has it spelled
/// (`types::present::references`): of a cast the callee would change a copy.
pub(super) fn needs_place(line: &str, span: &std::ops::Range<usize>) -> bool {
    stored(&line[..span.start], &line[span.end..])
        || pointer_in_declaration(&line[span.clone()]) && call_argument(line, span.start, span.end)
}

/// Whether `access`, `*(T)(...)`, has its type spelled as a declaration
/// does, with no star right after a name: `int64_t *`, `int ***`,
/// `const char *const *`, `int (**)(int)`, `int (Node::**)(int)`. The text's
/// own access of a number is `int64_t*`.
fn pointer_in_declaration(access: &str) -> bool {
    let Some(cast) = access.strip_prefix("*(") else {
        return false;
    };
    let mut depth = 0usize;
    let mut before = b'(';
    for byte in cast.bytes() {
        match byte {
            b')' if depth == 0 => return false,
            b')' => depth -= 1,
            b'(' => depth += 1,
            b'*' if !ident_byte(before) && before != b'*' => return true,
            _ => {}
        }
        before = byte;
    }
    false
}

/// `&` right before an access: the unary operator, as the printer puts a
/// space after the binary ones.
pub(super) fn address_taken(before: &str) -> bool {
    before.ends_with('&')
}

/// Whether the address between `start` and `end` is used only as it is: a
/// call argument, an assigned or returned value or a choice of `?:`, through
/// casts and parentheses. Any other use may step it.
pub(super) fn whole_value(line: &str, start: usize, end: usize) -> bool {
    whole_use(line, start, end).is_some()
}

/// How [`whole_value`] knows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whole {
    Plain,
    /// It is compared, or an argument of an operator or of an instance of a
    /// template: beside an index a home slot has no name for these.
    Alone,
}

/// Whether the address is an operand of a comparison: nothing is added to it.
pub(super) fn compared(line: &str, start: usize, end: usize) -> bool {
    whole_use(line, start, end) == Some(Whole::Alone)
}

fn whole_use(line: &str, start: usize, end: usize) -> Option<Whole> {
    let (mut start, mut end) = (start, end);
    loop {
        if call_argument(line, start, end) {
            return Some(match symbolic_argument(line, start, end) {
                true => Whole::Alone,
                false => Whole::Plain,
            });
        }
        let before = line[..start].trim_end();
        let after = line[end..].trim_start();
        // A cast: `(T*)` before the operand.
        if before.ends_with(')')
            && let Some(open) = before.rfind('(')
            && before[open + 1..before.len() - 1]
                .trim_end_matches(['*', ' '])
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"_ ".contains(&byte))
            && !before[..open].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
        {
            start = open;
            continue;
        }
        if before.ends_with('(')
            && after.starts_with(')')
            && !before[..before.len() - 1]
                .ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == ']')
        {
            start = before.len() - 1;
            end = line.len() - after.len() + 1;
            continue;
        }
        if before.ends_with(['?', ':']) || after.starts_with(':') {
            // The value of `a ? b : c` is the operand from here on.
            match enclosing(line, start, end) {
                Some((open, close)) => {
                    (start, end) = (open, close);
                    let outer = line[..open].trim_end();
                    if outer.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                        || super::stack_objects::dereference_before(&line[..=open]).is_some()
                    {
                        return Some(Whole::Plain);
                    }
                    continue;
                }
                None => return Some(Whole::Plain),
            }
        }
        let assigned = before.ends_with('=')
            && !["==", "!=", "<=", ">=", "+=", "-=", "&=", "|=", "^=", "*="]
                .iter()
                .any(|operator| before.ends_with(operator));
        let returned = before.ends_with("return") || before.ends_with("return /*?*/");
        return if (assigned || returned) && after.starts_with(';') {
            Some(Whole::Plain)
        } else {
            only_compared(before, after).then_some(Whole::Alone)
        };
    }
}

/// Whether the address between `before` and `after` is an operand of a
/// comparison, or the byte distance from a variable to it, which is made a
/// number of elements: `(int64_t)(rsp + 8 - v5) >> 3`. MSVC compares the
/// address of a parameter with the bounds of the vector it is appended to.
fn only_compared(before: &str, after: &str) -> bool {
    const COMPARISONS: [&str; 6] = [" ==", " !=", " <=", " >=", " <", " >"];
    let opens = |text: &str| {
        text.is_empty()
            || text.ends_with(['(', ',', '?', ':'])
            || [" =", "&&", "||", "return"]
                .iter()
                .any(|end| text.ends_with(end))
    };
    let closes = |text: &str| {
        text.is_empty()
            || text.starts_with([')', ',', ';', '?', ':'])
            || text.starts_with("&&")
            || text.starts_with("||")
    };
    // The other operand is no address of the stack itself: how two variables
    // lie to each other is not what the text says.
    let on_stack = |text: &str| names(&[text.to_owned()], "rsp");
    let left = COMPARISONS
        .iter()
        .find_map(|operator| before.strip_suffix(operator));
    if let Some(left) = left {
        return closes(after) && !on_stack(last_operand(left));
    }
    let right = COMPARISONS
        .iter()
        .find_map(|operator| after.strip_prefix(&format!("{} ", operator.trim_start())));
    if let Some(right) = right {
        return opens(before) && !on_stack(first_operand(right));
    }
    let distance = after.strip_prefix("- ").and_then(|rest| {
        let end = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            .count();
        (end > 0 && !rest.starts_with("rsp") && !rest.as_bytes()[0].is_ascii_digit())
            .then(|| &rest[end..])
    });
    distance.is_some_and(|rest| rest.starts_with(") >> ")) && before.ends_with("(int64_t)(")
}

/// The operand `text` starts with, up to `&&`, `||`, `,`, `?`, `:`, `;` or
/// the end of the parentheses around it.
fn first_operand(text: &str) -> &str {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth == 0 => return &text[..at],
            b')' | b']' => depth -= 1,
            b',' | b';' | b'?' if depth == 0 => return &text[..at],
            b' ' if depth == 0
                && [" && ", " || ", " : "]
                    .iter()
                    .any(|end| text[at..].starts_with(end)) =>
            {
                return &text[..at];
            }
            _ => {}
        }
    }
    text
}

/// The operand `text` ends with, as [`first_operand`].
fn last_operand(text: &str) -> &str {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate().rev() {
        match byte {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth == 0 => return &text[at + 1..],
            b'(' | b'[' => depth -= 1,
            b',' | b';' | b'?' if depth == 0 => return &text[at + 1..],
            b' ' if depth == 0
                && [" && ", " || ", " : "]
                    .iter()
                    .any(|end| text[..=at].ends_with(end)) =>
            {
                return &text[at + 1..];
            }
            _ => {}
        }
    }
    text
}

/// The parentheses around `[start, end)`: the offset of the opening one and
/// the one past the closing one.
fn enclosing(line: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    let ranges = code_ranges(line);
    let bytes = line.as_bytes();
    let find = |at: &mut dyn Iterator<Item = usize>, inward: u8, outward: u8| {
        let mut depth = 0usize;
        at.filter(|&at| in_code(&ranges, at)).find(|&at| {
            if bytes[at] == inward {
                depth += 1;
            } else if bytes[at] == outward {
                if depth == 0 {
                    return true;
                }
                depth -= 1;
            }
            false
        })
    };
    let open = find(&mut (0..start).rev(), b')', b'(')?;
    let close = find(&mut (end..bytes.len()), b'(', b')')?;
    Some((open, close + 1))
}

/// What replaces the stack addresses of a function.
#[derive(Debug, Default)]
pub(super) struct Edits {
    /// Structures, before the declaration.
    pub definitions: Vec<String>,
    /// The locals: type and declarator.
    pub locals: Vec<(String, String)>,
    /// Declarations with the value the variable starts with.
    pub initial: Vec<String>,
    pub replacements: Vec<(usize, Range<usize>, String)>,
    /// Whether they are the frame structure.
    pub structure: bool,
    /// [`super::stack_objects::Made::variables`].
    pub variables: Vec<(String, String)>,
    /// The function's declaration with the parameters it does not list.
    pub declaration: Option<String>,
    /// The objects with a loaded type, by what the text calls them.
    pub objects: Vec<(String, super::stack_types::ObjectType)>,
    /// Clauses of the `// assumes:` line.
    pub clauses: BTreeSet<&'static str>,
}

/// Whether the text shows an instruction that was not lifted and may use
/// memory.
pub(super) fn has_opaque(lines: &[String]) -> bool {
    lines.iter().any(|line| {
        line.contains("/* opaque memory")
            || line.contains("__opaque(\"") && line.contains("\", memory)")
    })
}

fn typed(occurrences: &[&Occurrence]) -> Option<Vec<(i64, String, i64)>> {
    occurrences
        .iter()
        .filter_map(|occurrence| match &occurrence.kind {
            Kind::Access { spelling, bytes } => {
                Some(bytes.map(|bytes| (occurrence.offset, spelling.clone(), bytes)))
            }
            _ => None,
        })
        .collect()
}

/// The accesses of `occurrences` whose size the spelling says; the others
/// name the whole object of a slot.
fn sized(occurrences: &[&Occurrence]) -> Vec<(i64, String, i64)> {
    occurrences
        .iter()
        .filter_map(|occurrence| match &occurrence.kind {
            Kind::Access {
                spelling,
                bytes: Some(bytes),
            } => Some((occurrence.offset, spelling.clone(), *bytes)),
            _ => None,
        })
        .collect()
}

fn is_stored(lines: &[String], occurrence: &Occurrence) -> bool {
    needs_place(&lines[occurrence.line], &occurrence.span)
}

/// The frame bytes `below` (every use of one in the text) as locals: `None`
/// when an address of one is made.
pub(super) fn frame(lines: &[String], below: &[&Occurrence], facts: &StackFacts) -> Option<Edits> {
    let addressed = below.iter().any(|occurrence| {
        !matches!(occurrence.kind, Kind::Access { .. })
            || address_taken(&lines[occurrence.line][..occurrence.span.start])
    });
    if addressed || facts.addresses.iter().any(|&at| at < 0) || has_opaque(lines) {
        return None;
    }
    let accesses = typed(below)?;
    let mut edits = Edits::default();
    let variables = storages(&accesses);
    for variable in &variables {
        let name = format!("local_{:x}", -variable.offset);
        if names(lines, &name) {
            return None;
        }
        edits.locals.push(variable.local(&name));
    }
    for occurrence in below {
        let Kind::Access {
            spelling,
            bytes: Some(bytes),
        } = &occurrence.kind
        else {
            return None;
        };
        let variable = variables
            .iter()
            .find(|variable| variable.holds(occurrence.offset, *bytes))?;
        let name = format!("local_{:x}", -variable.offset);
        edits.replacements.push((
            occurrence.line,
            occurrence.span.clone(),
            variable.access(
                &name,
                occurrence.offset,
                stored_as(
                    variable,
                    spelling,
                    &lines[occurrence.line],
                    &occurrence.span,
                ),
                is_stored(lines, occurrence),
            ),
        ));
    }
    Some(edits)
}

/// The type the declaration `line` gives the parameter `name`, with its
/// size.
fn parameter(line: &str, name: &str) -> Option<(String, i64)> {
    let ranges = code_ranges(line);
    let at = line.match_indices(name).map(|(at, _)| at).find(|&at| {
        in_code(&ranges, at)
            && line[at + name.len()..]
                .trim_start()
                .starts_with([',', ')', '/'])
    })?;
    let before = &line[..at];
    let from = before.rfind(['(', ','])? + 1;
    let spelling = before[from..].trim();
    if spelling.is_empty() || spelling.contains('/') {
        return None;
    }
    let bytes = if spelling.ends_with('*') {
        8
    } else {
        i64::try_from(spelling_bytes(spelling)?).ok()?
    };
    (bytes <= 8).then(|| (spelling.to_owned(), bytes))
}

/// The declaration `header` with `added` as its last parameters: `None`
/// unless it lists a parameter for each of the `registers` and after them
/// only stack arguments, from the first on.
fn with_parameters(header: &str, registers: i64, added: &[String]) -> Option<String> {
    let close = header.strip_suffix(" {")?.strip_suffix(')')?;
    let ranges = code_ranges(header);
    let mut depth = 0;
    let open = (0..close.len())
        .rev()
        .filter(|&at| in_code(&ranges, at))
        .find(|&at| {
            match header.as_bytes()[at] {
                b')' => depth += 1,
                b'(' if depth == 0 => return true,
                b'(' => depth -= 1,
                _ => {}
            }
            false
        })?;
    let list = &close[open + 1..];
    // The type of a function pointer or a template has commas of its own.
    if list.contains(['(', '<', '.']) || list.contains("/*") {
        return None;
    }
    let mut listed = list.split(", ").skip(usize::try_from(registers).ok()?);
    let mut at = 8 * registers + 8;
    let count = list.split(", ").count() as i64;
    let stack = listed.all(|parameter| {
        let whole = parameter.ends_with(&format!("stack_{at:x}"));
        at += 8;
        whole
    });
    (count >= registers && stack).then(|| format!("{close}, {}) {{", added.join(", ")))
}

/// The home slots whose store of their own register the header says is left
/// out: a variable for one the text still reads would have no value.
fn unshown_spills(lines: &[String]) -> BTreeSet<i64> {
    lines
        .iter()
        .take_while(|line| !line.ends_with('{'))
        .filter_map(|line| line.strip_prefix("// assumes: "))
        .flat_map(|line| line.split("; "))
        .filter_map(|clause| {
            let (registers, rest) = clause
                .strip_prefix("spills of ")?
                .split_once(" to the home space")?;
            // Alone or `for va_start`.
            rest.ends_with(" not shown").then_some(registers)
        })
        .flat_map(|registers| registers.split(", "))
        .filter_map(|register| {
            let at = ["rcx", "rdx", "r8", "r9"]
                .iter()
                .position(|&name| name == register)?;
            Some(8 * at as i64 + 8)
        })
        .collect()
}

/// The parameter the header names for the slot at `at`: as the prototype has
/// it, or, on Windows, by its place in the list.
fn received(header: &str, at: i64, facts: &StackFacts) -> Option<Received> {
    if let Some(known) = facts.received.get(&at) {
        return declares(header, &known.name).then(|| known.clone());
    }
    if !facts.microsoft {
        return None;
    }
    let list = parameters(header)?;
    let shown = list.get(usize::try_from(at / 8 - 1).ok()?)?;
    let from = shown.rfind([' ', '*', '&'])? + 1;
    let (spelling, name) = shown.split_at(from);
    Received::shown(spelling.trim_end(), name).filter(|_| declares(header, name))
}

/// The accesses of a stack argument whose slot the text no longer names.
struct Argument {
    /// The variable for what the function stores there.
    local: Option<(String, String)>,
    /// Its declaration, where it starts as the argument.
    initial: Option<String>,
    replacements: Vec<(usize, Range<usize>, String)>,
}

/// `uses` for [`phases`]: None where one is no plain load or store.
fn plain_uses(lines: &[String], uses: &[&Occurrence]) -> Option<Vec<Use>> {
    let accesses = typed(uses)?;
    uses.iter()
        .zip(accesses)
        .map(|(occurrence, (offset, _, bytes))| {
            let line = &lines[occurrence.line];
            let stored = is_stored(lines, occurrence);
            let assigned = line[occurrence.span.end..].starts_with(" = ")
                && !address_taken(&line[..occurrence.span.start]);
            if stored != assigned || !stored && needs_place(line, &occurrence.span) {
                return None;
            }
            Some(Use {
                line: occurrence.line,
                span: occurrence.span.clone(),
                offset,
                bytes,
                stored,
            })
        })
        .collect()
}

/// A name for the slot at `at` that the text does not have.
fn slot_variable(lines: &[String], at: i64, parameter: &str) -> Option<String> {
    let own = format!("stack_{at:x}");
    [own.clone(), format!("{own}_2")]
        .into_iter()
        .find(|name| name != parameter && !names(lines, name))
}

impl Argument {
    /// The slot at `at`, which `uses` name, as the parameter `received` and,
    /// where the function stores there, a variable.
    fn of(
        lines: &[String],
        declaration: usize,
        at: i64,
        received: &Received,
        uses: &[&Occurrence],
        facts: &StackFacts,
    ) -> Option<Self> {
        // A body that names the parameter may have given it another value.
        if mentions(&lines[declaration + 1..], &received.name) {
            return None;
        }
        let plain = plain_uses(lines, uses)?;
        // The code of a handler reads the slot as it is at the throw.
        if plain.iter().any(|one| one.stored) && facts.guarded {
            return None;
        }
        let routine = super::stack_objects::routine(lines, declaration);
        let found = phases(lines, routine, &plain);
        let starts = found.is_none();
        let found = found.unwrap_or_else(|| vec![Phase::Own; uses.len()]);
        let own: Vec<&Occurrence> = uses
            .iter()
            .zip(&found)
            .filter(|(_, phase)| **phase == Phase::Own)
            .map(|(&occurrence, _)| occurrence)
            .collect();
        let mut argument = Self {
            local: None,
            initial: None,
            replacements: Vec::new(),
        };
        let mut variable = None;
        if !own.is_empty() {
            let mut one = storages(&typed(&own)?);
            if one.len() != 1 || one[0].elements.is_some() {
                return None;
            }
            let storage = one.remove(0);
            let name = slot_variable(lines, at, &received.name)?;
            let (base, declarator) = storage.local(&name);
            if starts {
                if storage.offset != at {
                    return None;
                }
                let value = received.read(&storage.spelling, storage.bytes)?;
                argument.initial = Some(format!("    {base} {declarator} = {value};"));
            } else {
                argument.local = Some((base, declarator));
            }
            variable = Some((storage, name));
        }
        for ((occurrence, plain), phase) in uses.iter().zip(&plain).zip(&found) {
            let Kind::Access { spelling, .. } = &occurrence.kind else {
                return None;
            };
            let text = match (phase, &variable) {
                (Phase::Entry, _) if plain.offset == at => {
                    let value = received.read(spelling, plain.bytes)?;
                    // `(T *)p` for `(T *)(uint64_t)p`.
                    let line = &lines[occurrence.line];
                    match value.strip_prefix("(uint64_t)") {
                        Some(bare) if line[..occurrence.span.start].ends_with("*)") => {
                            bare.to_owned()
                        }
                        _ => value,
                    }
                }
                (Phase::Own, Some((storage, name))) => storage.access(
                    name,
                    plain.offset,
                    stored_as(storage, spelling, &lines[occurrence.line], &occurrence.span),
                    plain.stored,
                ),
                _ => return None,
            };
            argument
                .replacements
                .push((occurrence.line, occurrence.span.clone(), text));
        }
        Some(argument)
    }
}

/// The slot at `at` of an argument the declaration does not list, where the
/// function stores something of another type once it has read it: the variable
/// for that, and the uses that read the argument.
fn parted<'o>(
    lines: &[String],
    declaration: usize,
    at: i64,
    uses: &[&'o Occurrence],
    facts: &StackFacts,
) -> Option<(Argument, Vec<&'o Occurrence>)> {
    let plain = plain_uses(lines, uses)?;
    if facts.guarded || !plain.iter().any(|one| one.stored) {
        return None;
    }
    let routine = super::stack_objects::routine(lines, declaration);
    let found = phases(lines, routine, &plain)?;
    let of = |wanted: Phase| -> Vec<&'o Occurrence> {
        uses.iter()
            .zip(&found)
            .filter(|(_, phase)| **phase == wanted)
            .map(|(&occurrence, _)| occurrence)
            .collect()
    };
    let (first, own) = (of(Phase::Entry), of(Phase::Own));
    let (mut before, mut after) = (storages(&typed(&first)?), storages(&typed(&own)?));
    if before.len() != 1 || after.len() != 1 {
        return None;
    }
    let (before, after) = (before.remove(0), after.remove(0));
    if same(&before.spelling, &after.spelling) || after.elements.is_some() {
        return None;
    }
    let name = format!("stack_{at:x}_2");
    if names(lines, &name) {
        return None;
    }
    let replacements = own
        .iter()
        .map(|occurrence| {
            let Kind::Access { spelling, .. } = &occurrence.kind else {
                return None;
            };
            let stored = is_stored(lines, occurrence);
            let line = &lines[occurrence.line];
            let spelling = stored_as(&after, spelling, line, &occurrence.span);
            let text = after.access(&name, occurrence.offset, spelling, stored);
            Some((occurrence.line, occurrence.span.clone(), text))
        })
        .collect::<Option<_>>()?;
    let argument = Argument {
        local: Some(after.local(&name)),
        initial: None,
        replacements,
    };
    Some((argument, first))
}

/// The bytes above the return address: home slots as locals and stack
/// arguments as the parameters the declaration lists. `above` is every use
/// of one in the text, `below_reach` the highest address computed from one
/// below, and `summed` whether something may be added to an address of the
/// frame: it may then be the address of any argument, and only what the names
/// of the header hold without a store is shown. What cannot be shown keeps its
/// address.
pub(super) fn caller(
    lines: &[String],
    declaration: usize,
    above: &[&Occurrence],
    (below_reach, summed): (i64, bool),
    facts: &StackFacts,
) -> Edits {
    let mut edits = Edits::default();
    let header = &lines[declaration];
    if above.is_empty() || below_reach >= 0 || has_opaque(lines) {
        return edits;
    }
    let slot = |offset: i64| offset & !7;
    let home_end = if facts.microsoft { HOME_END } else { 8 };
    // Slots whose address goes somewhere.
    let mut escaped: BTreeSet<i64> = facts
        .addresses
        .iter()
        .filter(|&&at| at >= 8)
        .map(|&at| slot(at))
        .collect();
    for occurrence in above {
        let line = &lines[occurrence.line];
        let offset = occurrence.offset;
        match &occurrence.kind {
            Kind::Access { bytes, .. } => {
                let Some(bytes) = bytes else {
                    // A type of the program: what the text writes for the
                    // object a call takes by reference. No object of the
                    // home space reaches past its slot ([`HOME`]).
                    let referred = (8..home_end).contains(&offset)
                        && offset % 8 == 0
                        && facts.addresses.contains(&offset)
                        && needs_place(line, &occurrence.span)
                        && !(summed
                            && symbolic_argument(line, occurrence.span.start, occurrence.span.end));
                    if !referred {
                        return edits;
                    }
                    continue;
                };
                if offset < 8
                    || slot(offset) != slot(offset + bytes - 1)
                    || address_taken(&line[..occurrence.span.start])
                {
                    return edits;
                }
            }
            Kind::Address { reach, .. } => {
                let used = whole_use(line, occurrence.span.start, occurrence.span.end);
                let whole = match used {
                    Some(Whole::Plain) => true,
                    Some(Whole::Alone) => !summed,
                    None => false,
                };
                if offset < 8 || *reach != offset || !whole {
                    return edits;
                }
                escaped.insert(slot(offset));
            }
            Kind::Register { .. } => return edits,
        }
    }
    // From the first address of a stack argument up, or of a home slot from
    // which every argument register is stored, a list of variable arguments
    // may lie.
    let mut open = escaped
        .iter()
        .copied()
        .find(|&at| at >= home_end && !(facts.microsoft && facts.rewritten.contains(&at)))
        .map_or(i64::MAX, |at| if facts.microsoft { at } else { 0 });
    for &at in escaped.iter().filter(|&&at| at < home_end) {
        if !facts.rewritten.contains(&at)
            && (at..home_end)
                .step_by(8)
                .all(|slot| facts.homed.contains(&slot))
        {
            open = open.min(at);
        }
    }
    // A System V function of a Windows image has no home space.
    let sysv = ["rdi", "rsi"]
        .iter()
        .any(|name| names(std::slice::from_ref(header), name))
        || (8..HOME_END)
            .step_by(8)
            .any(|at| names(std::slice::from_ref(header), &format!("stack_{at:x}")));
    // The address of a slot may be the end of the object in the slot below
    // it, from which a callee walks down. Which slots exist is what the
    // instructions say, not the text: a spill may be left out of it, and the
    // caller filled every stack argument.
    // A callee that takes the slot by reference is handed the object in it.
    let referred = |at: i64| {
        let mut taken = above
            .iter()
            .filter(|occurrence| slot(occurrence.offset) == at)
            .filter_map(|occurrence| match occurrence.kind {
                Kind::Access { bytes: None, .. } => Some(true),
                Kind::Address { .. } => Some(false),
                _ => None,
            })
            .peekable();
        !summed && taken.peek().is_some() && taken.all(|by_reference| by_reference)
    };
    let joined = |left: i64| {
        left >= 8 && escaped.contains(&(left + 8)) && !facts.only_saves(left) && !referred(left + 8)
    };
    let slots: BTreeSet<i64> = above
        .iter()
        .map(|occurrence| slot(occurrence.offset))
        .chain(escaped.iter().copied())
        .chain(
            escaped
                .iter()
                .map(|&at| at - 8)
                .filter(|&left| joined(left)),
        )
        .collect();
    let of = |at: i64| -> Vec<&Occurrence> {
        above
            .iter()
            .copied()
            .filter(|occurrence| slot(occurrence.offset) == at)
            .collect()
    };
    let unshown = unshown_spills(lines);
    // A home slot the function uses in a way the text does not show has no
    // value there.
    let hidden = |at: i64| {
        let uses = of(at);
        unshown.contains(&at)
            || facts.uses(at) && uses.is_empty()
            || facts.stores(at)
                && !uses.iter().any(|occurrence| {
                    matches!(occurrence.kind, Kind::Access { .. }) && is_stored(lines, occurrence)
                })
    };
    let usable =
        |at: i64| at < open && !facts.handed_on(at) && !(at < home_end && (sysv || hidden(at)));
    let mut runs: Vec<Vec<i64>> = Vec::new();
    for &at in &slots {
        match runs.last_mut() {
            Some(run) if run.last() == Some(&(at - 8)) && joined(at - 8) => run.push(at),
            _ => runs.push(vec![at]),
        }
    }
    let mut paths: Vec<(Storage, String, Vec<&Occurrence>)> = Vec::new();
    // Stack arguments the declaration does not list, as the function stores
    // in them too.
    let mut passed: Vec<(i64, Vec<(i64, String, i64)>, Vec<&Occurrence>)> = Vec::new();
    for run in &runs {
        if matches!(run[..], [at] if !escaped.contains(&at)) {
            continue;
        }
        if run.iter().any(|&at| !usable(at)) {
            continue;
        }
        if run
            .iter()
            .any(|&at| at >= home_end || facts.read_at_entry(at))
        {
            continue;
        }
        let mut members = Vec::new();
        for &at in run {
            let uses = of(at);
            let accesses = sized(&uses);
            let variable = Storage::slot(&accesses, at);
            let prefix = if uses.is_empty() && !escaped.contains(&at) {
                "pad"
            } else {
                "home"
            };
            let name = format!("{prefix}_{at:x}");
            let path = if run.len() > 1 {
                format!("home.{name}")
            } else {
                name.clone()
            };
            members.push((variable, name, path, uses));
        }
        if run.len() == 1 {
            // An address the text does not show needs no variable.
            if members[0].3.is_empty() {
                continue;
            }
            edits.locals.push(members[0].0.local(&members[0].1));
        } else {
            let name = format!("home_{}", super::stack_objects::function_name(header));
            if names(lines, &name) || names(lines, "home") || !edits.definitions.is_empty() {
                continue;
            }
            edits.definitions.push(format!("struct {name} {{"));
            for (variable, member, ..) in &members {
                edits
                    .definitions
                    .push(format!("    {};", variable.declaration(member)));
            }
            edits.definitions.push("};".to_owned());
            edits
                .locals
                .push((format!("struct {name}"), "home".to_owned()));
        }
        edits.clauses.insert(HOME);
        paths.extend(
            members
                .into_iter()
                .map(|(variable, _, path, uses)| (variable, path, uses)),
        );
    }
    // Arguments whose slot the function has something of its own in later.
    let mut split: Vec<Argument> = Vec::new();
    for run in &runs {
        let [at] = run[..] else {
            continue;
        };
        if escaped.contains(&at) || !usable(at) {
            continue;
        }
        let uses = of(at);
        let Some(accesses) = typed(&uses) else {
            return Edits::default();
        };
        let prefix = if at < home_end { "home" } else { "stack" };
        if at >= home_end
            && let name = format!("stack_{at:x}")
            && names(std::slice::from_ref(header), &name)
        {
            // A body that names the parameter keeps it apart from its slot.
            if let Some((spelling, bytes)) = parameter(header, &name)
                && !names(&lines[declaration + 1..], &name)
            {
                let variable = Storage {
                    offset: at,
                    bytes,
                    spelling,
                    elements: None,
                };
                let whole = accesses.iter().all(|(offset, own, bytes)| {
                    variable.holds(*offset, *bytes) && !(own == "float" && variable.bytes == 8)
                });
                if !whole
                    && !summed
                    && let Some(received) = Received::shown(&variable.spelling, &name)
                    && let Some(argument) =
                        Argument::of(lines, declaration, at, &received, &uses, facts)
                {
                    split.push(argument);
                } else if accesses
                    .iter()
                    .all(|&(offset, _, bytes)| variable.holds(offset, bytes))
                {
                    paths.push((variable, name, uses));
                }
            }
            continue;
        }
        if facts.read_at_entry(at) {
            if at < home_end {
                continue;
            }
            if let Some(received) = received(header, at, facts).filter(|_| !summed) {
                split.extend(Argument::of(
                    lines,
                    declaration,
                    at,
                    &received,
                    &uses,
                    facts,
                ));
            } else if facts.microsoft {
                let parted = (!summed)
                    .then(|| parted(lines, declaration, at, &uses, facts))
                    .flatten();
                match parted {
                    Some((argument, first)) => {
                        let Some(accesses) = typed(&first) else {
                            continue;
                        };
                        split.push(argument);
                        passed.push((at, accesses, first));
                    }
                    None => passed.push((at, accesses, uses)),
                }
            }
            continue;
        }
        // An argument the declaration does not list and the text only reads,
        // as a jump hands it on: a variable for it would have no value.
        if at >= home_end && !uses.iter().any(|&occurrence| is_stored(lines, occurrence)) {
            continue;
        }
        for variable in storages(&accesses) {
            let name = format!("{prefix}_{:x}", variable.offset);
            let uses = uses
                .iter()
                .copied()
                .filter(|occurrence| variable.holds(occurrence.offset, 1))
                .collect();
            edits.locals.push(variable.local(&name));
            paths.push((variable, name, uses));
        }
    }
    if let Some((last, ..)) = passed.last() {
        // The slots below it are arguments too.
        let mut parameters = Vec::new();
        for at in (home_end..=*last).step_by(8) {
            let name = format!("stack_{at:x}");
            if names(std::slice::from_ref(header), &name) {
                continue;
            }
            let known = passed.iter().find(|(slot, ..)| *slot == at);
            let variable = match known.map(|(_, accesses, _)| storages(accesses)) {
                Some(mut one) if one.len() == 1 && one[0].offset == at => one.remove(0),
                _ => Storage {
                    offset: at,
                    bytes: 8,
                    spelling: "uint64_t".to_owned(),
                    elements: None,
                },
            };
            if variable.elements.is_some() || names(&lines[declaration + 1..], &name) {
                return Edits::default();
            }
            parameters.push(variable.declaration(&name));
            if let Some((.., uses)) = known {
                paths.push((variable, name, uses.clone()));
            }
        }
        edits.declaration = with_parameters(header, (home_end - 8) / 8, &parameters);
        if edits.declaration.is_none() {
            paths.retain(|(variable, ..)| {
                !passed.iter().any(|(at, ..)| *at == slot(variable.offset))
            });
        }
    }
    for argument in split {
        edits.locals.extend(argument.local);
        edits.initial.extend(argument.initial);
        edits.replacements.extend(argument.replacements);
    }
    for (variable, path, uses) in &paths {
        // A name the text has already is another variable.
        if names(lines, path)
            && !(path.starts_with("stack_") && names(std::slice::from_ref(header), path))
        {
            return Edits::default();
        }
        for occurrence in uses {
            let text = match &occurrence.kind {
                Kind::Access { spelling, .. } => variable.access(
                    path,
                    occurrence.offset,
                    stored_as(
                        variable,
                        spelling,
                        &lines[occurrence.line],
                        &occurrence.span,
                    ),
                    is_stored(lines, occurrence),
                ),
                Kind::Address { argument, .. } => {
                    let (line, span) = (&lines[occurrence.line], &occurrence.span);
                    let fits = |pointee: &Pointee| variable.taken_by(occurrence.offset, pointee);
                    let passed = *argument && converts(line, span, facts, &fits);
                    let handed = variable.address(path, occurrence.offset, passed);
                    let room = variable.offset + variable.bytes - occurrence.offset;
                    match argument {
                        true => given_as(handed, line, span, facts, &fits, room),
                        false => handed,
                    }
                }
                Kind::Register { .. } => return Edits::default(),
            };
            edits
                .replacements
                .push((occurrence.line, occurrence.span.clone(), text));
        }
    }
    edits
}

/// `locals` as declaration lines, one per type.
pub(super) fn declarations(locals: &[(String, String)]) -> Vec<String> {
    let mut by_type: Vec<(&str, Vec<&str>)> = Vec::new();
    for (ty, name) in locals {
        match by_type.iter_mut().find(|(known, _)| known == ty) {
            Some((_, list)) => list.push(name),
            None => by_type.push((ty, vec![name])),
        }
    }
    by_type
        .iter()
        .map(|(ty, list)| {
            let list = list.join(", ");
            let end = if list.ends_with("*/") || list.ends_with(';') {
                ""
            } else {
                ";"
            };
            format!("    {ty} {list}{end}")
        })
        .collect()
}
