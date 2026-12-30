//! The body of a function under the parameter types its symbol gives.
//!
//! The stored text is spelled for the types the decompiler declares: under
//! `uint16_t *rdi` the member at byte 0x30 is `rdi[0x18]`, under
//! `uint64_t rdi` it is `*(uint16_t*)(rdi + 0x30)`. A declaration that says
//! `Item const* rdi` instead gives every index, sum and dereference another
//! unit, and an integer another sign. Each use the new type would change is
//! spelled here with the type it was printed for: `*(uint16_t*)((uint64_t)rdi
//! + 0x30)`. A reference's name is the object, so its address is `&rdi`.

use crate::types::operand;

/// One parameter of the declaration.
#[derive(Debug, Clone)]
pub(super) struct Param {
    pub name: String,
    /// The type the decompiler printed, which the body is spelled for.
    pub stored: String,
    /// The type the symbol gives, which the declaration shows.
    pub declared: String,
}

/// What C reads through a pointer, or holds in a value, of a type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Element {
    /// An integer of so many bytes.
    Integer(u64, bool),
    /// Anything else whose size the name gives (`float`, `T*`, `bool`).
    Sized(u64),
    /// A class, an enum, `void`: the unit is not known.
    Unknown,
}

impl Element {
    fn bytes(self) -> Option<u64> {
        match self {
            Element::Integer(bytes, _) | Element::Sized(bytes) => Some(bytes),
            Element::Unknown => None,
        }
    }
}

fn unqualified(mut spelled: &str) -> &str {
    loop {
        spelled = spelled.trim();
        let cut = ["const", "volatile", "restrict", "__restrict"]
            .iter()
            .find_map(|word| {
                spelled
                    .strip_suffix(word)
                    .filter(|rest| rest.ends_with([' ', '*', '&']))
                    .or_else(|| {
                        spelled
                            .strip_prefix(word)
                            .filter(|rest| rest.starts_with(' '))
                    })
            });
        match cut {
            Some(rest) => spelled = rest,
            None => return spelled,
        }
    }
}

/// `spelled` as an element; `long` is the size of a `long`.
fn element(spelled: &str, long: u64) -> Element {
    let spelled = unqualified(spelled);
    if spelled.ends_with('*') {
        return Element::Sized(8);
    }
    let (bytes, signed) = match spelled {
        "char" | "signed char" | "int8_t" => (1, true),
        "unsigned char" | "char8_t" | "uint8_t" => (1, false),
        "short" | "int16_t" => (2, true),
        "unsigned short" | "char16_t" | "uint16_t" => (2, false),
        "int" | "int32_t" => (4, true),
        "unsigned int" | "unsigned" | "char32_t" | "uint32_t" => (4, false),
        "long" => (long, true),
        "unsigned long" => (long, false),
        "long long" | "int64_t" => (8, true),
        "unsigned long long" | "uint64_t" => (8, false),
        "bool" => return Element::Sized(1),
        "float" => return Element::Sized(4),
        "double" => return Element::Sized(8),
        _ => return Element::Unknown,
    };
    Element::Integer(bytes, signed)
}

/// The type `spelled` points or refers to.
fn pointee(spelled: &str) -> Option<(&str, bool)> {
    let spelled = unqualified(spelled);
    if let Some(to) = spelled.strip_suffix('*') {
        return Some((to.trim_end(), false));
    }
    let to = spelled.strip_suffix('&')?;
    Some((to.strip_suffix('&').unwrap_or(to).trim_end(), true))
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// Where the parameter `name` stands in `code`.
fn places(code: &str, name: &str) -> Vec<usize> {
    code.match_indices(name)
        .map(|(at, _)| at)
        .filter(|&at| {
            let (before, after) = (&code[..at], &code[at + name.len()..]);
            !(before.ends_with(word)
                || after.starts_with(word)
                || before.ends_with("->")
                || before.ends_with('.') && !before.ends_with("..."))
        })
        .collect()
}

/// The first operator of `after`, when it writes what stands before it.
fn assigned(after: &str) -> Option<&str> {
    let after = after.trim_start();
    [
        "<<=", ">>=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "++", "--",
    ]
    .into_iter()
    .find(|operator| after.starts_with(operator))
    .or_else(|| (after.starts_with('=') && !after.starts_with("==")).then_some("="))
}

/// Whether `before` ends with a cast, and what it casts to.
fn cast(before: &str) -> Option<&str> {
    let open = before.strip_suffix(')')?;
    let from = open.rfind('(')?;
    let inner = &open[from + 1..];
    let keyword = open[..from].ends_with(word);
    let named = inner.ends_with('*')
        || inner.starts_with("struct ")
        || element(inner, 8) != Element::Unknown;
    (named && !keyword).then_some(inner)
}

/// The literal of an index, when it is one.
fn literal(index: &str) -> Option<u64> {
    let index = index.trim();
    match index.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok(),
        None => index.parse().ok(),
    }
}

/// The `]` that closes the `[` at `open`.
fn closing(code: &str, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (at, c) in code[open..].char_indices() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(open + at);
                }
            }
            _ => {}
        }
    }
    None
}

/// Whether C computes with the operand between `before` and `after`: it is
/// not the whole of an argument, of an assigned value or of a test.
fn computed(before: &str, after: &str) -> bool {
    let (before, after) = (before.trim_end(), after.trim_start());
    let left = before.ends_with(['+', '-', '*', '/', '%', '|', '^', '~', '&', '<', '>'])
        && !before.ends_with("&&")
        && !before.ends_with("||");
    let right = after.starts_with(['+', '-', '*', '/', '%', '|', '^', '&', '<', '>'])
        && !after.starts_with("&&")
        && !after.starts_with("||");
    left || right
}

/// Whether the body keeps the parameter as it came in: a name that is
/// written, or whose own address is taken, needs the type it was printed
/// with.
pub(super) fn only_read<'l>(mut lines: impl Iterator<Item = &'l str>, name: &str) -> bool {
    lines.all(|line| {
        let Some(code) = operand::code(line) else {
            return !line.contains(name);
        };
        places(&code, name).into_iter().all(|at| {
            let (before, after) = (&code[..at], &code[at + name.len()..]);
            // `*p = v` and `*(T*)p = v` write what it points to.
            (before.ends_with(['*', ')']) || assigned(after).is_none())
                && !before.ends_with("++")
                && !before.ends_with("--")
                && (!before.ends_with('&') || before.ends_with("&&"))
        })
    })
}

type Edit = (usize, usize, String);

/// What the use of the name of `param` at `at` of `code` becomes; `taken`
/// says what the parameter of a callee it is given to is.
fn spelled(code: &str, at: usize, param: &Param, taken: Option<&str>, long: u64) -> Option<Edit> {
    let end = at + param.name.len();
    let name = param.name.as_str();
    let (before, after) = (&code[..at], &code[end..]);
    let stored = param.stored.trim();
    let Some((to, reference)) = pointee(&param.declared) else {
        return value(before, after, param, taken, long).map(|text| (at, end, text));
    };
    let address = if reference {
        format!("&{name}")
    } else {
        name.to_owned()
    };
    let shown = element(to, long);
    let read = pointee(stored).map(|(to, _)| (to, element(to, 8)));
    if after.starts_with("->") {
        return Some((at, end, format!("(({stored}){address})")));
    }
    if let Some((spelling, read)) = read {
        let width = read.bytes();
        let same_unit = width.is_some() && width == shown.bytes();
        let both = matches!((read, shown), (Element::Integer(..), Element::Integer(..)));
        // The sign matters where the element is read, not where it is
        // written; what a cast to its own width or a narrower one reads is
        // the same either way.
        let sign = |before: &str, write: Option<&str>| match (read, shown) {
            (Element::Integer(_, a), Element::Integer(_, b)) if a == b => Some(false),
            _ if before.ends_with('&') && !before.ends_with("&&") => Some(false),
            (Element::Integer(bytes, _), _) => match write {
                Some(">>=" | "/=" | "%=") => None,
                Some(_) => Some(false),
                None => Some(!cast(before).is_some_and(
                    |to| matches!(element(to, long), Element::Integer(to, _) if to <= bytes),
                )),
            },
            _ => None,
        };
        if after.starts_with('[') {
            let close = closing(code, end)?;
            let rest = &code[close + 1..];
            if same_unit
                && both
                && let Some(sign) = sign(before, assigned(rest))
            {
                let text = match (sign, reference) {
                    (false, false) => return None,
                    (false, true) => format!("(&{name})"),
                    (true, false) => format!("({spelling}){name}"),
                    (true, true) => format!("({spelling})(&{name})"),
                };
                return Some((at, end, text));
            }
            let postfix = rest.starts_with(['[', '(', '.'])
                || rest.starts_with("->")
                || rest.starts_with("++")
                || rest.starts_with("--");
            let taken = before.ends_with('&') && !before.ends_with("&&");
            if !postfix
                && !taken
                && let Some(offset) =
                    literal(&code[end + 1..close]).and_then(|index| index.checked_mul(width?))
            {
                let text = if offset == 0 {
                    format!("*({spelling}*){address}")
                } else {
                    format!("*({spelling}*)((uint64_t){address} + {})", hex(offset))
                };
                return Some((at, close + 1, text));
            }
            return Some((at, end, format!("(({spelling}*){address})")));
        }
        if before.ends_with('*') {
            // The printer puts a space on both sides of a binary `*`.
            let star = at - 1;
            let write = assigned(after);
            if same_unit
                && both
                && let Some(sign) = sign(&code[..star], write)
            {
                return match (sign, reference) {
                    (false, false) => None,
                    (false, true) => Some((star, end, name.to_owned())),
                    (true, false) => Some((star, end, format!("({spelling})*{name}"))),
                    (true, true) => Some((star, end, format!("({spelling}){name}"))),
                };
            }
            return Some((star, end, format!("*({spelling}*){address}")));
        }
        if cast(before).is_none() && computed(before, after) {
            // A sum of the same unit, whose element a cast reads.
            let summed = before.ends_with("*)(")
                && (after.starts_with(" + ") || after.starts_with(" - "))
                && same_unit;
            let text = if summed {
                address
            } else {
                format!("({spelling}*){address}")
            };
            return (text != name).then_some((at, end, text));
        }
    } else if cast(before).is_none() && computed(before, after) {
        let bytes = !reference
            && shown.bytes() == Some(1)
            && before.ends_with("*)(")
            && (after.starts_with(" + ") || after.starts_with(" - "));
        return (!bytes).then(|| (at, end, format!("(uint64_t){address}")));
    }
    // The address alone, or an argument.
    let text = match taken.map(|taken| (taken, pointee(taken))) {
        Some((_, Some((object, true)))) if cast(before).is_none() => {
            let same = unqualified(object) == unqualified(to);
            match (reference, same) {
                (true, true) => name.to_owned(),
                (false, true) => format!("*{name}"),
                _ => format!("*({object}*){address}"),
            }
        }
        _ => address,
    };
    (text != name).then_some((at, end, text))
}

fn hex(value: u64) -> String {
    if value < 10 {
        value.to_string()
    } else {
        format!("{value:#x}")
    }
}

/// A parameter passed by value: None where the declared type reads the same.
fn value(
    before: &str,
    after: &str,
    param: &Param,
    taken: Option<&str>,
    long: u64,
) -> Option<String> {
    let stored = param.stored.trim();
    let (read, shown) = (element(stored, 8), element(&param.declared, long));
    let Element::Integer(width, _) = read else {
        return None;
    };
    if read == shown {
        return None;
    }
    let cast_text = || Some(format!("({stored}){}", param.name));
    let shown_width = shown.bytes().unwrap_or(0);
    if let Some(to) = cast(before) {
        let low = matches!(element(to, long), Element::Integer(bytes, _)
            if bytes <= width.min(shown_width));
        return if low { None } else { cast_text() };
    }
    if computed(before, after) || before.ends_with('[') {
        return cast_text();
    }
    // A test for zero, or for a constant no sign is read from.
    let constant = after
        .strip_prefix(" == ")
        .or_else(|| after.strip_prefix(" != "))
        .map(|rest| {
            let end = rest.find(|c| !word(c)).unwrap_or(rest.len());
            literal(&rest[..end]).is_some_and(|value| value < 0x80) && !computed("", &rest[end..])
        });
    match constant {
        Some(true) => return None,
        Some(false) => return cast_text(),
        None => {}
    }
    if width == 8 {
        // The register as it came in.
        return None;
    }
    let narrow = |ty: &str| matches!(element(ty, long), Element::Integer(bytes, _) if bytes <= shown_width.min(4));
    if taken.is_some_and(narrow) || before.ends_with('!') {
        return None;
    }
    // `uint32_t v1 = rsi;`
    let kept = before
        .strip_suffix(" = ")
        .and_then(|left| left.trim_start().split_once(' '))
        .is_some_and(|(ty, name)| narrow(ty) && name.chars().all(word));
    if kept && after == ";" {
        None
    } else {
        cast_text()
    }
}

/// `line` with every use of `params` spelled for the declared types; `taken`
/// gives the type of the callee's parameter the whole argument at a place goes
/// to, and `low` says whether only the low 32 bits of the register matter at
/// a place that names it alone (`Token::reads_low_register`).
pub(super) fn respell(
    line: &str,
    params: &[Param],
    long: u64,
    taken: impl Fn(usize) -> Option<String>,
    low: impl Fn(usize) -> bool,
) -> Option<String> {
    let code = operand::code(line)?;
    let mut edits: Vec<Edit> = Vec::new();
    for param in params {
        for at in places(&code, &param.name) {
            let wide = matches!(element(&param.declared, long), Element::Integer(4.., _));
            if wide && low(at) {
                continue;
            }
            edits.extend(spelled(&code, at, param, taken(at).as_deref(), long));
        }
    }
    if edits.is_empty() {
        return None;
    }
    edits.sort_by_key(|&(start, end, _)| (start, end));
    let mut out = line.to_owned();
    for (start, end, text) in edits.into_iter().rev() {
        out.replace_range(start..end, &text);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown(line: &str, stored: &str, declared: &str) -> String {
        let param = Param {
            name: "rdi".to_owned(),
            stored: stored.to_owned(),
            declared: declared.to_owned(),
        };
        respell(line, &[param], 8, |_| None, |_| false).unwrap_or_else(|| line.to_owned())
    }

    /// Each text on the right reads the same bytes under the declared type
    /// as the left one does under the type it was printed for.
    #[test]
    fn a_member_keeps_its_offset_under_the_type_of_the_symbol() {
        for (line, stored, declared, expected) in [
            // A class: no unit, so a cast says it.
            (
                "v = rdi[0x18];",
                "uint16_t *",
                "Item const*",
                "v = *(uint16_t*)((uint64_t)rdi + 0x30);",
            ),
            (
                "v = rdi[0];",
                "uint16_t *",
                "Item const*",
                "v = *(uint16_t*)rdi;",
            ),
            (
                "v = *rdi;",
                "uint16_t *",
                "Item const*",
                "v = *(uint16_t*)rdi;",
            ),
            (
                "v = rdi[i];",
                "uint16_t *",
                "Item const*",
                "v = ((uint16_t*)rdi)[i];",
            ),
            (
                "v = &rdi[3];",
                "uint16_t *",
                "Item const*",
                "v = &((uint16_t*)rdi)[3];",
            ),
            (
                "v = rdi[3][2];",
                "uint32_t **",
                "Item const*",
                "v = ((uint32_t **)rdi)[3][2];",
            ),
            (
                "f(rdi + 4 /* 0x20 bytes */);",
                "uint64_t *",
                "Reg*",
                "f((uint64_t*)rdi + 4 /* 0x20 bytes */);",
            ),
            (
                "v = rdi->field_30;",
                "struct s_1_1 *",
                "Item*",
                "v = ((struct s_1_1 *)rdi)->field_30;",
            ),
            (
                "v = *(uint8_t*)(rdi + 0x34);",
                "uint64_t",
                "Item const*",
                "v = *(uint8_t*)((uint64_t)rdi + 0x34);",
            ),
            (
                "v = *(uint8_t*)(w + rdi + 1);",
                "uint64_t",
                "Item const*",
                "v = *(uint8_t*)(w + (uint64_t)rdi + 1);",
            ),
            ("f(rdi, 4);", "uint64_t", "Item*", "f(rdi, 4);"),
            (
                "v = *(uint8_t*)rdi;",
                "uint64_t",
                "Item*",
                "v = *(uint8_t*)rdi;",
            ),
            (
                "if (rdi != 0 && w) return;",
                "uint64_t",
                "Item*",
                "if (rdi != 0 && w) return;",
            ),
            // Another unit, and the same one.
            (
                "v = *(uint64_t*)(rdi + 8);",
                "uint64_t",
                "unsigned int const*",
                "v = *(uint64_t*)((uint64_t)rdi + 8);",
            ),
            (
                "v = *(uint32_t*)(rdi + 8);",
                "uint64_t",
                "char const*",
                "v = *(uint32_t*)(rdi + 8);",
            ),
            (
                "v = rdi[3];",
                "uint16_t *",
                "unsigned short*",
                "v = rdi[3];",
            ),
            (
                "v = *(double*)(rdi + 2);",
                "uint64_t *",
                "double const*",
                "v = *(double*)(rdi + 2);",
            ),
            (
                "v = rdi[2];",
                "uint64_t *",
                "double const*",
                "v = *(uint64_t*)((uint64_t)rdi + 0x10);",
            ),
            // A `char` is signed, the byte read is not.
            (
                "v = rdi[3];",
                "uint8_t *",
                "char const*",
                "v = (uint8_t)rdi[3];",
            ),
            ("rdi[3] = 0;", "uint8_t *", "char*", "rdi[3] = 0;"),
            (
                "rdi[3] >>= 1;",
                "uint8_t *",
                "char*",
                "*(uint8_t*)((uint64_t)rdi + 3) >>= 1;",
            ),
            (
                "v = (int8_t)rdi[3];",
                "uint8_t *",
                "char const*",
                "v = (int8_t)rdi[3];",
            ),
            (
                "v = (uint32_t)rdi[3];",
                "uint8_t *",
                "char const*",
                "v = (uint32_t)(uint8_t)rdi[3];",
            ),
            // The object of a reference, and its address.
            (
                "v = rdi[3] + *rdi;",
                "uint64_t *",
                "unsigned long&",
                "v = (&rdi)[3] + rdi;",
            ),
            (
                "v = rdi[3];",
                "uint64_t *",
                "Item const&",
                "v = *(uint64_t*)((uint64_t)&rdi + 0x18);",
            ),
            (
                "v = rdi->field_8;",
                "struct s_1_1 *",
                "Item const&",
                "v = ((struct s_1_1 *)&rdi)->field_8;",
            ),
            (
                "v = *(uint8_t*)(rdi + 8);",
                "uint64_t",
                "Item&&",
                "v = *(uint8_t*)((uint64_t)&rdi + 8);",
            ),
            ("f(rdi);", "uint64_t", "Item&", "f(&rdi);"),
            // An integer of another sign or width.
            (
                "if (rdi > 5) return;",
                "uint32_t",
                "int",
                "if ((uint32_t)rdi > 5) return;",
            ),
            (
                "if (rdi == 5) return;",
                "uint32_t",
                "int",
                "if (rdi == 5) return;",
            ),
            (
                "v = (uint64_t)(int32_t)rdi;",
                "uint32_t",
                "int",
                "v = (uint64_t)(int32_t)rdi;",
            ),
            (
                "v = (uint64_t)rdi;",
                "uint32_t",
                "int",
                "v = (uint64_t)(uint32_t)rdi;",
            ),
            (
                "uint64_t v1 = rdi;",
                "uint32_t",
                "int",
                "uint64_t v1 = (uint32_t)rdi;",
            ),
            (
                "uint32_t v1 = rdi;",
                "uint32_t",
                "int",
                "uint32_t v1 = rdi;",
            ),
            ("v = rdi / 3;", "uint32_t", "unsigned int", "v = rdi / 3;"),
            // Text that only looks like the name.
            (
                "f(\"rdi + 1\", x->rdi); /* rdi[3] */",
                "uint16_t *",
                "Item*",
                "f(\"rdi + 1\", x->rdi); /* rdi[3] */",
            ),
        ] {
            assert_eq!(
                shown(line, stored, declared),
                expected,
                "{stored} -> {declared}"
            );
        }
    }

    #[test]
    fn an_argument_of_a_reference_is_the_object() {
        let param = |declared: &str| Param {
            name: "rdi".to_owned(),
            stored: "uint64_t".to_owned(),
            declared: declared.to_owned(),
        };
        let given = |declared: &str, taken: &str| {
            respell(
                "f(rdi);",
                &[param(declared)],
                8,
                |_| Some(taken.to_owned()),
                |_| false,
            )
            .unwrap_or_else(|| "f(rdi);".to_owned())
        };
        assert_eq!(given("Item&", "Item const&"), "f(rdi);");
        assert_eq!(given("Item*", "Item const&"), "f(*rdi);");
        assert_eq!(given("Item*", "Other&"), "f(*(Other*)rdi);");
        assert_eq!(given("Item&", "Item*"), "f(&rdi);");
    }

    #[test]
    fn a_written_parameter_keeps_its_type() {
        let read = |line: &str| only_read([line].into_iter(), "rdi");
        for line in [
            "if (a) rdi = v;",
            "rdi = v;",
            "rdi += 8;",
            "rdi++;",
            "--rdi;",
            "f(&rdi);",
        ] {
            assert!(!read(line), "{line}");
        }
        for line in [
            "if (rdi == v) x = rdi;",
            "a && rdi;",
            "*rdi = 1;",
            "*(uint8_t*)rdi = 1;",
            "rdi[3] = 1;",
            "xrdi = 1;",
        ] {
            assert!(read(line), "{line}");
        }
    }
}
