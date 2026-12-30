//! `if (c) { v = a; } else { v = b; }` as `v = c ? a : b;` in the readable
//! view, and as `T v = c ? a : b;` where the text can declare `v` there.
//!
//! Both run the same things in the same order. What may differ is the value:
//! `?:` first converts what it chose to one type for both arms, so that
//! `c ? i : u` makes a negative `i` a large number where a wider `v` would
//! have got the negative one. The arms are therefore of one type as the text
//! spells it, or one of them is a constant the other's type holds. An arm
//! whose type the text does not show (a member, a call) goes only with a
//! constant that every type it can have there holds.
//!
//! The lines stay where a comment stands in or between the arms, where the
//! conditional would be long or hold another one, and beside a second `if` of
//! the same condition, which a reader takes in as one choice of two values.

use std::collections::BTreeMap;

use super::guesses::{closing, code_ranges, ident_byte, identifier_places};
use super::truth::{header, masked};
use super::unread_text::mentions;

/// No longer than this, its indentation aside.
const LONGEST: usize = 100;

/// Writes the choices of the text `lines` as conditional expressions. `joined`
/// gets one more for a variable where two of its assignments become one.
pub(super) fn apply(lines: &mut Vec<String>, joined: &mut BTreeMap<String, usize>) {
    let Some(header) = header(lines) else {
        return;
    };
    let mut at = header + 1;
    while at + 4 < lines.len() {
        if let Some(line) = chosen(lines, header, at) {
            if let Some((name, _)) = assignment(&lines[at + 1]) {
                *joined.entry(name.to_owned()).or_default() += 1;
            }
            lines.splice(at..at + 5, [line]);
            if declare_there(lines, header, at) {
                continue;
            }
        }
        at += 1;
    }
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The conditional assignment for the five lines from `at`.
fn chosen(lines: &[String], header: usize, at: usize) -> Option<String> {
    let deep = indent(&lines[at]);
    let condition = condition(&lines[at])?;
    let inner = |line: &str, text: &str| indent(line) == deep && line.trim_start() == text;
    if !inner(&lines[at + 2], "} else {") || !inner(&lines[at + 4], "}") {
        return None;
    }
    let (name, first) = assignment(&lines[at + 1])?;
    let (other, second) = assignment(&lines[at + 3])?;
    // One value whatever the condition says is no choice.
    if name != other
        || first == second
        || [at + 1, at + 3]
            .iter()
            .any(|&arm| indent(&lines[arm]) <= deep)
    {
        return None;
    }
    // `if (c) { ... } else { ... }` beside it on the same condition.
    let same = |line: &String| indent(line) == deep && self::condition(line) == Some(condition);
    let before = (header + 1..at).rev().take_while(|&line| {
        indent(&lines[line]) > deep || ["}", "} else {"].contains(&lines[line].trim_start())
    });
    let start = before.last().unwrap_or(at);
    if lines.get(at + 5).is_some_and(same)
        || start < at && lines[at - 1].trim_start() == "}" && same(&lines[start.max(1) - 1])
    {
        return None;
    }
    let code = String::from_utf8(masked(condition)).ok()?;
    if code.contains('?') || has_assignment(&code) {
        return None;
    }
    let types = Types { lines, header };
    if !agree(types.declared(name)?, types.of(first), types.of(second)) {
        return None;
    }
    let text = format!("{name} = {condition} ? {first} : {second};");
    (text.len() <= LONGEST).then(|| format!("{}{text}", &lines[at][..deep]))
}

/// The condition of `if (...) {`.
fn condition(line: &str) -> Option<&str> {
    let text = line.trim_start();
    let inside = text.strip_prefix("if (")?.strip_suffix(") {")?;
    let close = closing(text, 3, &code_ranges(text))?;
    (close == text.len() - 3).then_some(inside)
}

/// Whether `code` changes something it names.
fn has_assignment(code: &str) -> bool {
    let bytes = code.as_bytes();
    code.contains("++")
        || code.contains("--")
        || code.match_indices('=').any(|(at, _)| {
            bytes.get(at + 1) != Some(&b'=')
                && !(at > 0 && matches!(bytes[at - 1], b'=' | b'!'))
                && !(at > 0 && matches!(bytes[at - 1], b'<' | b'>'))
        })
        || code.contains("<<=")
        || code.contains(">>=")
}

/// `name = value;`, the one statement of the line, without a comment, with no
/// choice or assignment in the value.
fn assignment(line: &str) -> Option<(&str, &str)> {
    let text = line.trim_start().strip_suffix(';')?;
    let (name, value) = text.split_once(" = ")?;
    let code = String::from_utf8(masked(text)).ok()?;
    let plain = !name.is_empty()
        && !name.as_bytes()[0].is_ascii_digit()
        && name.bytes().all(ident_byte)
        && !text.contains("/*")
        && !text.contains("//")
        && !code.contains([';', '?', '{'])
        && !has_assignment(&code[name.len() + 3..]);
    plain.then_some((name, value))
}

/// What the text shows of the type of a value.
#[derive(Debug, Clone, PartialEq)]
enum Shown {
    /// An integer of this many bits.
    Integer {
        signed: bool,
        bits: u32,
    },
    /// An integer constant, with the type C gives it.
    Constant {
        value: u64,
        signed: bool,
        bits: u32,
    },
    Float,
    Double,
    FloatConstant,
    DoubleConstant,
    /// A string literal.
    Text,
    /// A structure, a pointer or an enumeration, as it is spelled.
    Other(String),
    Unknown,
}

struct Types<'t> {
    lines: &'t [String],
    header: usize,
}

impl Types<'_> {
    /// The type the function declares its variable or parameter `name` with.
    fn declared(&self, name: &str) -> Option<Shown> {
        spelled(&self.spelling(name)?)
    }

    fn spelling(&self, name: &str) -> Option<String> {
        let header = &self.lines[self.header];
        let list = header.strip_suffix(") {").unwrap_or(header);
        let mut found: Vec<String> = Vec::new();
        for line in &self.lines[self.header + 1..] {
            if !mentions(line, name) {
                continue;
            }
            let code = String::from_utf8(masked(line)).ok()?;
            for statement in code.split(';') {
                found.extend(declaration_of(statement, name));
            }
        }
        if found.is_empty() {
            let code = String::from_utf8(masked(list)).ok()?;
            let open = code.find('(')?;
            let mut depth = 0;
            let mut from = open + 1;
            for (at, byte) in code.bytes().enumerate().skip(open + 1) {
                match byte {
                    b'(' | b'<' | b'[' => depth += 1,
                    b')' | b'>' | b']' => depth -= 1,
                    b',' if depth == 0 => {
                        found.extend(declaration_of(&code[from..at], name));
                        from = at + 1;
                    }
                    _ => {}
                }
            }
            found.extend(declaration_of(&code[from..], name));
        }
        // Declared in two blocks: one spelling for both.
        let first = found.first()?.clone();
        found.iter().all(|one| *one == first).then_some(first)
    }

    /// The type of the expression `text`.
    fn of(&self, text: &str) -> Shown {
        self.typed(text.trim()).unwrap_or(Shown::Unknown)
    }

    fn typed(&self, text: &str) -> Option<Shown> {
        if let Some(constant) = constant(text) {
            return Some(constant);
        }
        let ranges = code_ranges(text);
        if text.starts_with('"') {
            let code = masked(text);
            let whole = code.len() > 1 && !code[1..code.len() - 1].contains(&b' ');
            return (whole && ranges.len() < 2 && text.ends_with('"')).then_some(Shown::Text);
        }
        if text.bytes().all(ident_byte) {
            return self.declared(text);
        }
        // Nothing but one operand: a space outside every bracket parts two.
        let mut depth = 0;
        let code = masked(text);
        for (at, byte) in code.iter().enumerate() {
            match byte {
                b'(' | b'[' => depth += 1,
                b')' | b']' => depth -= 1,
                b' ' if depth == 0 => return self.computed(text, &code, at),
                _ => {}
            }
        }
        // `p[2]` and `*p` of a pointer the function declares.
        let element = match text.strip_prefix('*') {
            Some(pointer) if pointer.bytes().all(ident_byte) => Some(pointer),
            Some(_) => None,
            None => text.split_once('[').and_then(|(name, index)| {
                (index.ends_with(']') && !index[..index.len() - 1].contains(['[', ']']))
                    .then_some(name)
            }),
        };
        if let Some(pointer) = element.filter(|name| name.bytes().all(ident_byte)) {
            return pointed(&self.spelling(pointer)?).and_then(spelled);
        }
        if let Some(rest) = text.strip_prefix('*') {
            let close = closing(rest, 0, &code_ranges(rest))?;
            let ty = rest.strip_prefix('(')?.get(..close - 1)?;
            // `*(T*)p[2]` is not what `(T*)p` points to.
            return pointed(ty).and_then(spelled);
        }
        if text.starts_with('(') {
            let close = closing(text, 0, &ranges)?;
            if close + 1 == text.len() {
                return self.typed(&text[1..close]);
            }
            let ty = &text[1..close];
            let next = code[close + 1];
            return (type_name(ty) && !matches!(next, b'.' | b'-' | b'[')).then(|| spelled(ty))?;
        }
        None
    }

    /// The type of `a + b`, both integers the text shows the types of.
    fn computed(&self, text: &str, code: &[u8], space: usize) -> Option<Shown> {
        let mut parts = Vec::new();
        let (mut from, mut at) = (0, space);
        loop {
            parts.push(&text[from..at]);
            let sign = code
                .get(at + 1)
                .filter(|_| code.get(at + 2) == Some(&b' '))?;
            if !b"+-*&|^/%".contains(sign) {
                return None;
            }
            from = at + 3;
            let mut depth = 0;
            let next = (from..code.len()).find(|&at| {
                match code[at] {
                    b'(' | b'[' => depth += 1,
                    b')' | b']' => depth -= 1,
                    _ => {}
                }
                depth == 0 && code[at] == b' '
            });
            match next {
                Some(next) => at = next,
                None => break,
            }
        }
        parts.push(&text[from..]);
        let mut all: Option<(bool, u32)> = None;
        for part in parts {
            let (signed, bits) = match self.typed(part)? {
                Shown::Integer { signed, bits } | Shown::Constant { signed, bits, .. } => {
                    (signed, bits)
                }
                _ => return None,
            };
            all = Some(common(all.unwrap_or((true, 32)), (signed, bits)));
        }
        let (signed, bits) = all?;
        Some(Shown::Integer { signed, bits })
    }
}

/// The type `statement` declares `name` with, if it does: `uint32_t v1, *v2`.
fn declaration_of(statement: &str, name: &str) -> Option<String> {
    let statement = statement.trim_start();
    let left = statement.split(" = ").next()?.trim_end();
    if [
        "return ",
        "extern ",
        "goto ",
        "case ",
        "static ",
        "volatile ",
    ]
    .iter()
    .any(|word| left.starts_with(word))
    {
        return None;
    }
    // The type ends before the first name.
    let mut depth = 0;
    let first = left
        .char_indices()
        .find(|&(_, c)| {
            match c {
                '<' | '(' => depth += 1,
                '>' | ')' => depth -= 1,
                _ => {}
            }
            depth == 0 && c == ','
        })
        .map_or(left.len(), |(at, _)| at);
    let start = left[..first].rfind([' ', '*'])? + 1;
    let base = left[..start].trim_end_matches(['*', ' ']);
    if !type_name(base) {
        return None;
    }
    let stars = |piece: &str| piece.matches('*').count();
    let pieces = std::iter::once(&left[base.len()..first]).chain(
        left.get(first + 1..)
            .into_iter()
            .flat_map(|rest| rest.split(',')),
    );
    for piece in pieces {
        let piece = piece.trim();
        if piece.trim_start_matches(['*', ' ']) == name {
            return Some(format!("{base}{}", "*".repeat(stars(piece))));
        }
    }
    None
}

/// Whether `text` is a type and no expression.
fn type_name(text: &str) -> bool {
    let base = text.trim_end_matches(['*', ' ']);
    let base = base.strip_prefix("const ").unwrap_or(base);
    integer(base).is_some()
        || matches!(base, "float" | "double" | "void" | "bool")
        || ["struct ", "enum ", "union "]
            .iter()
            .any(|word| base.starts_with(word))
}

/// Signedness and bits of an integer type.
fn integer(name: &str) -> Option<(bool, u32)> {
    Some(match name {
        "bool" => (false, 1),
        "uint8_t" | "unsigned char" => (false, 8),
        "int8_t" | "char" | "signed char" => (true, 8),
        "uint16_t" | "unsigned short" => (false, 16),
        "int16_t" | "short" => (true, 16),
        "uint32_t" | "unsigned int" => (false, 32),
        "int32_t" | "int" => (true, 32),
        "uint64_t" | "unsigned long long" => (false, 64),
        "int64_t" | "long long" => (true, 64),
        _ => return None,
    })
}

fn spelled(ty: &str) -> Option<Shown> {
    let ty = ty.trim();
    let stars = ty.matches('*').count();
    let base = ty.trim_end_matches(['*', ' ']);
    if stars > 0 {
        return Some(Shown::Other(format!("{base} {}", "*".repeat(stars))));
    }
    let base = base.strip_prefix("const ").unwrap_or(base);
    Some(match base {
        "float" => Shown::Float,
        "double" => Shown::Double,
        "void" => return None,
        _ => match integer(base) {
            Some((signed, bits)) => Shown::Integer { signed, bits },
            None => Shown::Other(base.to_owned()),
        },
    })
}

/// What the pointer type `ty` points to.
fn pointed(ty: &str) -> Option<&str> {
    type_name(ty)
        .then(|| ty.trim_end().strip_suffix('*').map(str::trim_end))
        .flatten()
}

fn constant(text: &str) -> Option<Shown> {
    match text {
        "true" | "false" => {
            let value = u64::from(text == "true");
            return Some(Shown::Constant {
                value,
                signed: true,
                bits: 32,
            });
        }
        _ => {}
    }
    let digits = text.strip_suffix('u').unwrap_or(text);
    let unsigned = digits.len() < text.len();
    if !text.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let (value, hexadecimal) = match digits.strip_prefix("0x") {
        Some(hex) => (u64::from_str_radix(hex, 16).ok(), true),
        None => (digits.parse().ok(), false),
    };
    if let Some(value) = value {
        let signs = !unsigned;
        let (signed, bits) = match value {
            0..=0x7fff_ffff => (signs, 32),
            0x8000_0000..=0xffff_ffff if hexadecimal || unsigned => (false, 32),
            0..=0x7fff_ffff_ffff_ffff => (signs, 64),
            _ => (false, 64),
        };
        return Some(Shown::Constant {
            value,
            signed,
            bits,
        });
    }
    let (number, float) = match text.strip_suffix('f') {
        Some(number) => (number, true),
        None => (text, false),
    };
    (number.contains('.') && number.parse::<f64>().is_ok()).then_some(match float {
        true => Shown::FloatConstant,
        false => Shown::DoubleConstant,
    })
}

/// The type C computes with for two integers.
fn common(a: (bool, u32), b: (bool, u32)) -> (bool, u32) {
    let promoted = |(signed, bits): (bool, u32)| match bits {
        0..=31 => (true, 32),
        _ => (signed, bits),
    };
    let (a, b) = (promoted(a), promoted(b));
    match a.1.cmp(&b.1) {
        std::cmp::Ordering::Less => b,
        std::cmp::Ordering::Greater => a,
        std::cmp::Ordering::Equal => (a.0 && b.0, a.1),
    }
}

/// Whether `target` gets the same from `c ? a : b` as from the assignment of
/// the one chosen.
fn agree(target: Shown, a: Shown, b: Shown) -> bool {
    use Shown::*;
    let real = matches!(target, Float | Double);
    match (a, b) {
        (Unknown, Unknown) => false,
        (Unknown, known) | (known, Unknown) => match known {
            // Any number holds it, and it is the null pointer. `0u` would
            // take the sign from an `int`.
            Constant {
                value: 0,
                signed: true,
                bits: 32,
            } => !real,
            // A pointer goes with no other integer; where the variable holds
            // no address, the other arm is none.
            Constant { value, .. } => {
                value <= 1 << 24 && matches!(target, Integer { bits: 2..=32, .. })
            }
            FloatConstant => target == Float,
            _ => false,
        },
        (Constant { .. }, Constant { .. }) if !matches!(target, Integer { .. }) => false,
        (a @ (Integer { .. } | Constant { .. }), b @ (Integer { .. } | Constant { .. })) => {
            let ty = |shown: &Shown| match *shown {
                Integer { signed, bits } | Constant { signed, bits, .. } => (signed, bits),
                _ => (false, 0),
            };
            if !matches!(a, Constant { .. }) && !matches!(b, Constant { .. }) {
                return ty(&a) == ty(&b);
            }
            let (signed, bits) = common(ty(&a), ty(&b));
            let holds = |shown: &Shown| match *shown {
                Constant { value, .. } => value <= u64::MAX >> (64 - bits + u32::from(signed)),
                Integer {
                    signed: from,
                    bits: size,
                } => size < bits && (signed || !from) || size == bits && signed == from,
                _ => false,
            };
            holds(&a) && holds(&b)
                || matches!(target, Integer { bits: wanted, .. } if wanted <= bits)
        }
        (Float | FloatConstant, Float | FloatConstant)
        | (Double | DoubleConstant, Double | DoubleConstant) => real,
        (Text, Text) => pointer_to_text(&target),
        (Text, Other(ty)) | (Other(ty), Text) => {
            pointer_to_text(&target) && pointer_to_text(&Other(ty))
        }
        (Text, Constant { value: 0, .. }) | (Constant { value: 0, .. }, Text) => {
            pointer_to_text(&target)
        }
        (Other(ty), Constant { value: 0, .. }) | (Constant { value: 0, .. }, Other(ty)) => {
            ty.ends_with('*')
        }
        (Other(a), Other(b)) => a == b,
        _ => false,
    }
}

fn pointer_to_text(shown: &Shown) -> bool {
    matches!(shown, Shown::Other(ty) if ty == "const char *" || ty == "char *")
}

/// Declares the variable the line `at` gives a value on that line, where
/// nothing outside the rest of its block names it. Whether a line before it is
/// gone.
fn declare_there(lines: &mut Vec<String>, header: usize, at: usize) -> bool {
    let deep = indent(&lines[at]);
    let Some((name, _)) = lines[at].trim_start().split_once(" = ") else {
        return false;
    };
    let name = name.to_owned();
    // `T v, *w;`
    let places: Vec<usize> = (header + 1..lines.len())
        .filter(|&line| line != at && mentions(&lines[line], &name))
        .collect();
    let Some((&from, uses)) = places.split_first() else {
        return false;
    };
    let text = lines[from].trim_start().to_owned();
    let end = (at + 1..lines.len())
        .find(|&line| indent(&lines[line]) < deep)
        .unwrap_or(lines.len());
    if from > at
        || mentions(&lines[header], &name)
        || !uses.iter().all(|line| (at..end).contains(line))
        || identifier_places(&lines[at], &name, &code_ranges(&lines[at])).len() != 1
        || !text.ends_with(';')
        || text.contains(['=', '(', '<', '/', '['])
        || text.starts_with("extern ")
        || text.starts_with("static ")
        || text.matches(';').count() != 1
        // A jump past it would come from where the value was another.
        || lines[at..end].iter().any(|line| line.trim_end().ends_with(':'))
        || lines[at - 1].trim_end().ends_with(':')
        // C++ lets no `case` after it in the same `switch` jump past it.
        || lines.get(end).is_some_and(|line| line.trim_end().ends_with(':'))
    {
        return false;
    }
    let Some(ty) = declaration_of(text.trim_end_matches(';'), &name) else {
        return false;
    };
    let base = ty.trim_end_matches('*').to_owned();
    let stars = ty.len() - base.len();
    let names = &text[base.len()..text.len() - 1];
    let kept: Vec<&str> = names
        .split(',')
        .map(str::trim)
        .filter(|piece| piece.trim_start_matches('*') != name)
        .collect();
    let declared = format!("{base} {}", "*".repeat(stars));
    if indent(&lines[from]) > deep || lines[at].len() - deep + declared.len() > LONGEST + 20 {
        return false;
    }
    lines[at].insert_str(deep, &declared);
    if kept.is_empty() {
        lines.remove(from);
        true
    } else {
        let start = indent(&lines[from]);
        lines[from] = format!("{}{base} {};", " ".repeat(start), kept.join(", "));
        false
    }
}
