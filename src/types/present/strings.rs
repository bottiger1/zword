//! Strings the set's types say are strings, where the text has an address.
//!
//! * [`Context::string_arguments`]: what a format reads with `%s` is the
//!   string the image holds there. Any other constant passed to a `char *`
//!   parameter stays an address, `f(&g_5000 /* "0" */)`.
//! * [`Context::default_strings`]: so does what stands for a null pointer,
//!   `v1 != 0 ? v1 : (uint64_t)&g_5000 /* "" */`, and a result.
//!
//! * [`Context::compared_strings`]: what a `const char *` is compared with, and
//!   another argument of the function is, in the readable view: `p == "door" ||
//!   same(p, "door")`.
//!
//! * [`Context::meant_strings`]: an argument that is the address of a literal of
//!   one character or none and of nothing else is the literal, in the readable
//!   view.
//!
//! The type of the place says that it takes characters of one byte: the bytes
//! `A\0\0\0` are `"A"` or `L"A"`. It says neither that a literal starts there,
//! `f(p, p + 5)`, nor that it ends at the first NUL, `f("a\0b", n)`. Nor does
//! the symbol a PDB has of a literal there: the linker may put it right behind
//! the array whose end is meant. The comment, in the readable view, is that
//! symbol's literal.

use super::*;
use crate::decompile::guesses::{code_ranges, in_code};
use crate::decompile::literals::{self, StringWindow, string_literal};

/// The address `&g_5000`, or `(uint64_t)&g_5000`, is.
pub(super) fn placeholder(text: &str) -> Option<u64> {
    let text = text.strip_prefix("(uint64_t)").unwrap_or(text);
    let digits = text.strip_prefix("&g_")?;
    let hexadecimal = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    (hexadecimal.then(|| u64::from_str_radix(digits, 16).ok()))?
}

/// `text` without the spaces around it, a comment behind it and parentheses
/// around all of it, as a span.
pub(super) fn bare(text: &str, (mut from, mut to): (usize, usize)) -> (usize, usize) {
    loop {
        let part = &text[from..to];
        from += part.len() - part.trim_start().len();
        to = from + part.trim().len();
        let part = &text[from..to];
        if part.ends_with("*/")
            && let Some(comment) = part.rfind("/*").filter(|&at| at > 0)
        {
            to = from + comment;
        } else if argument_list(part, 0).is_some_and(|(_, end)| end + 1 == part.len()) {
            (from, to) = (from + 1, to - 1);
        } else {
            return (from, to);
        }
    }
}

/// The values of the choice in `span`, `c ? a : b`, or its one value.
pub(super) fn arms(text: &str, span: (usize, usize), depth: usize, out: &mut Vec<(usize, usize)>) {
    let (from, to) = bare(text, span);
    let code = code_ranges(&text[from..to]);
    let mut open = 0i32;
    let mut question = None;
    for (at, byte) in text[from..to].bytes().enumerate() {
        if !in_code(&code, at) {
            continue;
        }
        let at = from + at;
        match byte {
            b'(' | b'[' => open += 1,
            b')' | b']' => open -= 1,
            b'?' if open == 0 && question.is_none() && text[at..].starts_with("? ") => {
                question = Some(at + 1);
            }
            b':' if open == 0
                && depth < 8
                && text[..at].ends_with(' ')
                && text[at..].starts_with(": ") =>
            {
                if let Some(question) = question {
                    arms(text, (question, at), depth + 1, out);
                    arms(text, (at + 1, to), depth + 1, out);
                    return;
                }
            }
            _ => {}
        }
    }
    if question.is_none() {
        out.push((from, to));
    }
}

/// The conversions of the `printf` format literal `text` starts with, one for
/// each argument it takes: whether it is `%s` for characters of one byte.
/// `None` where it has one no C library knows.
fn conversions(text: &str) -> Option<Vec<bool>> {
    let taken = taken(text)?;
    Some(
        taken
            .into_iter()
            .map(|taken| taken == Taken::Text)
            .collect(),
    )
}

/// What a conversion of a format takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Taken {
    /// Characters of one byte.
    Text,
    /// An integer of 64 bits or another pointer, on Windows.
    Wide,
    /// An integer of no more than 32 bits, on Windows.
    Integer,
    Float,
    /// `printf` takes a width for a `*`, and `scanf` nothing; `%n` is none a
    /// text means by accident, but a library may refuse it; `100% done` has the
    /// conversion `% d`, and is as likely given nothing.
    Doubtful,
}

/// What each conversion of the format literal `text` starts with takes.
pub(super) fn taken(text: &str) -> Option<Vec<Taken>> {
    let end = literal_length(text).filter(|_| text.starts_with('"'))?;
    let mut rest = text[1..end - 1].chars().peekable();
    let mut out = Vec::new();
    while let Some(c) = rest.next() {
        if c != '%' {
            continue;
        }
        if rest.next_if_eq(&'%').is_some() {
            continue;
        }
        let mut spaced = false;
        while let Some(c) = rest.next_if(|c| "-+ #0123456789.*'".contains(*c)) {
            spaced |= c == ' ';
            if c == '*' {
                out.push(Taken::Doubtful);
            }
        }
        let mut size = String::new();
        while let Some(c) = rest.next_if(|c| "hlLqjztwI".contains(*c)) {
            size.push(c);
            if c == 'I' {
                while let Some(c) = rest.next_if(|c| matches!(c, '3' | '2' | '6' | '4')) {
                    size.push(c);
                }
            }
        }
        out.push(match rest.next()? {
            's' if matches!(size.as_str(), "" | "h") => Taken::Text,
            'n' => Taken::Doubtful,
            c if "sdiouxXcCSpeEfFgGaA".contains(c) && spaced => Taken::Doubtful,
            's' | 'S' | 'p' => Taken::Wide,
            'c' | 'C' => Taken::Integer,
            c if "diouxX".contains(c) => match size.as_str() {
                "" | "h" | "hh" | "l" | "I32" => Taken::Integer,
                _ => Taken::Wide,
            },
            c if "eEfFgGaA".contains(c) => Taken::Float,
            _ => return None,
        });
    }
    Some(out)
}

/// The length of the string literal `text` starts with.
pub(in crate::types) fn literal_length(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 1;
    while *bytes.get(at)? != b'"' {
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    Some(at + 1)
}

/// The literal of `(uint64_t)"server"`, the cast left out.
pub(super) fn cast_literal(text: &str) -> Option<&str> {
    text.strip_prefix("(uint64_t)").filter(|literal| {
        literal.starts_with('"') && literal_length(literal) == Some(literal.len())
    })
}

/// Whether the value `code` holds, or one of those it chooses from, is computed
/// by a sum: `v2 + 1`, `v3 != 0 ? v3 : v4 - 8`; not one that is read through a
/// sum, `*(uint64_t*)(v2 + 8)`, `v2[v3 + 1]`, nor what a call returns. The names
/// it is a copy of go into `names`. True for what is not understood.
fn sums(code: &str, names: &mut Vec<String>) -> bool {
    let bytes = code.as_bytes();
    // For each open bracket, whether what is in it is none of the value.
    let mut opaque: Vec<bool> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let hidden = opaque.last().copied().unwrap_or(false);
        match bytes[at] {
            b'(' => {
                let before = code[..at].trim_end();
                let read = match operand::conversion(before, before.len()) {
                    // `(uint64_t)(v2 + 1)` converts, `*(uint64_t*)(v2 + 1)` reads.
                    Some((open, ty)) if converts(ty) => before[..open].ends_with('*'),
                    Some(_) => true,
                    None => {
                        before.ends_with(|c: char| c.is_ascii_alphanumeric() || "_]>".contains(c))
                    }
                };
                opaque.push(hidden || read);
            }
            b'[' => opaque.push(true),
            b')' | b']' => {
                if opaque.pop().is_none() {
                    return true;
                }
            }
            b'+' if !hidden => return true,
            b'-' if !hidden && bytes.get(at + 1) != Some(&b'>') => return true,
            byte if !hidden && (byte.is_ascii_alphabetic() || byte == b'_') => {
                let length = (code[at..].bytes())
                    .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
                    .count();
                // `&table` is the same address at any time.
                if !code[..at].ends_with('&') {
                    names.push(code[at..at + length].to_owned());
                }
                at += length;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    !opaque.is_empty()
}

/// Whether what stands between parentheses is a type of plain words.
fn converts(ty: &str) -> bool {
    !ty.is_empty()
        && ty.trim_end_matches(['*', ' ']).split(' ').all(|part| {
            part.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
        && (ty.ends_with('*')
            || ty.ends_with("_t")
            || ["char", "int", "float", "double", "bool", "_Bool", "long"]
                .iter()
                .any(|word| ty.ends_with(word)))
}

/// The value a comparison has on the left of its operator, which ends at `end`.
fn compared(code: &str, end: usize) -> Option<(usize, usize)> {
    let open = match operand::enclosing(code, end, end).ok()? {
        Some((open, _)) => open + 1,
        None => return None,
    };
    let operators = operand::operators(code, open, end);
    let from = match operators.last() {
        Some(last) if ["&&", "||", "?", ":"].contains(&last.text) => last.end(),
        Some(_) => return None,
        None => open,
    };
    let part = &code[from..end];
    let from = from + part.len() - part.trim_start().len();
    let to = from + part.trim().len();
    (from < to).then_some((from, to))
}

/// A constant with its string in a comment, given to a `const char *`.
#[derive(Debug, Clone, Copy)]
pub(super) struct Given {
    pub line: usize,
    /// Where its `&g_` starts.
    pub start: usize,
    pub address: u64,
}

/// A constant that is an argument, or one that a choice makes the argument, for
/// a `char *`, with the literal a symbol says is there.
#[derive(Debug, Clone)]
pub(super) struct Noted {
    line: usize,
    /// Its `&g_5000`.
    at: (usize, usize),
    address: u64,
    literal: String,
    /// Whether it is all of an argument, so that no other value beside it
    /// asks for a number.
    argument: bool,
    /// Whether it is in place of a null pointer.
    default: bool,
    before: Before,
}

impl Context<'_> {
    /// Whether `ty` is `float` or `double`.
    fn is_number(&self, ty: &Ty) -> bool {
        matches!(
            self.strip(ty),
            Ty::Base {
                encoding: Encoding::Float,
                ..
            }
        )
    }

    /// Whether `ty` is a pointer to `const char`, or a typedef of one.
    fn points_to_const_char(&self, ty: &Ty) -> bool {
        let Ty::Pointer { mut to, .. } = self.strip(ty) else {
            return false;
        };
        let mut fixed = false;
        for _ in 0..32 {
            to = match *to {
                Ty::Qualified { ty, is_const, .. } => {
                    fixed |= is_const;
                    ty
                }
                other => {
                    let next = self.strip(&other);
                    let same = matches!(
                        next,
                        Ty::Base {
                            encoding: Encoding::SignedChar,
                            size: 1,
                            ..
                        }
                    );
                    return fixed && same;
                }
            };
        }
        false
    }

    /// Keeps the constant in `span`, whose comment has the string there, which
    /// `parameter` takes. A call that may be told of more bytes than the string
    /// has takes no literal.
    fn given_string(
        &self,
        text: &str,
        span: (usize, usize),
        parameter: &Ty,
        (arguments, signature): (&[(usize, usize)], &Signature),
    ) {
        let Some(line) = self.line_index else {
            return;
        };
        if !self.neighbours.is_some_and(|world| world.readable())
            || self.abi.name != "win64"
            || arguments.len() != signature.params.len()
            || !self.points_to_const_char(parameter)
        {
            return;
        }
        let (from, to) = bare(text, span);
        let Some(address) = placeholder(&text[from..to]) else {
            return;
        };
        let Some(literal) = self.text_there(address) else {
            return;
        };
        if !text[to..].starts_with(&format!(" /* {literal} */")) {
            return;
        }
        let Some((bytes, _)) =
            (self.neighbours).and_then(|world| world.string_at(address, literals::BESIDE_BYTES))
        else {
            return;
        };
        let Some(length) = bytes.iter().position(|&byte| byte == 0) else {
            return;
        };
        // A number that is not known, or text behind the NUL where no literal
        // starts: `list("ab\0cd\0")`.
        let mut counts = Vec::new();
        for (&argument, (_, ty)) in arguments.iter().zip(&signature.params) {
            if argument == span || matches!(self.strip(ty), Ty::Pointer { .. }) {
                continue;
            }
            let (from, to) = bare(text, argument);
            let value = &text[from..to];
            let value = value.rsplit("*/ ").next().unwrap_or(value);
            match literal_value(value) {
                Some(count) => counts.push(count),
                None if ["true", "false"].contains(&value) || self.is_number(ty) => {}
                None => return,
            }
        }
        let behind = bytes[length..].iter().position(|&byte| byte != 0);
        let inside =
            behind.is_some_and(|behind| !(address + (length + behind) as u64).is_multiple_of(4));
        let whole = bytes.len() < literals::BESIDE_BYTES;
        if inside || literals::goes_on(&bytes, (length + 1, 1), address, (whole, false), &counts) {
            return;
        }
        let start = to - text[from..to].len() + text[from..to].find('&').unwrap_or(0);
        self.given_strings.borrow_mut().push(Given {
            line,
            start,
            address,
        });
    }

    /// Shows a string the function gives to a `const char *` and compares a
    /// value with as the literal in both places. A comparison alone keeps the
    /// address: `p != a + 4` is one with the end of `a`, and with what the linker
    /// put behind it. So is every use where
    ///
    /// * another use of the address is neither of the two;
    /// * an object the set names ends there, or the set may not name them all;
    /// * what is compared is computed by a sum anywhere in the function, or its
    ///   variable has its address taken.
    pub(super) fn compared_strings(
        &self,
        lines: &[SourceLine],
        places: &[Vec<own::Place>],
        edits: &mut [Vec<LineEdit>],
    ) {
        let given = self.given_strings.take();
        if given.is_empty() || !globals::names_every(self.set) {
            return;
        }
        let mut addresses: Vec<u64> = given.iter().map(|given| given.address).collect();
        addresses.sort_unstable();
        addresses.dedup();
        let codes: Vec<Option<String>> = (lines.iter())
            .map(|line| operand::code(&line.text))
            .collect();
        for address in addresses {
            let changed = self.compared_string(address, lines, &codes, places, &given, edits);
            for (index, edited) in changed.unwrap_or_default() {
                edits[index] = edited;
            }
        }
    }

    /// The edits of each line that has the `address`; None where it stays.
    fn compared_string(
        &self,
        address: u64,
        lines: &[SourceLine],
        codes: &[Option<String>],
        places: &[Vec<own::Place>],
        given: &[Given],
        edits: &[Vec<LineEdit>],
    ) -> Option<Vec<(usize, Vec<LineEdit>)>> {
        const CAST: &str = "(uint64_t)";
        let literal = self.text_there(address)?;
        if self.enclosing(address.checked_sub(1)?).is_some() {
            return None;
        }
        let name = format!("&g_{address:x}");
        let comment = format!(" /* {literal} */");
        let mut out = Vec::new();
        let mut compares = false;
        for (index, line) in lines.iter().enumerate() {
            let text = line.text.as_str();
            // Also a line that names it without its address taken.
            if !text.contains(&name[1..]) || text.trim_start().starts_with("//") {
                continue;
            }
            let code = codes[index].as_deref()?;
            let mut edited = edits[index].clone();
            for (at, _) in code.match_indices(&name[1..]) {
                if code[at + name.len() - 1..]
                    .starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                {
                    continue;
                }
                let start = at
                    .checked_sub(1)
                    .filter(|&at| code[at..].starts_with('&'))?;
                let end = start + name.len();
                if !text[end..].starts_with(&comment) {
                    return None;
                }
                let end = end + comment.len();
                let cast = code[..start].ends_with(CAST);
                let from = start - if cast { CAST.len() } else { 0 };
                if (given.iter()).any(|given| (given.line, given.start) == (index, start)) {
                    let shown = literal.clone();
                    own::replace(&mut edited, text, from, end, shown, "string").then_some(())?;
                    continue;
                }
                let before = &code[..from];
                let operator = [" == ", " != "]
                    .iter()
                    .find(|sign| before.ends_with(**sign))?;
                let after = code[end..].trim_start();
                [")", "&& ", "|| ", "? ", ": "]
                    .iter()
                    .any(|next| after.starts_with(next))
                    .then_some(())?;
                let value = compared(code, from - operator.len())?;
                self.stands_still(&code[value.0..value.1], codes)
                    .then_some(())?;
                // A pointer the text declares as one is compared as one.
                let pointer = (places[index].iter()).any(|place| {
                    (place.start, place.end) == value && self.points_to_char(&place.ty)
                }) || self.own_declaration(&code[value.0..value.1])
                    && (self.vars.get(&code[value.0..value.1]))
                        .is_some_and(|var| self.points_to_char(&var.ty));
                let cast = if pointer { "" } else { CAST };
                let shown = format!("{cast}{literal}");
                own::replace(&mut edited, text, from, end, shown, "string").then_some(())?;
                compares = true;
            }
            out.push((index, edited));
        }
        compares.then_some(out)
    }

    /// Whether no line gives `value`, or a variable it is a copy of, the result
    /// of a sum, as a pointer that is moved over an array.
    fn stands_still(&self, value: &str, codes: &[Option<String>]) -> bool {
        let mut names = Vec::new();
        if sums(value, &mut names) {
            return false;
        }
        names.push(value.to_owned());
        let mut at = 0;
        while let Some(name) = names.get(at).cloned() {
            at += 1;
            if names[..at - 1].contains(&name) {
                continue;
            }
            if names.len() > 256 {
                return false;
            }
            for code in codes {
                let Some(code) = code.as_deref() else {
                    return false;
                };
                if !code.contains(&name) {
                    continue;
                }
                let taken = code.match_indices(&name).any(|(at, _)| {
                    code[..at].ends_with('&')
                        && !code[..at].ends_with("&&")
                        && !code[at + name.len()..]
                            .starts_with(|c: char| c.is_ascii_alphanumeric() || "_[.-".contains(c))
                });
                if taken {
                    return false;
                }
                let values = (stores(code).into_iter())
                    .map(|store| (store.place, store.value, store.operator == "="))
                    .chain(
                        own::moves(code)
                            .into_iter()
                            .map(|step| (step.place, step.value, true)),
                    );
                for (place, value, plain) in values {
                    if code[place.0..place.1].trim() == name
                        && (!plain || sums(&code[value.0..value.1], &mut names))
                    {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Whether `ty` is a pointer to plain `char`, `const` or not.
    pub(super) fn points_to_char(&self, ty: &Ty) -> bool {
        let Ty::Pointer { to, .. } = self.strip(ty) else {
            return false;
        };
        matches!(
            self.strip(&to),
            Ty::Base {
                encoding: Encoding::SignedChar,
                size: 1,
                ..
            }
        )
    }

    /// The literal of the printable text from `address` up to a NUL, in memory
    /// nothing writes: what reads up to the NUL there reads the same of it.
    /// `None` where the set names the address.
    pub(super) fn text_there(&self, address: u64) -> Option<String> {
        if self.enclosing(address).is_some() || self.global_label(address).is_some() {
            return None;
        }
        let (mut text, _) = self
            .neighbours?
            .string_at(address, literals::BESIDE_BYTES)?;
        let length = text.iter().position(|&byte| byte == 0)? + 1;
        let textual = |byte: &u8| matches!(byte, 0x20..=0x7e | b'\t' | b'\n' | b'\r');
        if !text[..length - 1].iter().all(textual) {
            return None;
        }
        text.truncate(length);
        let window = StringWindow {
            bytes: text,
            previous: Some(0),
            pure: true,
            wide: false,
        };
        let literal = string_literal(&window, address)?;
        literal.truncated.is_none().then_some(literal.text)
    }

    /// The literal of one character or none at `address`, where its symbol
    /// says that one of that size and of `char` is there, and what ends there.
    pub(super) fn short_literal(&self, address: u64) -> Option<(String, Before)> {
        let (size, before) = globals::short_literal(self.set, address)?;
        let (bytes, _) = self.neighbours?.string_at(address, 2)?;
        let length = bytes.iter().position(|&byte| byte == 0)? as u64 + 1;
        let literal = (length == size).then(|| self.text_there(address));
        Some((literal.flatten()?, before))
    }

    /// The edit that says in a comment, in the readable view, which literal of
    /// one character or none starts at the `address` that ends at `end`. It
    /// does not say that it is meant: `f(a, a + 4)` is the end of the array
    /// before it. Of an argument [`Self::meant_strings`] decides on that:
    /// `passed` gives its line, whether the constant is all of it, not one of
    /// a choice, and whether it is in place of a null pointer.
    fn note_literal(
        &self,
        address: u64,
        text: &str,
        end: usize,
        passed: Option<(usize, bool, bool)>,
        out: &mut Vec<LineEdit>,
    ) {
        if self.neighbours.is_some_and(|world| world.readable())
            && !text[end..].starts_with(" /* ")
            && let Some((literal, before)) = self.short_literal(address)
        {
            let digits = text[..end].trim_end_matches(|c: char| c.is_ascii_hexdigit());
            let start = digits.len() - "&g_".len();
            let shown = format!("{} /* {literal} */", &text[start..end]);
            let noted = own::replace(out, text, start, end, shown, "string");
            if let Some((line, argument, default)) = passed.filter(|_| noted) {
                self.noted_strings.borrow_mut().push(Noted {
                    line,
                    at: (start, end),
                    address,
                    literal,
                    argument,
                    default,
                    before,
                });
            }
        }
    }

    /// Shows the constants [`Self::note_literal`] kept as their literals. A
    /// symbol says how many bytes the literal has, and nothing ends at its
    /// address; or another literal does, the constant is in place of a null
    /// pointer, and the function has no address in that literal, whose end it
    /// would be. All of a function's uses of an address are shown so, or none:
    /// `h->n = "6"; id("6") == h->n` compares one object with itself.
    pub(super) fn meant_strings(
        &self,
        lines: &[SourceLine],
        function: &[SourceLine],
        edits: &mut [Vec<LineEdit>],
    ) {
        const CAST: &str = "(uint64_t)";
        let mut noted = self.noted_strings.take();
        noted.sort_by_key(|noted| (noted.address, noted.line, noted.at));
        noted.dedup_by_key(|noted| (noted.address, noted.line, noted.at));
        if function.len() != lines.len() {
            return;
        }
        for uses in noted.chunk_by(|one, other| one.address == other.address) {
            // However the text has the address, in a comment too.
            let (address, before) = (uses[0].address, uses[0].before);
            let digits = format!("{address:x}");
            let said = lines.iter().map(|line| line.text.matches(&digits).count());
            if said.sum::<usize>() != uses.len() {
                continue;
            }
            let within = |places: std::ops::Range<u64>| {
                (lines.iter().flat_map(|line| &line.tokens)).any(|token| {
                    matches!(token.entity, Some(EntityRef::Address { address: at })
                        if places.contains(&at))
                })
            };
            // `f("a", "a" + 1)`: the end of the literal, or what is behind its
            // NUL, is one with its start.
            let size = globals::short_literal(self.set, address).map_or(0, |(size, _)| size);
            let part = |at: u64| {
                let digits = format!("{at:x}");
                lines.iter().any(|line| line.text.contains(&digits))
            };
            if within(address + 1..address + size + 1) || (address + 1..=address + size).any(part) {
                continue;
            }
            let meant = match before {
                Before::Nothing => true,
                Before::Literal(start) => {
                    uses.iter().all(|noted| noted.default) && !within(start..address)
                }
                Before::Unknown => false,
            };
            if !meant {
                continue;
            }
            for noted in uses {
                let (text, edits) = (&lines[noted.line].text, &mut edits[noted.line]);
                let (start, end) = noted.at;
                if !edits.iter().any(|edit| (edit.start, edit.end) == noted.at) {
                    continue;
                }
                // The literal has the type the conversion gives the address.
                let typed = (edits.iter())
                    .find(|edit| edit.end == start && edit.text == "(const char *)")
                    .map(|edit| edit.start);
                let number = (noted.argument && text[..start].ends_with(CAST))
                    .then(|| start - CAST.len())
                    .filter(|_| !edits.iter().any(|edit| edit.end == start));
                let from = typed.or(number).unwrap_or(start);
                own::replace(edits, text, from, end, noted.literal.clone(), "string");
            }
        }
    }

    /// The edits that show the constants `span` of `text` is, or chooses, as
    /// strings: a `char *` stands there, which is read up to its NUL where
    /// `ends`; else see [`Self::note_literal`]. An address whose comment has
    /// the string stays: something compares it, or may read on behind the NUL.
    fn strings_of(&self, text: &str, span: (usize, usize), ends: bool, out: &mut Vec<LineEdit>) {
        let mut values = Vec::new();
        arms(text, span, 0, &mut values);
        let whole = values.len() == 1;
        for (start, end) in values {
            let value = &text[start..end];
            if [" /* \"", " /* L\""]
                .iter()
                .any(|said| text[end..].starts_with(said))
            {
                continue;
            }
            // The arms of a choice stay the numbers they are.
            let literal = match placeholder(value) {
                Some(address) if ends => self.text_there(address),
                Some(address) => {
                    let place = value_place(text, start, end, "", ["", ""]);
                    let default = matches!(place, Some(ValuePlace::NullsDefault { .. }));
                    let passed = self.line_index.map(|line| (line, whole, default));
                    self.note_literal(address, text, end, passed, out);
                    continue;
                }
                None if whole => cast_literal(value).map(str::to_owned),
                None => None,
            };
            if let Some(literal) = literal {
                let cast = if whole || !value.starts_with("(uint64_t)") {
                    ""
                } else {
                    "(uint64_t)"
                };
                own::replace(out, text, start, end, format!("{cast}{literal}"), "string");
            }
        }
    }

    /// The edits that pass the constant `&g_5000` of the call whose callee's
    /// name ends at `after` to a `char *` parameter of `signature` as the
    /// string there. An argument is matched to its parameter as
    /// [`Self::bool_arguments`] does.
    pub(super) fn string_arguments(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        out: &mut Vec<LineEdit>,
    ) {
        if !matches!(self.abi.name, "sysv-x86_64" | "win64")
            || self.hidden_return(signature) != Ok(None)
            || !["&g_", "(uint64_t)\""]
                .iter()
                .any(|form| text[after..].contains(form))
        {
            return;
        }
        let positional = self.abi.name == "win64";
        let Some(spans) = self.listed_arguments(text, after) else {
            return;
        };
        let mut integers = 0usize;
        for (index, (_, ty)) in signature.params.iter().enumerate() {
            let place = if positional { index } else { integers };
            if !positional {
                if integer_class(ty, &self.abi, &self.resolvers, 0) {
                    integers += 1;
                } else if matches!(
                    self.strip(ty),
                    Ty::Base {
                        encoding: Encoding::Float,
                        ..
                    }
                ) {
                    continue;
                } else {
                    // An aggregate's places are its classification's.
                    return;
                }
            }
            if !self.points_to_char(ty) {
                continue;
            }
            let Some(&span) = spans.get(place) else {
                return;
            };
            // The stored text holds back a string beside a larger number. A
            // format has text and conversions up to its NUL, whatever is
            // counted beside it.
            let (from, to) = bare(text, span);
            if signature.variadic
                && index + 1 == signature.params.len()
                && let Some(address) = placeholder(&text[from..to])
                && let Some(literal) = self.text_there(address)
                && let said = format!(" /* {literal} */")
                && text[to..].starts_with(&said)
                && conversions(&literal).is_some_and(|conversions| !conversions.is_empty())
            {
                own::replace(out, text, from, to + said.len(), literal, "string");
                continue;
            }
            self.given_string(text, span, ty, (&spans, signature));
            self.strings_of(text, span, false, out);
        }
        // After the `...` of a function, what its format reads as `%s`.
        let fixed = signature.params.len();
        if !positional || !signature.variadic || !globals::names_every(self.set) {
            return;
        }
        let format = fixed
            .checked_sub(1)
            .filter(|&last| self.points_to_char(&signature.params[last].1))
            .and_then(|last| spans.get(last))
            .and_then(|&span| {
                let (from, to) = bare(text, span);
                let format = &text[from..to];
                match placeholder(format) {
                    Some(address) => conversions(&self.text_there(address)?),
                    None => conversions(format),
                }
            });
        for (&span, string) in spans.iter().skip(fixed).zip(format.unwrap_or_default()) {
            // It reads up to the NUL, or less.
            if string {
                self.strings_of(text, span, true, out);
            }
        }
    }

    /// See the module's comment. `signature` is the function's own.
    pub(super) fn default_strings(
        &self,
        lines: &[SourceLine],
        signature: Option<&Signature>,
        edits: &mut [Vec<LineEdit>],
    ) {
        // A function without debug information may use a constant that has
        // none either, and so no name.
        let Some(signature) = signature else {
            return;
        };
        if !lines.iter().any(|line| line.text.contains("&g_")) {
            return;
        }
        let returned = (signature.ret.as_ref()).is_some_and(|ty| self.points_to_char(ty));
        let char_variable =
            |name: &str| (self.vars.get(name)).is_some_and(|var| self.points_to_char(&var.ty));
        for (index, line) in lines.iter().enumerate() {
            let text = line.text.as_str();
            if !text.contains("(uint64_t)&g_") {
                continue;
            }
            let code = code_ranges(text);
            for (start, cast) in text.match_indices("(uint64_t)&g_") {
                if !in_code(&code, start) {
                    continue;
                }
                let end = start + cast.len();
                let digits = text[end..].bytes().take_while(u8::is_ascii_hexdigit);
                let end = end + digits.count();
                let Some(address) = placeholder(&text[start..end]) else {
                    continue;
                };
                let near = |index: usize| lines.get(index).map_or("", |line| line.text.trim());
                let above = near(index.wrapping_sub(1));
                let below = [near(index + 1), near(index + 2)];
                let Some(place) = value_place(text, start, end, above, below) else {
                    continue;
                };
                let string = match place {
                    ValuePlace::NullsDefault { value } => {
                        returned && text.trim_start().starts_with("return ") || char_variable(value)
                    }
                    ValuePlace::Given { target } => char_variable(target),
                    // Every value of it is text.
                    ValuePlace::Value { target } => {
                        char_variable(target) && self.number_pointers.contains(target)
                    }
                    ValuePlace::Returned => returned,
                    ValuePlace::Other => false,
                };
                if !string {
                    continue;
                }
                // What a variable or a result is compared with is not known.
                let default = matches!(place, ValuePlace::NullsDefault { .. });
                let passed =
                    (default && is_argument(text, (start, end))).then_some((index, false, true));
                self.note_literal(address, text, end, passed, &mut edits[index]);
            }
        }
    }
}

/// Whether the constant at `span` of `text` is an argument of a call by name,
/// or one a choice that is an argument may give: `f(a, (p != 0 ? p : &g_5000))`.
fn is_argument(text: &str, span: (usize, usize)) -> bool {
    let code = code_ranges(text);
    text[..span.0].match_indices('(').any(|(open, _)| {
        let name = |c: char| c.is_ascii_alphanumeric() || "_:.->~".contains(c);
        let callee = &text[text[..open].trim_end_matches(name).len()..open];
        // `__rol(p, 3)` computes with it, `_InterlockedExchange64(&g, p)` stores it.
        let call = callee.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            && !matches!(
                callee,
                "if" | "while" | "for" | "switch" | "return" | "sizeof"
            )
            && !callee.starts_with("__")
            && !callee.starts_with("_Interlocked");
        call && in_code(&code, open)
            && call_arguments(text, open).is_some_and(|spans| {
                let around = spans
                    .iter()
                    .find(|given| given.0 <= span.0 && span.1 <= given.1);
                // `f(v2 = p != 0 ? p : &g_5000)` gives it to a variable too.
                let around = around.filter(|given| !text[given.0..given.1].contains(" = "));
                around.is_some_and(|&given| {
                    let mut values = Vec::new();
                    arms(text, given, 0, &mut values);
                    values.contains(&span)
                })
            })
    })
}

/// How the text has an address as a value.
#[derive(Debug, PartialEq)]
enum ValuePlace<'t> {
    /// In place of `value`, a null pointer.
    NullsDefault {
        value: &'t str,
    },
    /// To a variable, in place of a null pointer.
    Given {
        target: &'t str,
    },
    Returned,
    /// To a variable, otherwise.
    Value {
        target: &'t str,
    },
    /// An argument.
    Other,
}

/// How `text`, between the line `above` and those `below`, has the address at
/// `start..end` as a value; `None` where it reads what is there or computes
/// with it.
fn value_place<'t>(
    text: &'t str,
    start: usize,
    end: usize,
    above: &str,
    below: [&str; 2],
) -> Option<ValuePlace<'t>> {
    let (before, after) = (&text[..start], &text[end..]);
    let ends = [";", ")", ",", " :", " /*"]
        .iter()
        .any(|end| after.starts_with(end));
    if !ends || before.ends_with("*)") && !before.ends_with(" *)") {
        return None;
    }
    // `return /*?*/ (uint64_t)&g_5000`, `(uint8_t *)(uint64_t)&g_5000`.
    let before = before.strip_suffix("/*?*/ ").unwrap_or(before);
    let before = ["(uint8_t *)", "(char *)", "(const char *)"]
        .iter()
        .find_map(|cast| before.strip_suffix(cast))
        .unwrap_or(before);
    let word = |c: char| c.is_ascii_alphanumeric() || "_.->[]".contains(c);
    // `v1 != 0 ? v1 : ..`, `v1 == 0 ? .. : v1`.
    if let Some(before) = before.strip_suffix(" : ") {
        let value = &before[before.trim_end_matches(word).len()..];
        let null = !value.is_empty() && before.ends_with(&format!("{value} != 0 ? {value}"));
        return Some(if null {
            ValuePlace::NullsDefault { value }
        } else {
            ValuePlace::Other
        });
    }
    if let Some(before) = before.strip_suffix(" == 0 ? ") {
        let value = &before[before.trim_end_matches(word).len()..];
        let rest = after
            .strip_prefix(" : ")
            .and_then(|after| after.strip_prefix(value));
        let null = !value.is_empty() && rest.is_some_and(|rest| !rest.starts_with(word));
        return Some(if null {
            ValuePlace::NullsDefault { value }
        } else {
            ValuePlace::Other
        });
    }
    if let Some(before) = before.strip_suffix(" = ") {
        // `if (v1 == 0) v1 = ..;`, or in the arm of that test; and `if (v1 ==
        // 0) { v2 = ..; } else { v2 = name(v1);`.
        let tested = |text: &str| -> Option<String> {
            let (condition, _) = text.trim().strip_prefix("if (")?.split_once(") ")?;
            let value = condition.strip_suffix(" == 0")?;
            (!value.is_empty() && value.chars().all(word)).then(|| value.to_owned())
        };
        let target = &before[before.trim_end_matches(word).len()..];
        let given = |value: String| {
            let of_it = |rest: &str| {
                rest.match_indices(value.as_str()).any(|(at, _)| {
                    !rest[..at].ends_with(word) && !rest[at + value.len()..].starts_with(word)
                })
            };
            value == target
                || below[0] == "} else {"
                    && (below[1].strip_prefix(target))
                        .and_then(|rest| rest.strip_prefix(" = "))
                        .is_some_and(of_it)
        };
        let guarded = !target.is_empty()
            && if before.trim() == target {
                tested(above).is_some_and(given)
            } else {
                tested(before).is_some_and(|value| value == target)
            };
        return Some(if guarded {
            ValuePlace::Given { target }
        } else {
            ValuePlace::Value { target }
        });
    }
    if before.ends_with("return ") {
        return Some(ValuePlace::Returned);
    }
    (before.ends_with(" ? ") || before.ends_with(", ") || before.ends_with('('))
        .then_some(ValuePlace::Other)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn default(text: &str, above: &str, below: [&str; 2]) -> bool {
        let start = text.find("(uint64_t)&g_5000").unwrap();
        let end = start + "(uint64_t)&g_5000".len();
        matches!(
            value_place(text, start, end, above, below),
            Some(ValuePlace::NullsDefault { .. } | ValuePlace::Given { .. })
        )
    }

    #[test]
    fn what_stands_for_a_null_pointer_is_its_default() {
        let none = ["", ""];
        for text in [
            "    v2 = v1 != 0 ? v1 : (uint64_t)&g_5000;",
            "    f(1, (p->name != 0 ? p->name : (uint64_t)&g_5000));",
            "    f((v1 == 0 ? (uint64_t)&g_5000 : v1));",
            "    if (v1 == 0) v1 = (uint64_t)&g_5000;",
        ] {
            assert!(default(text, "", none), "{text}");
        }
        let set = "        v2 = (uint64_t)&g_5000;";
        assert!(default(set, "    if (v2 == 0) {", none));
        assert!(default(
            set,
            "if (v1 == 0) {",
            ["} else {", "v2 = name_of(v1);"]
        ));
        // The first bytes of two constants copied from, by a number's value.
        assert!(!default(
            set,
            "if (v1 == 0) {",
            ["} else {", "v2 = (uint64_t)&g_6000;"]
        ));
        assert!(!default(
            set,
            "if (v1 == 0) {",
            ["} else {", "v2 = name_of(v11);"]
        ));
        assert!(!default(set, "", none));
        for text in [
            "    v2 = v1 != 0 ? v3 : (uint64_t)&g_5000;",
            "    v2 = v11 != 0 ? v1 : (uint64_t)&g_5000;",
            "    v2 = v1 == 0 ? (uint64_t)&g_5000 : v11;",
            "    if (v1 == 0) v2 = (uint64_t)&g_5000;",
            "    v2 = v1 != 0 ? v1 : (uint64_t)&g_5000 + v3;",
        ] {
            assert!(!default(text, "", none), "{text}");
        }
    }

    #[test]
    fn a_constant_that_a_call_is_given_is_an_argument() {
        for (text, given) in [
            ("    f(1, (v1 != 0 ? v1 : (uint64_t)&g_5000));", true),
            (
                "    v2 = f(v1 != 0 ? v1 : (uint64_t)&g_5000, 3) == v3;",
                true,
            ),
            (
                "    if (C::f((v1 == 0 ? (uint64_t)&g_5000 : v1)) == 0) {",
                true,
            ),
            ("    v2 = v1 != 0 ? v1 : (uint64_t)&g_5000;", false),
            ("    return v1 != 0 ? v1 : (uint64_t)&g_5000;", false),
            ("    if ((v1 != 0 ? v1 : (uint64_t)&g_5000) == v2) {", false),
            ("    f((v1 != 0 ? v1 : (uint64_t)&g_5000) == v2);", false),
            ("    f(v2 - (v1 != 0 ? v1 : (uint64_t)&g_5000), 1);", false),
            ("    f(v2 = v1 != 0 ? v1 : (uint64_t)&g_5000);", false),
            (
                "    v2 = __rol((v1 != 0 ? v1 : (uint64_t)&g_5000), 3);",
                false,
            ),
            (
                "    _InterlockedExchange64(&g_6000, (v1 != 0 ? v1 : (uint64_t)&g_5000));",
                false,
            ),
            (
                "    v2 = (uint64_t)(v1 != 0 ? v1 : (uint64_t)&g_5000);",
                false,
            ),
        ] {
            let start = text.find("(uint64_t)&g_5000").unwrap();
            let span = (start, start + "(uint64_t)&g_5000".len());
            assert_eq!(is_argument(text, span), given, "{text}");
        }
    }

    #[test]
    fn a_read_of_the_constant_is_no_value() {
        for text in [
            "    v2 = *(uint64_t*)(uint64_t)&g_5000;",
            "    v2 = v1 + (uint64_t)&g_5000;",
            "    v2 = *(uint8_t*)(v1 + (uint64_t)&g_5000);",
            "    v2 = (uint64_t)&g_5000 + v1;",
        ] {
            let start = text.find("(uint64_t)&g_5000").unwrap();
            let end = start + "(uint64_t)&g_5000".len();
            assert!(
                value_place(text, start, end, "", ["", ""]).is_none(),
                "{text}"
            );
        }
    }

    #[test]
    fn a_format_says_what_its_arguments_are() {
        let of = |text: &str| conversions(text);
        assert_eq!(
            of(r#""%s %ls %hs %S %ws""#).unwrap(),
            [true, false, true, false, false]
        );
        assert_eq!(of(r#""%-*s%% %.*s""#).unwrap(), [false, true, false, true]);
        assert_eq!(
            of(r#""%I64d %lld %5.2f %s\n""#).unwrap(),
            [false, false, false, true]
        );
        assert_eq!(of(r#""100%""#), None);
        assert_eq!(of(r#""%y %s""#), None);
        assert_eq!(of(r#"L"%s""#), None);
        assert_eq!(of("v1"), None);
        use Taken::{Doubtful, Float, Integer, Text, Wide};
        assert_eq!(
            taken(r#""%s %I64d %ls %-5.2f %p""#).unwrap(),
            [Text, Wide, Wide, Float, Wide]
        );
        assert_eq!(
            taken(r#""%ld %I32u %hhx %lld %zu %Ix %S %c""#).unwrap(),
            [Integer, Integer, Integer, Wide, Wide, Wide, Wide, Integer]
        );
        assert_eq!(taken(r#""%*d""#).unwrap(), [Doubtful, Integer]);
        assert_eq!(taken(r#""100% done""#).unwrap(), [Doubtful]);
        assert_eq!(taken(r#""%d%n""#).unwrap(), [Integer, Doubtful]);
        assert_eq!(taken(r#""%2$s %1$s""#), None);
        assert_eq!(taken(r#""%Z""#), None);
        assert_eq!(taken(r#""100%% %%d""#).unwrap(), []);
    }

    #[test]
    fn the_values_of_a_choice_are_found() {
        let of = |text: &str| -> Vec<String> {
            let mut out = Vec::new();
            arms(text, (0, text.len()), 0, &mut out);
            out.iter()
                .map(|&(from, to)| text[from..to].to_owned())
                .collect()
        };
        assert_eq!(of(" &g_5000 /* \"ab\" */"), ["&g_5000"]);
        assert_eq!(
            of("(v1 != 0 ? v1 : (uint64_t)&g_5000)"),
            ["v1", "(uint64_t)&g_5000"]
        );
        assert_eq!(
            of("a ? f(b ? c : d) : e ? g : h"),
            ["f(b ? c : d)", "g", "h"]
        );
        assert_eq!(of("\"a ? b : c\""), ["\"a ? b : c\""]);
        assert_eq!(of("(v1)[2] + (v2)"), ["(v1)[2] + (v2)"]);
    }

    #[test]
    fn a_literal_is_one_whole() {
        assert_eq!(cast_literal(r#"(uint64_t)"a\"b""#), Some(r#""a\"b""#));
        assert_eq!(cast_literal(r#"(uint64_t)"a" + "b""#), None);
        assert_eq!(cast_literal(r#""a""#), None);
        assert_eq!(placeholder("(uint64_t)&g_5000"), Some(0x5000));
        assert_eq!(placeholder("&g_5000 + 4"), None);
        assert_eq!(placeholder("&g_name"), None);
    }
}
