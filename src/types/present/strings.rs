//! Strings the set's types say are strings, where the text has an address.
//!
//! * [`Context::string_arguments`]: a constant passed to a `char *` parameter
//!   is the string the image holds there, `f("0")`. The text alone leaves
//!   out what so few bytes, or the byte before them, do not show to be text.
//! * [`Context::compared_literals`]: `p != (uint64_t)"server"` is `p !=
//!   "server"` where `p` is a `char *`: C compares two pointers as it does the
//!   numbers they convert to.
//! * [`Context::default_strings`]: `v1 != 0 ? v1 : (uint64_t)&g_5000` is `v1 !=
//!   0 ? v1 : (uint64_t)""`. Where a PDB names every variable, a constant
//!   without a name that stands for a null pointer is a string literal.

use super::*;
use crate::decompile::guesses::{code_ranges, in_code};
use crate::decompile::literals::{StringWindow, string_literal};

/// The most bytes of a string shown whole.
const MAX_BYTES: usize = 200;

/// The address `&g_5000`, or `(uint64_t)&g_5000`, is.
fn placeholder(text: &str) -> Option<u64> {
    let text = text.strip_prefix("(uint64_t)").unwrap_or(text);
    let digits = text.strip_prefix("&g_")?;
    let hexadecimal = digits.bytes().all(|byte| byte.is_ascii_hexdigit());
    (hexadecimal.then(|| u64::from_str_radix(digits, 16).ok()))?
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

    /// The literal of the string at `address`, which something reads as one:
    /// printable text up to a NUL in memory nothing writes. `None` where the
    /// set names the address, and where nothing shows that one character or
    /// none is a string.
    fn string_there(&self, address: u64) -> Option<String> {
        if self.enclosing(address).is_some() || self.global_label(address).is_some() {
            return None;
        }
        let (mut text, previous) = self.neighbours?.string_at(address, MAX_BYTES)?;
        let textual = |byte: &u8| matches!(byte, 0x20..=0x7e | b'\t' | b'\n' | b'\r');
        // So few bytes are a string's after the end of one, or in one, whose
        // tail the linker shares, or where the set would name anything else.
        let starts = text.len() >= 2
            || previous.is_none_or(|byte| byte == 0 || textual(&byte))
            || globals::names_every(self.set);
        if !text.iter().all(|byte| textual(byte)) || !starts {
            return None;
        }
        text.push(0);
        let window = StringWindow {
            bytes: text,
            previous: Some(0),
            pure: true,
            wide: false,
        };
        let literal = string_literal(&window, address)?;
        literal.truncated.is_none().then_some(literal.text)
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
            let Some(&(from, to)) = spans.get(place) else {
                return;
            };
            let argument = text[from..to].trim();
            let start = to - text[from..to].trim_start().len();
            let literal = match placeholder(argument) {
                Some(address) => self.string_there(address),
                None => cast_literal(argument).map(str::to_owned),
            };
            if let Some(literal) = literal {
                out.push(LineEdit {
                    start,
                    end: start + argument.len(),
                    was: argument.to_owned(),
                    text: literal,
                    kind: "string",
                });
            }
        }
        // After the `...` of a function the address of data without a name is
        // a string's: a number is passed itself, an object by its name.
        if !positional || !signature.variadic || !globals::names_every(self.set) {
            return;
        }
        for &(from, to) in spans.iter().skip(signature.params.len()) {
            let argument = text[from..to].trim();
            let start = to - text[from..to].trim_start().len();
            if let Some(literal) = placeholder(argument).and_then(|at| self.string_there(at)) {
                out.push(LineEdit {
                    start,
                    end: start + argument.len(),
                    was: argument.to_owned(),
                    text: literal,
                    kind: "string",
                });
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
        let returned = signature
            .ret
            .as_ref()
            .is_some_and(|ty| self.points_to_char(ty));
        // Where each address is a value, and whether it is a string's.
        let mut found: HashMap<u64, (Vec<(usize, usize, usize)>, bool)> = HashMap::new();
        let mut read: HashSet<u64> = HashSet::new();
        for (index, line) in lines.iter().enumerate() {
            let text = line.text.as_str();
            if !text.contains("&g_") {
                continue;
            }
            let code = code_ranges(text);
            for (at, _) in text.match_indices("&g_") {
                if !in_code(&code, at) {
                    continue;
                }
                let end = at + "&g_".len();
                let digits = text[end..].bytes().take_while(u8::is_ascii_hexdigit);
                let end = end + digits.count();
                let start = text[..at]
                    .strip_suffix("(uint64_t)")
                    .map_or(at, |before| before.len());
                let Some(address) = placeholder(&text[start..end]) else {
                    continue;
                };
                let near = |index: usize| lines.get(index).map_or("", |line| line.text.trim());
                let above = near(index.wrapping_sub(1));
                let below = [near(index + 1), near(index + 2)];
                match value_place(text, start, end, above, below) {
                    Some(place) if start < at => {
                        let (places, string) = found.entry(address).or_default();
                        places.push((index, start, end));
                        *string |= match place {
                            ValuePlace::NullsDefault => true,
                            ValuePlace::Returned => returned,
                            ValuePlace::Other => false,
                        };
                    }
                    // An argument may be read as anything, and says nothing.
                    Some(_) => {}
                    None => {
                        read.insert(address);
                    }
                }
            }
        }
        for (address, (places, string)) in found {
            if !string || read.contains(&address) {
                continue;
            }
            let Some(literal) = self.string_there(address) else {
                continue;
            };
            for (index, start, end) in places {
                let text = lines[index].text.as_str();
                let shown = format!("(uint64_t){literal}");
                own::replace(&mut edits[index], text, start, end, shown, "string");
            }
        }
    }
}

/// How the text has an address as a value.
enum ValuePlace {
    /// In place of a null pointer.
    NullsDefault,
    Returned,
    /// An argument, or a value of a variable.
    Other,
}

/// How `text`, between the line `above` and those `below`, has the address at
/// `start..end` as a value; `None` where it reads what is there or computes
/// with it.
fn value_place(
    text: &str,
    start: usize,
    end: usize,
    above: &str,
    below: [&str; 2],
) -> Option<ValuePlace> {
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
            ValuePlace::NullsDefault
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
            ValuePlace::NullsDefault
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
            ValuePlace::NullsDefault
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
            Some(ValuePlace::NullsDefault)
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
    fn a_literal_is_one_whole() {
        assert_eq!(cast_literal(r#"(uint64_t)"a\"b""#), Some(r#""a\"b""#));
        assert_eq!(cast_literal(r#"(uint64_t)"a" + "b""#), None);
        assert_eq!(cast_literal(r#""a""#), None);
        assert_eq!(placeholder("(uint64_t)&g_5000"), Some(0x5000));
        assert_eq!(placeholder("&g_5000 + 4"), None);
        assert_eq!(placeholder("&g_name"), None);
    }
}
