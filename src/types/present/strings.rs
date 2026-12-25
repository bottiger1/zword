//! Strings the set's types say are strings, where the text has an address.
//!
//! * [`Context::string_arguments`]: a constant passed to a `char *` parameter
//!   is the string the image holds there, `f("0")`. The text alone leaves
//!   out what so few bytes, or the byte before them, do not show to be text.
//! * [`Context::compared_literals`]: `p != (uint64_t)"server"` is `p !=
//!   "server"` where `p` is a `char *`: C compares two pointers as it does the
//!   numbers they convert to.
//! * [`Context::default_strings`]: `v1 != 0 ? v1 : (uint64_t)&g_5000` is `v1 !=
//!   0 ? v1 : (uint64_t)""` where `v1` is a `char *`. Where a PDB names every
//!   variable, a constant without a name there is a string literal.
//!
//! The type of the place says that it takes characters of one byte: the bytes
//! `A\0\0\0` are `"A"` or `L"A"`. A literal ends at its NUL: where a call that
//! takes the constant takes a number that may count more bytes, or more of
//! the constant follows, it stays an address ([`literals::goes_on`]).

use super::*;
use crate::decompile::guesses::{code_ranges, in_code};
use crate::decompile::literals::{self, StringWindow, string_literal};

/// The address `&g_5000`, or `(uint64_t)&g_5000`, is.
fn placeholder(text: &str) -> Option<u64> {
    let text = text.strip_prefix("(uint64_t)").unwrap_or(text);
    let digits = text.strip_prefix("&g_")?;
    let hexadecimal = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    (hexadecimal.then(|| u64::from_str_radix(digits, 16).ok()))?
}

/// `text` without the spaces around it, a comment behind it and parentheses
/// around all of it, as a span.
fn bare(text: &str, (mut from, mut to): (usize, usize)) -> (usize, usize) {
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
fn arms(text: &str, span: (usize, usize), depth: usize, out: &mut Vec<(usize, usize)>) {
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

/// The numbers a list of `text` has, `f(p, 5)`, which may count something.
fn numbers_listed(text: &str, counts: &mut Vec<u64>) {
    for item in text.split(['(', ',', ')']) {
        let item = item.split("/*").next().unwrap_or(item).trim();
        let item = item.trim_end_matches(['u', 'l']);
        let number = match item.strip_prefix("0x") {
            Some(digits) => u64::from_str_radix(digits, 16).ok(),
            None => item.parse().ok(),
        };
        counts.extend(number);
    }
}

/// The conversions of the `printf` format literal `text` starts with, one for
/// each argument it takes: whether it is `%s` for characters of one byte.
/// `None` where it has one no C library knows.
fn conversions(text: &str) -> Option<Vec<bool>> {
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
        while let Some(c) = rest.next_if(|c| "-+ #0123456789.*'".contains(*c)) {
            if c == '*' {
                out.push(false);
            }
        }
        let mut size = String::new();
        while let Some(c) = rest.next_if(|c| "hlLqjztwI".contains(*c)) {
            size.push(c);
            if c == 'I' {
                while rest
                    .next_if(|c| matches!(c, '3' | '2' | '6' | '4'))
                    .is_some()
                {}
            }
        }
        match rest.next()? {
            's' => out.push(matches!(size.as_str(), "" | "h")),
            c if "diouxXcCSpneEfFgGaA".contains(c) => out.push(false),
            _ => return None,
        }
    }
    Some(out)
}

/// The length of the string literal `text` starts with.
fn literal_length(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = 1;
    while *bytes.get(at)? != b'"' {
        at += if bytes[at] == b'\\' { 2 } else { 1 };
    }
    Some(at + 1)
}

/// The literal of `(uint64_t)"server"`, the cast left out.
fn cast_literal(text: &str) -> Option<&str> {
    text.strip_prefix("(uint64_t)").filter(|literal| {
        literal.starts_with('"') && literal_length(literal) == Some(literal.len())
    })
}

impl Context<'_> {
    /// Whether `ty` is a pointer to plain `char`, `const` or not.
    fn points_to_char(&self, ty: &Ty) -> bool {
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

    /// The literal of the string at `address`, where a `char *` stands, beside
    /// `counts` in a call: printable text up to a NUL in memory nothing
    /// writes. `None` where the set names the address, and where nothing shows
    /// that one character or none is a string, or that it ends there.
    fn string_there(&self, address: u64, counts: &[u64]) -> Option<String> {
        if self.enclosing(address).is_some() || self.global_label(address).is_some() {
            return None;
        }
        let (mut text, previous) = self
            .neighbours?
            .string_at(address, literals::BESIDE_BYTES)?;
        let textual = |byte: &u8| matches!(byte, 0x20..=0x7e | b'\t' | b'\n' | b'\r');
        let length = text.iter().position(|&byte| byte == 0)? + 1;
        // So few bytes are a string's after the end of one, or in one, whose
        // tail the linker shares, or where the set would name anything else.
        let starts = length > 2
            || previous.is_none_or(|byte| byte == 0 || textual(&byte))
            || globals::names_every(self.set);
        if !text[..length - 1].iter().all(textual) || !starts {
            return None;
        }
        let apart = self.abi.name == "win64";
        let whole = text.len() < literals::BESIDE_BYTES;
        if apart && literals::followed_on(&text, length, address)
            || literals::goes_on(&text, (length, 1), address, (whole, apart), counts)
        {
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

    /// The edits that show the constants `span` of `text` is, or chooses, as
    /// strings: a `char *` stands there. An address whose comment has the
    /// string stays: something compares it, or may read on behind the NUL,
    /// which nothing does of a `format`.
    fn strings_of(
        &self,
        text: &str,
        span: (usize, usize),
        counts: &[u64],
        format: bool,
        out: &mut Vec<LineEdit>,
    ) {
        let mut values = Vec::new();
        arms(text, span, 0, &mut values);
        let whole = values.len() == 1;
        for (start, end) in values {
            let value = &text[start..end];
            if !format
                && [" /* \"", " /* L\""]
                    .iter()
                    .any(|said| text[end..].starts_with(said))
            {
                continue;
            }
            // The arms of a choice stay the numbers they are.
            let literal = match placeholder(value) {
                Some(address) => self.string_there(address, counts),
                None if whole => cast_literal(value).map(str::to_owned),
                None => None,
            };
            if let Some(literal) = literal {
                // The comment that says which string is there is not needed.
                let said = format!(" /* {literal} */");
                let end = end
                    + if text[end..].starts_with(&said) {
                        said.len()
                    } else {
                        0
                    };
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
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        let mut counts = Vec::new();
        for &(from, to) in &spans {
            let (from, to) = bare(text, (from, to));
            // `(uint32_t)5`, `c ? 3 : 5`.
            numbers_listed(&text[from..to].replace(['?', ':'], ","), &mut counts);
        }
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
            // A format has text and conversions up to its NUL, whatever the
            // numbers beside it count.
            let format = signature.variadic
                && index + 1 == signature.params.len()
                && placeholder(&text[bare(text, span).0..bare(text, span).1])
                    .and_then(|address| self.string_there(address, &[]))
                    .and_then(|literal| conversions(&literal))
                    .is_some_and(|conversions| !conversions.is_empty());
            let counted: &[u64] = if format { &[] } else { &counts };
            self.strings_of(text, span, counted, format, out);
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
                    Some(address) => conversions(&self.string_there(address, &[])?),
                    None => conversions(format),
                }
            });
        for (&span, string) in spans.iter().skip(fixed).zip(format.unwrap_or_default()) {
            // It reads up to the NUL, or less.
            if string {
                self.strings_of(text, span, &[], false, out);
            }
        }
    }

    /// Whether the operand of a comparison `text` ends with (`before`), or
    /// starts with, is a variable the set says is a `char *`.
    fn compares_char(&self, text: &str, before: bool) -> bool {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        let name = if before {
            &text[text.trim_end_matches(word).len()..]
        } else {
            &text[..text.len() - text.trim_start_matches(word).len()]
        };
        let rest = if before {
            text[..text.len() - name.len()].trim_end()
        } else {
            text[name.len()..].trim_start()
        };
        let alone = if before {
            rest.ends_with(['(']) && !rest.ends_with("*(")
                || rest.ends_with("&&")
                || rest.ends_with("||")
        } else {
            rest.starts_with([')', ';']) || rest.starts_with("&&") || rest.starts_with("||")
        };
        alone && (self.vars.get(name)).is_some_and(|var| self.points_to_char(&var.ty))
    }

    /// See the module's comment.
    pub(super) fn compared_literals(&self, lines: &[SourceLine], edits: &mut [Vec<LineEdit>]) {
        const CAST: &str = "(uint64_t)";
        for (line, edits) in lines.iter().zip(edits) {
            let text = line.text.as_str();
            if !text.contains("(uint64_t)\"") {
                continue;
            }
            let code = code_ranges(text);
            for (start, _) in text.match_indices("(uint64_t)\"") {
                let literal = start + CAST.len();
                let Some(length) = in_code(&code, start)
                    .then(|| literal_length(&text[literal..]))
                    .flatten()
                else {
                    continue;
                };
                let end = literal + length;
                let before = text[..start].trim_end();
                let mut after = text[end..].trim_start();
                // `"server" /* 0x5000 */`: the comment stays.
                if let Some(comment) = after.strip_prefix("/*") {
                    let Some((_, rest)) = comment.split_once("*/") else {
                        continue;
                    };
                    after = rest.trim_start();
                }
                let compared = ["==", "!="].iter().any(|operator| {
                    before
                        .strip_suffix(operator)
                        .is_some_and(|before| self.compares_char(before.trim_end(), true))
                        || after
                            .strip_prefix(operator)
                            .is_some_and(|after| self.compares_char(after.trim_start(), false))
                });
                if compared {
                    let shown = text[literal..end].to_owned();
                    own::replace(edits, text, start, end, shown, "string");
                }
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
        if !lines.iter().any(|line| line.text.contains("&g_")) || !globals::names_every(self.set) {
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
                let (string, held) = match place {
                    ValuePlace::NullsDefault { value } => {
                        let given = returned && text.trim_start().starts_with("return ");
                        (given || char_variable(value), None)
                    }
                    ValuePlace::Given { target } => (char_variable(target), Some(target)),
                    ValuePlace::Returned => (returned, None),
                    ValuePlace::Other => (false, None),
                };
                if !string {
                    continue;
                }
                // What calls count that take it, here or by its variable.
                let mut counts = Vec::new();
                numbers_listed(text, &mut counts);
                if let Some(held) = held {
                    for line in lines.iter().filter(|line| has_word(&line.text, held)) {
                        numbers_listed(&line.text, &mut counts);
                    }
                }
                if let Some(literal) = self.string_there(address, &counts) {
                    let shown = format!("(uint64_t){literal}");
                    own::replace(&mut edits[index], text, start, end, shown, "string");
                }
            }
        }
    }
}

fn has_word(text: &str, name: &str) -> bool {
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    text.match_indices(name)
        .any(|(at, _)| !text[..at].ends_with(word) && !text[at + name.len()..].starts_with(word))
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
    /// An argument, or a value of a variable.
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
            ValuePlace::Other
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
