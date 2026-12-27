//! Where a value of a printed line goes: what C computes with it, read off
//! the printer's own spelling (a binary operator has a space on both sides,
//! a unary one none after it).

/// `text` with its comments and the contents of its string and character
/// literals blanked, byte for byte; `None` for one that does not end.
pub(crate) fn code(text: &str) -> Option<String> {
    let mut out = text.as_bytes().to_vec();
    let mut at = 0;
    while at < out.len() {
        let end = match out[at] {
            b'/' if out.get(at + 1) == Some(&b'*') => {
                let end = at + 2 + text.get(at + 2..)?.find("*/")? + 2;
                out[at..end].fill(b' ');
                end
            }
            b'/' if out.get(at + 1) == Some(&b'/') => {
                let end = out.len();
                out[at..end].fill(b' ');
                end
            }
            // A name's scope between quotes (`anonymous namespace').
            b'`' => {
                let mut open = 0;
                let mut close = at;
                loop {
                    match (out.get(close)?, out[close - usize::from(close > 0)]) {
                        (b'`', _) | (b'\'', b' ') => open += 1,
                        (b'\'', _) => open -= 1,
                        _ => {}
                    }
                    close += 1;
                    if open == 0 {
                        break close;
                    }
                }
            }
            quote @ (b'"' | b'\'') => {
                let mut close = at + 1;
                while *out.get(close)? != quote {
                    close += if out[close] == b'\\' { 2 } else { 1 };
                }
                out[at + 1..close].fill(b' ');
                close + 1
            }
            _ => at + 1,
        };
        at = end;
    }
    String::from_utf8(out).ok()
}

/// A binary operator at the top level of a group, by C's precedence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Operator<'t> {
    pub at: usize,
    pub text: &'t str,
}

pub(super) const MULTIPLY: i8 = 10;
pub(super) const ADD: i8 = 9;
pub(super) const SHIFT: i8 = 8;
pub(super) const RELATION: i8 = 7;
pub(super) const EQUALITY: i8 = 6;
pub(super) const AND: i8 = 5;
pub(super) const XOR: i8 = 4;
pub(super) const OR: i8 = 3;
pub(super) const BOTH: i8 = 2;
pub(super) const EITHER: i8 = 1;
pub(super) const CONDITION: i8 = 0;
pub(super) const ASSIGN: i8 = -1;
pub(super) const COMMA: i8 = -2;

impl Operator<'_> {
    pub fn end(&self) -> usize {
        self.at + self.text.len()
    }

    pub fn precedence(&self) -> i8 {
        match self.text {
            "*" | "/" | "%" => MULTIPLY,
            "+" | "-" => ADD,
            "<<" | ">>" => SHIFT,
            "<" | ">" | "<=" | ">=" => RELATION,
            "==" | "!=" => EQUALITY,
            "&" => AND,
            "^" => XOR,
            "|" => OR,
            "&&" => BOTH,
            "||" => EITHER,
            "?" | ":" => CONDITION,
            "," => COMMA,
            _ => ASSIGN,
        }
    }
}

/// The binary operators of `code[from..to]` outside every parenthesis and
/// bracket in it.
pub(super) fn operators(code: &str, from: usize, to: usize) -> Vec<Operator<'_>> {
    const SPELLED: [&str; 31] = [
        "<<=", ">>=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "<=", ">=", "==",
        "!=", "&&", "||", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "=", "?", ":",
    ];
    let mut found = Vec::new();
    let mut depth = 0usize;
    let bytes = code.as_bytes();
    let mut at = from;
    while at < to {
        match bytes[at] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => found.push(Operator {
                at,
                text: &code[at..at + 1],
            }),
            b' ' if depth == 0 => {
                if let Some(operator) = SPELLED.iter().find(|operator| {
                    code[at + 1..to]
                        .strip_prefix(**operator)
                        .is_some_and(|rest| rest.starts_with(' '))
                }) {
                    found.push(Operator {
                        at: at + 1,
                        text: &code[at + 1..at + 1 + operator.len()],
                    });
                    at += operator.len();
                }
            }
            _ => {}
        }
        at += 1;
    }
    found
}

/// The innermost parenthesis or bracket around `start..end`: where it opens
/// and closes. `Ok(None)` at the top level, `Err` where they do not match.
pub(super) fn enclosing(
    code: &str,
    start: usize,
    end: usize,
) -> Result<Option<(usize, usize)>, ()> {
    let bytes = code.as_bytes();
    let mut depth = 0usize;
    let mut open = None;
    for at in (0..start).rev() {
        match bytes[at] {
            b')' | b']' => depth += 1,
            b'(' | b'[' if depth == 0 => {
                open = Some(at);
                break;
            }
            b'(' | b'[' => depth -= 1,
            _ => {}
        }
    }
    let Some(open) = open else {
        return Ok(None);
    };
    depth = 0;
    for (at, byte) in bytes.iter().enumerate().skip(end) {
        match byte {
            b'(' | b'[' => depth += 1,
            b')' | b']' if depth == 0 => return Ok(Some((open, at))),
            b')' | b']' => depth -= 1,
            _ => {}
        }
    }
    Err(())
}

/// The conversion that stands right before `at` (`(uint32_t)`): where it
/// opens and the type it names.
pub(super) fn conversion(code: &str, at: usize) -> Option<(usize, &str)> {
    let inner = code[..at].strip_suffix(')')?;
    let (open, _) = enclosing(code, inner.len(), inner.len()).ok()??;
    Some((open, inner[open + 1..].trim()))
}

/// Whether `value` of [`code`] is the address of a constant or a variable
/// with a name, or a string literal, as a number or not: `(uint64_t)&g_5000`,
/// `&name[2].size`, `(uint64_t)"none"`.
pub(super) fn constant_address(value: &str) -> bool {
    let value = value.strip_prefix("(uint64_t)").unwrap_or(value);
    let place = value.strip_prefix('&').is_some_and(|place| {
        place.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && (place.chars()).all(|c| c.is_ascii_alphanumeric() || "_.:[]".contains(c))
    });
    // `code` blanks what a literal has between its quotes.
    let literal = (value
        .strip_prefix('"')
        .and_then(|rest| rest.strip_suffix('"')))
    .is_some_and(|inside| !inside.contains('"'));
    place || literal
}

/// The value `v1` of `v1 != 0 ? v1 : constant` or `v1 == 0 ? constant : v1`,
/// by [`constant_address`].
pub(super) fn null_default(value: &str) -> Option<&str> {
    let (test, arms) = value.split_once(" ? ")?;
    let (first, second) = arms.split_once(" : ")?;
    let (name, chosen, constant) = match test.strip_suffix(" != 0") {
        Some(name) => (name, first, second),
        None => (test.strip_suffix(" == 0")?, second, first),
    };
    (name == chosen.trim() && constant_address(constant.trim())).then_some(name)
}

/// The bytes of the integer type `spelling` names.
pub(super) fn integer(spelling: &str) -> Option<u64> {
    super::present::cast_size(spelling).filter(|_| spelling.contains("int"))
}

fn word_end(text: &str) -> bool {
    text.ends_with(|last: char| last.is_ascii_alphanumeric() || matches!(last, '_' | ')' | ']'))
}

/// Whether the statement `code` uses more than the low `bytes` bytes of the
/// value at `start..end` on its way out: as an address or an index, a shift
/// count, or an argument, before a conversion to an integer no wider. Its
/// low bits alone do not give the statement's then, however narrow the
/// place it stores to.
pub(super) fn used_whole(code: &str, mut start: usize, mut end: usize, bytes: u64) -> bool {
    for _ in 0..64 {
        while let Some((open, spelling)) = conversion(code, start) {
            match integer(spelling) {
                Some(width) if width <= bytes => return false,
                Some(_) => start = open,
                None => return true,
            }
        }
        let before = &code[..start];
        if before.ends_with(['*', '&']) || word_end(before) {
            return true;
        }
        if code[end..].starts_with(['[', '(', '.']) || code[end..].starts_with("->") {
            return true;
        }
        let Ok(group) = enclosing(code, start, end) else {
            return true;
        };
        let (from, to) = group.map_or((0, code.len()), |(open, close)| (open + 1, close));
        // The count of a shift: the term after a `<<` with only tighter
        // operators between.
        let all = operators(code, from, to);
        if all
            .iter()
            .rev()
            .filter(|operator| operator.at < start)
            .find(|operator| operator.precedence() <= SHIFT)
            .is_some_and(|operator| operator.precedence() == SHIFT)
        {
            return true;
        }
        let Some((open, close)) = group else {
            return false;
        };
        if code.as_bytes()[open] == b'[' {
            return true;
        }
        (start, end) = (open, close + 1);
    }
    true
}

/// Whether a pointer that steps by one byte, shown at `start..end` of
/// `code` where the text computes with its address as an unsigned integer
/// of `pointer_size` bytes, gives the text's value there in C.
///
/// Moved by an integer it stays a pointer, which C compares unsigned; no
/// other arithmetic takes a pointer. The difference of two pointers has the
/// same bits as the integers' but is signed: it must not reach an operator
/// that reads the sign (an order comparison, `/`, `%`, `>>`, a conversion
/// to floating point or to a wider integer) before an integer conversion or
/// a place takes its bits. `is_integer` says that an operand is shown as an
/// integer; what is subtracted counts as a pointer otherwise.
///
/// A sum of a pointer that leaves its object is not defined in C, and gcc
/// takes one as never null. So where it is a number to the text (tested,
/// compared with an integer, kept as one, or part of a longer sum with a
/// difference), it is one: only a sum that is an address, given to a
/// pointer, a callee or the caller, or compared with another pointer stays.
pub(super) fn pointer_stands(
    code: &str,
    mut start: usize,
    mut end: usize,
    pointer_size: u64,
    is_integer: &dyn Fn(&str) -> bool,
) -> bool {
    // The value so far is the difference of two pointers.
    let mut difference = false;
    // It moved by a constant, and by something else.
    let mut moved = false;
    let mut varied = false;
    let bits_taken = |difference: bool| !difference || pointer_size == 8;
    for _ in 0..64 {
        if let Some((_, spelling)) = conversion(code, start) {
            if spelling.starts_with('*') {
                // A call through a pointer: its argument.
                return bits_taken(difference);
            }
            return spelling.ends_with('*')
                || matches!(spelling, "bool" | "_Bool") && !(moved || varied || difference)
                || !varied
                    && integer(spelling)
                        .is_some_and(|bytes| !difference || !moved && bytes <= pointer_size);
        }
        let before = &code[..start];
        if before.ends_with(['-', '~']) {
            return false;
        }
        if before.ends_with('!') {
            return !(moved || varied || difference);
        }
        if before.ends_with(['*', '&']) || word_end(before) {
            return bits_taken(difference);
        }
        let Ok(group) = enclosing(code, start, end) else {
            return false;
        };
        let (from, to) = group.map_or((0, code.len()), |(open, close)| (open + 1, close));
        // A 128-bit value beside it would widen the difference.
        if code[from..to].contains("128_t") {
            return false;
        }
        let all = operators(code, from, to);
        // The operators `left..right` are inside the value so far.
        let mut right = all.partition_point(|operator| operator.at < start);
        let mut left = right;
        loop {
            let tightest = left
                .checked_sub(1)
                .into_iter()
                .chain((right < all.len()).then_some(right))
                .map(|index| all[index].precedence())
                .max();
            let Some(level) = tightest else {
                break;
            };
            let (inner_left, inner_right) = (left, right);
            while left > 0 && all[left - 1].precedence() >= level {
                left -= 1;
            }
            while right < all.len() && all[right].precedence() >= level {
                right += 1;
            }
            let run = || {
                (left..inner_left)
                    .chain(inner_right..right)
                    .filter(|&index| all[index].precedence() == level)
            };
            let spelled = |texts: &[&str]| run().any(|index| texts.contains(&all[index].text));
            match level {
                MULTIPLY => {
                    if !difference || spelled(&["/", "%"]) {
                        return false;
                    }
                }
                ADD => {
                    let mut minus = false;
                    for index in run() {
                        // The operand on the side away from the value.
                        let (from, to) = if index < inner_left {
                            let start = (0..index)
                                .rev()
                                .find(|&other| all[other].precedence() <= ADD)
                                .map_or(from, |other| all[other].end());
                            (start, all[index].at)
                        } else {
                            let end = (index + 1..all.len())
                                .find(|&other| all[other].precedence() <= ADD)
                                .map_or(to, |other| all[other].at);
                            (all[index].end(), end)
                        };
                        let term = code[from..to].trim().trim_end_matches(';');
                        let term = term.strip_prefix("return ").unwrap_or(term);
                        if number(term).is_some() {
                            moved = true;
                        } else if all[index].text == "-" && !is_integer(term) && !minus {
                            minus = true;
                        } else {
                            varied = true;
                        }
                    }
                    let differed = difference;
                    difference |= run().any(|index| {
                        if all[index].text != "-" {
                            return false;
                        }
                        if index + 1 == inner_left {
                            return true;
                        }
                        // What it subtracts, up to the next operator that
                        // binds no tighter.
                        let next = (index + 1..all.len())
                            .find(|&next| all[next].precedence() <= ADD)
                            .unwrap_or(all.len());
                        let term = &code[all[index].end()..all.get(next).map_or(to, |op| op.at)];
                        next == index + 1 && !is_integer(term.trim().trim_end_matches(';'))
                    });
                    varied |= differed || difference && moved;
                }
                SHIFT => {
                    if !difference || spelled(&[">>"]) {
                        return false;
                    }
                }
                RELATION | EQUALITY => {
                    let plain = !(moved || varied || difference);
                    // The other side, a pointer unless it is seen not to be.
                    let index = if inner_left > left {
                        inner_left - 1
                    } else {
                        inner_right
                    };
                    let (from, to) = if index < inner_left {
                        let start = (0..index)
                            .rev()
                            .find(|&other| all[other].precedence() <= level)
                            .map_or(from, |other| all[other].end());
                        (start, all[index].at)
                    } else {
                        let end = (index + 1..all.len())
                            .find(|&other| all[other].precedence() <= level)
                            .map_or(to, |other| all[other].at);
                        (all[index].end(), end)
                    };
                    let other = code[from..to].trim().trim_end_matches(';');
                    let other = other.strip_prefix("return ").unwrap_or(other);
                    let same =
                        number(other) != Some(0) && number(other).is_none() && !is_integer(other);
                    return !difference && (same || plain && level == EQUALITY);
                }
                BOTH | EITHER => return !(moved || varied || difference),
                AND | XOR | OR => {
                    if !difference {
                        return false;
                    }
                }
                CONDITION => {
                    if all.get(inner_right).is_some_and(|next| next.text == "?") {
                        return !(moved || varied || difference);
                    }
                }
                ASSIGN => {
                    let Some(assign) = inner_left.checked_sub(1).map(|index| &all[index]) else {
                        return true;
                    };
                    let place = code[from..assign.at].trim();
                    return match assign.text {
                        "=" => {
                            // Kept as a number: `uint64_t v1`, `v1`.
                            let number =
                                !place.contains('*') && (place.contains(' ') || is_integer(place));
                            !(number && (moved || varied))
                                && (!varied || place.contains('*') && !place.starts_with('*'))
                                && !place.starts_with("*(float")
                                && !place.starts_with("*(double")
                                && !place.starts_with("float ")
                                && !place.starts_with("double ")
                                && bits_taken(difference)
                        }
                        "/=" | "%=" | ">>=" => false,
                        _ => difference && bits_taken(difference),
                    };
                }
                _ => return bits_taken(difference),
            }
        }
        let Some((open, close)) = group else {
            return bits_taken(difference);
        };
        let head = code[..open].trim_end();
        if (moved || varied || difference)
            && (code.as_bytes()[open] == b'['
                || ["if", "while"].iter().any(|word| head.ends_with(word)))
        {
            return false;
        }
        if code.as_bytes()[open] == b'['
            || ["if", "while", "switch"].iter().any(|word| {
                head.strip_suffix(word)
                    .is_some_and(|rest| rest.is_empty() || rest.ends_with([' ', '}']))
            })
        {
            return bits_taken(difference);
        }
        (start, end) = (open, close + 1);
    }
    false
}

/// What is known to be 0 or 1 beside the expression itself.
pub(super) struct Known<'k> {
    /// Whether the access or variable at a span of the line is.
    pub place: &'k dyn Fn(usize, usize) -> bool,
    /// Whether the variable or the function's result of a name is.
    pub value: &'k dyn Fn(&str) -> bool,
}

/// Whether `code[from..to]` is 0 or 1 whatever its operands are.
pub(super) fn zero_or_one(
    code: &str,
    mut from: usize,
    mut to: usize,
    known: &Known<'_>,
    depth: usize,
) -> bool {
    if depth > 32 || from >= to {
        return false;
    }
    from += code[from..to].len() - code[from..to].trim_start().len();
    to = from + code[from..to].trim_end().len();
    if from >= to {
        return false;
    }
    let holds = |from: usize, to: usize| zero_or_one(code, from, to, known, depth + 1);
    let all = operators(code, from, to);
    if let Some(loosest) = all.iter().map(Operator::precedence).min() {
        let mut starts = vec![from];
        let mut ends = Vec::new();
        for operator in all.iter().filter(|op| op.precedence() == loosest) {
            ends.push(operator.at);
            starts.push(operator.end());
        }
        ends.push(to);
        let mut operands = starts.into_iter().zip(ends);
        return match loosest {
            RELATION | EQUALITY | BOTH | EITHER => true,
            AND => operands.any(|(from, to)| holds(from, to)),
            XOR | OR => operands.all(|(from, to)| holds(from, to)),
            // `a ? b : c`, without another conditional beside it.
            CONDITION => {
                let conditionals: Vec<&str> = all
                    .iter()
                    .filter(|op| op.precedence() == CONDITION)
                    .map(|op| op.text)
                    .collect();
                conditionals == ["?", ":"] && operands.skip(1).all(|(from, to)| holds(from, to))
            }
            // The top bit of an unsigned value of a known width.
            SHIFT if all.len() == 1 && all[0].text == ">>" => {
                let value = code[from..all[0].at].trim();
                let count = number(code[all[0].end()..to].trim());
                value
                    .strip_prefix("(uint")
                    .and_then(|rest| rest.split_once("_t)"))
                    .and_then(|(bits, _)| bits.parse::<u64>().ok())
                    .is_some_and(|bits| bits >= 32 && count == Some(bits - 1))
            }
            _ => false,
        };
    }
    let text = &code[from..to];
    if text.starts_with('!') || matches!(number(text), Some(0 | 1)) || (known.place)(from, to) {
        return true;
    }
    if text.starts_with('(') {
        let Ok(Some((_, close))) = enclosing(code, from + 1, from + 1) else {
            return false;
        };
        if close + 1 == to {
            return holds(from + 1, close);
        }
        let spelling = code[from + 1..close].trim();
        return matches!(spelling, "bool" | "_Bool")
            || integer(spelling).is_some() && holds(close + 1, to);
    }
    let name = text
        .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .map_or(text, |end| &text[..end]);
    if name.len() == text.len() {
        return (known.value)(name);
    }
    // A call that is the whole operand.
    let open = from + name.len();
    code.as_bytes()[open] == b'('
        && enclosing(code, open + 1, open + 1) == Ok(Some((open, to - 1)))
        && (known.value)(name)
}

pub(super) fn number(text: &str) -> Option<u64> {
    // `v1 + 1u`, computed unsigned.
    let text = text.strip_suffix('u').unwrap_or(text);
    match text.strip_prefix("0x") {
        Some(hex) => u64::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the variable that is tested may be the other arm, and only an
    /// address the text spells out stands for its null.
    #[test]
    fn a_conditional_is_the_variable_or_a_constant_for_its_null() {
        for (value, name) in [
            ("v1 != 0 ? v1 : (uint64_t)&g_5000", Some("v1")),
            ("v1 == 0 ? (uint64_t)&g_5000 : v1", Some("v1")),
            ("v1 == 0 ? (uint64_t)\"none\" : v1", Some("v1")),
            ("v1 != 0 ? v1 : (uint64_t)&items[2].name", Some("v1")),
            // The other way round, another variable, a number, a sum, a
            // place read, two conditionals and a comparison of the low half.
            ("v1 == 0 ? v1 : (uint64_t)&g_5000", None),
            ("v2 != 0 ? v1 : (uint64_t)&g_5000", None),
            ("v1 != 0 ? v1 : 7", None),
            ("v1 != 0 ? v1 : (uint64_t)&g_5000 + 8", None),
            ("v1 != 0 ? v1 : *(uint64_t*)&g_5000", None),
            ("v1 != 0 ? v1 : v2 != 0 ? v2 : (uint64_t)&g_5000", None),
            ("(uint32_t)v1 != 0 ? v1 : (uint64_t)&g_5000", None),
            ("v1 != 0 ? v1 : (uint32_t)&g_5000", None),
            ("v1 != 0 ? v1 : (uint64_t)&v2->name", None),
        ] {
            assert_eq!(null_default(&code(value).unwrap()), name, "{value}");
        }
    }
}
