//! Types that travel: from the types a set states to the variables that
//! hold the same values, inside a function and across direct calls (read
//! time; nothing is stored).
//!
//! The stored text of a function is read for what moves a value from one
//! place to another ([`Body`]):
//!
//! - `v = w;` (a copy), `v = <access through w>;` (a load of a pointer
//!   member, in any form the printer writes: `*(T*)(w + N)`, `w[k]`,
//!   `*w`, `w->field_N`), `v = f(...);` (a call's result), `v = 0;`;
//! - `f(..., v, ...)`: `v` passed whole as an argument of a direct call;
//! - `return v;`;
//! - `v = g;`, `v = &g;`, `g = v;`: a global the set types, read, its
//!   address taken, or written whole;
//! - `<access through w> = v;`: `v` stored whole into a pointer member;
//! - `v = *(T*)(w + 8 + (i << 5));`, `v = w + 8 + (i << 5);`: an element of
//!   an array `w` reaches, loaded, or its address ([`linear`]).
//!
//! [`solve`] gives each variable of a function the one type all of that
//! evidence agrees on (a class given where the base class at its
//! start is asked for agrees): the type of the variable copied, of the member
//! loaded or stored into, of the global read or written (a pointer to it
//! for its address), of the callee's result, of the callee's parameter it
//! is passed as, of the function's own result it returns. A variable the set types
//! keeps its stated type. Two evidences that disagree cancel (the variable
//! stays untyped and the conflict is listed). A variable written more than
//! once is typed only when every write it is given is of that type (or a
//! null constant); one written by `++`, `+=` or through its address never.
//!
//! What a place takes a variable as holds on the lines every way to which
//! passes that place, but for a call that may only ask what the object is
//! ([`Call::decides`]) or is given a declared base class as a derived one
//! ([`places`]), not before it nor on another way. A call that may ask counts
//! where the variable is in no place but those stated to be of that type. A
//! variable has the strongest type that holds at every use; where a stronger
//! one holds on a line, the line shows it with a cast ([`Solved::lines`]).
//!
//! Only pointers to structures and unions travel (the types that change
//! how the text reads: `p->member`); integers do not.
//!
//! That is so for the lines before the place too where every run comes to
//! one that takes the variable as the type (`d = malloc(sizeof *d);
//! d->legs = 4; feed(d);`), unless the object becomes one of another class.
//! A constructor, or a class's table stored, makes the object there: what was
//! read of the memory before it is not of that object (`p = free_list;
//! free_list = *(void **)p; new (p) Dog;`), so such a place gives the type
//! only to the lines before it that read nothing of the memory: what they
//! store, a constructor compiled into the function may have. The type is
//! the one the place takes; where the source had one that only begins alike
//! (a buffer filled as another structure and converted for the call), the
//! text does not show it. Nor does it show a constructor that left no call
//! and no table store: with a `return` or a typed parameter after it, what
//! was read before it has the type.
//!
//! [`Propagator`] joins functions: a callee's parameter and result types
//! come from what the set states for the callee or, a level down, from the
//! callee's own body (never from another caller: a helper that returns
//! different types to different callers is not typed by one of them); a
//! parameter's only what each run of the callee takes it as; a
//! function's parameter takes the type every direct caller passes in it,
//! and its result the type every caller that keeps it gives the variable
//! it lands in, when the image enters the function only through those
//! calls. Each function is read at most [`MAX_DEPTH`] calls away from the
//! one shown, and at most [`MAX_BODIES`] functions per answer.
//!
//! The other functions' texts are those of a finished sweep
//! (`fields::sweep_texts`), never what the store happens to hold: an answer
//! does not depend on which functions were decompiled before it. Without a
//! finished sweep no type travels between functions, and the answer says
//! so. What a callee reads of its arguments comes from its code
//! ([`World::parameters_read`]), with or without a sweep.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use super::{
    decides::Flows,
    frame_writers::{Says, Touch, Touches},
    kept_words, linear,
    model::Ty,
    operand,
    places::{self, Event, Place, Reads, Ways},
    ranges::{Bounds, Ranges},
};
pub(crate) use crate::decompile::call_agreement::{Placed, Read, ResultUse};
pub(crate) use crate::decompile::call_leftovers::Called;
use crate::{
    annotations::inferred_names::{bare, group, identifiers, statement_start, written},
    classes::fields::{self, Declared, LocalStructs, Use},
    decompile::{
        SourceLine, argument_losses, callee_reads,
        tokens::{EntityRef, Token, TokenKind},
    },
    ir::CallConvention,
};

/// Calls away from the function shown that a type travels.
pub const MAX_DEPTH: usize = 3;
/// Functions whose text one answer reads besides its own.
pub const MAX_BODIES: usize = 64;
/// Direct callers of one function read; more leave its parameters and
/// result untyped.
pub const MAX_CALLERS: usize = 32;
/// Stored lines of one function read for its evidence.
pub const MAX_LINES: usize = 20_000;
/// Rounds of the growing pass over one function.
const MAX_ROUNDS: usize = 16;
/// The step of a type that a word of the frame carries which lies below an
/// address the text takes: that what is given the address writes nothing
/// there is assumed ([`kept_words`]).
pub(crate) const BELOW: &str = "kept in the frame below an address that is taken";
/// Steps kept in a fact's chain, [`BELOW`] apart.
const MAX_CHAIN: usize = 8;
/// Other functions' evidence kept for later answers in one process.
const MAX_CACHED_BODIES: usize = 16_384;

/// The greatest number both are multiples of.
fn divisor(a: i64, b: i64) -> i64 {
    let (mut a, mut b) = (a.saturating_abs(), b.saturating_abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// The step in the chain of a variable that is given a literal.
pub(super) const OF_LITERAL: &str = "the text of a literal";

/// Whether a variable is of a type as a literal is given to it.
pub(super) fn of_literal(fact: &Fact) -> bool {
    fact.chain.iter().any(|step| step == OF_LITERAL)
}

/// How the stored text declares a variable.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Decl {
    /// The declared type can hold a pointer (a pointer, or an integer of
    /// the pointer's width).
    pub pointer_wide: bool,
    /// The declared type as the access forms read it.
    pub declared: Option<Declared>,
    /// The bytes of a declared integer.
    pub integer: Option<u64>,
    /// The bytes of a `float` or `double`.
    pub number: Option<u64>,
}

/// One write of a variable.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Write {
    /// `v = w;`
    Copy(String),
    /// `v = <access through base at offset, pointer-wide>;`
    Load { base: String, offset: i64 },
    /// The same through the pointers loaded on the way:
    /// `v = *(uint64_t*)(base->field_80 + 8);` is of 0x80, then 8.
    Through { base: String, offsets: Vec<i64> },
    /// A sum of an address and other values, each with its scale, what it is
    /// where it may be the address, and what is known of it: loaded through
    /// (`v = *(uint64_t*)(w + i * 8);`) or the address itself.
    Scaled {
        terms: Vec<(i64, Option<Write>, Bounds)>,
        offset: i64,
        load: bool,
    },
    /// `v = i * 24;`: so many times another value, which is no address.
    Times(i64),
    /// `v += 24;`: changed in place by so much.
    Step(i64),
    /// `v = *(uint64_t*)(rsp - 0x80);`: what one of these of
    /// [`Body::frame_writes`] wrote there, where that is known (else none),
    /// the line, and the word's offset from the stack pointer at entry.
    Frame {
        writers: Vec<usize>,
        line: usize,
        word: i64,
    },
    /// `v = f(...);`: the call's index in [`Body::calls`].
    Result(usize),
    /// `v = g;` (`address: false`) or `v = &g;` (`true`) for the global at
    /// `at`.
    Global { at: u64, address: bool },
    /// `v = 0;`
    Null,
    /// `v = w != 0 ? w : (uint64_t)&g_5000;`: `w`, or a constant's address
    /// for its null.
    Chosen(String),
    /// `v = (uint64_t)"text";`
    Literal,
    /// Any other value.
    Value,
    /// `v++`, `v += n`, `&v`: changed in place or through its address.
    Modified,
}

impl Write {
    /// A pointer-wide load: the value it is through, and the bytes added.
    fn loaded(self) -> Option<(Write, i64)> {
        match self {
            Write::Load { base, offset } => Some((Write::Copy(base), offset)),
            Write::Through { base, mut offsets } => {
                let last = offsets.pop()?;
                let inner = match offsets[..] {
                    [] => return None,
                    [offset] => Write::Load { base, offset },
                    _ => Write::Through { base, offsets },
                };
                Some((inner, last))
            }
            _ => None,
        }
    }
}

/// One place a variable's value goes to whole.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Sink {
    /// Argument `index` (from 0) of call `call`.
    Argument { call: usize, index: usize },
    /// `return v;`
    Returned,
    /// `g = v;` for the global at the address.
    Global(u64),
    /// `<access through base at offset, pointer-wide> = v;`
    Store { base: String, offset: i64 },
    /// `*(uint64_t*)v = &g;`: what `v` points to begins with the address of
    /// the global, a class's table where it is one.
    Begins(u64),
}

#[derive(Debug, Clone, Default)]
pub(crate) struct Evidence {
    /// Position in the declaration's parameters.
    pub param: Option<usize>,
    pub writes: Vec<Write>,
    pub sinks: Vec<Sink>,
    /// Spelled by tokens of different kinds or entities, by text no token
    /// marks, or declared twice: two variables printed alike.
    pub mixed: bool,
    /// The bytes accessed through the variable, from the lowest offset to
    /// the highest end (addresses taken count as accesses of no bytes).
    pub reach: Option<(i64, i64)>,
    /// What each line does with it.
    pub places: Vec<Place>,
    /// It is read from the frame below an address the text takes.
    below: bool,
    kind: Option<TokenKind>,
    entity: Option<EntityRef>,
    /// Something reads it.
    read: bool,
    /// Where the code of the lines that give it a value ends.
    given: Vec<u64>,
    /// The variables it is copied to.
    copies: Vec<String>,
    /// The arguments it is that a call may not have (`/*?*/ v1`).
    doubted: Vec<Sink>,
    /// It is somewhere that [`text_place`] does not know.
    elsewhere: bool,
}

impl Evidence {
    /// What every value of the variable `name` is a multiple of, where that
    /// is more than 1: `v = 0; v += 24;`, `v = i * 24;`. Whatever the values
    /// are, the variable added to an array of elements of that size gives
    /// the address of an element, as `p[i]` does.
    fn times(&self, name: &str) -> Option<i64> {
        if self.param.is_some() || self.kind == Some(TokenKind::Param) {
            return None;
        }
        let mut times = 0;
        for write in &self.writes {
            times = divisor(
                times,
                match write {
                    Write::Null => 0,
                    Write::Times(by) | Write::Step(by) => *by,
                    Write::Scaled {
                        terms,
                        offset,
                        load: false,
                    } => match &terms[..] {
                        [(1, Some(Write::Copy(of)), _)] if of == name => *offset,
                        [(scale, None, _)] => divisor(*scale, *offset),
                        _ => return None,
                    },
                    _ => return None,
                },
            );
        }
        (times > 1).then_some(times)
    }
}

/// What a call's result is used for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kept {
    /// A statement of its own.
    Discarded,
    /// The whole value of an assignment to this variable.
    Assigned(String),
    /// Anything else.
    Used,
}

/// What a call printed in the text reaches.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Callee {
    /// The function there.
    At(u64),
    /// What the entry at `offset` of a table points to: a virtual function,
    /// where `table` is what an object begins with whose class has one
    /// there.
    Slot { table: Write, offset: i64 },
    /// What the value points to: a variable or a global.
    Pointer(Write),
}

impl Callee {
    pub(super) fn address(&self) -> Option<u64> {
        match self {
            Callee::At(address) => Some(*address),
            Callee::Slot { .. } | Callee::Pointer(_) => None,
        }
    }

    fn spelled(&self) -> String {
        match self {
            Callee::At(address) => format!("0x{address:x}"),
            Callee::Slot { offset, .. } => format!("the virtual function at 0x{offset:x}"),
            Callee::Pointer(_) => "the function pointed to".to_owned(),
        }
    }
}

/// One call printed in the text, direct, of a virtual function or through
/// a pointer.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Call {
    pub callee: Callee,
    /// Each argument that is one variable (with at most a cast to a
    /// pointer-wide type), in printed order.
    pub args: Vec<Option<String>>,
    /// The global each argument is the address of, in the same order.
    pub globals: Vec<Option<u64>>,
    /// The text calls the runtime's `dynamic_cast` by its name.
    pub converts: bool,
    /// An argument is `?` or marked `/*?*/`: the callee may take fewer. What
    /// is marked is none of `args`.
    pub doubtful: bool,
    /// The list ends with `?`: the callee may take more. What stands before
    /// it is in its place.
    pub open: bool,
    /// The line it is on.
    pub line: usize,
    /// What the callee does to the object its first argument points to, by
    /// the name the text has.
    pub life: Option<Life>,
    /// Its result, or what it writes to, decides how the run goes on
    /// ([`super::decides`]): it may ask what an argument is.
    pub decides: bool,
    /// The call instructions the line cites, when the line holds no other
    /// call.
    pub sites: Vec<u64>,
    pub kept: Kept,
}

/// One `return` with a value.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Returned {
    Var(String),
    Null,
    Other,
}

/// The evidence a function's stored lines give.
#[derive(Debug, Clone, Default)]
pub(crate) struct Body {
    /// The declaration's parameters, in order.
    pub params: Vec<String>,
    /// Whether the declaration was read: `params` are all it lists.
    pub declared: bool,
    pub decls: HashMap<String, Decl>,
    /// The globals the text declares `extern uint64_t g;`.
    pub words: std::collections::HashSet<String>,
    pub structs: LocalStructs,
    /// What the text writes to words of the frame, by line.
    pub frame_writes: Vec<(usize, Write)>,
    /// What the lines do to what is in the frame, where that is read.
    frame_touches: Option<Touches>,
    /// The arguments of the calls by the line: where each is in it, the call
    /// and its place in the list.
    given: BTreeMap<usize, Vec<super::frame_writers::Given>>,
    /// The writes of variables that read a word of the frame, each with its
    /// line and the word.
    words_read: Vec<(String, usize, (usize, i64))>,
    pub vars: BTreeMap<String, Evidence>,
    pub calls: Vec<Call>,
    pub returns: Vec<Returned>,
    /// Whether the text is `complete`: it prints every call the function's
    /// graph holds.
    pub complete: bool,
    /// The lines of `returns`.
    return_lines: Vec<usize>,
    /// The order its lines run in, where that is known.
    pub order: Option<places::Lines>,
    /// While it is read.
    ranges: Ranges,
    flows: Flows,
    line: usize,
}

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// A declaration's type: words of a type name and trailing `*`s, not a
/// statement's keyword.
fn type_spelling(text: &str) -> bool {
    let base = text.trim_end_matches(['*', ' ']);
    let mut words = base.split(' ');
    let first = words.next().unwrap_or("");
    !base.is_empty()
        && base.split(' ').all(|word| {
            !word.is_empty() && word.bytes().all(ident_byte) && !word.as_bytes()[0].is_ascii_digit()
        })
        && !matches!(
            first,
            "return"
                | "if"
                | "else"
                | "do"
                | "while"
                | "for"
                | "switch"
                | "case"
                | "goto"
                | "sizeof"
                | "break"
                | "continue"
                | "default"
        )
}

fn decl_of(spelling: &str, pointer_bytes: u64) -> Decl {
    let spelling = spelling.trim();
    let integer = match pointer_bytes {
        4 => matches!(spelling, "uint32_t" | "int32_t"),
        _ => matches!(spelling, "uint64_t" | "int64_t"),
    };
    Decl {
        pointer_wide: integer || spelling.ends_with('*'),
        declared: Declared::parse(spelling),
        integer: operand::integer(spelling),
        number: match spelling {
            "float" => Some(4),
            "double" => Some(8),
            _ => None,
        },
    }
}

/// The end of the expression that starts at `start`: the first `;` or
/// `,` outside brackets, or the bracket that closes around it.
fn expression_end(text: &str, start: usize) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut at = start;
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                let quote = bytes[at];
                at += 1;
                while at < bytes.len() && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => match text[at + 2..].find("*/") {
                Some(end) => at += 2 + end + 1,
                None => return bytes.len(),
            },
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => match depth.checked_sub(1) {
                Some(less) => depth = less,
                None => return at,
            },
            b';' | b',' if depth == 0 => return at,
            _ => {}
        }
        at += 1;
    }
    bytes.len()
}

/// The `=` of a statement `<place> = <value>` that starts at `start`: the
/// first one outside brackets, strings and comments that is no part of a
/// comparison or a compound assignment.
fn top_level_assignment(text: &str, start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut depth = 0usize;
    let mut at = start;
    while at < bytes.len() {
        match bytes[at] {
            b'"' | b'\'' => {
                let quote = bytes[at];
                at += 1;
                while at < bytes.len() && bytes[at] != quote {
                    at += if bytes[at] == b'\\' { 2 } else { 1 };
                }
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                at += 2 + text[at + 2..].find("*/")? + 1;
            }
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
            b';' if depth == 0 => return None,
            b'=' if depth == 0 => {
                let before = at.checked_sub(1).map(|at| bytes[at]);
                let compound = before.is_some_and(|byte| b"=!<>+-*/%&|^".contains(&byte));
                if compound || bytes.get(at + 1) == Some(&b'=') {
                    return None;
                }
                return Some(at);
            }
            _ => {}
        }
        at += 1;
    }
    None
}

/// Whether the token at `start` of `text` stands in a comment that says a
/// callee may read it (`f(a /* rdx=v2? */)`). `code` is the text without its
/// comments. A note that names a further result of a call (`&rdx=v3`) writes
/// the variable.
fn only_read_in_note(text: &str, code: &str, start: usize) -> bool {
    if code.as_bytes().get(start) == text.as_bytes().get(start) {
        return false;
    }
    let register = text[..start]
        .strip_suffix('=')
        .map(|before| before.trim_end_matches(|c: char| c.is_ascii_alphanumeric()));
    register.is_some_and(|before| !before.ends_with('&'))
}

/// Whether the variable at `start..end` of `text` stands in the address of
/// something it points to (`&p->f`, `&p[k]`): the variable is read, and its
/// own address is not taken.
fn member_address(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].trim_end();
    let after = &text[end..];
    before.ends_with('&') && (after.starts_with("->") || after.starts_with('['))
}

struct Line<'l> {
    text: &'l str,
    /// The address it cites.
    source: Option<u64>,
    tokens: Vec<&'l Token>,
}

impl<'l> Line<'l> {
    fn span(&self, index: usize) -> Range<usize> {
        let token = self.tokens[index];
        let start = token.start as usize;
        start..start + usize::from(token.len)
    }

    /// The one token spanning exactly `range`.
    fn lone(&self, range: &Range<usize>) -> Option<usize> {
        let mut found = (0..self.tokens.len()).filter(|&index| {
            let span = self.span(index);
            span.start >= range.start && span.end <= range.end
        });
        let first = found.next()?;
        (found.next().is_none() && self.span(first) == *range).then_some(first)
    }

    /// `range` without a leading cast to a pointer-wide type, which keeps
    /// the value.
    fn uncast(&self, range: Range<usize>, pointer_bytes: u64) -> Range<usize> {
        if !self.text[range.clone()].starts_with('(') {
            return range;
        }
        let Some((close, parts)) = group(self.text, range.start, b',') else {
            return range;
        };
        if parts.len() != 1 || close + 1 >= range.end {
            return range;
        }
        let content = self.text[range.start + 1..close].trim();
        let wide = content.ends_with('*')
            && (fields::canonical(content).is_some()
                || content.starts_with("struct ") && type_spelling(content))
            || fields::canonical(content)
                .and_then(|spelling| fields::spelling_bytes(&spelling))
                .is_some_and(|bytes| bytes == pointer_bytes && !content.contains("double"));
        if !wide {
            return range;
        }
        let rest = close + 1;
        let text = &self.text[rest..range.end];
        rest + (text.len() - text.trim_start().len())..range.end
    }

    fn variable(&self, index: usize) -> bool {
        matches!(self.tokens[index].kind, TokenKind::Local | TokenKind::Param)
    }

    /// The address of the global token `index` names: its entity, or the
    /// `g_<hex>` name the printer gives a global without a symbol.
    fn global(&self, index: usize) -> Option<u64> {
        let token = &self.tokens[index];
        if token.kind != TokenKind::Global {
            return None;
        }
        if let Some(EntityRef::Address { address }) = token.entity {
            return Some(address);
        }
        let name = self.text.get(self.span(index))?.strip_prefix("g_")?;
        u64::from_str_radix(name, 16).ok()
    }

    /// The address inside a global that is all of `range`
    /// (`((uint64_t)&_ZTV1T + 0x10)`, one token).
    fn inside(&self, range: &Range<usize>) -> Option<u64> {
        let index = (0..self.tokens.len()).find(|&index| self.span(index) == *range)?;
        let token = &self.tokens[index];
        match token.entity {
            Some(EntityRef::Address { address })
                if token.kind == TokenKind::Global
                    && self.text[range.clone()].starts_with("((uint64_t)&") =>
            {
                Some(address)
            }
            _ => None,
        }
    }

    /// The global `range` reads a pointer from by its address, as the text
    /// has one with a symbol: `*(uint64_t*)&g /* 0x40f0 */`.
    fn loaded_global(&self, range: &Range<usize>, pointer_bytes: u64) -> Option<u64> {
        if pointer_bytes != 8 {
            return None;
        }
        let value = self.text.get(range.clone())?;
        let place = value.strip_prefix("*(uint64_t*)")?;
        let place = place.split(" /* 0x").next()?;
        let start = range.start + "*(uint64_t*)".len();
        let at = self.address(&(start..start + place.len()))?;
        let note = &value["*(uint64_t*)".len() + place.len()..];
        (note.is_empty() || note == format!(" /* 0x{at:x} */")).then_some(at)
    }

    /// The global `range` is the address of (`&g`). The token of an address
    /// holds the `&`, and a conversion before it.
    fn address(&self, range: &Range<usize>) -> Option<u64> {
        let name = self.text.get(range.clone())?.strip_prefix('&')?;
        let start = range.end - name.len();
        let mut found = (0..self.tokens.len()).filter(|&index| {
            let span = self.span(index);
            span.start < range.end && range.start < span.end
        });
        let (Some(index), None) = (found.next(), found.next()) else {
            return None;
        };
        let span = self.span(index);
        if self.tokens[index].kind != TokenKind::Global
            || span.end != range.end
            || !matches!(self.text.get(span.start..start)?, "" | "&" | "(uint64_t)&")
        {
            return None;
        }
        match self.tokens[index].entity {
            Some(EntityRef::Address { address }) => Some(address),
            _ => u64::from_str_radix(name.strip_prefix("g_")?, 16).ok(),
        }
    }
}

/// Whether `name` is the runtime's function behind `dynamic_cast`.
pub(crate) fn converts(name: &str) -> bool {
    matches!(name, "__RTDynamicCast" | "__dynamic_cast")
}

/// What a function does to the object its first argument points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Life {
    /// A constructor: it is one of that class from there on.
    Begins,
    /// A destructor or a deallocation.
    Ends,
}

/// What the function called `name` does to the object it is given.
pub(crate) fn life(name: &str) -> Option<Life> {
    if name.contains("::~")
        || name.starts_with("operator delete")
        || matches!(
            name,
            "free" | "_free_base" | "_free_dbg" | "_ZdlPv" | "_ZdlPvm"
        )
    {
        return Some(Life::Ends);
    }
    // `N::T<A>::T<A>`, by the names without the arguments.
    let mut depth = 0usize;
    let plain: String = name
        .chars()
        .filter(|&c| {
            depth += usize::from(c == '<');
            let shown = depth == 0;
            depth -= usize::from(c == '>' && depth > 0);
            shown
        })
        .collect();
    let (scope, last) = plain.rsplit_once("::")?;
    (scope.rsplit("::").next() == Some(last)).then_some(Life::Begins)
}

/// Whether the variable at `range` of `text` is only asked to be null.
fn null_test(text: &str, range: &Range<usize>) -> bool {
    let (before, after) = (&text[..range.start], &text[range.end..]);
    let ended = |rest: &str| rest.starts_with([')', ' ', ';', ',']);
    let compared = [" == 0", " != 0"]
        .iter()
        .any(|test| after.strip_prefix(test).is_some_and(ended));
    let operand = before.ends_with(['(', '!'])
        || before.ends_with("&& ")
        || before.ends_with("|| ")
        || before.ends_with("= ")
        || before.ends_with("return ");
    let whole = (before.ends_with('!') || before.ends_with("if (") || before.ends_with("while ("))
        && after.starts_with(')');
    operand && compared || whole
}

/// Whether the variable at `range` of the line `code` is where a `const char *`
/// stands as the number it was did, without a conversion, and the variable it
/// is copied to there. `None` for every place not named here. `sink` is that of
/// the place, `None` where the variable is given a value; whether the type of
/// a sink takes one is asked elsewhere ([`Solver::no_text`]).
fn text_place<'c>(
    code: &'c str,
    range: &Range<usize>,
    sink: Option<Option<&Sink>>,
) -> Option<Option<&'c str>> {
    let at = (range.start, range.end);
    let (before, after) = (&code[..range.start], code[range.end..].trim_start());
    let holds = |fits: bool| fits.then_some(None);
    // A statement that is one assignment.
    let step = || {
        let mut moves = super::present::moves(code).into_iter();
        moves.find(|step| {
            let one = !code[step.value.0..step.value.1].contains(" = ");
            one && (step.place == at || step.value == at)
        })
    };
    match sink {
        None => return holds(step().is_some_and(|step| step.place == at)),
        Some(Some(Sink::Argument { .. })) => {
            let first = before.trim_end().ends_with(['(', ',']);
            return holds(first && after.starts_with([',', ')']));
        }
        Some(Some(Sink::Returned)) => {
            return holds(before.ends_with("return ") && after.starts_with(';'));
        }
        Some(Some(Sink::Global(_) | Sink::Store { .. })) => {
            return holds(step().is_some_and(|step| step.value == at));
        }
        Some(Some(Sink::Begins(_))) => return None,
        Some(None) => {}
    }
    // `v2 = v1;`
    if let Some(step) = step() {
        let to = &code[step.place.0..step.place.1];
        return numbered(to).then_some(Some(to));
    }
    // `v1 != 0`
    let tested = (after.strip_prefix("== 0"))
        .or_else(|| after.strip_prefix("!= 0"))
        .is_some_and(|rest| {
            let ends = [")", ";", ",", " && ", " || ", " ? "];
            ends.iter().any(|end| rest.starts_with(end))
        });
    let opens = ["(", "&& ", "|| ", " = ", "return "];
    if tested && opens.iter().any(|open| before.ends_with(open)) {
        return Some(None);
    }
    // `*(uint8_t*)v1`, `*(uint8_t*)(v1 + 4)`
    let (open, close) = match before.strip_suffix('(') {
        Some(sum) if sum.ends_with("*)") => {
            let step = after
                .strip_prefix("+ ")
                .or_else(|| after.strip_prefix("- "))?;
            let digits = &step[..step.find(')')?];
            operand::number(digits)?;
            (sum.len(), code.len() - after.len() + 2 + digits.len() + 1)
        }
        _ => (range.start, range.end),
    };
    let (cast, spelled) = operand::conversion(code, open)?;
    let whole = spelled.strip_suffix('*').is_some_and(|to| {
        let to = to.trim_end();
        fields::spelling_bytes(to).is_some() && !to.ends_with('*')
    });
    let read = code[..cast]
        .strip_suffix('*')
        .is_some_and(|rest| !rest.ends_with(['*', '&', '+', '-']));
    let ends = !code[close..].starts_with(['[', '(', '-', '.']);
    holds(whole && read && ends && !super::present::stored_through(code, range.start, range.end))
}

/// Whether `name` is one of the text's own names for a value, `v1`: no place
/// of the frame, which debug information may give a type.
fn numbered(name: &str) -> bool {
    (name.strip_prefix('v'))
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|c| c.is_ascii_digit()))
}

impl Body {
    /// The evidence in `lines`, the stored lines of the function at
    /// `entry`. `pointer_bytes` is the ABI's pointer size.
    pub(crate) fn read(lines: &[SourceLine], entry: u64, pointer_bytes: u64) -> Body {
        let mut body = Body {
            structs: fields::local_structs(lines.iter().map(|line| line.text.as_str())),
            ..Body::default()
        };
        let codes: Vec<Option<String>> = lines
            .iter()
            .take(MAX_LINES)
            .map(|line| operand::code(&line.text))
            .collect();
        body.flows = Flows::read(
            codes
                .iter()
                .zip(lines)
                .map(|(code, line)| code.as_deref().unwrap_or(&line.text)),
        );
        let mut header = false;
        for (at, line) in lines.iter().take(MAX_LINES).enumerate() {
            body.line = at;
            if !header && let Some(ends) = fields::parameter_ends(line, entry) {
                header = true;
                body.declared = true;
                body.header(line, &ends, pointer_bytes);
                body.ranges = Ranges::read(&lines[..lines.len().min(MAX_LINES)], &body.params);
                if lines.len() <= MAX_LINES {
                    let text: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
                    body.order = places::Lines::read(&text, at);
                }
                continue;
            }
            body.line(line, pointer_bytes);
        }
        if !lines.iter().any(|line| kept_words::shared(&line.text)) {
            if let Some(order) = &body.order
                && !body.words_read.is_empty()
            {
                let writes = (body.frame_writes.iter().enumerate())
                    .map(|(at, &(line, _))| (line, at))
                    .collect();
                body.frame_touches = Touches::read(&codes, order, &body.given, &writes);
            }
            body.find_kept(&codes);
        }
        body.given = BTreeMap::new();
        body.ranges = Ranges::default();
        body.flows = Flows::default();
        body
    }

    /// Gives the variables that read a word of the frame back what was
    /// written there ([`kept_words`]).
    fn find_kept(&mut self, codes: &[Option<String>]) {
        let reads: std::collections::HashSet<(usize, i64)> =
            self.words_read.iter().map(|(_, _, read)| *read).collect();
        let (Some(order), false) = (
            &self.order,
            reads.is_empty() || self.frame_writes.is_empty(),
        ) else {
            return;
        };
        let writers = kept_words::writers(codes, order, &reads);
        let at: HashMap<usize, usize> = (self.frame_writes.iter().enumerate())
            .map(|(at, &(line, _))| (line, at))
            .collect();
        for (name, write, read) in std::mem::take(&mut self.words_read) {
            if let Some((lines, above)) = writers.get(&read)
                && let Some(kept) = lines.iter().map(|line| at.get(line).copied()).collect()
                && let Some(var) = self.vars.get_mut(&name)
            {
                let (line, word) = read;
                var.writes[write] = Write::Frame {
                    writers: kept,
                    line,
                    word,
                };
                var.below |= above;
            }
        }
    }

    /// The variables that get what is read from the frame below an address
    /// the text takes, by whatever way.
    fn below(&self) -> std::collections::BTreeSet<String> {
        self.made_from(|var| var.below)
    }

    /// The variables that get what is kept in the frame, by whatever way.
    fn kept(&self) -> std::collections::BTreeSet<String> {
        self.made_from(|var| {
            (var.writes.iter())
                .any(|write| matches!(write, Write::Frame { writers, .. } if !writers.is_empty()))
        })
    }

    /// The variables `first` says and those that get their value by way of
    /// one.
    fn made_from(&self, first: impl Fn(&Evidence) -> bool) -> std::collections::BTreeSet<String> {
        fn from(write: &Write, below: &std::collections::BTreeSet<String>) -> bool {
            match write {
                Write::Copy(source) | Write::Chosen(source) => below.contains(source),
                Write::Load { base, .. } | Write::Through { base, .. } => below.contains(base),
                Write::Scaled { terms, .. } => (terms.iter())
                    .any(|(_, term, _)| term.as_ref().is_some_and(|term| from(term, below))),
                _ => false,
            }
        }
        let mut below: std::collections::BTreeSet<String> = (self.vars.iter())
            .filter(|(_, var)| first(var))
            .map(|(name, _)| name.clone())
            .collect();
        loop {
            let more: Vec<String> = (self.vars.iter())
                .filter(|(name, var)| {
                    !below.contains(*name)
                        && var.writes.iter().any(|write| match write {
                            Write::Frame { writers, .. } => {
                                (writers.iter()).any(|&at| from(&self.frame_writes[at].1, &below))
                            }
                            write => from(write, &below),
                        })
                })
                .map(|(name, _)| name.clone())
                .collect();
            if below.is_empty() || more.is_empty() {
                return below;
            }
            below.extend(more);
        }
    }

    fn var(&mut self, name: &str) -> &mut Evidence {
        self.vars.entry(name.to_owned()).or_default()
    }

    fn header(&mut self, line: &SourceLine, ends: &[(&str, usize)], pointer_bytes: u64) {
        let text = line.text.as_str();
        for (position, &(name, end)) in ends.iter().enumerate() {
            let start = end - name.len();
            let before = &text[..start];
            let from = before.rfind(['(', ',']).map_or(0, |at| at + 1);
            let spelling = before[from..].trim_start();
            // One its symbol leaves no place for is marked.
            let spelling = spelling.strip_prefix("/*?*/ ").unwrap_or(spelling);
            self.decls
                .insert(name.to_owned(), decl_of(spelling, pointer_bytes));
            self.params.push(name.to_owned());
            let var = self.var(name);
            var.param = Some(position);
            var.kind = Some(TokenKind::Param);
        }
    }

    fn line(&mut self, source: &SourceLine, pointer_bytes: u64) {
        let text = source.text.as_str();
        let code = operand::code(text);
        let mut tokens: Vec<&Token> = source
            .tokens
            .iter()
            .filter(|token| {
                let start = token.start as usize;
                token.len > 0
                    && text.get(start..start + usize::from(token.len)).is_some()
                    && !code
                        .as_deref()
                        .is_some_and(|code| only_read_in_note(text, code, start))
            })
            .collect();
        tokens.sort_by_key(|token| token.start);
        let line = Line {
            text,
            source: source.source.as_ref().map(|source| source.address),
            tokens,
        };
        // Every identifier of the code must be a token of one kind.
        let mut spelled: HashMap<&str, usize> = HashMap::new();
        for range in identifiers(text) {
            *spelled.entry(&text[range]).or_default() += 1;
        }
        let mut marked: HashMap<&str, usize> = HashMap::new();
        for index in 0..line.tokens.len() {
            *marked.entry(&text[line.span(index)]).or_default() += 1;
        }
        for index in 0..line.tokens.len() {
            if !line.variable(index) {
                continue;
            }
            let word = &text[line.span(index)];
            let token = line.tokens[index];
            let differs = spelled.get(word) != marked.get(word);
            let var = self.var(word);
            var.mixed |= differs;
            match var.kind {
                None => var.kind = Some(token.kind),
                Some(kind) if kind != token.kind => var.mixed = true,
                Some(_) => {}
            }
            match (var.entity, token.entity) {
                (None, entity) => var.entity = entity,
                (Some(known), Some(entity)) if known != entity => var.mixed = true,
                _ => {}
            }
        }
        // A declaration: `T a;`, `T a, b;`, `T *a = ...;`.
        let indent = text.len() - text.trim_start().len();
        let mut declared: Vec<usize> = Vec::new();
        if let Some(first) = (0..line.tokens.len()).find(|&index| line.variable(index)) {
            let lead = &text[indent..line.span(first).start];
            if lead.ends_with([' ', '*']) && type_spelling(lead.trim()) {
                let decl = decl_of(lead, pointer_bytes);
                declared.push(first);
                let mut previous = line.span(first).end;
                for next in first + 1..line.tokens.len() {
                    let range = line.span(next);
                    if !line.variable(next) || &text[previous..range.start] != ", " {
                        break;
                    }
                    declared.push(next);
                    previous = range.end;
                }
                for &index in &declared {
                    let name = &text[line.span(index)];
                    match self.decls.get(name) {
                        Some(known) if *known != decl => self.var(name).mixed = true,
                        Some(_) => {}
                        None => {
                            self.decls.insert(name.to_owned(), decl.clone());
                        }
                    }
                }
            }
        }
        if let Some(names) = text[indent..].strip_prefix("extern uint64_t ") {
            let names = names.split(';').next().unwrap_or("");
            self.words
                .extend(names.split(", ").map(|name| name.trim().to_owned()));
        }
        // Calls, by the start of their callee.
        let mut calls: Vec<(usize, usize, usize)> = Vec::new();
        // What each variable of the line is there for.
        let mut events: BTreeMap<usize, Event> = BTreeMap::new();
        let mut passed: Vec<(usize, usize, usize)> = Vec::new();
        let mut doubted: Vec<(usize, usize, usize)> = Vec::new();
        // The first argument of each call; without a number, one that fills
        // the bytes there.
        let mut objects: Vec<(Range<usize>, Option<usize>)> = Vec::new();
        let mut found: Vec<(Range<usize>, Callee)> = Vec::new();
        for index in 0..line.tokens.len() {
            let token = line.tokens[index];
            let range = line.span(index);
            let (TokenKind::Function | TokenKind::Import, Some(EntityRef::Address { address })) =
                (token.kind, token.entity)
            else {
                continue;
            };
            found.push((range, Callee::At(address)));
        }
        for (open, _) in text.match_indices("(*") {
            found.extend(self.slot(&line, open, pointer_bytes));
        }
        for (range, callee) in found {
            if !text[range.end..].starts_with('(') {
                continue;
            }
            let Some((close, parts)) = group(text, range.end, b',') else {
                continue;
            };
            let empty = parts.len() == 1 && text[parts[0].clone()].trim().is_empty();
            let mut doubtful = false;
            let mut open = false;
            let mut args = Vec::new();
            let mut globals = Vec::new();
            for (at, part) in parts.iter().enumerate().filter(|_| !empty) {
                if at == 0 {
                    objects.push((part.clone(), Some(self.calls.len())));
                }
                let (range, unsure) = bare(text, part.clone());
                if !unsure && at > 0 && at + 1 == parts.len() && &text[range.clone()] == "?" {
                    open = true;
                    continue;
                }
                doubtful |= unsure || &text[range.clone()] == "?";
                let range = line.uncast(range, pointer_bytes);
                globals.push(line.address(&range).filter(|_| !unsure));
                let index = args.len();
                let arguments = self.given.entry(self.line).or_default();
                arguments.push((range.clone(), self.calls.len(), index));
                let lone = line.lone(&range).filter(|&found| line.variable(found));
                if let Some(found) = lone {
                    events.insert(found, Event::Passed);
                }
                if let Some(found) = lone.filter(|_| unsure) {
                    doubted.push((self.calls.len(), args.len(), found));
                }
                let lone = lone.filter(|_| !unsure);
                if let Some(found) = lone {
                    passed.push((self.calls.len(), args.len(), found));
                }
                args.push(lone.map(|found| text[line.span(found)].to_owned()));
            }
            let statement = text[close + 1..].trim_start().starts_with(';')
                && statement_start(text[..range.start].trim_end());
            // `f(v) /* arguments inferred */;` keeps no result either.
            let rest = code.as_deref().unwrap_or(text).get(close + 1..);
            let alone = rest.is_some_and(|rest| rest.trim_start().starts_with(';'))
                && statement_start(text[..range.start].trim_end());
            calls.push((range.start, close, self.calls.len()));
            self.calls.push(Call {
                callee,
                args,
                globals,
                converts: converts(&text[range.clone()]),
                doubtful,
                open,
                line: self.line,
                life: life(&text[range.clone()]),
                decides: self
                    .flows
                    .decides(self.line, &text[range.end + 1..close], alone),
                sites: Vec::new(),
                kept: if statement {
                    Kept::Discarded
                } else {
                    Kept::Used
                },
            });
        }
        for (at, name) in text.match_indices("memset(") {
            let open = at + name.len() - 1;
            if !text[..at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                && let Some((_, parts)) = group(text, open, b',')
                && let Some(filled) = parts.first()
            {
                objects.retain(|(argument, _)| argument != filled);
                objects.push((filled.clone(), None));
            }
        }
        let direct: Vec<u64> = source
            .call_sites
            .iter()
            .filter(|site| !site.indirect)
            .map(|site| site.source.address)
            .collect();
        if let [(_, _, call)] = calls[..]
            && self.calls[call].callee.address().is_some()
            && source.call_sites.len() == direct.len()
            && !direct.is_empty()
        {
            self.calls[call].sites = direct;
        }
        for (call, index, token) in passed {
            let var = self.var(&text[line.span(token)]);
            events.insert(token, Event::Sink(var.sinks.len()));
            var.sinks.push(Sink::Argument { call, index });
        }
        for &(call, index, token) in &doubted {
            let var = self.var(&text[line.span(token)]);
            var.doubted.push(Sink::Argument { call, index });
        }
        // Writes.
        let mut reads: BTreeMap<usize, Reads> = BTreeMap::new();
        let mut nested = std::collections::BTreeSet::new();
        let mut last = std::collections::BTreeSet::new();
        for index in 0..line.tokens.len() {
            if !line.variable(index) {
                continue;
            }
            let range = line.span(index);
            let is_declared = declared.contains(&index);
            if !written(text, range.start, range.end, is_declared)
                || member_address(text, range.start, range.end)
                    && matches!(
                        self.decls
                            .get(&text[range.clone()])
                            .and_then(|decl| decl.declared.as_ref()),
                        Some(Declared::Struct(_) | Declared::Pointer { .. })
                    )
            {
                continue;
            }
            let after = &text[range.end..];
            let trimmed = after.trim_start();
            // The word of the frame it is read from.
            let mut assigned = None;
            let write = if trimmed.starts_with('=') && !trimmed.starts_with("==") {
                let start = range.end + (after.len() - trimmed.len()) + 1;
                let end = expression_end(text, start);
                if pointer_bytes == 8
                    && let (value, false) = bare(text, start..end)
                    && !value.is_empty()
                    && let Some(code) = code.as_deref()
                {
                    assigned = kept_words::read(code, &line.uncast(value, pointer_bytes));
                }
                self.assigned(&line, start..end, &calls, pointer_bytes)
            } else {
                let start = range.end + (after.len() - trimmed.len()) + 2;
                (trimmed.starts_with("+= "))
                    .then(|| operand::number(text[start..expression_end(text, start)].trim()))
                    .flatten()
                    .and_then(|step| i64::try_from(step).ok())
                    .map_or(Write::Modified, Write::Step)
            };
            let range_end = range.end;
            let name = text[range].to_owned();
            if let Write::Result(call) = write {
                self.calls[call].kept = Kept::Assigned(name.clone());
            }
            if !is_declared && !text[..line.span(index).start].trim().is_empty() {
                nested.insert(index);
            }
            if text[expression_end(text, range_end)..].trim() == ";" {
                last.insert(index);
            }
            let word = assigned.filter(|_| write == Write::Value);
            let write = match word {
                Some(word) => Write::Frame {
                    writers: Vec::new(),
                    line: self.line,
                    word,
                },
                None => write,
            };
            let var = self.var(&name);
            let at = var.writes.len();
            events.insert(index, Event::Write(at));
            var.writes.push(write);
            var.given
                .extend((source.source.as_ref()).map(|code| code.address + u64::from(code.size)));
            if let Some(word) = word {
                self.words_read.push((name, at, (self.line, word)));
            }
        }
        // `*(uint64_t*)(rsp - 0x80) = v;`
        if pointer_bytes == 8
            && let Some((_, start)) = code.as_deref().and_then(kept_words::written)
        {
            let end = expression_end(text, start);
            let write = self.assigned(&line, start..end, &calls, pointer_bytes);
            self.frame_writes.push((self.line, write));
        }
        // `g = v;` and `<access through w> = v;`.
        if let Some((token, event)) = self.store(&line, indent, pointer_bytes) {
            events.insert(token, event);
        }
        // Where the address the variable at `at` is in goes on to.
        let goes_on = |at: usize| {
            let given = objects
                .iter()
                .filter(|(argument, _)| argument.contains(&at))
                .min_by_key(|(argument, _)| argument.len());
            let address = |argument: &str| {
                argument.starts_with('&')
                    || !["->", "[", "*("].iter().any(|load| argument.contains(load))
            };
            match given {
                Some((argument, call)) if address(text[argument.clone()].trim()) => match call {
                    Some(call) => Reads::Address(Some(*call)),
                    None => Reads::Nothing,
                },
                None if address(text.split_once(" = ").map_or(text, |(_, value)| value)) => {
                    Reads::Address(None)
                }
                _ => Reads::Bytes,
            }
        };
        // What is accessed through each variable.
        for index in 0..line.tokens.len() {
            if !line.variable(index) || declared.contains(&index) {
                continue;
            }
            let range = line.span(index);
            let name = &text[range.clone()];
            let declared = match self.decls.get(name) {
                Some(decl) => match &decl.declared {
                    Some(declared) => declared.clone(),
                    None => continue,
                },
                None => Declared::Integer("uint64_t".into()),
            };
            let found =
                fields::occurrence(text, range.start, range.len(), &declared, &self.structs);
            if let Use::Access { access, .. } | Use::Address(access) = &found.shown {
                let bytes = match &found.shown {
                    Use::Access { address: false, .. } => fields::spelling_bytes(&access.spelling),
                    _ => Some(0),
                };
                let end = bytes
                    .and_then(|bytes| access.offset.checked_add(i64::try_from(bytes).ok()?))
                    .unwrap_or(i64::MAX);
                let started = access.offset < 8
                    && end > 0
                    && matches!(&found.shown, Use::Access { address: false, .. })
                    && written(text, found.start, found.end, false);
                let event = if started {
                    Event::Started
                } else if access.offset < 0 {
                    Event::Use(i64::MAX)
                } else {
                    Event::Use(end)
                };
                events.entry(index).or_insert(event);
                let read = if matches!(&found.shown, Use::Access { address: true, .. })
                    || !matches!(&found.shown, Use::Access { .. })
                    || text[..found.start].trim_end().ends_with('&')
                {
                    goes_on(range.start)
                } else if text[found.end..].trim_start().starts_with("= ") {
                    Reads::Nothing
                } else {
                    Reads::Bytes
                };
                reads.insert(index, read);
            }
            let (offset, bytes) = match &found.shown {
                Use::Access {
                    access,
                    address: false,
                } => match fields::spelling_bytes(&access.spelling) {
                    Some(bytes) => (access.offset, bytes as i64),
                    None => continue,
                },
                Use::Access {
                    access,
                    address: true,
                }
                | Use::Address(access) => (access.offset, 0),
                _ => continue,
            };
            let var = self.var(name);
            let end = offset.saturating_add(bytes);
            var.reach = Some(match var.reach {
                Some((low, high)) => (low.min(offset), high.max(end)),
                None => (offset, end),
            });
        }
        // `return v;`
        for index in 0..line.tokens.len() {
            let range = line.span(index);
            if line.tokens[index].kind != TokenKind::Keyword || &text[range.clone()] != "return" {
                continue;
            }
            let start = range.end;
            let end = expression_end(text, start);
            let (value, _) = bare(text, start..end);
            if value.is_empty() {
                continue;
            }
            let value = line.uncast(value, pointer_bytes);
            let returned = if &text[value.clone()] == "0" {
                Returned::Null
            } else if let Some(found) = line.lone(&value).filter(|&found| line.variable(found)) {
                let name = text[line.span(found)].to_owned();
                let var = self.var(&name);
                events.insert(found, Event::Sink(var.sinks.len()));
                var.sinks.push(Sink::Returned);
                Returned::Var(name)
            } else {
                Returned::Other
            };
            self.returns.push(returned);
            self.return_lines.push(self.line);
        }
        for index in 0..line.tokens.len() {
            if !line.variable(index) || declared.contains(&index) && !events.contains_key(&index) {
                continue;
            }
            let range = line.span(index);
            let var = self.var(&text[range.clone()]);
            let sink = match events.get(&index) {
                Some(Event::Write(_)) => None,
                Some(Event::Passed) => var.doubted.last().map(Some),
                Some(Event::Sink(at)) => var.sinks.get(*at).map(Some),
                _ => Some(None),
            };
            var.read |= sink.is_some();
            match (code.as_deref()).and_then(|code| text_place(code, &range, sink)) {
                Some(copy) => var.copies.extend(copy.map(str::to_owned)),
                None => var.elsewhere = true,
            }
        }
        let sure = places::runs_whole(code.as_deref().unwrap_or(text));
        for index in 0..line.tokens.len() {
            let range = line.span(index);
            if !line.variable(index) || declared.contains(&index) && !events.contains_key(&index) {
                continue;
            }
            if !events.contains_key(&index) && null_test(text, &range) {
                let code = code.as_deref().unwrap_or(text);
                if let Some(event) = places::null_branch(code, &text[range.clone()]) {
                    events.insert(index, event);
                } else {
                    continue;
                }
            }
            // Where its value is copied to, and what is computed from it, the
            // type goes along. `x = v = f();` writes it.
            let event = events.remove(&index).unwrap_or_else(|| {
                let after = text[range.end..].trim_start();
                if after.starts_with("= ") {
                    Event::Write(usize::MAX)
                } else {
                    Event::Use(i64::MAX)
                }
            });
            // `if (v != 0) f(v);`: as in a block behind that test.
            let sure = sure
                || matches!(event, Event::Sink(_))
                    && places::runs_unless_null(
                        code.as_deref().unwrap_or(text),
                        &text[range.clone()],
                    );
            let place = Place {
                line: self.line,
                sure,
                nested: nested.contains(&index),
                last: last.contains(&index),
                reads: match event {
                    Event::Use(_) | Event::Started => {
                        reads.remove(&index).unwrap_or_else(|| goes_on(range.start))
                    }
                    _ => Reads::Nothing,
                },
                event,
            };
            self.var(&text[range]).places.push(place);
        }
    }

    /// The object that begins with `table`: `v` where that is a load at `v`,
    /// here or where the variable that holds it is written.
    pub(super) fn object(&self, table: &Write) -> Option<Write> {
        let table = match table {
            Write::Copy(name) => {
                let var = self.vars.get(name).filter(|var| !var.mixed)?;
                match (var.param, var.kind, &var.writes[..]) {
                    (None, Some(TokenKind::Local), [write]) => write,
                    _ => return None,
                }
            }
            table => table,
        };
        match table.clone().loaded()? {
            (object, 0) => Some(object),
            _ => None,
        }
    }

    /// The variable that what `table` holds is loaded through.
    fn root<'b>(&'b self, table: &'b Write) -> Option<&'b str> {
        let base = |write: &'b Write| match write {
            Write::Copy(name) => Some(name.as_str()),
            Write::Load { base, .. } | Write::Through { base, .. } => Some(base.as_str()),
            _ => None,
        };
        let Write::Copy(name) = table else {
            return base(table);
        };
        match self.vars.get(name).map(|var| (var.param, &var.writes[..])) {
            Some((None, [write @ (Write::Load { .. } | Write::Through { .. })])) => base(write),
            _ => Some(name),
        }
    }

    /// The variables written once, with a pointer loaded through others.
    pub(super) fn loads(&self) -> HashMap<String, (String, Vec<i64>)> {
        self.vars
            .iter()
            .filter(|(_, var)| {
                !var.mixed && var.param.is_none() && var.kind == Some(TokenKind::Local)
            })
            .filter_map(|(name, var)| match &var.writes[..] {
                [Write::Load { base, offset }] => {
                    Some((name.clone(), (base.clone(), vec![*offset])))
                }
                [Write::Through { base, offsets }] => {
                    Some((name.clone(), (base.clone(), offsets.clone())))
                }
                _ => None,
            })
            .collect()
    }

    /// The variables that hold the table pointer of an object, with it.
    pub(super) fn tables(&self) -> HashMap<String, Write> {
        self.vars
            .keys()
            .filter_map(|name| {
                let object = self.object(&Write::Copy(name.clone()))?;
                Some((name.clone(), object))
            })
            .collect()
    }

    /// The callee `(**(uint64_t*)(*(uint64_t*)v + 8))` whose parenthesis
    /// opens at `open`, and where it stands: what an entry of the table an
    /// object begins with points to. `(*t[1])` where `t` holds the table.
    /// `(*v)` calls what `v` points to.
    fn slot(
        &self,
        line: &Line<'_>,
        open: usize,
        pointer_bytes: u64,
    ) -> Option<(Range<usize>, Callee)> {
        let (close, parts) = group(line.text, open, b',')?;
        let [whole] = &parts[..] else {
            return None;
        };
        // The outermost `*` is the function's own.
        let loaded = whole.start + 1..whole.end;
        let callee = match self.value(line, loaded, &[], pointer_bytes) {
            value @ (Write::Copy(_) | Write::Global { address: false, .. }) => {
                Callee::Pointer(value)
            }
            value => {
                let (table, offset) = value.loaded()?;
                Callee::Slot { table, offset }
            }
        };
        Some((open..close + 1, callee))
    }

    /// The sink of a statement `<place> = v;` whose place is a global or
    /// a pointer-wide access through one variable, and `v` one variable.
    /// Which variable that is a sink of, by its token.
    fn store(
        &mut self,
        line: &Line<'_>,
        indent: usize,
        pointer_bytes: u64,
    ) -> Option<(usize, Event)> {
        let text = line.text;
        let equals = top_level_assignment(text, indent)?;
        let place = indent..text[..equals].trim_end().len();
        let start = equals + 1;
        let end = expression_end(text, start);
        if !text[end..].trim_start().starts_with(';') {
            return None;
        }
        let (value, doubtful) = bare(text, start..end);
        if doubtful || value.is_empty() {
            return None;
        }
        let value = line.uncast(value, pointer_bytes);
        let table = line.address(&value).or_else(|| line.inside(&value));
        let found = line.lone(&value).filter(|&found| line.variable(found));
        if found.is_none() && table.is_none() {
            return None;
        }
        let sink = if let Some(at) = line.lone(&place).and_then(|token| line.global(token)) {
            Sink::Global(at)
        } else {
            let mut inside = (0..line.tokens.len())
                .filter(|&index| line.variable(index) && place.contains(&line.span(index).start));
            let (Some(base), None) = (inside.next(), inside.next()) else {
                return None;
            };
            let span = line.span(base);
            let base = &text[span.clone()];
            let Some(declared) = self.decls.get(base).and_then(|decl| decl.declared.clone()) else {
                return None;
            };
            let found = fields::occurrence(text, span.start, span.len(), &declared, &self.structs);
            match found.shown {
                Use::Access {
                    access,
                    address: false,
                } if found.start == place.start
                    && found.end == place.end
                    && fields::spelling_bytes(&access.spelling) == Some(pointer_bytes)
                    && !access.spelling.contains("double") =>
                {
                    Sink::Store {
                        base: base.to_owned(),
                        offset: access.offset,
                    }
                }
                _ => return None,
            }
        };
        match (found, table, sink) {
            (Some(found), _, sink) => {
                let var = self.var(&text[line.span(found)]);
                var.sinks.push(sink);
                Some((found, Event::Sink(var.sinks.len() - 1)))
            }
            (None, Some(table), Sink::Store { base, offset: 0 }) => {
                let token = (0..line.tokens.len()).find(|&index| {
                    line.variable(index)
                        && text[line.span(index)] == base
                        && line.span(index).start < equals
                })?;
                let var = self.var(&base);
                var.sinks.push(Sink::Begins(table));
                Some((token, Event::Sink(var.sinks.len() - 1)))
            }
            _ => None,
        }
    }

    /// The value written by `v = <range>`.
    fn value(
        &self,
        line: &Line<'_>,
        range: Range<usize>,
        calls: &[(usize, usize, usize)],
        pointer_bytes: u64,
    ) -> Write {
        let text = line.text;
        let (range, doubtful) = bare(text, range);
        if doubtful || range.is_empty() {
            return Write::Value;
        }
        let range = line.uncast(range, pointer_bytes);
        let value = &text[range.clone()];
        if value == "0" {
            return Write::Null;
        }
        if let Some(found) = line.lone(&range).filter(|&found| line.variable(found)) {
            return Write::Copy(text[line.span(found)].to_owned());
        }
        if value.starts_with('"') && super::present::literal_length(value) == Some(value.len()) {
            return Write::Literal;
        }
        // A global, or its address.
        if let Some(at) = line.address(&range) {
            return Write::Global { at, address: true };
        }
        if let Some(at) = line.lone(&range).and_then(|found| line.global(found)) {
            return Write::Global { at, address: false };
        }
        if let Some(&(_, _, call)) = calls
            .iter()
            .find(|&&(start, close, _)| start == range.start && close + 1 == range.end)
        {
            return Write::Result(call);
        }
        if let Some(at) = line.loaded_global(&range, pointer_bytes) {
            return Write::Global { at, address: false };
        }
        if text[range.clone()].contains(" ? ")
            && let Some(code) = operand::code(text)
            && let Some(name) = operand::null_default(&code[range.clone()])
            && (0..line.tokens.len()).any(|index| {
                line.variable(index) && line.span(index) == (range.start..range.start + name.len())
            })
        {
            return Write::Chosen(name.to_owned());
        }
        // One variable, accessed: the whole value.
        let mut inside = (0..line.tokens.len())
            .filter(|&index| line.variable(index) && range.contains(&line.span(index).start));
        let (Some(base), None) = (inside.next(), inside.next()) else {
            return Write::Value;
        };
        let span = line.span(base);
        let name = &text[span.clone()];
        let Some(declared) = self.decls.get(name).and_then(|decl| decl.declared.clone()) else {
            return Write::Value;
        };
        let found = fields::occurrence(text, span.start, span.len(), &declared, &self.structs);
        match found.shown {
            Use::Access {
                access,
                address: false,
            } if found.start == range.start
                && found.end == range.end
                && fields::spelling_bytes(&access.spelling) == Some(pointer_bytes)
                && !access.spelling.contains("double") =>
            {
                Write::Load {
                    base: name.to_owned(),
                    offset: access.offset,
                }
            }
            Use::Access {
                access,
                address: false,
            } if range.start < found.start
                && fields::spelling_bytes(&access.spelling) == Some(pointer_bytes)
                && !access.spelling.contains(['*', 'd']) =>
            {
                match loaded_through(text, &range, found.start..found.end, pointer_bytes) {
                    Some(mut offsets) => {
                        offsets.insert(0, access.offset);
                        Write::Through {
                            base: name.to_owned(),
                            offsets,
                        }
                    }
                    None => Write::Value,
                }
            }
            _ => Write::Value,
        }
    }

    /// What a statement writes that is `= ` the text of `range`.
    fn assigned(
        &self,
        line: &Line<'_>,
        range: Range<usize>,
        calls: &[(usize, usize, usize)],
        pointer_bytes: u64,
    ) -> Write {
        match self.value(line, range.clone(), calls, pointer_bytes) {
            Write::Value => self
                .scaled(line, range, calls, pointer_bytes)
                .unwrap_or(Write::Value),
            write => write,
        }
    }

    /// The same where `v` gets an element of an array or its address, by a
    /// computed index, or what a global points to.
    fn scaled(
        &self,
        line: &Line<'_>,
        range: Range<usize>,
        calls: &[(usize, usize, usize)],
        pointer_bytes: u64,
    ) -> Option<Write> {
        if pointer_bytes != 8 {
            return None;
        }
        let (range, doubtful) = bare(line.text, range);
        if doubtful || range.is_empty() {
            return None;
        }
        let code = operand::code(line.text)?;
        // `(uint64_t)v1 * 24` converts `v1` alone.
        let range = if operand::operators(&code, range.start, range.end).is_empty() {
            line.uncast(range, pointer_bytes)
        } else {
            range
        };
        if !line.text[range.clone()].contains([' ', '[', '*']) {
            return None;
        }
        let element = |name: &str| match self.decls.get(name)?.declared.as_ref()? {
            Declared::Pointer { element, .. } => Some(element.clone()),
            _ => None,
        };
        let access = linear::access(&code, range.start, self, element)
            .filter(|access| access.end == range.end);
        let (sum, load) = match access {
            Some(access)
                if fields::spelling_bytes(&access.spelled) == Some(pointer_bytes)
                    && !access.spelled.contains("double") =>
            {
                (access.sum, true)
            }
            Some(_) => return None,
            None => (linear::sum(&code, range.start, range.end, self)?, false),
        };
        if sum.terms.len() < 2 && !load && sum.offset <= 0 {
            let times = divisor(sum.terms.first()?.scale, sum.offset);
            return (times > 1).then_some(Write::Times(times));
        }
        let terms: Vec<_> = sum
            .terms
            .iter()
            .map(|term| {
                let write = (term.scale == 1 && term.wide)
                    .then(|| self.value(line, term.start..term.end, calls, pointer_bytes))
                    .filter(|write| !matches!(write, Write::Value | Write::Null | Write::Literal));
                let name = &line.text[term.start..term.end];
                let bounds = self
                    .ranges
                    .bounds((line.text, line.source), range.start, name);
                (term.scale, write, bounds)
            })
            .collect();
        // Multiples alone are no address: what adds one to an address reaches
        // the elements by the values it is of.
        let address = terms.iter().any(|(_, write, _)| write.is_some());
        (address || !load && !terms.is_empty()).then_some(Write::Scaled {
            terms,
            offset: sum.offset,
            load,
        })
    }

    /// Whether `name` may hold a pointer.
    fn holds_pointer(&self, name: &str) -> bool {
        self.decls.get(name).is_none_or(|decl| decl.pointer_wide)
    }
}

impl linear::Names for Body {
    fn integer(&self, name: &str) -> Option<u64> {
        match self.decls.get(name) {
            Some(decl) => decl.integer,
            None => self.words.contains(name).then_some(8),
        }
    }

    fn step(&self, name: &str) -> Option<u64> {
        match self.decls.get(name)?.declared.as_ref()? {
            Declared::Pointer { bytes, .. } => Some(*bytes),
            _ => None,
        }
    }

    fn element(&self, name: &str) -> Option<u64> {
        match self.decls.get(name)?.declared.as_ref()? {
            Declared::Pointer { element, .. } => operand::integer(element),
            _ => None,
        }
    }

    fn field(&self, name: &str, field: &str) -> Option<u64> {
        let Declared::Struct(of) = self.decls.get(name)?.declared.as_ref()? else {
            return None;
        };
        let offset = i64::from_str_radix(field.strip_prefix("field_")?, 16).ok()?;
        operand::integer(self.structs.get(of)?.get(&offset)?)
    }
}

/// The offsets the pointer-wide loads around `inner` add, inner first, where
/// `whole` is nothing else: `*(uint64_t*)(<inner> + 8)`. `inner` is an
/// integer, so what is added is bytes.
pub(super) fn loaded_through(
    text: &str,
    whole: &Range<usize>,
    inner: Range<usize>,
    pointer_bytes: u64,
) -> Option<Vec<i64>> {
    let mut before = text.get(whole.start..inner.start)?;
    let mut after = text.get(inner.end..whole.end)?;
    let mut offsets = Vec::new();
    while !before.is_empty() || !after.is_empty() {
        // `*(uint64_t*)*p` as well as `*(uint64_t*)(*p + 8)`.
        let group = before.ends_with(")(");
        let (outer, cast) = before
            .strip_suffix(if group { ")(" } else { ")" })?
            .rsplit_once("*(")?;
        let pointee = cast.strip_suffix('*')?;
        if fields::spelling_bytes(pointee) != Some(pointer_bytes) || pointee == "double" {
            return None;
        }
        let offset = match after.strip_prefix(" + ").filter(|_| group) {
            Some(rest) => {
                let end = rest.find(')')?;
                let number = &rest[..end];
                after = &rest[end..];
                match number.strip_prefix("0x") {
                    Some(hex) => i64::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                }
            }
            None => 0,
        };
        if group {
            after = after.strip_prefix(')')?;
        }
        before = outer;
        // What it loads is added to again only as an integer.
        if !before.is_empty() && pointee.contains('*') {
            return None;
        }
        offsets.push(offset);
    }
    (offsets.len() < 4).then_some(offsets)
}

/// A type a variable or a parameter is found to have, with the steps that
/// carried it there (the first step names where it came from).
#[derive(Debug, Clone, PartialEq)]
pub struct Fact {
    pub ty: Ty,
    pub chain: Vec<String>,
}

impl Fact {
    pub(crate) fn then(&self, step: String) -> Fact {
        let mut chain = self.chain.clone();
        if chain.len() < MAX_CHAIN {
            chain.push(step);
        }
        Fact {
            ty: self.ty.clone(),
            chain,
        }
    }

    /// Whether it rests on what [`BELOW`] says.
    pub(crate) fn below(&self) -> bool {
        self.chain.iter().any(|step| step == BELOW)
    }

    /// The same, resting on that where `below`.
    fn resting(mut self, below: bool) -> Fact {
        if below && !self.below() {
            self.chain.push(BELOW.to_owned());
        }
        self
    }
}

/// What [`solve`] asks about types and about other functions.
pub(crate) trait Facts {
    /// The type the set states for a variable of the function.
    fn stated(&self, var: &str) -> Option<Ty>;
    /// The result type the set states for the function.
    fn stated_return(&self) -> Option<Ty>;
    /// Parameter `index` (from 0) from the function's callers.
    fn caller_param(&mut self, index: usize) -> Option<Fact>;
    /// The result from the function's callers.
    fn caller_return(&mut self) -> Option<Fact>;
    /// Parameter `index` of `callee`, for a call printed with `count`
    /// arguments.
    fn callee_param(
        &mut self,
        callee: u64,
        index: usize,
        count: Option<usize>,
        sure: bool,
    ) -> Option<Fact>;
    /// The result of `callee`.
    fn callee_return(&mut self, callee: u64) -> Option<Fact>;
    /// Whether the debug information or a user states what the function
    /// returns, and no function merged with it returns something else.
    fn states_result(&self, _callee: u64) -> bool {
        false
    }
    /// Whether the debug information or a user states what the function takes.
    fn states_params(&self, _callee: u64) -> bool {
        false
    }
    /// The member of `bytes` bytes at `offset` through a pointer of type
    /// `pointer`: its type and its name.
    fn member(&mut self, pointer: &Ty, offset: i64, bytes: u64) -> Option<(Ty, String)>;
    /// What `offset` bytes and `scales` times values from a pointer of type
    /// `pointer` on is: the member of `bytes` bytes there, or without them
    /// the element or member that starts there.
    fn element(
        &mut self,
        _pointer: &Ty,
        _offset: i64,
        _scales: &[(i64, Bounds)],
        _bytes: Option<u64>,
    ) -> Option<Ty> {
        None
    }
    /// Whether a type travels (a pointer to a structure or union).
    fn travels(&self, ty: &Ty) -> bool;
    /// Whether more than one member has bytes of the `bytes` at `offset` of
    /// what `pointer` points to.
    fn shared(&self, _pointer: &Ty, _offset: i64, _bytes: u64) -> bool {
        false
    }
    /// Whether the type is `void *`.
    fn untyped_pointer(&self, _ty: &Ty) -> bool {
        false
    }
    /// Whether a pointer of type `from` is stored to a place of type `to`
    /// as it is, and what is written through it may be: `to` is `void *` or
    /// no pointer, or points to the same or the base it begins with.
    fn stored_as(&self, _from: &Ty, _to: &Ty) -> bool {
        true
    }
    /// Whether what `pointer` points to is `const`.
    fn to_const(&self, _pointer: &Ty) -> bool {
        false
    }
    /// Whether `ty` is a pointer to a number, a pointer or `void`.
    fn to_number(&self, _ty: &Ty) -> bool {
        false
    }
    /// Whether `ty` points to a number whose type, as it is spelled, the
    /// signs of the text are read by: not `u8 *` of a typedef.
    fn to_plain_number(&self, _ty: &Ty) -> bool {
        false
    }
    /// Whether `ty` is a pointer to plain `char`, `const` or not.
    fn to_char(&self, _ty: &Ty) -> bool {
        false
    }
    /// `const char *`.
    fn text(&self) -> Option<Ty> {
        None
    }
    /// Whether a place of type `ty` takes a `const char *` as it is.
    fn takes_text(&self, _ty: &Ty) -> bool {
        false
    }
    /// Whether argument `index` of `callee` may be a `const char *` as it is:
    /// the prototype takes one there, or there is none.
    fn text_param(&self, _callee: u64, _index: usize) -> bool {
        true
    }
    /// Whether no variable of another type than a pointer to one byte is, by
    /// the debug information, in a register from the code at `at` on.
    fn text_from(&self, _at: u64) -> bool {
        true
    }
    /// Whether the value that line `line` of the text gives a variable is no
    /// local the debug information has with another type than `ty`.
    fn held_as(&self, _line: usize, _ty: &Ty) -> bool {
        true
    }
    /// Whether a symbol says that a literal of `char` is at `address`.
    fn literal(&self, _address: u64) -> bool {
        false
    }
    /// Whether two types are the same type.
    fn same(&self, a: &Ty, b: &Ty) -> bool;
    /// Whether `inner` points to a base class at the start of what `outer`
    /// points to: one address is both.
    fn begins(&self, _outer: &Ty, _inner: &Ty) -> bool {
        false
    }
    /// The size of what a pointer of type `pointer` points to.
    fn pointee_size(&self, pointer: &Ty) -> Option<u64>;
    /// The type the set states for the global at `address`.
    fn global(&self, address: u64) -> Option<Ty>;
    /// The type of the `bytes` bytes at `address` inside a global the set
    /// types, or of the outermost element or member that starts there.
    fn inside_global(&self, _address: u64, _bytes: Option<u64>) -> Option<Ty> {
        None
    }
    /// A pointer to the class whose objects begin with the address of the
    /// table at `address`.
    fn object_of(&self, _address: u64) -> Option<Ty> {
        None
    }
    /// What a call returns that is one of the runtime's `dynamic_cast`.
    fn cast_result(&self, _call: &Call) -> Option<Ty> {
        None
    }
    /// Whether the table an object of `pointer` begins with is known to have
    /// a function at `offset`.
    fn has_virtual(&self, _pointer: &Ty, _offset: i64) -> bool {
        false
    }
    /// What the function at `address` does to the object its first argument
    /// points to.
    fn life(&self, _address: u64) -> Option<Life> {
        None
    }
    /// Whether the virtual function at `offset` of the table of what
    /// `pointer` points to is the destructor.
    fn virtual_ends(&self, _pointer: &Ty, _offset: i64) -> bool {
        false
    }
    /// Parameter `index` of the virtual function whose entry is at `offset`
    /// of the table an object of `pointer` begins with, for a call printed
    /// with `count` arguments.
    fn virtual_param(
        &self,
        _pointer: &Ty,
        _offset: i64,
        _index: usize,
        _count: Option<usize>,
    ) -> Option<Ty> {
        None
    }
    /// The result of that function.
    fn virtual_return(&self, _pointer: &Ty, _offset: i64) -> Option<Ty> {
        None
    }
    /// Parameter `index` of the function the pointer `ty` is of, where a
    /// call passes `count` arguments.
    fn pointed_param(&self, _ty: &Ty, _index: usize, _count: Option<usize>) -> Option<Ty> {
        None
    }
    /// Whether `ty` is a pointer to a function.
    fn to_function(&self, _ty: &Ty) -> bool {
        false
    }
    /// Whether what `pointer` points to has several pointers of other types at
    /// `offset`, one a pointer to a function: a union does not say which of
    /// its members is read.
    fn several(&self, _pointer: &Ty, _offset: i64) -> bool {
        false
    }
    /// The same of the global that `address` is in.
    fn several_global(&self, _address: u64) -> bool {
        false
    }
    /// What the set states the 8 bytes at `word` from the stack pointer at
    /// entry to be, and its name: a local variable the debug information
    /// places there, or a member of one.
    fn local(&mut self, _word: i64) -> Option<(Ty, String)> {
        None
    }
    /// What a callee does to the word of [`Facts::local`] that takes the
    /// address at `at` from the stack pointer at entry as a pointer of type
    /// `taken`, None where that is not known.
    fn local_given(&mut self, _word: i64, _at: i64, _taken: Option<&Ty>) -> Says {
        Says::Other
    }
    /// The pointer the set states argument `index` of a call of `callee` to
    /// be, in the order the text has them.
    fn stated_argument(&self, _callee: u64, _index: usize) -> Option<Ty> {
        None
    }
    /// The same of a call of the virtual function at `offset` in the table of
    /// what `pointer` points to.
    fn virtual_argument(&self, _pointer: &Ty, _offset: i64, _index: usize) -> Option<Ty> {
        None
    }
    /// Where the variable with the word of [`Facts::local`] begins, if that is
    /// with the address of its class's table.
    fn local_table(&self, _word: i64) -> Option<i64> {
        None
    }
    /// Whether the member `name` of type `ty` is a pointer to a function of a
    /// known prototype.
    fn function_pointer(&self, _ty: &Ty, _name: &str) -> bool {
        false
    }
    /// The result of the function the pointer `ty` is of.
    fn pointed_return(&self, _ty: &Ty) -> Option<Ty> {
        None
    }
}

/// What [`solve`] finds for one function.
#[derive(Debug, Clone, Default)]
pub struct Solved {
    /// Variables the set does not type, with the type found.
    pub facts: BTreeMap<String, Fact>,
    /// Variables whose evidence disagrees, with the types offered.
    pub conflicts: BTreeMap<String, Vec<Ty>>,
    /// The function's result, from its own `return` statements.
    pub returned: Option<Fact>,
    /// The types shown for single lines only, stronger than the variable's.
    pub lines: BTreeMap<String, BTreeMap<usize, Fact>>,
    /// The type every value of a variable is shown to be of: what is written
    /// says it, or each run takes it as one afterwards.
    pub always: BTreeMap<String, Fact>,
    /// The same, or an object of the type is made there on each run: what a
    /// constructor gives its parameter.
    pub made: BTreeMap<String, Fact>,
    /// Variables with no type in `facts` that hold a pointer to a number, to
    /// a pointer or to nothing known (`char *`, `int *`, `void *`), by what
    /// is written to them alone: every write loads one of that type, is the
    /// result of a function that returns one, copies such a variable or is
    /// null. What takes the variable says nothing, as
    /// any of these converts to `void *`.
    pub numbers: BTreeMap<String, Fact>,
    /// The variables a value or a use offers a type, those of `numbers` with
    /// them.
    pub offered: std::collections::BTreeSet<String>,
    /// What the types of `facts` rest on.
    pub rests: BTreeMap<String, Rests>,
    /// The variables that get what is kept in the frame, by whatever way.
    pub kept: std::collections::BTreeSet<String>,
    /// The lines on which a parameter holds another value than its caller
    /// gave it, of another type than its own: that type, or none where no
    /// one type is shown.
    pub replaced: Replaced,
}

/// See [`Solved::replaced`].
pub type Replaced = BTreeMap<String, BTreeMap<usize, Option<Fact>>>;

impl Solved {
    /// Whether a type rests on what [`BELOW`] says.
    pub(crate) fn below(&self) -> bool {
        (self.facts.values().chain(self.numbers.values()))
            .chain(self.lines.values().flat_map(BTreeMap::values))
            .any(Fact::below)
    }
}

/// What says that a variable is of the type found for it, rather than of
/// another that converts to it or that a conversion makes of it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Rests {
    /// A value it is given is of that type.
    pub value: bool,
    /// A call it holds the result of is stated to return another type.
    pub against: bool,
    /// The lines that take it as that type: as an argument, or stored to a
    /// place of it. A `return` of it is none: a null is returned as anything.
    pub uses: Vec<usize>,
    /// It is in no place but those stated to be of that type, one of them a
    /// call that may ask what it is.
    pub alone: bool,
}

enum Evaluated {
    Typed(Fact),
    Null,
    Unknown,
    Modified,
}

struct Solver<'b, 'f> {
    body: &'b Body,
    facts: &'f mut dyn Facts,
    pointer_bytes: u64,
    /// Stated types that travel.
    stated: HashMap<String, Fact>,
    /// Where they are not those of the values.
    replaced: &'b Replaced,
    /// Every variable the set types.
    typed: std::collections::BTreeSet<String>,
    own_return: Option<Fact>,
    seeds: HashMap<usize, Option<Fact>>,
    callee_params: HashMap<(usize, usize), Option<Fact>>,
    callee_returns: HashMap<usize, Option<Fact>>,
    ways: HashMap<String, Option<std::rc::Rc<Ways>>>,
    /// The variables whose type may rest on what [`BELOW`] says.
    below: std::collections::BTreeSet<String>,
    /// The variables with a type because of [`Solver::alone`].
    lone: std::collections::BTreeSet<String>,
    /// The variables that hold pointers to numbers, while those are looked
    /// for ([`Solved::numbers`]).
    numbers: Option<BTreeMap<String, Fact>>,
    /// The steps searches of the frame may still take.
    steps: usize,
}

/// The types found so far: of whole variables, and of the lines a stronger
/// one is shown for.
#[derive(Default)]
struct Found {
    vars: BTreeMap<String, Fact>,
    lines: BTreeMap<String, BTreeMap<usize, Fact>>,
}

/// What one pass finds, with the types that disagree and [`Solved::always`].
#[derive(Default)]
struct Pass {
    found: Found,
    conflicts: BTreeMap<String, Vec<Ty>>,
    always: BTreeMap<String, Fact>,
    made: BTreeMap<String, Fact>,
    offered: std::collections::BTreeSet<String>,
}

/// Where a type is shown to hold of a variable.
struct Held {
    ty: Ty,
    /// At every use.
    used: bool,
    /// Of each value written to it.
    always: bool,
    /// The same, or an object of the type is made there on each run.
    made: bool,
    /// On each line of its [`Ways`].
    lines: Vec<bool>,
}

/// What is known of a variable in one pass.
struct Known<'k> {
    var: &'k Evidence,
    /// What the value it starts with gives, for a parameter, and each write.
    start: Option<Evaluated>,
    writes: Vec<Evaluated>,
    /// What each sink takes it as.
    sinks: Vec<Option<Fact>>,
    /// The sinks whose type holds for the line only: the call may ask what
    /// the object is, or takes a value of a base class as a derived one.
    asks: Vec<bool>,
    /// A write not typed so far may be of a type yet to be found.
    trusting: bool,
}

impl Solver<'_, '_> {
    fn known(&self, var: &str, found: &Found, line: usize) -> Option<Fact> {
        if let Some(fact) = self.replaced.get(var).and_then(|lines| lines.get(&line)) {
            return fact.clone();
        }
        self.stated
            .get(var)
            .or_else(|| found.lines.get(var).and_then(|lines| lines.get(&line)))
            .or_else(|| found.vars.get(var))
            .or_else(|| self.numbers.as_ref()?.get(var))
            .map(|fact| fact.clone().resting(self.below.contains(var)))
    }

    /// See [`Solved::replaced`]. A value of no known type, of a base of the
    /// parameter's class or of one derived from it is taken as the source
    /// names it, by the parameter's own type.
    fn replaced(&mut self, found: &Found) -> Replaced {
        let body = self.body;
        let mut all = Replaced::new();
        for (name, var) in &body.vars {
            if var.param.is_none() && var.kind != Some(TokenKind::Param) {
                continue;
            }
            let Some(own) = self.stated.get(name).cloned() else {
                continue;
            };
            let writes: Vec<(&Place, Evaluated)> = var
                .places
                .iter()
                .filter_map(|place| {
                    let Event::Write(at) = place.event else {
                        return None;
                    };
                    // A store through it is no write of it.
                    let write = var.writes.get(at)?;
                    Some((place, self.evaluate(write, found, place.line)))
                })
                .collect();
            let another = |value: &Evaluated| {
                matches!(value, Evaluated::Typed(fact)
                    if !self.is_a(&fact.ty, &own.ty) && !self.is_a(&own.ty, &fact.ty))
            };
            if !writes.iter().any(|(_, value)| another(value)) {
                continue;
            }
            let places: Vec<&Place> = writes.iter().map(|(place, _)| *place).collect();
            let Some(comes) = (body.order.as_ref()).and_then(|order| order.comes_from(&places))
            else {
                let lines = var.places.iter().map(|place| (place.line, None));
                all.insert(name.clone(), lines.collect());
                continue;
            };
            let mut lines = BTreeMap::new();
            for (line, from) in comes {
                let from: Vec<&Evaluated> = from
                    .iter()
                    .filter_map(|&at| at.map(|at| &writes[at].1))
                    .filter(|value| !matches!(value, Evaluated::Null))
                    .chain(from.contains(&None).then_some(&Evaluated::Unknown))
                    .collect();
                if !from.iter().any(|value| another(value)) {
                    continue;
                }
                let one = from.iter().find_map(|value| match value {
                    Evaluated::Typed(fact)
                        if from.iter().all(|other| {
                            matches!(other, Evaluated::Typed(other)
                                if self.is_a(&other.ty, &fact.ty))
                        }) =>
                    {
                        Some(fact.then(format!("held by {name} from there on")))
                    }
                    _ => None,
                });
                lines.insert(line, one);
            }
            if !lines.is_empty() {
                all.insert(name.clone(), lines);
            }
        }
        all
    }

    /// Whether a type is looked for: a pointer to a structure, and once
    /// those are found ([`Solver::numbers`]) any pointer to a number.
    fn wanted(&self, ty: &Ty) -> bool {
        self.facts.travels(ty) || self.numbers.is_some() && self.facts.to_number(ty)
    }

    /// Whether the type `ty` of the member `name` is looked for: a table of
    /// virtual functions does not say what it points to.
    fn loaded(&self, ty: &Ty, name: &str) -> bool {
        self.wanted(ty) && (!self.facts.to_function(ty) || self.facts.function_pointer(ty, name))
    }

    fn seed(&mut self, index: usize) -> Option<Fact> {
        if let Some(known) = self.seeds.get(&index) {
            return known.clone();
        }
        let found = self
            .facts
            .caller_param(index)
            .filter(|fact| self.facts.travels(&fact.ty));
        self.seeds.insert(index, found.clone());
        found
    }

    fn argument(&mut self, call: usize, index: usize, found: &Found, line: usize) -> Option<Fact> {
        if let Some(known) = self.callee_params.get(&(call, index)) {
            return known.clone();
        }
        let site = &self.body.calls[call];
        let count = (!site.open).then_some(site.args.len());
        let callee = match &site.callee {
            Callee::At(address) => *address,
            Callee::Pointer(value) => {
                let (pointer, of) = self.called_pointer(value, found, line)?;
                let ty = self
                    .facts
                    .pointed_param(&pointer, index, count)
                    .filter(|ty| self.facts.travels(ty))?;
                return Some(Fact {
                    ty,
                    chain: of
                        .then(format!("passed as argument {} of it", index + 1))
                        .chain,
                });
            }
            // By what the object is found to be so far.
            Callee::Slot { table, offset } => {
                if let Some((member, of)) = self.member_function(table, *offset, found, line) {
                    let ty = self
                        .facts
                        .pointed_param(&member, index, count)
                        .filter(|ty| self.facts.travels(ty))?;
                    return Some(Fact {
                        ty,
                        chain: of
                            .then(format!("passed as argument {} of it", index + 1))
                            .chain,
                    });
                }
                let object = self.body.object(table)?;
                let Evaluated::Typed(object) = self.evaluate(&object, found, line) else {
                    return None;
                };
                let ty = self
                    .facts
                    .virtual_param(&object.ty, *offset, index, count)
                    .filter(|ty| self.facts.travels(ty))?;
                return Some(Fact {
                    ty,
                    chain: object
                        .then(format!(
                            "passed as argument {} of {}",
                            index + 1,
                            site.callee.spelled()
                        ))
                        .chain,
                });
            }
        };
        let found = self
            .facts
            .callee_param(callee, index, count, !site.doubtful)
            .filter(|fact| self.facts.travels(&fact.ty))
            .map(|fact| {
                fact.then(format!(
                    "passed as argument {} of {}",
                    index + 1,
                    site.callee.spelled()
                ))
            });
        self.callee_params.insert((call, index), found.clone());
        found
    }

    /// The type of the pointer to a function that is the member at `offset`
    /// of what `table` points to, and where it comes from.
    fn member_function(
        &mut self,
        table: &Write,
        offset: i64,
        found: &Found,
        line: usize,
    ) -> Option<(Ty, Fact)> {
        let Evaluated::Typed(table) = self.evaluate(table, found, line) else {
            return None;
        };
        let (ty, name) = self.facts.member(&table.ty, offset, self.pointer_bytes)?;
        self.facts
            .function_pointer(&ty, &name)
            .then(|| (ty, table.then(format!("calls member {name}"))))
    }

    /// The type of the pointer to a function that `value`, a variable or a
    /// global, is, and where it comes from.
    fn called_pointer(&mut self, value: &Write, found: &Found, line: usize) -> Option<(Ty, Fact)> {
        let Evaluated::Typed(pointer) = self.evaluate(value, found, line) else {
            return None;
        };
        let ty = pointer.ty.clone();
        self.facts
            .function_pointer(&ty, "")
            .then(|| (ty, pointer.then("is called".to_owned())))
    }

    /// The pointer to a number that the function called is stated to return,
    /// while those are looked for.
    fn number_result(&mut self, call: usize, found: &Found, line: usize) -> Option<Fact> {
        self.numbers.as_ref()?;
        let fact = match &self.body.calls[call].callee {
            Callee::At(callee) => {
                let callee = *callee;
                (self.facts.states_result(callee)).then_some(())?;
                (self.facts.callee_return(callee)?)
                    .then(format!("holds the result of 0x{callee:x}"))
            }
            Callee::Pointer(_) => return None,
            slot @ Callee::Slot { table, offset } => {
                let object = self.body.object(table)?;
                let Evaluated::Typed(object) = self.evaluate(&object, found, line) else {
                    return None;
                };
                let ty = self.facts.virtual_return(&object.ty, *offset)?;
                Fact {
                    ty,
                    chain: object
                        .then(format!("holds the result of {}", slot.spelled()))
                        .chain,
                }
            }
        };
        // `void *` is what a member it is kept in says ([`Self::kept_as`]).
        self.facts.to_plain_number(&fact.ty).then_some(fact)
    }

    fn result(&mut self, call: usize, found: &Found, line: usize) -> Option<Fact> {
        if let Some(known) = self.callee_returns.get(&call) {
            return known.clone();
        }
        let callee = match &self.body.calls[call].callee {
            Callee::At(address) => *address,
            Callee::Pointer(value) => {
                let (pointer, of) = self.called_pointer(value, found, line)?;
                let ty = self
                    .facts
                    .pointed_return(&pointer)
                    .filter(|ty| self.facts.travels(ty))?;
                return Some(Fact {
                    ty,
                    chain: of.then("holds its result".to_owned()).chain,
                });
            }
            slot @ Callee::Slot { table, offset } => {
                if let Some((member, of)) = self.member_function(table, *offset, found, line) {
                    let ty = self
                        .facts
                        .pointed_return(&member)
                        .filter(|ty| self.facts.travels(ty))?;
                    return Some(Fact {
                        ty,
                        chain: of.then("holds its result".to_owned()).chain,
                    });
                }
                let object = self.body.object(table)?;
                let Evaluated::Typed(object) = self.evaluate(&object, found, line) else {
                    return None;
                };
                let ty = self
                    .facts
                    .virtual_return(&object.ty, *offset)
                    .filter(|ty| self.facts.travels(ty))?;
                return Some(Fact {
                    ty,
                    chain: object
                        .then(format!("holds the result of {}", slot.spelled()))
                        .chain,
                });
            }
        };
        let found = self
            .facts
            .callee_return(callee)
            .filter(|fact| self.facts.travels(&fact.ty))
            .or_else(|| {
                let ty = self
                    .facts
                    .cast_result(&self.body.calls[call])
                    .filter(|ty| self.facts.travels(ty))?;
                Some(Fact {
                    ty,
                    chain: vec!["the class a dynamic_cast converts to".into()],
                })
            })
            .map(|fact| fact.then(format!("holds the result of 0x{callee:x}")));
        self.callee_returns.insert(call, found.clone());
        found
    }

    /// The type of the global at `at` the set states (a pointer to it for
    /// its `address`), when that travels.
    fn global(&self, at: u64, address: bool) -> Option<Fact> {
        let inside = |bytes| self.facts.inside_global(at, bytes);
        let whole = self.facts.global(at);
        let ty = if address {
            whole.or_else(|| inside(None))?
        } else {
            whole
                .filter(|ty| self.wanted(ty))
                .or_else(|| inside(Some(self.pointer_bytes)))?
        };
        let (ty, step) = if address {
            (
                Ty::Pointer {
                    to: Box::new(ty),
                    size: u32::try_from(self.pointer_bytes).ok()?,
                    reference: false,
                },
                format!("the address of the global at 0x{at:x} as the set types it"),
            )
        } else {
            (ty, format!("the global at 0x{at:x} as the set types it"))
        };
        // The address of a number may be the end of what stands before it.
        let wanted = match address {
            true => self.facts.travels(&ty),
            false => self.wanted(&ty) && !self.facts.several_global(at),
        };
        wanted.then(|| Fact {
            ty,
            chain: vec![step],
        })
    }

    /// The terms with a variable that holds a sum itself, given once, as
    /// that sum's.
    fn spread(
        &self,
        terms: &[(i64, Option<Write>, Bounds)],
        offset: i64,
        found: &Found,
        line: usize,
    ) -> (Vec<(i64, Option<Write>, Bounds)>, i64) {
        let mut terms = terms.to_vec();
        let mut total = offset;
        for _ in 0..4 {
            let held = terms
                .iter()
                .enumerate()
                .find_map(|(index, (scale, write, _))| {
                    let Some(Write::Copy(name)) = write else {
                        return None;
                    };
                    if *scale != 1 || self.known(name, found, line).is_some() {
                        return None;
                    }
                    let var = self.body.vars.get(name).filter(|var| !var.mixed)?;
                    if self.body.decls.get(name).and_then(|decl| decl.integer) == Some(8)
                        && let Some(times) = var.times(name)
                    {
                        let multiple = (times, None, Bounds::default());
                        return Some((index, vec![multiple], 0));
                    }
                    match var.writes.as_slice() {
                        [
                            Write::Scaled {
                                terms,
                                offset,
                                load: false,
                            },
                        ] => Some((index, terms.clone(), *offset)),
                        _ => None,
                    }
                });
            let Some((index, inner, by)) = held else {
                break;
            };
            let Some(sum) = total.checked_add(by).filter(|_| terms.len() < 8) else {
                break;
            };
            total = sum;
            terms.remove(index);
            terms.extend(inner);
        }
        (terms, total)
    }

    fn evaluate(&mut self, write: &Write, found: &Found, line: usize) -> Evaluated {
        match write {
            Write::Copy(source) => match self.known(source, found, line) {
                Some(fact) => Evaluated::Typed(fact.then(format!("copy of {source}"))),
                None => Evaluated::Unknown,
            },
            // The constant's own type is not looked at: only a pointer to a
            // number is one whatever it points to.
            Write::Chosen(source) if self.numbers.is_some() => {
                match self.known(source, found, line) {
                    Some(fact) if self.facts.to_plain_number(&fact.ty) => {
                        Evaluated::Typed(fact.then(format!("{source} or a constant for its null")))
                    }
                    _ => Evaluated::Unknown,
                }
            }
            Write::Chosen(_) => Evaluated::Unknown,
            Write::Load { base, offset } => {
                let Some(fact) = self.known(base, found, line) else {
                    // Through a variable that holds a sum.
                    let terms = [(1, Some(Write::Copy(base.clone())), Bounds::default())];
                    let (terms, offset) = self.spread(&terms, *offset, found, line);
                    if terms.len() < 2 {
                        return Evaluated::Unknown;
                    }
                    let load = Write::Scaled {
                        terms,
                        offset,
                        load: true,
                    };
                    return self.evaluate(&load, found, line);
                };
                match self.facts.member(&fact.ty, *offset, self.pointer_bytes) {
                    Some((ty, name))
                        if self.loaded(&ty, &name) && !self.facts.several(&fact.ty, *offset) =>
                    {
                        Evaluated::Typed(Fact {
                            ty,
                            chain: fact.then(format!("member {name} of {base}")).chain,
                        })
                    }
                    _ => Evaluated::Unknown,
                }
            }
            Write::Through { base, offsets } => {
                let Some(fact) = self.known(base, found, line) else {
                    return Evaluated::Unknown;
                };
                let mut fact = fact.clone();
                let mut of = base.clone();
                let mut last = String::new();
                let mut several = false;
                for offset in offsets {
                    several = self.facts.several(&fact.ty, *offset);
                    let Some((ty, name)) = self.facts.member(&fact.ty, *offset, self.pointer_bytes)
                    else {
                        return Evaluated::Unknown;
                    };
                    fact = Fact {
                        ty,
                        chain: fact.then(format!("member {name} of {of}")).chain,
                    };
                    last.clone_from(&name);
                    of = name;
                }
                if self.loaded(&fact.ty, &last) && !several {
                    Evaluated::Typed(fact)
                } else {
                    Evaluated::Unknown
                }
            }
            Write::Scaled {
                terms,
                offset,
                load,
            } => {
                let (terms, offset) = self.spread(terms, *offset, found, line);
                let (terms, offset) = (&terms, &offset);
                let mut base: Option<(usize, Fact)> = None;
                for (index, (_, write, _)) in terms.iter().enumerate() {
                    if let Some(write) = write
                        && let Evaluated::Typed(fact) = self.evaluate(write, found, line)
                    {
                        // Two addresses: which one the other is added to
                        // is not said.
                        if base.replace((index, fact)).is_some() {
                            return Evaluated::Unknown;
                        }
                    }
                }
                let Some((index, fact)) = base else {
                    return Evaluated::Unknown;
                };
                let scales: Vec<(i64, Bounds)> = terms
                    .iter()
                    .enumerate()
                    .filter(|(other, _)| *other != index)
                    .map(|(_, (scale, _, bounds))| (*scale, *bounds))
                    .collect();
                let bytes = load.then_some(self.pointer_bytes);
                let Some(ty) = self.facts.element(&fact.ty, *offset, &scales, bytes) else {
                    return Evaluated::Unknown;
                };
                let (ty, step) = if *load {
                    (ty, "an element it reaches")
                } else {
                    let Ok(size) = u32::try_from(self.pointer_bytes) else {
                        return Evaluated::Unknown;
                    };
                    let ty = Ty::Pointer {
                        to: Box::new(ty),
                        size,
                        reference: false,
                    };
                    (ty, "the address of an element it reaches")
                };
                if !self.wanted(&ty) || *load && self.facts.several(&fact.ty, *offset) {
                    return Evaluated::Unknown;
                }
                Evaluated::Typed(Fact {
                    ty,
                    chain: fact.then(step.to_owned()).chain,
                })
            }
            Write::Result(call) => match (self.result(*call, found, line))
                .or_else(|| self.number_result(*call, found, line))
            {
                Some(fact) => Evaluated::Typed(fact),
                None => Evaluated::Unknown,
            },
            Write::Global { at, address } => match self.global(*at, *address) {
                Some(fact) => Evaluated::Typed(fact),
                None => Evaluated::Unknown,
            },
            Write::Frame {
                writers,
                line,
                word,
            } => match self.kept(writers, found) {
                Evaluated::Unknown => {
                    (self.local(*word, *line, found)).map_or(Evaluated::Unknown, Evaluated::Typed)
                }
                kept => kept,
            },
            Write::Null => Evaluated::Null,
            Write::Value | Write::Literal => Evaluated::Unknown,
            Write::Times(_) => Evaluated::Unknown,
            Write::Step(_) | Write::Modified => Evaluated::Modified,
        }
    }

    /// What the lines `writers` keep in a word of the frame, where all keep
    /// the same.
    fn kept(&mut self, writers: &[usize], found: &Found) -> Evaluated {
        if writers.is_empty() {
            return Evaluated::Unknown;
        }
        let mut one: Option<Fact> = None;
        for &writer in writers {
            let (line, write) = &self.body.frame_writes[writer];
            match (self.evaluate(write, found, *line), &one) {
                (Evaluated::Null, _) => {}
                (Evaluated::Typed(fact), None) => one = Some(fact),
                (Evaluated::Typed(fact), Some(one)) if self.facts.same(&fact.ty, &one.ty) => {}
                _ => return Evaluated::Unknown,
            }
        }
        one.map_or(Evaluated::Null, |fact| {
            Evaluated::Typed(fact.then("kept in the frame".to_owned()))
        })
    }

    /// Takes back what the set states of the frame ([`Solver::local`]) where
    /// anything else known of the variable is of another type: the source
    /// converted the pointer, so it says nothing of the variable.
    fn frame_last(
        &mut self,
        var: &Evidence,
        found: &Found,
        start: Option<&Evaluated>,
        writes: &mut [Evaluated],
        sinks: &[Option<Fact>],
    ) {
        let mut stated = vec![false; writes.len()];
        for (at, write) in var.writes.iter().enumerate() {
            if let Write::Frame { writers, .. } = write {
                stated[at] = matches!(writes[at], Evaluated::Typed(_))
                    && matches!(self.kept(writers, found), Evaluated::Unknown);
            }
        }
        if !stated.contains(&true) {
            return;
        }
        let typed = |value: &Evaluated| match value {
            Evaluated::Typed(fact) => Some(fact.ty.clone()),
            _ => None,
        };
        let mut others: Vec<Ty> = start.and_then(typed).into_iter().collect();
        others.extend(
            (writes.iter().zip(&stated))
                .filter_map(|(write, stated)| (!stated).then(|| typed(write)).flatten()),
        );
        others.extend(sinks.iter().flatten().map(|fact| fact.ty.clone()));
        for (write, stated) in writes.iter_mut().zip(stated) {
            let against = |ty: Ty| {
                (others.iter()).any(|other| !self.is_a(other, &ty) && !self.is_a(&ty, other))
            };
            if stated && typed(write).is_some_and(against) {
                *write = Evaluated::Unknown;
            }
        }
    }

    /// The pointer the set states a word of the frame to be that `at` reads: a
    /// local variable the debug information places there, or a member of one,
    /// where nothing else can be there ([`super::frame_writers`]).
    fn local(&mut self, word: i64, at: usize, found: &Found) -> Option<Fact> {
        let (ty, name) = self.facts.local(word)?;
        if !self.loaded(&ty, &name) {
            return None;
        }
        let body = self.body;
        let touches = body.frame_touches.as_ref()?;
        // From where the address is kept, it may be written through anywhere.
        let held = touches.all().any(|(_, touch)| {
            matches!(touch, Touch::Held(at)
                if self.facts.local_given(word, at, None) != Says::Nothing)
        });
        if held {
            return None;
        }
        // An object is made anew where the table of its class is stored.
        let table = self.facts.local_table(word);
        let mut left = std::mem::take(&mut self.steps);
        let there = touches.before(at, &mut left, |line, touch| match touch {
            Touch::Given { at, call, index } => {
                let taken = self.given(call, index, found, line);
                match self.facts.local_given(word, at, taken.as_ref()) {
                    Says::Alone if self.ends_before(touches, at, word) => Says::Nothing,
                    says => says,
                }
            }
            Touch::Held(_) => Says::Nothing,
            Touch::Kept { at, .. } | Touch::Written { at, .. } if Some(at) == table => Says::Other,
            Touch::Kept { at, .. } | Touch::Zero { at, .. } | Touch::Written { at, .. }
                if at >= word + 8 =>
            {
                Says::Nothing
            }
            Touch::Kept { at, .. } if at + 8 <= word => Says::Nothing,
            Touch::Zero { at, bytes } | Touch::Written { at, bytes }
                if at.saturating_add(bytes) <= word =>
            {
                Says::Nothing
            }
            Touch::Kept { at, write } if at == word => {
                let (line, write) = &self.body.frame_writes[write];
                match self.evaluate(write, found, *line) {
                    Evaluated::Null => Says::Leaves { null: true },
                    Evaluated::Typed(fact) if self.facts.same(&fact.ty, &ty) => {
                        Says::Leaves { null: false }
                    }
                    _ => Says::Other,
                }
            }
            Touch::Zero { at, bytes } if at <= word && at.saturating_add(bytes) >= word + 8 => {
                Says::Leaves { null: true }
            }
            _ => Says::Other,
        });
        self.steps = left;
        there.then(|| Fact {
            ty,
            chain: vec![format!("{name} in the frame as the set types it")],
        })
    }

    /// Whether the objects made at `at` of the frame are known, each by its
    /// constructor or the table of its class, and end before `word`.
    fn ends_before(&mut self, touches: &Touches, at: i64, word: i64) -> bool {
        let body = self.body;
        let mut made = false;
        for (_, touch) in touches.all() {
            let class = match touch {
                Touch::Given {
                    at: to,
                    call,
                    index: 0,
                } if to == at => match body.calls[call].callee {
                    Callee::At(callee) if self.facts.life(callee) == Some(Life::Begins) => {
                        self.facts.stated_argument(callee, 0)
                    }
                    _ => continue,
                },
                Touch::Kept { at: to, write } if to == at => match body.frame_writes[write].1 {
                    Write::Global { at, address: true } => self.facts.object_of(at),
                    _ => None,
                },
                Touch::Zero { at: to, .. } | Touch::Written { at: to, .. } if to == at => None,
                _ => continue,
            };
            let says = self.facts.local_given(word, at, class.as_ref());
            if class.is_none() || !matches!(says, Says::Nothing | Says::Alone) {
                return false;
            }
            made = true;
        }
        made
    }

    /// The pointer the prototype of the call has for argument `index`.
    fn given(&mut self, call: usize, index: usize, found: &Found, line: usize) -> Option<Ty> {
        let site = &self.body.calls[call];
        match &site.callee {
            Callee::At(callee) => self.facts.stated_argument(*callee, index),
            Callee::Slot { table, offset } => {
                let object = self.body.object(table)?;
                let Evaluated::Typed(object) = self.evaluate(&object, found, line) else {
                    return None;
                };
                self.facts.virtual_argument(&object.ty, *offset, index)
            }
            Callee::Pointer(_) => Some(self.argument(call, index, found, line)?.ty),
        }
    }

    /// The one class all calls and stores take the variable as, where what
    /// is written to it are pointers to base classes at its start, the text
    /// reads past the end of those, and everything it reads is a member of
    /// that size of the class: the source converts the pointer it loads
    /// (`static_cast<Derived *>(table->entries[i].base)`).
    fn derived<'f>(
        &mut self,
        name: &str,
        var: &Evidence,
        written: &[Fact],
        taken: &'f [Fact],
    ) -> Option<&'f Fact> {
        let (derived, rest) = taken.split_first()?;
        if written.is_empty()
            || !rest
                .iter()
                .all(|other| self.facts.same(&other.ty, &derived.ty))
            || !written.iter().all(|given| {
                self.facts.same(&derived.ty, &given.ty) || self.facts.begins(&derived.ty, &given.ty)
            })
        {
            return None;
        }
        let (low, high) = var.reach?;
        let past = written.iter().all(|given| {
            self.facts
                .pointee_size(&given.ty)
                .is_some_and(|size| u64::try_from(high).is_ok_and(|high| high > size))
        });
        let body = self.body;
        let Some(Declared::Struct(of)) = body.decls.get(name)?.declared.as_ref() else {
            return None;
        };
        let fields = body.structs.get(of)?;
        (low >= 0
            && past
            && !fields.is_empty()
            && fields.iter().all(|(offset, spelled)| {
                fields::spelling_bytes(spelled)
                    .is_some_and(|size| self.facts.member(&derived.ty, *offset, size).is_some())
            }))
        .then_some(derived)
    }

    /// What the place `sink` takes the variable `name` as.
    fn taken(&mut self, name: &str, sink: &Sink, found: &Found, line: usize) -> Option<Fact> {
        match sink {
            Sink::Begins(at) => {
                let ty = self.facts.object_of(*at)?;
                self.facts.travels(&ty).then(|| Fact {
                    ty,
                    chain: vec![format!("begins with the class's table at 0x{at:x}")],
                })
            }
            Sink::Argument { call, index } => {
                // A virtual function takes the object as what the variable
                // was found to be: that shows nothing of it.
                if let Callee::Slot { table, .. } = &self.body.calls[*call].callee
                    && self.body.root(table) == Some(name)
                {
                    return None;
                }
                self.argument(*call, *index, found, line)
            }
            Sink::Returned => self
                .own_return
                .as_ref()
                .map(|fact| fact.then("returned".into())),
            Sink::Global(at) => self
                .global(*at, false)
                .map(|fact| fact.then("stored into it".into())),
            Sink::Store { base, offset } => {
                let fact = self.known(base, found, line)?;
                match self.facts.member(&fact.ty, *offset, self.pointer_bytes) {
                    Some((ty, member))
                        if self.wanted(&ty) && !self.facts.several(&fact.ty, *offset) =>
                    {
                        Some(Fact {
                            ty,
                            chain: fact
                                .then(format!("stored into member {member} of {base}"))
                                .chain,
                        })
                    }
                    _ => None,
                }
            }
        }
    }

    /// The class of the object `var` points to, by the tables the text stores
    /// at its start.
    fn object(&self, var: &Evidence) -> Option<Fact> {
        let mut found: Option<Fact> = None;
        for sink in &var.sinks {
            let Sink::Begins(at) = sink else {
                continue;
            };
            let Some(ty) = self.facts.object_of(*at) else {
                continue;
            };
            let derives = |outer: &Ty, inner: &Ty| {
                self.facts.same(outer, inner) || self.facts.begins(outer, inner)
            };
            match &found {
                Some(known) if derives(&known.ty, &ty) => {}
                Some(known) if !derives(&ty, &known.ty) => return None,
                _ => {
                    found = Some(Fact {
                        ty,
                        chain: vec![format!("begins with the class's table at 0x{at:x}")],
                    });
                }
            }
        }
        found.filter(|fact| self.facts.travels(&fact.ty))
    }

    /// Of `types` that are each the base at the start of the next, the first
    /// that has all the text reads through the variable: the source converts
    /// a pointer to a base class to one of a derived class on the way
    /// (`static_cast<Derived *>(entry->base)`), and what the text reads says
    /// how far.
    fn on_one_line<'f>(
        &self,
        name: &str,
        var: &Evidence,
        types: &[&'f Fact],
        written: &[Fact],
    ) -> Option<&'f Fact> {
        let mut line: Vec<&Fact> = types.to_vec();
        line.sort_by_key(|fact| {
            types
                .iter()
                .filter(|other| self.facts.begins(&fact.ty, &other.ty))
                .count()
        });
        if !line
            .windows(2)
            .all(|pair| self.facts.begins(&pair[1].ty, &pair[0].ty))
        {
            return None;
        }
        // It is no base of all that is written to it.
        line.retain(|fact| {
            written.is_empty()
                || written.iter().any(|given| {
                    self.facts.same(&fact.ty, &given.ty) || self.facts.begins(&fact.ty, &given.ty)
                })
        });
        let high = var.reach.map_or(0, |(_, high)| high);
        let slots: Vec<i64> = self
            .body
            .calls
            .iter()
            .filter_map(|call| match &call.callee {
                Callee::Slot { table, offset } => {
                    (self.body.object(table)? == Write::Copy(name.to_owned())).then_some(*offset)
                }
                Callee::At(_) | Callee::Pointer(_) => None,
            })
            .collect();
        let reads = |fact: &Fact| {
            self.facts
                .pointee_size(&fact.ty)
                .is_some_and(|size| u64::try_from(high).is_ok_and(|high| high <= size))
        };
        let calls = |fact: &Fact| {
            slots
                .iter()
                .all(|offset| self.facts.has_virtual(&fact.ty, *offset))
        };
        line.iter()
            .find(|fact| reads(fact) && calls(fact))
            .or_else(|| line.iter().find(|fact| reads(fact)))
            .copied()
    }

    /// Whether `outer` is `inner`, or a class that begins with it.
    fn is_a(&self, outer: &Ty, inner: &Ty) -> bool {
        self.facts.same(outer, inner) || self.facts.begins(outer, inner)
    }

    /// Whether the write `write` gives a value of `ty`.
    fn gives(&self, known: &Known<'_>, value: &Evaluated, write: Option<&Write>, ty: &Ty) -> bool {
        match value {
            Evaluated::Typed(fact) => self.is_a(&fact.ty, ty),
            Evaluated::Null => true,
            Evaluated::Unknown => {
                known.trusting
                    && match write {
                        Some(
                            Write::Copy(_)
                            | Write::Load { .. }
                            | Write::Through { .. }
                            | Write::Scaled { .. },
                        ) => true,
                        // Without a writer nothing found later types it.
                        Some(Write::Frame { writers, .. }) => !writers.is_empty(),
                        _ => false,
                    }
            }
            Evaluated::Modified => false,
        }
    }

    /// The lines with the variable, where their order is known.
    fn ways(&mut self, name: &str, var: &Evidence) -> Option<std::rc::Rc<Ways>> {
        if let Some(ways) = self.ways.get(name) {
            return ways.clone();
        }
        let order = self.body.order.as_ref();
        let ways = order
            .and_then(|order| Ways::of(&var.places, order))
            .map(std::rc::Rc::new);
        self.ways.insert(name.to_owned(), ways.clone());
        ways
    }

    /// Where the type `ty` is shown to hold of the variable: by what is
    /// written to it, or by the places that take it as one, each for the
    /// lines every way to which passes it ([`places`]).
    fn held(&mut self, known: &Known<'_>, ways: Option<&Ways>, ty: &Ty) -> Held {
        // An object that begins with the address of its class's table.
        let starts = self.facts.has_virtual(ty, 0)
            || self
                .facts
                .member(ty, 0, self.pointer_bytes)
                .is_some_and(|(_, name)| name.ends_with("__vftable") || name.contains("_vptr"));
        // Two classes of which neither is the other's base are said of two
        // objects.
        let related = |fact: &Fact| self.is_a(&fact.ty, ty) || self.is_a(ty, &fact.ty);
        let given = known.start.iter().chain(&known.writes);
        let given = given.filter_map(|value| match value {
            Evaluated::Typed(fact) => Some(fact),
            _ => None,
        });
        let one = known.sinks.iter().flatten().chain(given).all(related);
        let write = |at: usize| {
            known
                .writes
                .get(at)
                .is_some_and(|value| self.gives(known, value, known.var.writes.get(at), ty))
        };
        let start = known
            .start
            .as_ref()
            .is_none_or(|value| self.gives(known, value, None, ty));
        // It is one whatever the places say.
        let written = start && (0..known.writes.len()).all(write);
        let Some(ways) = ways else {
            return Held {
                ty: ty.clone(),
                used: one && written,
                always: one && written,
                made: one && written,
                lines: Vec::new(),
            };
        };
        let takes = |at: usize| {
            !known.asks[at]
                && matches!(known.sinks.get(at), Some(Some(fact)) if self.is_a(&fact.ty, ty))
        };
        // The table of a base stored where the object was one of a derived
        // class: what is left of it once that class's destructor ran.
        let ended = ways.after(
            &|event| match event {
                Event::Write(at) => match known.writes.get(*at) {
                    Some(Evaluated::Typed(fact)) => Some(&fact.ty),
                    _ => None,
                },
                Event::Sink(at) if !known.asks[*at] => {
                    known.sinks[*at].as_ref().map(|fact| &fact.ty)
                }
                _ => None,
            },
            &|before, at| {
                matches!(known.var.sinks.get(at), Some(Sink::Begins(_)))
                    && known.sinks[at].as_ref().is_some_and(|base| {
                        !self.facts.same(before, &base.ty) && self.facts.begins(before, &base.ty)
                    })
            },
        );
        // Where an object is made: the memory was not one before.
        let made = |at: usize| match known.var.sinks.get(at) {
            Some(Sink::Begins(_)) => true,
            Some(Sink::Argument { call, index: 0 }) => self.life(*call) == Some(Life::Begins),
            _ => false,
        };
        let of = |event: &Event| -> Option<bool> {
            match event {
                Event::Write(at) => Some(write(*at)),
                Event::Sink(at) => {
                    let fact = known.sinks.get(*at).and_then(Option::as_ref);
                    let ended = match known.var.sinks.get(*at) {
                        Some(Sink::Argument { call, index: 0 }) => match self.life(*call) {
                            _ if matches!(self.body.calls[*call].callee, Callee::Slot { offset, .. }
                                    if self.facts.virtual_ends(ty, offset)) =>
                            {
                                true
                            }
                            Some(Life::Ends) => true,
                            Some(Life::Begins) => !takes(*at),
                            None => false,
                        },
                        // It is of that class from there on.
                        Some(Sink::Begins(_)) => !takes(*at) || ended.contains(at),
                        _ => false,
                    };
                    (!ended && fact.is_none_or(related)).then(|| takes(*at))
                }
                _ => Some(false),
            }
        };
        let holds = ways.holds(start, starts, &of);
        let becomes = ways.becomes(&takes, &|event| match event {
            Event::Sink(at) => {
                matches!(known.var.sinks.get(*at), Some(Sink::Begins(_)))
                    && !matches!(known.sinks.get(*at), Some(Some(fact)) if related(fact))
            }
            Event::Started => starts,
            _ => false,
        });
        // Each value written to it is of the type, or each run takes it as
        // one before it is written again or the run ends.
        let every = |comes: &[(bool, bool)]| {
            one && (start || ways.entered(comes))
                && ways.lines().iter().zip(comes).all(|(line, comes)| {
                    line.iter().all(|place| {
                        !matches!(place.event, Event::Write(_))
                            || of(&place.event) == Some(true)
                            || comes.1
                    })
                })
        };
        // As one that was there before, not one made there.
        let told = ways.comes(&takes, &made);
        let always = every(&told);
        // `d = malloc(sizeof *d); d->legs = 4; feed(d);`: it is one from
        // where it is written on, not only from the call on. Before a place
        // that makes it, only where it is stored to.
        let or_made = every(&ways.comes(&takes, &|_| false));
        let holds = if or_made {
            let of = |event: &Event| match event {
                Event::Write(_) => Some(true),
                _ => of(event),
            };
            let from_start = ways.holds(true, starts, &of);
            let makers: Vec<usize> = (ways.lines().iter().flatten())
                .filter(|place| {
                    place.sure && matches!(place.event, Event::Sink(at) if made(at) && takes(at))
                })
                .map(|place| place.line)
                .collect();
            (from_start.iter().zip(holds).enumerate())
                .map(|(at, (&from_start, holds))| {
                    let reads =
                        |place: &Place| self.reads(place, self.made_after(place.line, &makers), 0);
                    holds || from_start && (told[at].0 || !ways.lines()[at].iter().any(reads))
                })
                .collect()
        } else {
            holds
        };
        let mut lines = Vec::new();
        let mut used = one;
        for (at, line) in ways.lines().iter().enumerate() {
            // `if ((v = f()) != 0 && v->x)`: the uses may follow the write.
            let nested = line
                .iter()
                .filter(|place| place.nested)
                .all(|place| of(&place.event) == Some(true));
            // Something other than a table is stored where its table is.
            let over = starts && line.iter().any(|place| place.event == Event::Started);
            let held = holds[at] && nested && !over && (written || !becomes[at]);
            lines.push(held);
            for place in line {
                match &place.event {
                    Event::Write(_) | Event::Null { .. } => {}
                    Event::Sink(sink) => used &= held || takes(*sink),
                    Event::Use(_) | Event::Passed | Event::Started => used &= held,
                }
            }
        }
        Held {
            ty: ty.clone(),
            used: used || one && written,
            always: always || one && written,
            made: or_made || one && written,
            lines,
        }
    }

    /// What the call `call` does to the object of its first argument.
    fn life(&self, call: usize) -> Option<Life> {
        let call = &self.body.calls[call];
        let callee = call.callee.address();
        call.life
            .or_else(|| callee.and_then(|callee| self.facts.life(callee)))
    }

    /// The first of the lines `makers` that each run of `line` comes to
    /// without a branch before it.
    fn made_after(&self, line: usize, makers: &[usize]) -> Option<usize> {
        let order = self.body.order.as_ref()?;
        let on = std::iter::successors(Some(line), |&line| order.straight_on(line));
        on.skip(1).find(|line| makers.contains(line))
    }

    /// Whether what the memory held before line `made` may be read at `place`,
    /// or where the address goes on to from there. A constructor makes an
    /// object at the address, and `w = v + 8;` reads nothing where all that
    /// is done with `w` by then is storing through it.
    fn reads(&self, place: &Place, made: Option<usize>, depth: usize) -> bool {
        let call = match place.reads {
            Reads::Nothing => return false,
            Reads::Bytes => return true,
            Reads::Address(call) => call,
        };
        if let Some(call) = call {
            return self.life(call) != Some(Life::Begins);
        }
        let written = |var: &&Evidence| {
            let here =
                |other: &Place| other.line == place.line && matches!(other.event, Event::Write(_));
            var.places.iter().any(here)
        };
        let mut copies = self.body.vars.values().filter(written).peekable();
        if depth > 3 || copies.peek().is_none() {
            return true;
        }
        let before =
            |other: &&Place| made.is_none_or(|made| (place.line..=made).contains(&other.line));
        copies.any(|copy| {
            copy.mixed
                || copy
                    .places
                    .iter()
                    .filter(before)
                    .any(|place| match place.event {
                        // `f(&w)` may read it.
                        Event::Write(at) => {
                            matches!(copy.writes.get(at), Some(Write::Modified | Write::Step(_)))
                        }
                        Event::Null { .. } => false,
                        Event::Sink(at) => !matches!(
                            copy.sinks.get(at),
                            Some(Sink::Argument { call, index: 0 })
                                if self.life(*call) == Some(Life::Begins)
                        ),
                        Event::Passed => true,
                        Event::Use(_) | Event::Started => self.reads(place, made, depth + 1),
                    })
        })
    }

    /// The strongest type that holds on each line the variable is read on,
    /// where one has all that the line reads of it.
    fn by_line(&self, ways: &Ways, held: &[Held], everything: &[Fact]) -> BTreeMap<usize, Fact> {
        let mut found = BTreeMap::new();
        for (at, line) in ways.lines().iter().enumerate() {
            let read = line
                .iter()
                .any(|place| !matches!(place.event, Event::Null { .. }));
            let written = |place: &Place| matches!(place.event, Event::Write(_));
            if !read || line.iter().any(written) {
                continue;
            }
            let here: Vec<&Held> = held.iter().filter(|held| held.lines[at]).collect();
            let Some(best) = here
                .iter()
                .find(|best| here.iter().all(|other| self.is_a(&best.ty, &other.ty)))
            else {
                continue;
            };
            let size = self.facts.pointee_size(&best.ty);
            let has = |place: &Place| match place.event {
                Event::Use(i64::MAX) => true,
                Event::Use(high) => {
                    size.is_none_or(|size| u64::try_from(high).is_ok_and(|high| high <= size))
                }
                _ => true,
            };
            if let Some(fact) = everything
                .iter()
                .find(|fact| self.facts.same(&fact.ty, &best.ty))
                .filter(|_| line.iter().all(has))
            {
                found.insert(line[0].line, fact.clone());
            }
        }
        found
    }

    /// See [`Solved::numbers`], and the variables with a value of such a type.
    fn pointers_to_numbers(
        &mut self,
        found: &Found,
        conflicts: &BTreeMap<String, Vec<Ty>>,
    ) -> (BTreeMap<String, Fact>, std::collections::BTreeSet<String>) {
        let body = self.body;
        let open: Vec<(&String, &Evidence)> = body
            .vars
            .iter()
            .filter(|(name, var)| {
                !(var.mixed
                    || var.param.is_some()
                    || var.kind == Some(TokenKind::Param)
                    || var.writes.is_empty()
                    || self.typed.contains(*name)
                    || found.vars.contains_key(*name)
                    || found.lines.contains_key(*name)
                    || conflicts.contains_key(*name))
                    && body.holds_pointer(name)
            })
            .collect();
        self.numbers = Some(BTreeMap::new());
        // Each round types what is written from those typed before.
        for _ in 0..MAX_ROUNDS {
            let mut added = self.texts(&open, found);
            for (name, var) in &open {
                if (self.numbers.iter().any(|known| known.contains_key(*name)))
                    || added.iter().any(|(text, _)| text == *name)
                {
                    continue;
                }
                let mut one: Option<Fact> = None;
                let every = var
                    .writes
                    .iter()
                    .all(|write| match self.evaluate(write, found, 0) {
                        Evaluated::Null => true,
                        Evaluated::Typed(fact) if self.facts.to_number(&fact.ty) => match &one {
                            Some(known) => self.facts.same(&known.ty, &fact.ty),
                            None => {
                                one = Some(fact);
                                true
                            }
                        },
                        _ => false,
                    });
                if every && one.is_some() {
                    added.extend(one.map(|fact| ((*name).clone(), fact)));
                } else if let Some(fact) = self.kept_as(name, var, found) {
                    added.push(((*name).clone(), fact));
                }
            }
            if added.is_empty() {
                break;
            }
            self.numbers.get_or_insert_default().extend(added);
        }
        let mut offered = std::collections::BTreeSet::new();
        // One typed on single lines is none of `open`.
        for (name, var) in &body.vars {
            let typed = self.typed.contains(name) || found.vars.contains_key(name);
            if var.writes.len() < 2 || var.mixed || typed {
                continue;
            }
            let number = var.writes.iter().any(|write| {
                matches!(self.evaluate(write, found, 0), Evaluated::Typed(fact)
                    if self.facts.to_number(&fact.ty))
            });
            if number {
                offered.insert(name.clone());
            }
        }
        (self.numbers.take().unwrap_or_default(), offered)
    }

    /// The variables of `open` that hold text and nothing else: each value is a
    /// literal, 0, a pointer to plain `char` or another of these, and every
    /// place they are in takes a `const char *` ([`text_place`],
    /// [`Self::no_text`]). They are found together, so that none is a
    /// `const char *` that goes to one that turns out a number.
    ///
    /// A literal of the text has to be among the values. An address where debug
    /// information has a literal may be the end of the object before it.
    fn texts(&mut self, open: &[(&String, &Evidence)], found: &Found) -> Vec<(String, Fact)> {
        let known = |solver: &Self, name: &str| {
            let numbers = solver.numbers.as_ref();
            numbers.is_some_and(|numbers| numbers.contains_key(name))
        };
        let fits = |solver: &Self, name: &str, var: &Evidence| {
            var.read && !var.elsewhere && numbered(name) && !known(solver, name)
        };
        let any = |write: &Write| matches!(write, Write::Literal);
        if !(open.iter()).any(|(name, var)| fits(self, name, var) && var.writes.iter().any(any)) {
            return Vec::new();
        }
        let Some(ty) = self.facts.text() else {
            return Vec::new();
        };
        /// A variable that may be one.
        struct Text {
            /// A value of it is a literal of the text.
            literal: bool,
            chain: Vec<String>,
            /// Its values that are other variables, and those it is given to.
            of: Vec<String>,
            to: Vec<String>,
        }
        let mut texts: BTreeMap<&String, Text> = BTreeMap::new();
        for (name, var) in open {
            if !fits(self, name, var)
                || !var.given.iter().all(|&at| self.facts.text_from(at))
                || self.no_text(var, found)
            {
                continue;
            }
            let mut text = Text {
                literal: false,
                chain: Vec::new(),
                of: Vec::new(),
                to: var.copies.clone(),
            };
            let every = var.writes.iter().all(|write| match write {
                Write::Literal => {
                    text.literal = true;
                    true
                }
                Write::Global { at, address: true } if self.facts.literal(*at) => true,
                write => match (self.evaluate(write, found, 0), write) {
                    (Evaluated::Null, _) => true,
                    (Evaluated::Typed(fact), _) if self.facts.to_char(&fact.ty) => {
                        text.literal |= of_literal(&fact);
                        if text.chain.is_empty() {
                            text.chain = fact.chain;
                        }
                        true
                    }
                    (Evaluated::Unknown, Write::Copy(of)) => {
                        text.of.push(of.clone());
                        true
                    }
                    _ => false,
                },
            });
            if every {
                texts.insert(name, text);
            }
        }
        loop {
            // A copy of one with a literal is one too.
            while let Some(name) = (texts.iter())
                .find(|(_, text)| {
                    !text.literal
                        && (text.of.iter()).any(|of| texts.get(of).is_some_and(|of| of.literal))
                })
                .map(|(name, _)| *name)
            {
                texts.entry(name).and_modify(|text| text.literal = true);
            }
            let gone: Vec<&String> = (texts.iter())
                .filter(|(_, text)| {
                    let taken = |to: &String| {
                        let numbers = self.numbers.as_ref();
                        texts.contains_key(to)
                            || (numbers.and_then(|numbers| numbers.get(to))).is_some_and(of_literal)
                    };
                    !text.literal
                        || !text.of.iter().all(|of| texts.contains_key(of))
                        || !text.to.iter().all(taken)
                })
                .map(|(name, _)| *name)
                .collect();
            if gone.is_empty() {
                break;
            }
            texts.retain(|name, _| !gone.contains(name));
            // What only one of those said is to be said again.
            for (name, text) in &mut texts {
                let var = &self.body.vars[*name];
                text.literal = var.writes.iter().any(any)
                    || (var.writes.iter()).any(|write| {
                        matches!(write, Write::Copy(of)
                            if (self.numbers.as_ref().and_then(|numbers| numbers.get(of)))
                                .is_some_and(of_literal))
                    });
            }
        }
        (texts.into_iter())
            .map(|(name, text)| {
                // First: a long chain takes no more steps.
                let mut chain = vec![OF_LITERAL.to_owned()];
                chain.extend(text.chain);
                chain.truncate(MAX_CHAIN);
                let ty = ty.clone();
                (name.clone(), Fact { ty, chain })
            })
            .collect()
    }

    /// What the type `ty` found for the variable `name` rests on.
    fn rests(&mut self, name: &str, ty: &Ty, found: &Found) -> Option<Rests> {
        let body = self.body;
        let var = body.vars.get(name)?;
        let mut rests = Rests {
            alone: self.lone.contains(name),
            ..Rests::default()
        };
        for place in &var.places {
            match place.event {
                Event::Write(at) => {
                    let write = var.writes.get(at)?;
                    // A copy has the type its source has on every line, not
                    // one it has on some.
                    let line = match write {
                        Write::Copy(_) => 0,
                        _ => place.line,
                    };
                    match (self.evaluate(write, found, line), write) {
                        (Evaluated::Typed(given), _) => {
                            rests.value |=
                                self.facts.same(&given.ty, ty) || self.facts.begins(&given.ty, ty);
                        }
                        (_, Write::Result(call)) => {
                            rests.against |= (self.stated_result(*call, found, place.line))
                                .is_some_and(|stated| {
                                    !matches!(stated, Ty::Void) && !self.facts.same(&stated, ty)
                                });
                        }
                        _ => {}
                    }
                }
                Event::Sink(at) => {
                    let sink = var.sinks.get(at)?;
                    if *sink != Sink::Returned
                        && (self.taken(name, sink, found, place.line))
                            .is_some_and(|taken| self.facts.same(&taken.ty, ty))
                    {
                        rests.uses.push(place.line);
                    }
                }
                _ => {}
            }
        }
        Some(rests)
    }

    /// The type stated for what the call returns, one that travels or not.
    fn stated_result(&mut self, call: usize, found: &Found, line: usize) -> Option<Ty> {
        let body = self.body;
        match &body.calls[call].callee {
            Callee::At(callee) => Some(self.facts.callee_return(*callee)?.ty),
            Callee::Pointer(value) => {
                let (pointer, _) = self.called_pointer(value, found, line)?;
                self.facts.pointed_return(&pointer)
            }
            Callee::Slot { table, offset } => {
                if let Some((member, _)) = self.member_function(table, *offset, found, line) {
                    return self.facts.pointed_return(&member);
                }
                let object = body.object(table)?;
                let Evaluated::Typed(object) = self.evaluate(&object, found, line) else {
                    return None;
                };
                self.facts.virtual_return(&object.ty, *offset)
            }
        }
    }

    /// Whether the function called is known, and nothing says what it returns
    /// or it is a `void *`.
    fn unstated_result(&mut self, call: usize) -> bool {
        let Callee::At(callee) = self.body.calls[call].callee else {
            return false;
        };
        self.facts
            .callee_return(callee)
            .is_none_or(|fact| self.facts.untyped_pointer(&fact.ty))
    }

    /// Whether a place takes `var` as something a pointer of type `ty` is not
    /// without a conversion, or the memory is written before it is `const`.
    fn otherwise(&mut self, var: &Evidence, ty: &Ty, found: &Found) -> bool {
        self.facts.to_const(ty)
            || var.sinks.iter().any(|sink| {
                let place = self.place(sink, found);
                place.is_some_and(|place| !self.facts.stored_as(ty, &place))
            })
    }

    /// Whether a sink of `var` may need a conversion to take a `const char *`.
    /// Of what is called through a pointer all has to be known: a prototype
    /// that takes a number there says no less than one that takes a pointer.
    fn no_text(&mut self, var: &Evidence, found: &Found) -> bool {
        var.sinks.iter().chain(&var.doubted).any(|sink| {
            let place = match sink {
                Sink::Argument { call, index } => match self.body.calls[*call].callee {
                    Callee::At(callee) => return !self.facts.text_param(callee, *index),
                    _ => (self.argument(*call, *index, found, 0)).map(|fact| fact.ty),
                },
                Sink::Store { base, offset } => {
                    let holder = self.known(base, found, 0);
                    // Another member of a union may be the one shown.
                    holder
                        .filter(|holder| {
                            !(self.facts).shared(&holder.ty, *offset, self.pointer_bytes)
                        })
                        .and_then(|_| self.place(sink, found))
                }
                _ => self.place(sink, found),
            };
            !place.is_some_and(|place| self.facts.takes_text(&place))
        })
    }

    /// What `sink` is stated to be.
    fn place(&mut self, sink: &Sink, found: &Found) -> Option<Ty> {
        match sink {
            Sink::Argument { call, index } => {
                let site = &self.body.calls[*call];
                let Callee::At(callee) = site.callee else {
                    return None;
                };
                let count = (!site.open).then_some(site.args.len());
                (self.facts)
                    .callee_param(callee, *index, count, !site.doubtful)
                    .map(|fact| fact.ty)
            }
            Sink::Returned => self.facts.stated_return(),
            Sink::Global(at) => self.facts.global(*at),
            Sink::Store { base, offset } => {
                let holder = self.known(base, found, 0)?;
                (self.facts)
                    .member(&holder.ty, *offset, self.pointer_bytes)
                    .map(|(ty, _)| ty)
            }
            Sink::Begins(_) => None,
        }
    }

    /// The pointer to a number `var` is of by the members it is stored to:
    /// `p = q ? realloc(q, n) : malloc(n); h->items = p;`. Each value must be
    /// a call's result nothing states a type of, a null or one of the type,
    /// and be stored to such a member before the next one or the end; and no
    /// member may have it as anything else. `void *` says nothing, nor does
    /// one of the members of a union.
    fn kept_as(&mut self, name: &str, var: &Evidence, found: &Found) -> Option<Fact> {
        let mut one: Option<Fact> = None;
        let mut takes = Vec::new();
        for sink in &var.sinks {
            let Sink::Store { base, offset } = sink else {
                takes.push(false);
                continue;
            };
            let Some(fact) = self.taken(name, sink, found, 0) else {
                // A number, or nothing known.
                let holder = self.known(base, found, 0)?;
                match self.facts.member(&holder.ty, *offset, self.pointer_bytes) {
                    Some(_) => return None,
                    None => takes.push(false),
                }
                continue;
            };
            let shared = self
                .known(base, found, 0)
                .is_none_or(|holder| self.facts.shared(&holder.ty, *offset, self.pointer_bytes));
            if shared || !self.facts.to_number(&fact.ty) || self.facts.untyped_pointer(&fact.ty) {
                return None;
            }
            if one
                .as_ref()
                .is_some_and(|known| !self.facts.same(&known.ty, &fact.ty))
            {
                return None;
            }
            one.get_or_insert(fact);
            takes.push(true);
        }
        let one = one?;
        if self.otherwise(var, &one.ty, found) {
            return None;
        }
        for write in &var.writes {
            let of = match (self.evaluate(write, found, 0), write) {
                (Evaluated::Null, _) => true,
                (Evaluated::Typed(fact), _) => self.facts.same(&fact.ty, &one.ty),
                (Evaluated::Unknown, Write::Result(call)) => self.unstated_result(*call),
                _ => false,
            };
            if !of {
                return None;
            }
        }
        let comes = self
            .ways(name, var)?
            .comes(&|at| takes.get(at) == Some(&true), &|_| false);
        let ways = self.ways(name, var)?;
        ways.lines()
            .iter()
            .zip(&comes)
            .all(|(line, comes)| {
                line.iter().all(|place| match place.event {
                    Event::Write(at) => matches!(var.writes.get(at), Some(Write::Null)) || comes.1,
                    _ => true,
                })
            })
            .then_some(one)
    }

    /// Whether the variable `name` is only ever given a value, compared with
    /// null and taken by places stated to be of one type. A call that may ask
    /// what the object is ([`Call::decides`]) says nothing of the ways after
    /// it, but here nothing on them uses the variable as anything else.
    ///
    /// No type found for a place or a variable counts, only those the set
    /// states: else one found here could be the reason for the next. A value
    /// stated to be of another type, a base or a derived class too, is not
    /// one.
    fn alone(
        &mut self,
        name: &str,
        var: &Evidence,
        found: &Found,
        writes: &[Evaluated],
        sinks: &[Option<Fact>],
    ) -> bool {
        let Some(Some(first)) = sinks.first() else {
            return false;
        };
        let ty = first.ty.clone();
        let local = var.param.is_none() && var.kind != Some(TokenKind::Param) && numbered(name);
        let placed = var.places.iter().all(|place| match place.event {
            Event::Write(at) => at < var.writes.len(),
            Event::Sink(at) => at < var.sinks.len(),
            Event::Null { .. } => true,
            Event::Use(_) | Event::Passed | Event::Started => false,
        });
        if !local || !placed || !var.sinks.iter().all(|sink| self.states(sink)) {
            return false;
        }
        let one = |facts: &dyn Facts, fact: &Fact| facts.same(&fact.ty, &ty);
        let taken = (sinks.iter()).all(|fact| fact.as_ref().is_some_and(|it| one(self.facts, it)));
        taken
            && (writes.iter().zip(&var.writes)).all(|(value, write)| match value {
                Evaluated::Typed(fact) => one(self.facts, fact),
                Evaluated::Null => true,
                Evaluated::Unknown => self.unstated(write, found),
                Evaluated::Modified => false,
            })
            && var.places.iter().all(|place| match place.event {
                Event::Write(at) => {
                    matches!(writes[at], Evaluated::Null) || self.facts.held_as(place.line, &ty)
                }
                _ => true,
            })
    }

    /// Whether the set itself states the type of the place `sink`.
    fn states(&self, sink: &Sink) -> bool {
        match sink {
            Sink::Argument { call, .. } => match self.body.calls[*call].callee {
                Callee::At(callee) => self.facts.states_params(callee),
                Callee::Slot { .. } | Callee::Pointer(_) => false,
            },
            Sink::Returned => self.facts.stated_return().is_some(),
            Sink::Global(_) => true,
            Sink::Store { base, .. } => self.stated.contains_key(base),
            Sink::Begins(_) => false,
        }
    }

    /// Whether nothing says of what type the value `write` gives is, where it
    /// is of none that is looked for. `void *` says nothing.
    fn unstated(&mut self, write: &Write, found: &Found) -> bool {
        // Bytes loaded through a pointer to a number have no type yet.
        let open = |solver: &Self, ty: &Ty| {
            solver.facts.to_plain_number(ty) || solver.facts.untyped_pointer(ty)
        };
        let of = |solver: &Self, name: &str| match solver.known(name, found, 0) {
            Some(fact) => Some(fact.ty),
            None => solver.facts.stated(name),
        };
        match write {
            Write::Value | Write::Null => true,
            Write::Copy(name) | Write::Chosen(name) => {
                of(self, name).is_none_or(|ty| self.facts.untyped_pointer(&ty))
            }
            Write::Load { base, offset } => {
                let through = of(self, base);
                self.loads_unstated(through, &[*offset])
            }
            Write::Through { base, offsets } => {
                let through = of(self, base);
                self.loads_unstated(through, offsets)
            }
            Write::Scaled { terms, load, .. } => terms.iter().all(|(_, term, _)| {
                let ty = match term {
                    None | Some(Write::Value | Write::Null) => return true,
                    Some(Write::Copy(name)) => of(self, name),
                    Some(Write::Global { at, address: false }) => self.facts.global(*at),
                    Some(_) => return false,
                };
                ty.is_none_or(|ty| matches!(ty, Ty::Base { .. }) || *load && open(self, &ty))
            }),
            Write::Result(call) => (self.stated_result(*call, found, 0))
                .is_none_or(|ty| self.facts.untyped_pointer(&ty)),
            Write::Global { at, address: false } => (self.facts.global(*at)).map_or_else(
                || (self.facts.inside_global(*at, None)).is_none(),
                |ty| self.facts.untyped_pointer(&ty),
            ),
            Write::Frame { writers, word, .. } if writers.is_empty() => {
                (self.facts.local(*word)).is_none_or(|(ty, _)| self.facts.untyped_pointer(&ty))
            }
            _ => false,
        }
    }

    /// Whether what is loaded at `offsets`, each through the pointer loaded
    /// before, first through one of type `through`, is stated to be of no
    /// type, or is a `void *`.
    fn loads_unstated(&mut self, through: Option<Ty>, offsets: &[i64]) -> bool {
        let Some(mut ty) = through else {
            return true;
        };
        for offset in offsets {
            if self.facts.to_plain_number(&ty) || self.facts.untyped_pointer(&ty) {
                return true;
            }
            if !self.facts.travels(&ty) {
                return false;
            }
            match self.facts.member(&ty, *offset, self.pointer_bytes) {
                Some((member, _)) => ty = member,
                None => return false,
            }
        }
        self.facts.untyped_pointer(&ty)
    }

    /// One pass: each variable's type from the types `found` so far. With
    /// `strict`, a variable written by more than one value keeps a type
    /// only when every write gives it.
    fn pass(&mut self, found: &Found, strict: bool) -> Pass {
        let mut next = Pass::default();
        let body = self.body;
        for (name, var) in &body.vars {
            if var.mixed || self.typed.contains(name) || !body.holds_pointer(name) {
                continue;
            }
            // A parameter holds the value its callers pass before any
            // write.
            let seed = var.param.and_then(|index| self.seed(index));
            let start =
                (var.param.is_some() || var.kind == Some(TokenKind::Param)).then(|| match seed {
                    Some(fact) => Evaluated::Typed(fact.then("passed by every caller".into())),
                    None => Evaluated::Unknown,
                });
            // The lines of the writes and the sinks.
            let mut lines = (vec![0; var.writes.len()], vec![0; var.sinks.len()]);
            for place in &var.places {
                let line = match place.event {
                    Event::Write(at) => lines.0.get_mut(at),
                    Event::Sink(at) => lines.1.get_mut(at),
                    _ => None,
                };
                if let Some(line) = line {
                    *line = place.line;
                }
            }
            let mut writes: Vec<Evaluated> = var
                .writes
                .iter()
                .zip(&lines.0)
                .map(|(write, &line)| self.evaluate(write, found, line))
                .collect();
            if writes
                .iter()
                .any(|write| matches!(write, Evaluated::Modified))
            {
                continue;
            }
            let sinks: Vec<Option<Fact>> = var
                .sinks
                .iter()
                .zip(&lines.1)
                .map(|(sink, &line)| self.taken(name, sink, found, line))
                .collect();
            self.frame_last(var, found, start.as_ref(), &mut writes, &sinks);
            let alone = self.alone(name, var, found, &writes, &sinks);
            let mut lone = false;
            let asks = var
                .sinks
                .iter()
                .zip(&sinks)
                .map(|(sink, fact)| {
                    let (Sink::Argument { call, index }, Some(fact)) = (sink, fact) else {
                        return false;
                    };
                    // A constructor makes the object it returns the address
                    // of: that result asks nothing.
                    let makes = *index == 0 && self.life(*call) == Some(Life::Begins);
                    let asks = body.calls[*call].decides && !makes;
                    lone |= asks && alone;
                    asks && !alone
                        || start.iter().chain(&writes).any(|value| {
                            matches!(value, Evaluated::Typed(given)
                                if !self.facts.same(&fact.ty, &given.ty)
                                    && self.facts.begins(&fact.ty, &given.ty))
                        })
                })
                .collect();
            if lone {
                self.lone.insert(name.clone());
            } else {
                self.lone.remove(name);
            }
            let known = Known {
                var,
                start,
                writes,
                sinks,
                asks,
                trusting: !strict,
            };
            let writes: Vec<&Evaluated> = known.start.iter().chain(&known.writes).collect();
            let mut offered: Vec<Fact> = Vec::new();
            for write in &writes {
                if let Evaluated::Typed(fact) = write {
                    offered.push(fact.clone());
                }
            }
            let everything: Vec<Fact> = offered
                .iter()
                .chain(known.sinks.iter().flatten())
                .cloned()
                .collect();
            if !everything.is_empty() {
                next.offered.insert(name.clone());
            }
            let ways = self.ways(name, var);
            let mut held: Vec<Held> = Vec::new();
            for fact in &everything {
                if !held.iter().any(|held| self.facts.same(&held.ty, &fact.ty)) {
                    held.push(self.held(&known, ways.as_deref(), &fact.ty));
                }
            }
            let mut by_line = ways
                .as_deref()
                .map(|ways| self.by_line(ways, &held, &everything))
                .unwrap_or_default();
            // The one all its values are of. A variable the text reads
            // before the start or past the end of what the type points to
            // holds something else (a larger structure that begins with it,
            // say).
            let whole = |facts: &dyn Facts, ty: &Ty| {
                var.reach.is_none_or(|(low, high)| {
                    low >= 0
                        && facts
                            .pointee_size(ty)
                            .is_none_or(|size| u64::try_from(high).is_ok_and(|high| high <= size))
                })
            };
            let certain = |of: &dyn Fn(&Held) -> bool| {
                let certain: Vec<&Held> = held.iter().filter(|held| of(held)).collect();
                let best = certain
                    .iter()
                    .find(|best| certain.iter().all(|other| self.is_a(&best.ty, &other.ty)))
                    .filter(|best| whole(self.facts, &best.ty))?;
                let mut facts = everything.iter();
                facts
                    .find(|fact| self.facts.same(&fact.ty, &best.ty))
                    .cloned()
            };
            if let Some(fact) = certain(&|held| held.always) {
                next.always.insert(name.clone(), fact);
            }
            if let Some(fact) = certain(&|held| held.made) {
                next.made.insert(name.clone(), fact);
            }
            // The types that hold wherever the variable is used.
            let holding = |facts: &dyn Facts, ty: &Ty| {
                held.iter()
                    .any(|held| held.used && facts.same(&held.ty, ty))
            };
            // The most derived class whose table the text stores at it: its
            // constructor stores those of its bases first.
            if let Some(object) = self.object(var)
                && holding(self.facts, &object.ty)
            {
                offered.push(object);
            }
            let written = offered.len();
            offered.extend(known.sinks.iter().flatten().cloned());
            let mut types: Vec<&Fact> = Vec::new();
            for fact in &offered {
                if holding(self.facts, &fact.ty)
                    && !types
                        .iter()
                        .any(|known| self.facts.same(&known.ty, &fact.ty))
                {
                    types.push(fact);
                }
            }
            let mut cast = false;
            // What is written to it holds the type at its start, and that
            // type holds what it is given to: a class where its base is
            // asked for.
            if types.len() > 1
                && let Some(given) = offered[..written].iter().find(|given| {
                    if !holding(self.facts, &given.ty) {
                        return false;
                    }
                    let holds = |outer: &Fact, inner: &Fact| {
                        self.facts.same(&outer.ty, &inner.ty)
                            || self.facts.begins(&outer.ty, &inner.ty)
                    };
                    offered[..written].iter().all(|other| holds(other, given))
                        && offered[written..].iter().all(|other| holds(given, other))
                })
            {
                types = vec![given];
            } else if types.len() > 1
                && let Some(derived) =
                    self.derived(name, var, &offered[..written], &offered[written..])
                && holding(self.facts, &derived.ty)
            {
                types = vec![derived];
                cast = true;
            } else if types.len() > 1
                && let Some(one) = self.on_one_line(name, var, &types, &offered[..written])
            {
                types = vec![one];
                cast = true;
            } else if types.len() > 1 {
                // The one all are.
                let base = types
                    .iter()
                    .copied()
                    .find(|base| types.iter().all(|other| self.is_a(&other.ty, &base.ty)));
                types = base.map_or(types, |base| vec![base]);
            }
            match types.as_slice() {
                [] => {
                    if held.len() > 1 {
                        next.conflicts
                            .insert(name.clone(), held.into_iter().map(|held| held.ty).collect());
                    }
                }
                [one] => {
                    let values = writes
                        .iter()
                        .filter(|write| !matches!(write, Evaluated::Null))
                        .count();
                    let every = writes.iter().all(|write| match write {
                        Evaluated::Typed(fact) => {
                            self.facts.same(&fact.ty, &one.ty)
                                || self.facts.begins(&fact.ty, &one.ty)
                                || cast && self.facts.begins(&one.ty, &fact.ty)
                        }
                        Evaluated::Null => true,
                        _ => false,
                    });
                    // What it is too small for is read where a stronger
                    // type is shown.
                    let fits = whole(self.facts, &one.ty)
                        || var.reach.is_some_and(|(low, _)| low >= 0)
                            && ways.is_some()
                            && var.places.iter().all(|place| {
                                let Event::Use(high) = place.event else {
                                    return true;
                                };
                                let size = |ty: &Ty| self.facts.pointee_size(ty).unwrap_or(0);
                                let has = |ty: &Ty| {
                                    u64::try_from(high).is_ok_and(|high| high <= size(ty))
                                };
                                high == i64::MAX
                                    || has(&one.ty)
                                    || by_line.get(&place.line).is_some_and(|fact| has(&fact.ty))
                            });
                    // Every value is memory a call returns, and goes on to a
                    // place that takes it as one, none as a class derived
                    // from it: `p = q ? realloc(q, n) : malloc(n);
                    // h->items = p;`.
                    let memory =
                        writes
                            .iter()
                            .zip(&var.writes)
                            .all(|(write, given)| match (write, given) {
                                (Evaluated::Null, _) => true,
                                (Evaluated::Typed(fact), _) => self.facts.same(&fact.ty, &one.ty),
                                (_, Write::Result(call)) => self.unstated_result(*call),
                                _ => false,
                            });
                    let taken = memory
                        && held.iter().any(|held| {
                            (held.always || held.made) && self.facts.same(&held.ty, &one.ty)
                        })
                        && (known.sinks.iter().flatten())
                            .all(|fact| self.facts.same(&fact.ty, &one.ty))
                        && !self.otherwise(var, &one.ty, found);
                    if fits && (!strict || values <= 1 || every || taken) {
                        next.found.vars.insert(name.clone(), (*one).clone());
                    }
                }
                more => {
                    next.conflicts.insert(
                        name.clone(),
                        more.iter().map(|fact| fact.ty.clone()).collect(),
                    );
                }
            }
            if let Some(whole) = next.found.vars.get(name) {
                by_line.retain(|_, fact| self.facts.begins(&fact.ty, &whole.ty));
            }
            if !by_line.is_empty() {
                next.found.lines.insert(name.clone(), by_line);
            }
        }
        next
    }
}

/// The types of the variables of `body` (see the module documentation).
pub(crate) fn solve(body: &Body, facts: &mut dyn Facts, pointer_bytes: u64) -> Solved {
    // What a parameter is given may be read through another one.
    let mut replaced = Replaced::new();
    let mut last = false;
    for round in 0.. {
        let (mut solved, mut next) = solve_with(body, facts, pointer_bytes, &replaced);
        let same = next.len() == replaced.len()
            && next.iter().zip(&replaced).all(|((a, x), (b, y))| {
                a == b
                    && x.len() == y.len()
                    && x.iter().zip(y).all(|((a, x), (b, y))| {
                        a == b
                            && match (x, y) {
                                (Some(x), Some(y)) => facts.same(&x.ty, &y.ty),
                                (x, y) => x.is_none() && y.is_none(),
                            }
                    })
            });
        if same || last {
            solved.replaced = replaced;
            return solved;
        }
        if round >= MAX_ROUNDS {
            // No type that every round finds.
            for (name, lines) in replaced {
                let next = next.entry(name).or_default();
                next.extend(lines.into_keys().map(|line| (line, None)));
            }
            for fact in next.values_mut().flat_map(BTreeMap::values_mut) {
                *fact = None;
            }
            last = true;
        }
        replaced = next;
    }
    unreachable!("the rounds end")
}

/// [`solve`] where the parameters hold what `replaced` says, and what they
/// are found to hold by those types.
fn solve_with(
    body: &Body,
    facts: &mut dyn Facts,
    pointer_bytes: u64,
    replaced: &Replaced,
) -> (Solved, Replaced) {
    let mut stated = HashMap::new();
    let mut typed = std::collections::BTreeSet::new();
    for name in body.vars.keys() {
        let Some(ty) = facts.stated(name) else {
            continue;
        };
        typed.insert(name.clone());
        if facts.travels(&ty) {
            stated.insert(
                name.clone(),
                Fact {
                    ty,
                    chain: vec![format!("{name} as the set types it")],
                },
            );
        }
    }
    let own_return = match facts.stated_return() {
        Some(ty) => facts.travels(&ty).then(|| Fact {
            ty,
            chain: vec!["the result type the set states".into()],
        }),
        None => facts.caller_return().filter(|fact| facts.travels(&fact.ty)),
    };
    let mut solver = Solver {
        body,
        facts,
        pointer_bytes,
        stated,
        replaced,
        typed,
        own_return,
        seeds: HashMap::new(),
        callee_params: HashMap::new(),
        callee_returns: HashMap::new(),
        ways: HashMap::new(),
        below: body.below(),
        lone: std::collections::BTreeSet::new(),
        numbers: None,
        steps: super::frame_writers::MAX_STEPS,
    };
    // Grow from nothing, trusting writes not yet typed; then drop every
    // type a write of its variable does not give, until none is dropped.
    let mut found = Found::default();
    let same = |facts: &dyn Facts, one: &BTreeMap<String, Fact>, two: &BTreeMap<String, Fact>| {
        one.len() == two.len()
            && one
                .iter()
                .zip(two)
                .all(|((a, x), (b, y))| a == b && facts.same(&x.ty, &y.ty))
    };
    let same_lines = |facts: &dyn Facts, one: &Found, two: &Found| {
        one.lines.len() == two.lines.len()
            && one.lines.iter().zip(&two.lines).all(|((a, x), (b, y))| {
                a == b
                    && x.len() == y.len()
                    && x.iter()
                        .zip(y)
                        .all(|((a, x), (b, y))| a == b && facts.same(&x.ty, &y.ty))
            })
    };
    for _ in 0..MAX_ROUNDS {
        let next = solver.pass(&found, false).found;
        let done =
            same(solver.facts, &next.vars, &found.vars) && same_lines(solver.facts, &next, &found);
        found = next;
        if done {
            break;
        }
    }
    let mut conflicts;
    let mut offered;
    let mut always;
    let mut made;
    loop {
        let mut next = solver.pass(&found, true);
        conflicts = next.conflicts;
        offered = next.offered;
        always = next.always;
        made = next.made;
        next.found.vars.retain(|name, fact| {
            found
                .vars
                .get(name)
                .is_some_and(|known| solver.facts.same(&known.ty, &fact.ty))
        });
        // What a line was found to have, or a base of it.
        for (name, lines) in &mut next.found.lines {
            let before = found.lines.get(name);
            let whole = found.vars.get(name);
            lines.retain(|line, fact| {
                before
                    .and_then(|before| before.get(line))
                    .or(whole)
                    .is_some_and(|known| solver.is_a(&known.ty, &fact.ty))
            });
        }
        next.found.lines.retain(|_, lines| !lines.is_empty());
        let done = same(solver.facts, &next.found.vars, &found.vars)
            && same_lines(solver.facts, &next.found, &found);
        found = next.found;
        if done {
            break;
        }
    }
    // The result: every `return` gives a typed variable or a null.
    let mut returned: Option<Fact> = None;
    let mut every = !body.returns.is_empty();
    for (value, &line) in body.returns.iter().zip(&body.return_lines) {
        match value {
            Returned::Null => {}
            Returned::Var(name) => match solver.known(name, &found, line) {
                Some(fact) => match &returned {
                    Some(known) if !solver.facts.same(&known.ty, &fact.ty) => every = false,
                    Some(known) => returned = Some(known.clone().resting(fact.below())),
                    None => returned = Some(fact.then(format!("returns {name}"))),
                },
                None => every = false,
            },
            Returned::Other => every = false,
        }
    }
    let (mut numbers, others) = solver.pointers_to_numbers(&found, &conflicts);
    let one = [&mut found.vars, &mut numbers, &mut always, &mut made];
    let facts = one.into_iter().flat_map(|facts| facts.iter_mut());
    let lines = (found.lines.iter_mut())
        .flat_map(|(name, lines)| lines.values_mut().map(move |fact| (name, fact)));
    for (name, fact) in facts.chain(lines) {
        if solver.below.contains(name) {
            *fact = fact.clone().resting(true);
        }
    }
    offered.extend(others);
    let rests = (found.vars.iter())
        .filter_map(|(name, fact)| Some((name.clone(), solver.rests(name, &fact.ty, &found)?)))
        // Those are found by what is written to them.
        .chain(numbers.keys().map(|name| {
            let rests = Rests {
                value: true,
                ..Rests::default()
            };
            (name.clone(), rests)
        }))
        .collect();
    let next = solver.replaced(&found);
    let solved = Solved {
        rests,
        facts: found.vars,
        lines: found.lines,
        numbers,
        offered,
        conflicts,
        returned: returned.filter(|_| every),
        always,
        made,
        kept: body.kept(),
        replaced: Replaced::new(),
    };
    (solved, next)
}

/// A function's stored text, for [`Propagator`].
pub(crate) struct Text {
    pub artifact: String,
    pub body: Arc<Body>,
}

/// What [`Propagator`] reads of the image and the store.
/// The locals a value may be, by their stored types.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LocalsHeld {
    /// No debug information read here places locals in registers.
    NoRecord,
    /// It does, and which of them the value is is not known.
    Unknown,
    /// The value is one of these types, null for one that is not known.
    Types(Vec<serde_json::Value>),
}

pub(crate) trait World {
    /// The evidence of the function at `entry`.
    fn text(&self, entry: u64) -> Option<Text>;
    /// The direct calls (and jumps) to `entry` as `(site, caller entry)`,
    /// when they are the only way the image enters it.
    fn callers(&self, entry: u64) -> Option<Vec<(u64, u64)>>;
    /// The image's own definition a call to `address` reaches through the
    /// dynamic linker (an ELF PLT stub or GOT slot bound to a global
    /// symbol the image defines).
    fn bound(&self, _address: u64) -> Option<u64> {
        None
    }
    /// The type of the set that is the class whose objects begin with the
    /// address of the table at `address`, by the image's type information.
    fn table_class(&self, _address: u64) -> Option<String> {
        None
    }
    /// The type of the set that is the class the runtime's `dynamic_cast`
    /// converts to, called with the addresses of `globals`.
    fn converted_class(&self, _globals: &[Option<u64>]) -> Option<String> {
        None
    }
    /// At most `max` bytes from `address` on, where a string is, and the byte
    /// before it, in memory of the image that nothing writes.
    fn string_at(&self, _address: u64, _max: usize) -> Option<(Vec<u8>, Option<u8>)> {
        None
    }
    /// Whether the text is shown in the readable view, which marks its
    /// guesses (`crate::decompile::guesses`).
    fn readable(&self) -> bool {
        false
    }
    /// The stored types of the variables of the text shown that are locals the
    /// debug information describes, by name.
    fn locals(&self) -> Option<&std::collections::BTreeMap<String, serde_json::Value>> {
        None
    }
    /// What the debug information has of the value line `line` of the text of
    /// the function at `entry` gives a variable.
    fn held(&self, _entry: u64, _line: usize) -> LocalsHeld {
        LocalsHeld::NoRecord
    }
    /// Keeps what the types say of the stack of the function at `entry` for
    /// the readable view of it (`crate::decompile::stack_types`,
    /// `crate::decompile::stack_arguments`).
    fn keep_stack_types(&self, _entry: u64, _types: crate::onecall::StackTypes) {}
    /// The parameters the code of the function at `entry` reads under the
    /// ABI named `abi`, whether or not [`World::text`] gives its text. Of a
    /// long function only the first part is read, unless `all` asks for it.
    /// `extra`: the positions of the arguments a call passes that its
    /// prototype does not list, the ones [`ParametersRead::whole`] is about.
    fn parameters_read(
        &self,
        _entry: u64,
        _abi: &str,
        _extra: std::ops::Range<usize>,
        _all: bool,
    ) -> Option<ParametersRead> {
        None
    }
    /// Whether the code of the function at `entry` is seen to take no
    /// argument from position `first` on
    /// (`callee_reads::takes_past`; Microsoft x64). `stated`: how many
    /// arguments a function's prototype says it takes, where one is known.
    fn takes_none_past(
        &self,
        _entry: u64,
        _abi: &str,
        _first: usize,
        _stated: &dyn Fn(u64) -> Option<usize>,
    ) -> bool {
        false
    }
    /// The registers a compiler counts as lost over a call of the function
    /// at `entry` under the ABI named `abi`, as `decompile::argument_losses`
    /// has them: none when that is not shown.
    fn lost_over_call(&self, _entry: u64, _abi: &str) -> u32 {
        0
    }
    /// Whether every call of `callee` the function at `entry` makes at the
    /// addresses `sites` (every call of it, where none is given) finds in the
    /// argument registers `positions` only
    /// what the function did not put there for it, and in the XMM registers
    /// of those `floats` has the bits of
    /// (`crate::decompile::call_leftovers`; Microsoft x64).
    fn left_over(
        &self,
        _entry: u64,
        _sites: &[u64],
        _callee: Called,
        _positions: std::ops::Range<usize>,
        _floats: u8,
    ) -> bool {
        false
    }
    /// Whether every call of `callee` the function at `entry` makes at the
    /// addresses `sites` (every call of it, where none is given) finds in
    /// `registers` what that function was called with.
    fn handed_on(&self, _entry: u64, _sites: &[u64], _callee: Called, _registers: &[&str]) -> bool {
        false
    }
    /// The indirect calls on each of the `count` lines of decompilation
    /// `artifact` of the function at `entry`, for lines stored without them
    /// (those of a sweep). None where that is not known.
    fn printed_calls(
        &self,
        _entry: u64,
        _artifact: &str,
        _count: usize,
    ) -> Option<HashMap<usize, Vec<u64>>> {
        None
    }

    /// What the function at `entry` does with the result of its calls of
    /// `callee` at `sites` (`crate::decompile::call_agreement`), under the
    /// ABI named `abi`. None where that is not known.
    fn result_use(
        &self,
        _entry: u64,
        _sites: &[u64],
        _callee: Called,
        _abi: &str,
    ) -> Option<ResultUse> {
        None
    }
    /// Whether those calls find their arguments in the registers `taken` of
    /// a prototype's parameters.
    fn arguments_placed(
        &self,
        _entry: u64,
        _sites: &[u64],
        _callee: Called,
        _taken: &[(usize, &str, Option<u8>)],
        _abi: &str,
        _received: &dyn Fn(&str) -> Option<u8>,
    ) -> Placed {
        Placed::Unknown
    }
}

/// How many parameters a function's own code reads, up to the last one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParametersRead {
    pub count: usize,
    /// Which of the integer argument registers its code is seen to read, a
    /// bit per position; under Microsoft x64 also a position whose XMM
    /// register it reads.
    pub registers: u32,
    /// Its code, and that of the functions it hands its registers on to,
    /// was read whole, and none of the extra arguments asked about can reach
    /// code that was not (`callee_reads::unread_may_take`): it takes no
    /// more.
    pub whole: bool,
}

/// What a solved function was solved with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Mode {
    /// Its own body and what its callees state or show.
    Body,
    /// That and what its callers pass and keep.
    Full,
}

/// The types one function's set gives, by the names its text uses.
pub(crate) trait Stated {
    /// The types of variables (parameters by register) the set states
    /// for the function at `entry` whose text is decompilation `artifact`.
    fn variables(&self, entry: u64, artifact: &str) -> HashMap<String, Ty>;
    /// The signature the set states for the function at `entry`.
    fn signature(&self, entry: u64) -> Option<super::model::Signature>;
    /// The type of parameter `index` of `signature`, when a call printed
    /// with `count` arguments passes it in that argument.
    fn param(&self, signature: &super::model::Signature, index: usize, count: usize) -> Option<Ty>;
    fn member(&mut self, pointer: &Ty, offset: i64, bytes: u64) -> Option<(Ty, String)>;
    /// See [`Facts::element`].
    fn element(
        &mut self,
        _pointer: &Ty,
        _offset: i64,
        _scales: &[(i64, Bounds)],
        _bytes: Option<u64>,
    ) -> Option<Ty> {
        None
    }
    /// See [`Facts::states_result`].
    fn states_result(&self, _callee: u64) -> bool {
        false
    }
    fn travels(&self, ty: &Ty) -> bool;
    /// Whether more than one member has bytes of the `bytes` at `offset` of
    /// what `pointer` points to.
    fn shared(&self, _pointer: &Ty, _offset: i64, _bytes: u64) -> bool {
        false
    }
    /// Whether the type is `void *`.
    fn untyped_pointer(&self, _ty: &Ty) -> bool {
        false
    }
    /// Whether a pointer of type `from` is stored to a place of type `to`
    /// as it is, and what is written through it may be: `to` is `void *` or
    /// no pointer, or points to the same or the base it begins with.
    fn stored_as(&self, _from: &Ty, _to: &Ty) -> bool {
        true
    }
    /// Whether what `pointer` points to is `const`.
    fn to_const(&self, _pointer: &Ty) -> bool {
        false
    }
    /// Whether `ty` is a pointer to a number, a pointer or `void`.
    fn to_number(&self, _ty: &Ty) -> bool {
        false
    }
    /// See [`Facts::to_plain_number`].
    fn to_plain_number(&self, _ty: &Ty) -> bool {
        false
    }
    /// See [`Facts::to_char`].
    fn to_char(&self, _ty: &Ty) -> bool {
        false
    }
    /// See [`Facts::text`].
    fn text(&self) -> Option<Ty> {
        None
    }
    /// See [`Facts::takes_text`].
    fn takes_text(&self, _ty: &Ty) -> bool {
        false
    }
    /// See [`Facts::text_param`].
    fn text_param(&self, _signature: &super::model::Signature, _index: usize) -> bool {
        true
    }
    /// See [`Facts::text_from`], of the function at `entry`.
    fn text_from(&self, _entry: u64, _at: u64) -> bool {
        true
    }
    /// See [`Facts::held_as`], of the function at `entry`.
    fn held_as(&self, _entry: u64, _line: usize, _ty: &Ty) -> bool {
        true
    }
    /// See [`Facts::literal`].
    fn literal(&self, _address: u64) -> bool {
        false
    }
    fn same(&self, a: &Ty, b: &Ty) -> bool;
    /// See [`Facts::begins`].
    fn begins(&self, _outer: &Ty, _inner: &Ty) -> bool {
        false
    }
    fn pointee_size(&self, pointer: &Ty) -> Option<u64>;
    /// The type the set states for the global at `address`.
    fn global(&self, _address: u64) -> Option<Ty> {
        None
    }
    /// See [`Facts::inside_global`].
    fn inside_global(&self, _address: u64, _bytes: Option<u64>) -> Option<Ty> {
        None
    }
    /// A pointer to the structure `name` of the set.
    fn structure(&self, _name: &str) -> Option<Ty> {
        None
    }
    /// What a call of a function of `signature` returns in the integer result
    /// register: the address of the result where it comes back in memory.
    fn result(&self, signature: &super::model::Signature) -> Option<Ty> {
        signature.ret.clone()
    }
    /// See [`Facts::life`].
    fn life(&self, _address: u64) -> Option<Life> {
        None
    }
    /// See [`Facts::virtual_ends`].
    fn virtual_ends(&self, _pointer: &Ty, _offset: i64) -> bool {
        false
    }
    /// Whether a constructor returns the address of the object it was given,
    /// as the Microsoft x64 convention has it, whatever its prototype says.
    fn returns_this(&self) -> bool {
        false
    }
    /// Whether the function at `address` is the runtime's `dynamic_cast`.
    fn converts(&self, _address: u64) -> bool {
        false
    }
    /// See [`Facts::has_virtual`].
    fn has_virtual(&self, _pointer: &Ty, _offset: i64) -> bool {
        false
    }
    /// The prototype of the virtual function whose entry is at `offset` of
    /// the table an object of `pointer` begins with.
    fn virtual_function(&self, _pointer: &Ty, _offset: i64) -> Option<super::model::Signature> {
        None
    }
    /// The prototype of the function the member `name` of type `ty` points
    /// to.
    fn pointed_function(&self, _ty: &Ty, _name: &str) -> Option<super::model::Signature> {
        None
    }
    /// See [`Facts::several`].
    fn several(&self, _pointer: &Ty, _offset: i64) -> bool {
        false
    }
    /// See [`Facts::several_global`].
    fn several_global(&self, _address: u64) -> bool {
        false
    }
    /// See [`Facts::local`]; of the function at `entry`.
    fn local(&mut self, _entry: u64, _word: i64) -> Option<(Ty, String)> {
        None
    }
    /// See [`Facts::local_given`].
    fn local_given(&mut self, _entry: u64, _word: i64, _at: i64, _taken: Option<&Ty>) -> Says {
        Says::Other
    }
    /// See [`Facts::stated_argument`].
    fn stated_argument(&self, _callee: u64, _index: usize) -> Option<Ty> {
        None
    }
    /// The same of a call of the virtual function at `offset` in the table of
    /// what `pointer` points to.
    fn virtual_argument(&self, _pointer: &Ty, _offset: i64, _index: usize) -> Option<Ty> {
        None
    }
    /// Where the variable with the word of [`Facts::local`] begins, if that is
    /// with the address of its class's table.
    fn local_table(&self, _word: i64) -> Option<i64> {
        None
    }
    /// See [`Facts::to_function`].
    fn to_function(&self, _ty: &Ty) -> bool {
        false
    }
}

/// The functions a solve read, those of the solves inside it with them.
#[derive(Debug, Clone, Default)]
struct Texts {
    texts: std::collections::BTreeSet<u64>,
    /// One was refused at [`MAX_BODIES`].
    cut: bool,
}

/// Functions a [`Propagator`] solved, for another one that differs from it
/// in the text of the first function alone.
#[derive(Default)]
pub(crate) struct Solutions {
    texts: HashMap<u64, Option<Arc<Text>>>,
    solved: HashMap<(u64, Mode, usize), (Arc<Solved>, Texts)>,
}

/// Solves functions together (see the module documentation).
pub(crate) struct Propagator<'w> {
    pub world: &'w dyn World,
    pub stated: &'w mut dyn Stated,
    pub pointer_bytes: u64,
    texts: HashMap<u64, Option<Arc<Text>>>,
    solved: HashMap<(u64, Mode, usize), (Arc<Solved>, Texts)>,
    /// What an earlier one of the same first function solved.
    known: Solutions,
    /// What each solve that is under way has read, the innermost last.
    reads: Vec<Texts>,
    /// Functions read besides the first.
    pub read: usize,
    /// Reads refused at [`MAX_BODIES`].
    pub cut: usize,
}

impl<'w> Propagator<'w> {
    pub(crate) fn new(
        world: &'w dyn World,
        stated: &'w mut dyn Stated,
        pointer_bytes: u64,
    ) -> Self {
        Propagator {
            world,
            stated,
            pointer_bytes,
            texts: HashMap::new(),
            solved: HashMap::new(),
            known: Solutions::default(),
            reads: Vec::new(),
            read: 0,
            cut: 0,
        }
    }

    /// This one with what an earlier one `known` for the same first function
    /// under the same types, whose text may have been another.
    pub(crate) fn knowing(self, known: Solutions) -> Self {
        Propagator { known, ..self }
    }

    /// What was solved without reading the function at `first`.
    pub(crate) fn solutions(self, first: u64) -> Solutions {
        let mut all = self.known;
        let texts = self.texts.into_iter().filter(|(entry, _)| *entry != first);
        all.texts.extend(texts);
        let solved = (self.solved.into_iter())
            .filter(|(_, (_, read))| !read.cut && !read.texts.contains(&first));
        all.solved.extend(solved);
        all
    }

    /// The functions read besides the one at `first`, with the artifact read
    /// (none: not stored).
    pub(crate) fn texts_read(&self, first: u64) -> Vec<(u64, Option<String>)> {
        (self.texts.iter())
            .filter(|(entry, _)| **entry != first)
            .map(|(entry, text)| (*entry, text.as_ref().map(|text| text.artifact.clone())))
            .collect()
    }

    /// What `key` was solved as before, where that is what it is solved as
    /// now: from the texts it read, all of which there is room to read.
    fn known(&mut self, key: (u64, Mode, usize)) -> Option<Arc<Solved>> {
        if let Some((solved, read)) = self.solved.get(&key) {
            if let Some(outer) = self.reads.last_mut() {
                outer.texts.extend(&read.texts);
                outer.cut |= read.cut;
            }
            return Some(solved.clone());
        }
        let (solved, read) = self.known.solved.get(&key)?.clone();
        let new = (read.texts.iter()).filter(|entry| !self.texts.contains_key(entry));
        if self.texts.is_empty() || self.read + new.count() > MAX_BODIES {
            return None;
        }
        for &entry in &read.texts {
            self.text(entry);
        }
        self.solved.insert(key, (solved.clone(), read));
        Some(solved)
    }

    fn text(&mut self, entry: u64) -> Option<Arc<Text>> {
        if let Some(read) = self.reads.last_mut() {
            read.texts.insert(entry);
        }
        if let Some(known) = self.texts.get(&entry) {
            return known.clone();
        }
        if !self.texts.is_empty() && self.read >= MAX_BODIES {
            self.cut += 1;
            if let Some(read) = self.reads.last_mut() {
                read.cut = true;
            }
            return None;
        }
        if !self.texts.is_empty() {
            self.read += 1;
        }
        let found = match self.known.texts.get(&entry) {
            Some(known) => known.clone(),
            None => self.world.text(entry).map(Arc::new),
        };
        self.texts.insert(entry, found.clone());
        found
    }

    /// The function at `entry` solved in `mode`, reading at most `depth`
    /// calls further.
    pub(crate) fn solve(&mut self, entry: u64, mode: Mode, depth: usize) -> Option<Arc<Solved>> {
        let key = (entry, mode, depth);
        if let Some(known) = self.known(key) {
            return Some(known);
        }
        let text = self.text(entry)?;
        let stated = self.stated.variables(entry, &text.artifact);
        let signature = self.stated.signature(entry);
        let pointer_bytes = self.pointer_bytes;
        let mut read = Texts::default();
        read.texts.insert(entry);
        self.reads.push(read);
        let mut facts = Function {
            propagator: self,
            entry,
            mode,
            depth,
            stated,
            signature,
        };
        let solved = Arc::new(solve(&text.body, &mut facts, pointer_bytes));
        let read = self.reads.pop().unwrap_or_default();
        if let Some(outer) = self.reads.last_mut() {
            outer.texts.extend(&read.texts);
            outer.cut |= read.cut;
        }
        self.solved.insert(key, (solved.clone(), read));
        Some(solved)
    }

    /// The type of parameter `index` of the function at `entry` from what
    /// every direct caller passes in it, solving callers at `depth`.
    fn by_callers(&mut self, entry: u64, depth: usize, index: Option<usize>) -> Option<Fact> {
        let callers = self.world.callers(entry)?;
        if callers.is_empty() || callers.len() > MAX_CALLERS {
            return None;
        }
        let count = self.text(entry)?.body.params.len();
        let mut found: Option<Fact> = None;
        // Every call to look at, with its site where that is known.
        let mut calls: Vec<(u64, Option<u64>, Arc<Text>, Call)> = Vec::new();
        let mut counted = std::collections::BTreeSet::new();
        for &(site, caller) in &callers {
            let text = self.text(caller)?;
            let to_entry = text
                .body
                .calls
                .iter()
                .filter(|call| call.callee == Callee::At(entry));
            if text.body.calls.iter().any(|call| !call.sites.is_empty()) {
                let mut printed = to_entry.filter(|call| call.sites.contains(&site));
                let call = printed.next()?.clone();
                // A call printed twice (a duplicated block) must say the same.
                if printed.any(|other| *other != call) {
                    return None;
                }
                calls.push((caller, Some(site), text, call));
                continue;
            }
            // A sweep's texts say of no call which instruction it is. All
            // of the calls such a text prints are looked at, once, where
            // they show every site of the caller. Code printed twice shows
            // a site twice, so as many calls as sites are no proof of that
            // unless the text leaves no call out.
            if !counted.insert(caller) {
                continue;
            }
            let sites = callers.iter().filter(|&&(_, by)| by == caller).count();
            let printed: Vec<Call> = to_entry.cloned().collect();
            if printed.is_empty() || sites > 1 && (!text.body.complete || printed.len() < sites) {
                return None;
            }
            let site = (sites == 1).then_some(site);
            for call in printed {
                calls.push((caller, site, text.clone(), call));
            }
        }
        for (caller, site, text, call) in calls {
            let var = match index {
                Some(index) => {
                    if call.doubtful || call.open || call.args.len() != count {
                        return None;
                    }
                    call.args.get(index)?.clone()?
                }
                None => match &call.kept {
                    Kept::Discarded => continue,
                    Kept::Assigned(var) => var.clone(),
                    Kept::Used => return None,
                },
            };
            let solved = self.solve(caller, Mode::Full, depth)?;
            // What it is when the call is made, and of a result what each
            // run of the caller takes it as.
            let shown = match index {
                Some(_) => solved
                    .lines
                    .get(&var)
                    .and_then(|lines| lines.get(&call.line))
                    .or_else(|| solved.facts.get(&var)),
                None => solved.always.get(&var),
            };
            let fact = match shown {
                Some(fact) => fact.clone(),
                None => {
                    let ty = self.stated.variables(caller, &text.artifact).remove(&var)?;
                    Fact {
                        ty,
                        chain: vec![format!("{var} of 0x{caller:x} as the set types it")],
                    }
                }
            };
            if !self.stated.travels(&fact.ty) {
                return None;
            }
            match &found {
                Some(known) if !self.stated.same(&known.ty, &fact.ty) => return None,
                Some(known) => found = Some(known.clone().resting(fact.below())),
                None => {
                    let at = site.map_or_else(String::new, |site| format!(" at 0x{site:x}"));
                    found = Some(match index {
                        Some(_) => fact.then(format!("{var} of 0x{caller:x}{at}")),
                        None => fact.then(format!("kept in {var} of 0x{caller:x}{at}")),
                    })
                }
            }
        }
        found
    }
}

/// [`Facts`] of one function inside a [`Propagator`].
struct Function<'p, 'w> {
    propagator: &'p mut Propagator<'w>,
    entry: u64,
    mode: Mode,
    depth: usize,
    stated: HashMap<String, Ty>,
    signature: Option<super::model::Signature>,
}

impl Facts for Function<'_, '_> {
    fn stated(&self, var: &str) -> Option<Ty> {
        self.stated.get(var).cloned()
    }

    fn stated_return(&self) -> Option<Ty> {
        self.signature.as_ref().map(super::model::Signature::ret)
    }

    fn caller_param(&mut self, index: usize) -> Option<Fact> {
        if self.mode != Mode::Full || self.depth == 0 {
            return None;
        }
        self.propagator
            .by_callers(self.entry, self.depth - 1, Some(index))
    }

    fn caller_return(&mut self) -> Option<Fact> {
        if self.mode != Mode::Full || self.depth == 0 {
            return None;
        }
        self.propagator.by_callers(self.entry, self.depth - 1, None)
    }

    fn callee_param(
        &mut self,
        callee: u64,
        index: usize,
        count: Option<usize>,
        sure: bool,
    ) -> Option<Fact> {
        if let Some(signature) = self.propagator.stated.signature(callee) {
            let count = count.unwrap_or(signature.params.len());
            let ty = self.propagator.stated.param(&signature, index, count)?;
            return Some(Fact {
                ty,
                chain: vec![format!(
                    "parameter {} of 0x{callee:x} as the set types it",
                    index + 1
                )],
            });
        }
        if self.depth == 0 || callee == self.entry {
            return None;
        }
        let text = self.propagator.text(callee)?;
        if !sure || count != Some(text.body.params.len()) {
            return None;
        }
        let param = text.body.params.get(index)?.clone();
        let solved = self.propagator.solve(callee, Mode::Body, self.depth - 1)?;
        // What the code takes it as on some ways only says nothing of what
        // every caller passes, nor does an object made there: only of a
        // constructor the caller knows that it makes one.
        let makes = index == 0 && self.propagator.stated.life(callee) == Some(Life::Begins);
        let facts = if makes { &solved.made } else { &solved.always };
        facts
            .get(&param)
            .map(|fact| fact.then(format!("parameter {} of 0x{callee:x}", index + 1)))
    }

    fn callee_return(&mut self, callee: u64) -> Option<Fact> {
        if let Some(signature) = self.propagator.stated.signature(callee) {
            let stated = &self.propagator.stated;
            let result = stated.result(&signature);
            if matches!(result, None | Some(Ty::Void))
                && stated.returns_this()
                && stated.life(callee) == Some(Life::Begins)
                && let Some(ty) = stated.param(&signature, 0, signature.params.len())
            {
                return Some(Fact {
                    ty,
                    chain: vec![format!("the object the constructor 0x{callee:x} returns")],
                });
            }
            return Some(Fact {
                ty: result.unwrap_or(Ty::Void),
                chain: vec![format!("result of 0x{callee:x} as the set types it")],
            });
        }
        if self.depth == 0 || callee == self.entry {
            return None;
        }
        let solved = self.propagator.solve(callee, Mode::Body, self.depth - 1)?;
        solved
            .returned
            .as_ref()
            .map(|fact| fact.then(format!("result of 0x{callee:x}")))
    }

    fn member(&mut self, pointer: &Ty, offset: i64, bytes: u64) -> Option<(Ty, String)> {
        self.propagator.stated.member(pointer, offset, bytes)
    }

    fn element(
        &mut self,
        pointer: &Ty,
        offset: i64,
        scales: &[(i64, Bounds)],
        bytes: Option<u64>,
    ) -> Option<Ty> {
        self.propagator
            .stated
            .element(pointer, offset, scales, bytes)
    }

    fn begins(&self, outer: &Ty, inner: &Ty) -> bool {
        self.propagator.stated.begins(outer, inner)
    }

    fn states_result(&self, callee: u64) -> bool {
        self.propagator.stated.states_result(callee)
    }

    fn states_params(&self, callee: u64) -> bool {
        self.propagator.stated.signature(callee).is_some()
    }

    fn travels(&self, ty: &Ty) -> bool {
        self.propagator.stated.travels(ty)
    }

    fn shared(&self, pointer: &Ty, offset: i64, bytes: u64) -> bool {
        self.propagator.stated.shared(pointer, offset, bytes)
    }

    fn untyped_pointer(&self, ty: &Ty) -> bool {
        self.propagator.stated.untyped_pointer(ty)
    }

    fn stored_as(&self, from: &Ty, to: &Ty) -> bool {
        self.propagator.stated.stored_as(from, to)
    }

    fn to_const(&self, pointer: &Ty) -> bool {
        self.propagator.stated.to_const(pointer)
    }

    fn to_number(&self, ty: &Ty) -> bool {
        self.propagator.stated.to_number(ty)
    }

    fn to_plain_number(&self, ty: &Ty) -> bool {
        self.propagator.stated.to_plain_number(ty)
    }

    fn to_char(&self, ty: &Ty) -> bool {
        self.propagator.stated.to_char(ty)
    }

    fn text(&self) -> Option<Ty> {
        self.propagator.stated.text()
    }

    fn takes_text(&self, ty: &Ty) -> bool {
        self.propagator.stated.takes_text(ty)
    }

    fn text_param(&self, callee: u64, index: usize) -> bool {
        let stated = &self.propagator.stated;
        let bound = || self.propagator.world.bound(callee);
        (stated.signature(callee))
            .or_else(|| stated.signature(bound()?))
            .is_none_or(|signature| stated.text_param(&signature, index))
    }

    fn text_from(&self, at: u64) -> bool {
        self.propagator.stated.text_from(self.entry, at)
    }

    fn held_as(&self, line: usize, ty: &Ty) -> bool {
        self.propagator.stated.held_as(self.entry, line, ty)
    }

    fn literal(&self, address: u64) -> bool {
        self.propagator.stated.literal(address)
    }

    fn same(&self, a: &Ty, b: &Ty) -> bool {
        self.propagator.stated.same(a, b)
    }

    fn pointee_size(&self, pointer: &Ty) -> Option<u64> {
        self.propagator.stated.pointee_size(pointer)
    }

    fn global(&self, address: u64) -> Option<Ty> {
        self.propagator.stated.global(address)
    }

    fn virtual_param(
        &self,
        pointer: &Ty,
        offset: i64,
        index: usize,
        count: Option<usize>,
    ) -> Option<Ty> {
        let signature = self.propagator.stated.virtual_function(pointer, offset)?;
        let count = count.unwrap_or(signature.params.len());
        self.propagator.stated.param(&signature, index, count)
    }

    fn virtual_return(&self, pointer: &Ty, offset: i64) -> Option<Ty> {
        let stated = &self.propagator.stated;
        stated.result(&stated.virtual_function(pointer, offset)?)
    }

    fn several(&self, pointer: &Ty, offset: i64) -> bool {
        self.propagator.stated.several(pointer, offset)
    }

    fn several_global(&self, address: u64) -> bool {
        self.propagator.stated.several_global(address)
    }

    fn local(&mut self, word: i64) -> Option<(Ty, String)> {
        self.propagator.stated.local(self.entry, word)
    }

    fn local_given(&mut self, word: i64, at: i64, taken: Option<&Ty>) -> Says {
        (self.propagator.stated).local_given(self.entry, word, at, taken)
    }

    fn stated_argument(&self, callee: u64, index: usize) -> Option<Ty> {
        self.propagator.stated.stated_argument(callee, index)
    }

    fn virtual_argument(&self, pointer: &Ty, offset: i64, index: usize) -> Option<Ty> {
        (self.propagator.stated).virtual_argument(pointer, offset, index)
    }

    fn local_table(&self, word: i64) -> Option<i64> {
        self.propagator.stated.local_table(word)
    }

    fn to_function(&self, ty: &Ty) -> bool {
        self.propagator.stated.to_function(ty)
    }

    fn function_pointer(&self, ty: &Ty, name: &str) -> bool {
        self.propagator.stated.pointed_function(ty, name).is_some()
    }

    fn pointed_param(&self, ty: &Ty, index: usize, count: Option<usize>) -> Option<Ty> {
        let signature = self.propagator.stated.pointed_function(ty, "")?;
        let count = count.unwrap_or(signature.params.len());
        self.propagator.stated.param(&signature, index, count)
    }

    fn pointed_return(&self, ty: &Ty) -> Option<Ty> {
        let stated = &self.propagator.stated;
        stated.result(&stated.pointed_function(ty, "")?)
    }

    fn inside_global(&self, address: u64, bytes: Option<u64>) -> Option<Ty> {
        self.propagator.stated.inside_global(address, bytes)
    }

    fn object_of(&self, address: u64) -> Option<Ty> {
        let class = self.propagator.world.table_class(address)?;
        self.propagator.stated.structure(&class)
    }

    fn cast_result(&self, call: &Call) -> Option<Ty> {
        let named = || {
            let callee = call.callee.address();
            callee.is_some_and(|callee| self.propagator.stated.converts(callee))
        };
        if !call.converts && !named() {
            return None;
        }
        let class = self.propagator.world.converted_class(&call.globals)?;
        self.propagator.stated.structure(&class)
    }

    fn has_virtual(&self, pointer: &Ty, offset: i64) -> bool {
        self.propagator.stated.has_virtual(pointer, offset)
    }

    fn life(&self, address: u64) -> Option<Life> {
        self.propagator.stated.life(address)
    }

    fn virtual_ends(&self, pointer: &Ty, offset: i64) -> bool {
        self.propagator.stated.virtual_ends(pointer, offset)
    }
}

/// The most GOT slots read for the definitions they bind.
const MAX_BOUND_SLOTS: usize = 1 << 20;

/// The image and the store of a session, for [`Propagator`]: functions'
/// texts in the newest finished sweep (or the exported one,
/// `fields::sweep_texts`), and their callers when the image enters them
/// only through direct calls and jumps. Without a finished sweep there are
/// neither: which other functions the store holds depends on what was
/// decompiled before.
pub(crate) struct Stored<'s> {
    session: &'s crate::onecall::Session<'s>,
    sweep: Option<Swept>,
    pointer_bytes: u64,
    /// See [`World::locals`].
    pub(crate) locals: std::collections::BTreeMap<String, serde_json::Value>,
    /// The text shown, and what its lines give ([`World::held`]) once asked.
    pub(crate) shown: Option<crate::annotations::present::NamesPage>,
    held: std::cell::OnceCell<Option<crate::annotations::present::HeldLines>>,
}

struct Swept {
    texts: Arc<fields::SweepTexts>,
    index: Arc<crate::function_index::FunctionIndex>,
    callers: Option<Arc<crate::decompile::return_uses::CallerIndex>>,
}

impl<'s> Stored<'s> {
    pub(crate) fn new(session: &'s crate::onecall::Session<'s>, pointer_bytes: u64) -> Self {
        let sweep = fields::sweep_texts(session).and_then(|texts| {
            Some(Swept {
                texts,
                index: match session.stored_function_index().ok()? {
                    Some(index) => index,
                    None => session.functions(0, 1).ok()?.ok()?,
                },
                callers: crate::classes::propagate::caller_index(session),
            })
        });
        Stored {
            session,
            sweep,
            pointer_bytes,
            locals: Default::default(),
            shown: None,
            held: Default::default(),
        }
    }

    /// The evidence of decompilation `artifact` of the function at `entry`.
    fn body(&self, entry: u64, artifact: &str, graph: &str) -> Option<Arc<Body>> {
        // A text never changes under its artifact ID, so its evidence is
        // read once per process for every answer that reaches it.
        type Key = (String, u64, String, u64);
        type Bodies = std::sync::Mutex<HashMap<Key, Option<Arc<Body>>>>;
        static BODIES: std::sync::OnceLock<Bodies> = std::sync::OnceLock::new();
        let key = (
            self.session.binary_id.to_owned(),
            entry,
            artifact.to_owned(),
            self.pointer_bytes,
        );
        let bodies = BODIES.get_or_init(Default::default);
        let known = bodies
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
            .cloned();
        if let Some(body) = known {
            return body;
        }
        let body = fields::pinned_lines(self.session, entry, artifact, graph)
            .filter(|(_, lines)| lines.len() <= MAX_LINES)
            .map(|(status, lines)| {
                let plain = super::present::noted::cut(&lines);
                let lines = plain.as_deref().unwrap_or(&lines);
                Arc::new(Body {
                    complete: status == crate::decompile::DecompilationStatus::Complete,
                    ..Body::read(lines, entry, self.pointer_bytes)
                })
            });
        let mut bodies = bodies.lock().unwrap_or_else(|error| error.into_inner());
        if bodies.len() >= MAX_CACHED_BODIES {
            bodies.clear();
        }
        bodies.insert(key, body.clone());
        body
    }

    /// What the code of the function at `entry` does with its argument
    /// registers ([`callee_reads::analyze_whole`]), read once per process.
    fn body_reads(
        &self,
        entry: u64,
        convention: CallConvention,
        large: bool,
    ) -> Option<(callee_reads::BodyReads, bool)> {
        type Key = (String, u64, std::mem::Discriminant<CallConvention>, bool);
        type Reads = std::sync::Mutex<HashMap<Key, Option<(callee_reads::BodyReads, bool)>>>;
        static READS: std::sync::OnceLock<Reads> = std::sync::OnceLock::new();
        let key = (
            self.session.binary_id.to_owned(),
            entry,
            std::mem::discriminant(&convention),
            large,
        );
        let reads = READS.get_or_init(Default::default);
        let known = reads
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .get(&key)
            .cloned();
        if let Some(known) = known {
            return known;
        }
        let opened = crate::decompile::callees::analyze_opened(
            self.session.root,
            self.session.binary_id,
            entry,
            convention,
            large,
        );
        let (found, sound) = match opened {
            Some(found) => (found, true),
            None => {
                let Ok(Ok((_, image))) = self.session.kept_image() else {
                    return None;
                };
                let found = callee_reads::analyze_whole(image, entry, convention, large);
                (found, image.capture_failure().is_none())
            }
        };
        if sound {
            let mut reads = reads.lock().unwrap_or_else(|error| error.into_inner());
            if reads.len() >= MAX_CACHED_BODIES {
                reads.clear();
            }
            reads.insert(key, found.clone());
        }
        found
    }
}

impl Stored<'_> {
    /// The instructions of the function at `entry`, for the questions one
    /// text asks of each of its calls.
    fn code(&self, entry: u64) -> Option<Arc<crate::decompile::call_leftovers::Code>> {
        use crate::decompile::call_leftovers::Code;
        // The function shown asks for each of its calls.
        type Last = std::sync::Mutex<Option<(String, u64, Option<Arc<Code>>)>>;
        static LAST: std::sync::OnceLock<Last> = std::sync::OnceLock::new();
        let last = LAST.get_or_init(Default::default);
        let known = last
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
            .filter(|(binary, at, _)| binary == self.session.binary_id && *at == entry)
            .map(|(.., code)| code.clone());
        known.unwrap_or_else(|| {
            let Ok(Ok((_, image))) = self.session.kept_image() else {
                return None;
            };
            let code =
                crate::analysis::analyze_function(image, entry, callee_reads::SIGNATURE_LIMITS)
                    .ok()
                    .and_then(|graph| Code::of(&graph))
                    .map(|code| code.with_parts(|address| image.x64_unwind_row(address)))
                    .map(Arc::new);
            if image.capture_failure().is_none() {
                *last.lock().unwrap_or_else(|error| error.into_inner()) =
                    Some((self.session.binary_id.to_owned(), entry, code.clone()));
            }
            code
        })
    }
}

impl World for Stored<'_> {
    fn readable(&self) -> bool {
        self.session.readable_shown.get()
    }

    fn locals(&self) -> Option<&std::collections::BTreeMap<String, serde_json::Value>> {
        Some(&self.locals)
    }

    fn held(&self, entry: u64, line: usize) -> LocalsHeld {
        let shown = self.shown.as_ref().filter(|page| page.entry == entry);
        let held =
            shown.and_then(|page| (self.held).get_or_init(|| page.held(self.session)).as_ref());
        match held {
            Some(held) => held.of(line),
            None if crate::annotations::present::has_pdb(self.session) => LocalsHeld::Unknown,
            None => LocalsHeld::NoRecord,
        }
    }

    fn keep_stack_types(&self, entry: u64, types: crate::onecall::StackTypes) {
        self.session.stack_types.replace(Some((entry, types)));
    }

    fn bound(&self, address: u64) -> Option<u64> {
        type Slots = std::sync::Mutex<Vec<(String, Arc<HashMap<u64, u64>>)>>;
        static SLOTS: std::sync::OnceLock<Slots> = std::sync::OnceLock::new();
        let Ok(Ok((_, image))) = self.session.image() else {
            return None;
        };
        let slots = {
            let mut cached = SLOTS
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(|error| error.into_inner());
            match cached.iter().find(|(id, _)| id == self.session.binary_id) {
                Some((_, slots)) => slots.clone(),
                None => {
                    let slots = Arc::new(image.elf_bound_slots(MAX_BOUND_SLOTS));
                    if cached.len() >= 4 {
                        cached.remove(0);
                    }
                    cached.push((self.session.binary_id.to_owned(), slots.clone()));
                    slots
                }
            }
        };
        image.elf_bound_definition(&slots, address)
    }

    fn string_at(&self, address: u64, max: usize) -> Option<(Vec<u8>, Option<u8>)> {
        let Ok(Ok((_, image))) = self.session.image() else {
            return None;
        };
        let constant = |at: u64| {
            let mut holding = (image.info.segments.iter()).filter(|segment| {
                at.checked_sub(segment.address)
                    .is_some_and(|offset| offset < segment.memory_size)
            });
            holding
                .next()
                .is_some_and(|segment| !segment.writable && !segment.executable)
                && holding.next().is_none()
        };
        if !constant(address) {
            return None;
        }
        let bytes = image.read_mapped_prefix(address, max).ok()?.bytes;
        let previous = (address.checked_sub(1))
            .filter(|&before| constant(before))
            .and_then(|before| image.read_mapped_prefix(before, 1).ok())
            .and_then(|read| read.bytes.first().copied());
        Some((bytes, previous))
    }

    fn table_class(&self, address: u64) -> Option<String> {
        crate::classes::fields::type_of_table(self.session, address)
    }

    fn converted_class(&self, globals: &[Option<u64>]) -> Option<String> {
        crate::classes::fields::type_converted_to(self.session, globals)
    }

    fn text(&self, entry: u64) -> Option<Text> {
        let (artifact, graph) = self.sweep.as_ref()?.texts.pin(entry)?;
        Some(Text {
            artifact: artifact.clone(),
            body: self.body(entry, artifact, graph)?,
        })
    }

    fn left_over(
        &self,
        entry: u64,
        sites: &[u64],
        callee: Called,
        positions: std::ops::Range<usize>,
        floats: u8,
    ) -> bool {
        self.code(entry)
            .is_some_and(|code| code.left_over(sites, callee, positions, floats))
    }

    fn handed_on(&self, entry: u64, sites: &[u64], callee: Called, registers: &[&str]) -> bool {
        self.code(entry)
            .is_some_and(|code| code.handed_on(sites, callee, registers))
    }

    fn printed_calls(
        &self,
        entry: u64,
        artifact: &str,
        count: usize,
    ) -> Option<HashMap<usize, Vec<u64>>> {
        let printed = crate::classes::virtual_calls::printed_calls(
            self.session,
            entry,
            None,
            artifact,
            count,
        )?;
        let mut out: HashMap<usize, Vec<u64>> = HashMap::new();
        for (site, lines) in printed.calls {
            for line in lines {
                out.entry(line).or_default().push(site);
            }
        }
        Some(out)
    }

    fn result_use(
        &self,
        entry: u64,
        sites: &[u64],
        callee: Called,
        abi: &str,
    ) -> Option<ResultUse> {
        self.code(entry)?.result_use(sites, callee, abi == "win64")
    }

    fn arguments_placed(
        &self,
        entry: u64,
        sites: &[u64],
        callee: Called,
        taken: &[(usize, &str, Option<u8>)],
        abi: &str,
        received: &dyn Fn(&str) -> Option<u8>,
    ) -> Placed {
        self.code(entry).map_or(Placed::Unknown, |code| {
            code.arguments_placed(sites, callee, taken, abi == "win64", received)
        })
    }

    /// From the image alone: the answer is the same whichever functions
    /// were decompiled before.
    fn parameters_read(
        &self,
        entry: u64,
        abi: &str,
        extra: std::ops::Range<usize>,
        all: bool,
    ) -> Option<ParametersRead> {
        let (convention, registers) = match abi {
            "win64" => (CallConvention::MicrosoftX64, 4),
            "sysv-x86_64" => (CallConvention::SysvAmd64, 6),
            _ => return None,
        };
        let mut whole = true;
        let mut body = |address: u64| {
            let mut found = self.body_reads(address, convention, false);
            if all && found.as_ref().is_none_or(|(_, whole)| !whole) {
                found = self.body_reads(address, convention, true).or(found);
            }
            whole &= found.as_ref().is_some_and(|(_, whole)| *whole);
            found.map(|(reads, _)| reads)
        };
        let depth = if all {
            callee_reads::MAX_BODIES
        } else {
            callee_reads::MAX_DEPTH
        };
        let (reads, stack, followed) = callee_reads::resolve_all_reads(entry, depth, &mut body)?;
        whole &= followed;
        // Under Microsoft x64 a float takes its position's register, and an
        // argument passed in one is not looked for in unread code: calls
        // with one after the parameters keep it (`present`).
        let on_stack = extra.end > registers;
        let registers_after = extra
            .take_while(|&position| position < registers)
            .fold(0u32, |mask, position| mask | 1 << position);
        let slot = |slot| {
            if let Some(definition) = self.bound(slot) {
                return Some(callee_reads::Bound::Function(definition));
            }
            let Ok(Ok((_, image))) = self.session.image() else {
                return None;
            };
            callee_reads::declared_import(image, slot, convention)
        };
        let read = |address| {
            // A call through the image's own import stub reaches the
            // definition it is bound to.
            let address = self.bound(address).unwrap_or(address);
            let read = |large| {
                self.body_reads(address, convention, large)
                    .filter(|(_, whole)| *whole)
            };
            read(false)
                .or_else(|| all.then(|| read(true)).flatten())
                .map(|(reads, _)| reads)
        };
        whole = whole
            && !callee_reads::unread_may_take(
                entry,
                (registers_after, on_stack),
                depth,
                read,
                slot,
            );
        let highest = |mask: u32| (32 - mask.leading_zeros()) as usize;
        let integers = (1u32 << registers) - 1;
        let floats = reads >> callee_reads::FLOAT_READS_SHIFT & 0xff;
        let win64 = abi == "win64";
        // Microsoft x64 goes by position: a float takes its position's register.
        let read = (reads | if win64 { floats } else { 0 }) & integers;
        let count = highest(read)
            + if win64 {
                0
            } else {
                floats.count_ones() as usize
            };
        let count = match highest(stack & crate::decompile::calls::STACK_ARGUMENT_SLOTS) {
            0 => count,
            slots => count.max(registers + slots),
        };
        Some(ParametersRead {
            count,
            registers: read,
            whole,
        })
    }

    fn takes_none_past(
        &self,
        entry: u64,
        abi: &str,
        first: usize,
        stated: &dyn Fn(u64) -> Option<usize>,
    ) -> bool {
        const CONVENTION: CallConvention = CallConvention::MicrosoftX64;
        let read = |address| {
            let read = |large| {
                self.body_reads(address, CONVENTION, large)
                    .filter(|(_, whole)| *whole)
            };
            Some(read(false).or_else(|| read(true))?.0)
        };
        abi == "win64" && !callee_reads::takes_past(entry, first, read, stated)
    }

    fn lost_over_call(&self, entry: u64, abi: &str) -> u32 {
        let convention = match abi {
            "win64" => CallConvention::MicrosoftX64,
            "sysv-x86_64" => CallConvention::SysvAmd64,
            _ => return 0,
        };
        let entry = self.bound(entry).unwrap_or(entry);
        let Ok(Ok((_, image))) = self.session.image() else {
            return 0;
        };
        argument_losses::over_call(image, entry, convention)
    }

    fn callers(&self, entry: u64) -> Option<Vec<(u64, u64)>> {
        use crate::function_index::Containing;
        let swept = self.sweep.as_ref()?;
        let callers = swept.callers.as_ref()?;
        if callers.may_be_taken(entry) {
            return None;
        }
        let (calls, jumps) = callers.sites_of(entry, MAX_CALLERS)?;
        let holder = |site: u64| match swept.index.containing(site) {
            Containing::Inside(holder) => Some(holder.address),
            _ => None,
        };
        let mut out = Vec::new();
        for site in calls {
            out.push((site, holder(site)?));
        }
        for site in jumps {
            let caller = holder(site)?;
            // A jump to the entry from the function's own body is a loop.
            if caller != entry {
                out.push((site, caller));
            }
        }
        Some(out)
    }
}

#[cfg(test)]
#[path = "flow_tests.rs"]
pub(crate) mod tests;
