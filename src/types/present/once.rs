//! Values read once, by the statement after the one that made them:
//!
//! ```c
//! struct list *v1 = &names();
//! p->entry = find(v1, "one");
//! ```
//!
//! is `p->entry = find(&names(), "one");`. Only a call or a member whose C
//! type is the one the variable is declared with, so that nothing around it
//! converts another number, and only where the reader computes the same in
//! whatever order C evaluates it: a call that may write memory stands beside
//! nothing the statement reads from memory, and no value is computed beside
//! another call. The value is computed once, whichever way a condition goes.

use super::mirrors::{Body, assignments, calls, declared, integer, mentions};
use super::*;
use crate::types::operand;

/// No line gets longer than this by what it takes in.
const LONGEST: usize = 160;

/// What calls nothing of the program, though it is spelled as a call.
const HELPERS: [&str; 8] = [
    "__float_bits",
    "__float_from_bits",
    "__double_bits",
    "__double_from_bits",
    "fabsf",
    "fabs",
    "sqrtf",
    "sqrt",
];

/// The callees by the names the text calls them; `None` for one of two.
pub(super) type Callees = HashMap<String, Option<u64>>;

struct Reader<'r> {
    body: &'r Body<'r>,
    callees: &'r Callees,
}

/// The line that reads what the line `at` of `texts` makes, with that in it.
/// `texts` is the body of a function, `codes` the same without its comments,
/// and `quiet` the line `at` without the notes that repeat.
pub(super) fn folded(
    body: &Body,
    callees: &Callees,
    texts: &[String],
    codes: &[String],
    at: usize,
    quiet: &str,
) -> Option<(usize, String)> {
    let reader = Reader { body, callees };
    let code = codes[at].trim_end();
    let statement = code.trim_start().strip_suffix(';')?;
    let (left, value) = statement.split_once(" = ")?;
    let (spelling, name) = declared(left)?;
    let digits = name.strip_prefix('v')?;
    if digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit())
        || body.declared_as(name)? != spelling
        // A variable of the source, shown by the name it has there.
        || (body.context.parked.iter()).any(|parked| parked.value == name)
        || statement.contains(';')
        // An argument of which the call sets the low byte alone: the note
        // that tells so (`guesses::byte_arguments`) is left out of `quiet`.
        || statement.contains("0xffffffffffffff00")
        || !texts[at].trim_end().ends_with(';')
    {
        return None;
    }
    let ty = reader.made(value.trim())?;
    let alike = body.alike(spelling, &ty);
    let whole = matches!(
        body.context.strip(&ty),
        Ty::Base {
            encoding: Encoding::Signed | Encoding::Unsigned,
            ..
        }
    );
    let bytes = integer(spelling).map(|(_, bytes)| u64::from(bytes));
    if !alike && (!whole || bytes.is_none()) {
        return None;
    }
    let mut places = (texts.iter().enumerate())
        .filter(|(_, text)| text.contains(name))
        .flat_map(|(line, text)| {
            mentions(text, name)
                .into_iter()
                .map(move |place| (line, place))
        });
    if places.next()?.0 != at {
        return None;
    }
    let (to, place) = places.next()?;
    let next = (at + 1..texts.len()).find(|&line| texts[line].trim() != mirrors::READ_IN_PLACE)?;
    if places.next().is_some() || to != next || !mentions(&codes[to], name).contains(&place) {
        return None;
    }
    let end = place + name.len();
    // The number of another integer type: only where the reader takes no
    // more of its bits than the variable has.
    let mut place = place;
    if !alike {
        let bytes = bytes?;
        let line = &texts[to];
        let converted = (line[..place].strip_suffix(')'))
            .and_then(|before| Some((before.rfind('(')?, before)))
            .and_then(|(open, before)| Some((open, &before[open + 1..])))
            .filter(|(open, _)| !calls(line).contains(open));
        if let Some((open, to)) = converted
            && integer(to).is_some_and(|(_, taken)| u64::from(taken) <= bytes)
        {
            if body.alike(to, &ty) {
                place = open;
            }
        } else if line[end..].trim_end() != ";"
            || !line[..place]
                .strip_suffix(" = ")
                .is_some_and(|target| reader.width(target).is_some_and(|taken| taken <= bytes))
        {
            return None;
        }
    }
    if !reader.reads(&codes[to], place, end, value.contains('(')) {
        return None;
    }
    let from = quiet.find(" = ")? + " = ".len();
    let shown = quiet.trim_end().strip_suffix(';')?.get(from..)?.trim();
    let (before, after) = (&texts[to][..place], &texts[to][end..]);
    let new = match shown.strip_prefix('&') {
        // `(&x)->a` is `x.a`.
        Some(object) => match after.strip_prefix("->") {
            Some(member) => format!("{before}{object}.{member}"),
            None if after.starts_with(['[', '.', '(']) || before.ends_with(['*', '&']) => {
                return None;
            }
            None => format!("{before}{shown}{after}"),
        },
        None => format!("{before}{shown}{after}"),
    };
    (length(&new) <= LONGEST.max(length(&texts[to]))).then_some((to, new))
}

/// The length of `text` without its notes, some of which the quiet view
/// leaves out.
fn length(text: &str) -> usize {
    let mut length = text.len();
    let mut rest = text;
    while let Some((_, note)) = rest.split_once(" /*") {
        let end = note.find("*/").map_or(note.len(), |end| end + 2);
        length -= end + 3;
        rest = &note[end..];
    }
    length
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Where the bracket that opens at `open` closes.
fn close(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in code.bytes().enumerate().skip(open) {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether what stands between brackets is the type of a conversion.
fn type_name(inner: &str) -> bool {
    let named = inner.trim_end_matches(['*', ' ']);
    operand::integer(named).is_some()
        || matches!(named, "float" | "double" | "bool" | "char" | "void")
        || ["struct ", "enum ", "union ", "const ", "unsigned "]
            .iter()
            .any(|word| named.starts_with(word))
}

impl Reader<'_> {
    /// The name of the callee that ends before the bracket `open`: where it
    /// starts, and the function it is.
    fn callee(&self, code: &str, open: usize) -> Option<(usize, u64)> {
        let (name, callee) = (self.callees.iter())
            .filter(|(name, _)| {
                code[..open].ends_with(name.as_str())
                    && !code[..open - name.len()]
                        .ends_with(|c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | ':'))
            })
            .max_by_key(|(name, _)| name.len())?;
        Some((open - name.len(), (*callee)?))
    }

    /// The C type of `value`: a member, a call, a member of what a call
    /// returns, or the address of an object a call returns.
    fn made(&self, value: &str) -> Option<Ty> {
        let (address, value) = match value.strip_prefix('&') {
            Some(object) => (true, object),
            None => (false, value),
        };
        let Some((open, callee)) = calls(value)
            .into_iter()
            .find_map(|open| Some((open, self.callee(value, open).filter(|(at, _)| *at == 0)?.1)))
        else {
            return self
                .body
                .member(value)
                .filter(|_| !address)
                .map(|member| member.ty);
        };
        let context = self.body.context;
        if context.result_differs(callee) || !context.result_stated(callee) {
            return None;
        }
        let rest = value[close(value, open)? + 1..].trim_end();
        let (ty, reference) = match context.callee_signature(callee)?.ret? {
            Ty::Pointer {
                to,
                reference: true,
                ..
            } => (*to, true),
            ty => (ty, false),
        };
        if rest.is_empty() {
            // The text says `&f()` where the address is the value.
            return (reference == address).then(|| match address {
                true => Ty::Pointer {
                    to: Box::new(ty),
                    size: 8,
                    reference: false,
                },
                false => ty,
            });
        }
        let ty = context.place_from(ty, rest)?;
        (!address && !self.body.volatile(&ty)).then_some(ty)
    }

    /// Whether the statement `code` reads the variable at `from..to` before
    /// it does anything, whatever it computes, and (`call`) computes the same
    /// where a call in its place writes memory.
    fn reads(&self, code: &str, from: usize, to: usize, call: bool) -> bool {
        self.region(code, from, call)
            .is_some_and(|region| self.stands(code, region, (from, to), call))
    }

    /// The part of `code` that is evaluated with the variable at `from`: the
    /// condition of an `if`, what is returned, or what a statement assigns or
    /// calls.
    fn region(&self, code: &str, from: usize, call: bool) -> Option<(usize, usize)> {
        let start = code.len() - code.trim_start().len();
        let statement = &code[start..];
        for word in ["if (", "switch ("] {
            if statement.starts_with(word) {
                let open = start + word.len() - 1;
                let end = close(code, open)?;
                return (from < end).then_some((open + 1, end));
            }
        }
        let end = start + statement.trim_end().strip_suffix(';')?.len();
        let first = statement.split([' ', '(']).next()?;
        if statement[..end - start].contains([';', '{', '}'])
            || matches!(
                first,
                "for" | "while" | "do" | "case" | "default" | "goto" | "else" | "extern" | "static"
            )
        {
            return None;
        }
        if first == "return" {
            return Some((start + "return".len(), end));
        }
        // Each place it stores to.
        let mut at = start;
        for equals in assignments(&code[..end]) {
            let target = code[at..equals].strip_suffix(' ')?;
            if call && (from < equals || !self.settled(target)) {
                return None;
            }
            at = equals + 1;
        }
        Some((if call { at } else { start }, end))
    }

    /// The bytes of the integer that `target` is given, one place alone.
    fn width(&self, target: &str) -> Option<u64> {
        let target = target.trim();
        let spelled = |spelling: &str| integer(spelling).map(|(_, bytes)| u64::from(bytes));
        if let Some(rest) = target.strip_prefix("*(") {
            return spelled(rest.split_once("*)")?.0);
        }
        if let Some((spelling, _)) = declared(target) {
            return spelled(spelling);
        }
        if let Some(spelling) = self.body.declared_as(target) {
            return spelled(spelling);
        }
        let member = self.body.member(target)?;
        matches!(
            self.body.context.strip(&member.ty),
            Ty::Base {
                encoding: Encoding::Signed | Encoding::Unsigned,
                ..
            }
        )
        .then_some(member.size)
    }

    /// Whether where `target` is depends on no memory.
    fn settled(&self, target: &str) -> bool {
        let target = target.trim();
        if declared(target).is_some_and(|(_, name)| self.body.own(name)) || self.body.own(target) {
            return true;
        }
        match target.strip_prefix('*') {
            Some(address) => self.still(address, &[]),
            None => self.path(target) == Some(target.len()),
        }
    }

    /// The length of the path `text` starts with, `v1->a.b[2]` or
    /// `g.a[v2].b`, where the bytes it names are found without a read.
    fn path(&self, text: &str) -> Option<usize> {
        let bytes = text.as_bytes();
        let name = |at: usize| bytes[at..].iter().take_while(|&&b| word(b)).count();
        let mut at = name(0);
        if at == 0 || bytes[0].is_ascii_digit() {
            return None;
        }
        // A static member, or an object of a namespace.
        while text[at..].starts_with("::") && name(at + 2) > 0 {
            at += 2 + name(at + 2);
        }
        if text[at..].starts_with("->") {
            if !self.body.own(&text[..at]) {
                return None;
            }
            at += 2 + name(at + 2);
        }
        loop {
            match bytes.get(at) {
                Some(b'.') if name(at + 1) > 0 => at += 1 + name(at + 1),
                Some(b'[') => {
                    let end = close(text, at)?;
                    if !self.body.array(&text[..at]) || !self.still(&text[at + 1..end], &[]) {
                        return None;
                    }
                    at = end + 1;
                }
                Some(b'-') if bytes.get(at + 1) == Some(&b'>') => return None,
                Some(b'(' | b'<' | b':') => return None,
                _ => return Some(at),
            }
        }
    }

    fn stands(
        &self,
        code: &str,
        (start, end): (usize, usize),
        (from, to): (usize, usize),
        call: bool,
    ) -> bool {
        let before = &code[start..from];
        if before.contains("&&") || before.contains("||") || before.contains('?') {
            return false;
        }
        if code[start..end].contains("++") || code[start..end].contains("--") {
            return false;
        }
        // What is evaluated after the value, if at all, and so is no matter.
        let mut later = None;
        let mut depth = 0i32;
        let mut level = 0;
        for (at, byte) in code.bytes().enumerate().take(end).skip(to) {
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth -= 1,
                _ => {}
            }
            match later {
                None if matches!(&code[at..end], rest if rest.starts_with("&&")
                    || rest.starts_with("||")
                    || rest.starts_with("? ")) =>
                {
                    later = Some((at, end));
                    level = depth;
                }
                // The brackets close, or the argument ends: C orders one
                // argument before no other.
                Some((from, whole))
                    if whole == end && (depth < level || depth == level && byte == b',') =>
                {
                    later = Some((from, at));
                    break;
                }
                _ => {}
            }
        }
        let later = later.unwrap_or((end, end));
        // What is read through the value is read after it.
        let mut read = to;
        while let Some(name) =
            (code[read..end].strip_prefix("->")).or_else(|| code[read..end].strip_prefix('.'))
        {
            let length = name.bytes().take_while(|&b| word(b)).count();
            read = end - name.len() + length;
        }
        let object = from - usize::from(from > start && code[..from].ends_with('*'));
        // The calls that take the value; no other may stand beside it.
        let mut names = vec![(object, read), later];
        for open in calls(&code[..end]).into_iter().filter(|&at| at >= start) {
            if (later.0..later.1).contains(&open) {
                continue;
            }
            let Some(shut) = close(code, open) else {
                return false;
            };
            if code[..open].ends_with(')') {
                // `(uint32_t)(v1 + 2)`, or a call through a pointer.
                let converts =
                    (code[..open].rfind('(')).is_some_and(|at| type_name(&code[at + 1..open - 1]));
                if !converts {
                    return false;
                }
                continue;
            }
            let helper = HELPERS.iter().find(|name| {
                code[..open].ends_with(**name)
                    && !code[..open - name.len()].ends_with(|c: char| word(c as u8))
            });
            if let Some(helper) = helper {
                names.push((open - helper.len(), open));
                continue;
            }
            match self.callee(code, open) {
                Some((at, _)) if open < from && to <= shut => names.push((at, open)),
                _ => return false,
            }
        }
        if !call {
            return true;
        }
        names.sort_unstable();
        let names: Vec<(usize, usize)> = (names.iter())
            .map(|(from, to)| (from - start.min(*from), to - start.min(*to)))
            .collect();
        self.still(&code[start..end], &names)
    }

    /// Whether `text`, without the parts `aside`, reads nothing from memory
    /// but variables of the function no pointer reaches.
    fn still(&self, text: &str, aside: &[(usize, usize)]) -> bool {
        let bytes = text.as_bytes();
        let mut at = 0;
        // Whether an operand ends here, so that `*` and `&` are binary.
        let mut operand = false;
        while at < bytes.len() {
            if let Some(&(_, end)) = aside.iter().find(|(from, end)| *from == at && end > from) {
                operand = true;
                at = end;
                continue;
            }
            match bytes[at] {
                b' ' => {}
                b'"' => {
                    let Some(end) = text[at + 1..].find('"') else {
                        return false;
                    };
                    at += end + 1;
                    operand = true;
                }
                b'0'..=b'9' => {
                    at += text[at..]
                        .bytes()
                        .take_while(|&b| word(b) || b == b'.')
                        .count();
                    operand = true;
                    continue;
                }
                b'(' => {
                    if let Some(end) = close(text, at)
                        && type_name(&text[at + 1..end])
                    {
                        at = end + 1;
                        operand = false;
                        continue;
                    }
                    operand = false;
                }
                b')' => operand = true,
                b'*' if operand => operand = false,
                b'&' if operand => {
                    at += usize::from(bytes.get(at + 1) == Some(&b'&'));
                    operand = false;
                }
                b'&' => {
                    let Some(length) = self.path(&text[at + 1..]) else {
                        return false;
                    };
                    at += 1 + length;
                    operand = true;
                    continue;
                }
                b'+' | b'-' | b'/' | b'%' | b'|' | b'^' | b'~' | b'!' | b'<' | b'>' | b'='
                | b',' | b'?' => {
                    if text[at..].starts_with("->") {
                        return false;
                    }
                    operand = false;
                }
                byte if word(byte) => {
                    let end = at + bytes[at..].iter().take_while(|&&b| word(b)).count();
                    let name = &text[at..end];
                    let reads = bytes
                        .get(end)
                        .is_some_and(|b| matches!(b, b'.' | b'[' | b':'))
                        || text[end..].starts_with("->");
                    if reads
                        || !(self.body.own(name) || matches!(name, "true" | "false" | "nullptr"))
                    {
                        return false;
                    }
                    at = end;
                    operand = true;
                    continue;
                }
                _ => return false,
            }
            at += 1;
        }
        true
    }
}
