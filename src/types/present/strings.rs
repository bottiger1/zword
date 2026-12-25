//! Strings the set's types say are strings, where the text has an address.
//!
//! * [`Context::string_arguments`]: what stands for a null pointer passed to a
//!   `char *` parameter, `f(p != 0 ? p : (uint64_t)"")`, and what a format
//!   reads with `%s`, is the string the image holds there. Any other constant
//!   passed there stays an address, `f(&g_5000 /* "0" */)`.
//! * [`Context::default_strings`]: `v1 != 0 ? v1 : (uint64_t)&g_5000` is `v1 !=
//!   0 ? v1 : (uint64_t)""` where `v1` is a `char *`.
//!
//! The type of the place says that it takes characters of one byte: the bytes
//! `A\0\0\0` are `"A"` or `L"A"`. It says neither that a literal starts there,
//! `f(p, p + 5)`, nor that it ends at the first NUL, `f("a\0b", n)`. So an
//! address is a literal only where a format reads it with `%s`, up to its NUL,
//! or where it is no end of anything, a null's default or a result, and a PDB
//! has the symbol of a literal of that size there.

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

    /// The literal of the printable text from `address` up to a NUL, in memory
    /// nothing writes: what reads up to the NUL there reads the same of it.
    /// `None` where the set names the address.
    fn text_there(&self, address: u64) -> Option<String> {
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
    /// says that one of that size and of `char` is there.
    fn short_literal(&self, address: u64) -> Option<String> {
        let size = globals::short_literal(self.set, address)?;
        let (bytes, _) = self.neighbours?.string_at(address, 2)?;
        let length = bytes.iter().position(|&byte| byte == 0)? as u64 + 1;
        (length == size).then(|| self.text_there(address)).flatten()
    }

    /// The edits that show the constants `span` of `text` is, or chooses, as
    /// strings: a `char *` stands there, which is read up to its NUL where
    /// `ends`. Else only a null's default is a literal: what starts at an
    /// argument's address may follow the array whose end is meant. Its text
    /// is a comment then, in the readable view. An address whose comment has the string stays: something
    /// compares it, or may read on behind the NUL.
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
                    let literal = self.short_literal(address);
                    let place = value_place(text, start, end, "", [""; 2]);
                    let default = matches!(place, Some(ValuePlace::NullsDefault { .. }));
                    if !default && self.neighbours.is_some_and(|world| world.readable()) {
                        if let Some(literal) = literal {
                            let shown = format!("{value} /* {literal} */");
                            own::replace(out, text, start, end, shown, "string");
                        }
                        continue;
                    }
                    literal.filter(|_| default)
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
        let Some(spans) = call_arguments(text, after) else {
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
                    ValuePlace::Returned => returned,
                    ValuePlace::Other => false,
                };
                if !string {
                    continue;
                }
                if let Some(literal) = self.short_literal(address) {
                    let shown = format!("(uint64_t){literal}");
                    own::replace(&mut edits[index], text, start, end, shown, "string");
                }
            }
        }
    }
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
