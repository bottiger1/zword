//! An address of the stored text as a sum: `(uint64_t)p + 8 + (i << 5)` is
//! `p`, 32 times `i` and 8.
//!
//! A sum is the value modulo 2^64, so it is only read where C computes in 64
//! bits: a part that C computes in fewer (`v1 * 8` of a `uint32_t v1`) is one
//! term, converted as C converts it, and a part whose width the text does not
//! say ends the reading. Nothing is taken out of a term.

use super::{
    operand::{self, ADD, MULTIPLY, SHIFT},
    present::cast_size,
};

/// The parts of an expression nested this deep are not read.
const MAX_DEPTH: usize = 24;
/// More terms than any address of arrays has.
const MAX_TERMS: usize = 8;

/// What the text declares the names in it as.
pub(crate) trait Names {
    /// The bytes of the integer variable `name`.
    fn integer(&self, name: &str) -> Option<u64>;
    /// The bytes `name + 1` steps, for a pointer variable.
    fn step(&self, name: &str) -> Option<u64>;
    /// The bytes of the integers `name` points to.
    fn element(&self, name: &str) -> Option<u64>;
    /// The bytes of the integer field `field` through `name`.
    fn field(&self, name: &str, field: &str) -> Option<u64>;
}

/// `scale` times the value of `start..end` of the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Term {
    pub scale: i64,
    pub start: usize,
    pub end: usize,
    /// The value has 64 bits in C as it stands.
    pub wide: bool,
}

/// The value of an expression modulo 2^64.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Sum {
    pub offset: i64,
    pub terms: Vec<Term>,
}

/// A load or store through a sum.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Access {
    pub start: usize,
    pub end: usize,
    /// The type of the bytes, as the text spells it.
    pub spelled: String,
    pub sum: Sum,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Width {
    Integer(u64),
    /// A pointer, by what it steps.
    Pointer(u64),
}

impl Width {
    fn wide(self) -> bool {
        matches!(self, Width::Integer(8) | Width::Pointer(_))
    }
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn trimmed(code: &str, from: usize, to: usize) -> (usize, usize) {
    let to = from + code[from..to].trim_end().len();
    let from = to - code[from..to].trim_start().len();
    (from, to)
}

/// Where the parenthesis or bracket opened at `open` closes.
fn closing(code: &str, open: usize) -> Option<usize> {
    operand::enclosing(code, open + 1, open + 1)
        .ok()?
        .filter(|(found, _)| *found == open)
        .map(|(_, close)| close)
}

/// The bytes a pointer spelled `spelling` (`uint32_t *`) steps.
fn step(spelling: &str) -> Option<u64> {
    let element = spelling.strip_suffix('*')?.trim_end();
    if element.ends_with('*') {
        return Some(8);
    }
    cast_size(element)
}

/// A conversion that starts at `from`: the type, and where its operand does.
fn conversion(code: &str, from: usize, to: usize) -> Option<(&str, usize)> {
    if !code[from..to].starts_with('(') {
        return None;
    }
    let close = closing(code, from)?;
    let spelling = code[from + 1..close].trim();
    let named = spelling
        .strip_prefix("struct ")
        .unwrap_or(spelling)
        .trim_end_matches(['*', ' ']);
    (close + 1 < to
        && !named.is_empty()
        && named.bytes().all(word)
        && (spelling.ends_with('*') || cast_size(spelling).is_some()))
    .then(|| (spelling, close + 1))
}

/// The operator C applies last in `from..to`.
fn last<'c>(code: &'c str, from: usize, to: usize) -> Option<operand::Operator<'c>> {
    let all = operand::operators(code, from, to);
    let loosest = all.iter().map(|operator| operator.precedence()).min()?;
    all.into_iter()
        .rev()
        .find(|operator| operator.precedence() == loosest)
}

/// The type C gives `from..to`, where the text says it.
fn width(code: &str, from: usize, to: usize, names: &dyn Names, depth: usize) -> Option<Width> {
    if depth > MAX_DEPTH {
        return None;
    }
    let (from, to) = trimmed(code, from, to);
    if from >= to {
        return None;
    }
    let of = |from, to| width(code, from, to, names, depth + 1);
    if let Some(operator) = last(code, from, to) {
        return match operator.precedence() {
            ADD => match (of(from, operator.at)?, of(operator.end(), to)?) {
                (Width::Pointer(_), Width::Pointer(_)) => None,
                (Width::Pointer(step), _) => Some(Width::Pointer(step)),
                (_, Width::Pointer(step)) if operator.text == "+" => Some(Width::Pointer(step)),
                (Width::Integer(left), Width::Integer(right)) => {
                    Some(Width::Integer(left.max(right).max(4)))
                }
                _ => None,
            },
            MULTIPLY | operand::AND | operand::XOR | operand::OR => {
                match (of(from, operator.at)?, of(operator.end(), to)?) {
                    (Width::Integer(left), Width::Integer(right)) => {
                        Some(Width::Integer(left.max(right).max(4)))
                    }
                    _ => None,
                }
            }
            SHIFT => match of(from, operator.at)? {
                Width::Integer(left) => Some(Width::Integer(left.max(4))),
                Width::Pointer(_) => None,
            },
            _ => None,
        };
    }
    let text = &code[from..to];
    if let Some(number) = operand::number(text) {
        return Some(Width::Integer(if number > u64::from(u32::MAX) {
            8
        } else {
            4
        }));
    }
    if text.bytes().all(word) {
        return match names.step(text) {
            Some(step) => Some(Width::Pointer(step)),
            None => names.integer(text).map(Width::Integer),
        };
    }
    if let Some((spelling, _)) = conversion(code, from, to) {
        return if spelling.ends_with('*') {
            step(spelling).map(Width::Pointer)
        } else {
            operand::integer(spelling).map(Width::Integer)
        };
    }
    if text.starts_with('(') && closing(code, from) == Some(to - 1) {
        return of(from + 1, to - 1);
    }
    if let Some(rest) = text.strip_prefix('~') {
        return match of(to - rest.len(), to)? {
            Width::Integer(bytes) => Some(Width::Integer(bytes.max(4))),
            Width::Pointer(_) => None,
        };
    }
    // `*(uint32_t*)p`, whole.
    if text.starts_with("*(") {
        let (spelling, operand) = conversion(code, from + 1, to)?;
        let element = spelling.strip_suffix('*')?.trim_end();
        return (unit(code, operand)? == to)
            .then(|| operand::integer(element))
            .flatten()
            .map(Width::Integer);
    }
    if let Some((name, field)) = text.split_once("->")
        && name.bytes().all(word)
        && field.bytes().all(word)
    {
        return names.field(name, field).map(Width::Integer);
    }
    // `p[k]`, whole.
    let name = text.bytes().take_while(|byte| word(*byte)).count();
    if name > 0 && text[name..].starts_with('[') && closing(code, from + name) == Some(to - 1) {
        return names.element(&text[..name]).map(Width::Integer);
    }
    None
}

/// The end of the operand a prefix operator at its front takes: a group, a
/// name, a name's field, or another such load.
fn unit(code: &str, from: usize) -> Option<usize> {
    let text = &code[from..];
    let end = if text.starts_with('(') {
        closing(code, from)? + 1
    } else if text.starts_with("*(") {
        let (_, operand) = conversion(code, from + 1, code.len())?;
        return unit(code, operand);
    } else {
        let name = |at: usize| code[at..].bytes().take_while(|byte| word(*byte)).count();
        let end = from + name(from);
        if code[from..].starts_with('&') {
            // `*(uint64_t*)&g`, a global read whole.
            from + 1 + name(from + 1)
        } else if code[end..].starts_with("->") {
            end + 2 + name(end + 2)
        } else {
            end
        }
    };
    let after = &code[end..];
    (end > from && !after.starts_with(['[', '(', '.']) && !after.starts_with("->")).then_some(end)
}

struct Reader<'r> {
    code: &'r str,
    names: &'r dyn Names,
    sum: Sum,
}

impl Reader<'_> {
    fn term(&mut self, start: usize, end: usize, scale: i64, wide: bool) -> Option<()> {
        let text = &self.code[start..end];
        if let Some(known) = self
            .sum
            .terms
            .iter_mut()
            .find(|term| term.wide == wide && self.code[term.start..term.end] == *text)
        {
            known.scale = known.scale.checked_add(scale)?;
        } else {
            if self.sum.terms.len() >= MAX_TERMS {
                return None;
            }
            self.sum.terms.push(Term {
                scale,
                start,
                end,
                wide,
            });
        }
        Some(())
    }

    /// Adds `scale` times `from..to`, converted to 64 bits as C does it.
    fn add(&mut self, from: usize, to: usize, scale: i64, depth: usize) -> Option<()> {
        if depth > MAX_DEPTH {
            return None;
        }
        let code = self.code;
        let (from, to) = trimmed(code, from, to);
        if let Some(number) = operand::number(&code[from..to]) {
            let number = i64::try_from(number).ok()?;
            self.sum.offset = self.sum.offset.checked_add(number.checked_mul(scale)?)?;
            return Some(());
        }
        let own = width(code, from, to, self.names, 0)?;
        if !own.wide() {
            return self.term(from, to, scale, false);
        }
        if let Some(operator) = last(code, from, to) {
            let (left, right) = ((from, operator.at), (operator.end(), to));
            match (operator.precedence(), operator.text) {
                (ADD, sign) => {
                    let steps =
                        |side: (usize, usize)| match width(code, side.0, side.1, self.names, 0) {
                            Some(Width::Pointer(step)) => i64::try_from(step).ok(),
                            _ => Some(1),
                        };
                    let (by_left, by_right) = (steps(left)?, steps(right)?);
                    let signed = if sign == "-" { -1 } else { 1 };
                    self.add(left.0, left.1, scale.checked_mul(by_right)?, depth + 1)?;
                    return self.add(
                        right.0,
                        right.1,
                        scale.checked_mul(by_left)?.checked_mul(signed)?,
                        depth + 1,
                    );
                }
                (MULTIPLY, "*") => {
                    for (number, other) in [(right, left), (left, right)] {
                        let (start, end) = trimmed(code, number.0, number.1);
                        if let Some(number) = operand::number(&code[start..end]) {
                            let by = i64::try_from(number).ok()?;
                            return self.add(other.0, other.1, scale.checked_mul(by)?, depth + 1);
                        }
                    }
                }
                (SHIFT, "<<") => {
                    let (start, end) = trimmed(code, right.0, right.1);
                    if let Some(count) = operand::number(&code[start..end]).filter(|n| *n < 32) {
                        let by = 1i64 << count;
                        return self.add(left.0, left.1, scale.checked_mul(by)?, depth + 1);
                    }
                }
                _ => {}
            }
            return self.term(from, to, scale, true);
        }
        if let Some((_, operand)) = conversion(code, from, to) {
            // A conversion between types of 64 bits keeps the value.
            if width(code, operand, to, self.names, 0).is_some_and(Width::wide) {
                return self.add(operand, to, scale, depth + 1);
            }
            return self.term(from, to, scale, true);
        }
        if code[from..].starts_with('(') && closing(code, from) == Some(to - 1) {
            return self.add(from + 1, to - 1, scale, depth + 1);
        }
        self.term(from, to, scale, true)
    }
}

/// Whether C gives `from..to` a pointer type.
pub(crate) fn is_pointer(code: &str, from: usize, to: usize, names: &dyn Names) -> bool {
    matches!(width(code, from, to, names, 0), Some(Width::Pointer(_)))
}

/// `from..to` of `code` ([`operand::code`]) as a sum, where C computes it in
/// 64 bits.
pub(crate) fn sum(code: &str, from: usize, to: usize, names: &dyn Names) -> Option<Sum> {
    if !width(code, from, to, names, 0)?.wide() {
        return None;
    }
    let mut reader = Reader {
        code,
        names,
        sum: Sum::default(),
    };
    reader.add(from, to, 1, 0)?;
    reader.sum.terms.retain(|term| term.scale != 0);
    Some(reader.sum)
}

/// The access that starts at `start` of `code`: `*(T*)(<sum>)`, or `p[<k>]`
/// for a pointer `p` the text declares.
pub(crate) fn access(
    code: &str,
    start: usize,
    names: &dyn Names,
    spelled: impl Fn(&str) -> Option<String>,
) -> Option<Access> {
    let text = &code[start..];
    if text.starts_with("*(") {
        let (spelling, operand) = conversion(code, start + 1, code.len())?;
        let element = spelling.strip_suffix('*')?.trim_end();
        let end = unit(code, operand)?;
        return Some(Access {
            start,
            end,
            spelled: element.to_owned(),
            sum: sum(code, operand, end, names)?,
        });
    }
    let end = start + text.bytes().take_while(|byte| word(*byte)).count();
    if end == start || !code[end..].starts_with('[') {
        return None;
    }
    let close = closing(code, end)?;
    if code[close + 1..].starts_with(['[', '(', '.']) || code[close + 1..].starts_with("->") {
        return None;
    }
    let step = names.step(&code[start..end])?;
    let mut reader = Reader {
        code,
        names,
        sum: Sum::default(),
    };
    reader.term(start, end, 1, true)?;
    reader.add(end + 1, close, i64::try_from(step).ok()?, 0)?;
    Some(Access {
        start,
        end: close + 1,
        spelled: spelled(&code[start..end])?,
        sum: reader.sum,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Declared;
    impl Names for Declared {
        fn integer(&self, name: &str) -> Option<u64> {
            match name {
                "a" | "b" => Some(8),
                "i" | "j" => Some(4),
                "c" => Some(1),
                _ => None,
            }
        }
        fn step(&self, name: &str) -> Option<u64> {
            match name {
                "p" => Some(4),
                "q" => Some(1),
                _ => None,
            }
        }
        fn element(&self, name: &str) -> Option<u64> {
            self.step(name)
        }
        fn field(&self, name: &str, field: &str) -> Option<u64> {
            (name == "s" && field == "field_10").then_some(8)
        }
    }

    /// The constant, and each term as its scale, its text and `wide`.
    type Read = (i64, Vec<(i64, String, bool)>);

    fn read(text: &str) -> Option<Read> {
        let code = operand::code(text).unwrap();
        let sum = sum(&code, 0, code.len(), &Declared)?;
        let terms = sum
            .terms
            .iter()
            .map(|term| (term.scale, code[term.start..term.end].to_owned(), term.wide))
            .collect();
        Some((sum.offset, terms))
    }

    fn terms(terms: &[(i64, &str, bool)]) -> Vec<(i64, String, bool)> {
        terms
            .iter()
            .map(|&(scale, text, wide)| (scale, text.to_owned(), wide))
            .collect()
    }

    #[test]
    fn an_address_is_its_terms_times_their_scales() {
        assert_eq!(
            read("a + 8 + (b << 5)"),
            Some((8, terms(&[(1, "a", true), (32, "b", true)])))
        );
        // `(v + 5) * 3 + w`, times 4: 12 v + 4 w + 60.
        assert_eq!(
            read("a + (b + 5 + ((uint64_t)(int32_t)i + (b + 5) * 2)) * 4"),
            Some((
                60,
                terms(&[
                    (1, "a", true),
                    (12, "b", true),
                    (4, "(uint64_t)(int32_t)i", true)
                ])
            ))
        );
        // A pointer steps by its element.
        assert_eq!(
            read("p + a + 3"),
            Some((12, terms(&[(1, "p", true), (4, "a", true)])))
        );
        assert_eq!(
            read("(uint64_t)p + a * 8 + *(uint64_t*)(b + 8)"),
            Some((
                0,
                terms(&[
                    (1, "p", true),
                    (8, "a", true),
                    (1, "*(uint64_t*)(b + 8)", true)
                ])
            ))
        );
        assert_eq!(
            read("s->field_10 + 0x10 - 8"),
            Some((8, terms(&[(1, "s->field_10", true)])))
        );
    }

    /// `i * 8` of 32 bits wraps at 2^32: it is one term, not 8 times `i`.
    #[test]
    fn what_c_computes_in_fewer_bits_is_one_term() {
        assert_eq!(
            read("a + i * 8"),
            Some((0, terms(&[(1, "a", true), (1, "i * 8", false)])))
        );
        assert_eq!(
            read("a + (uint64_t)(i + 1) * 8"),
            Some((0, terms(&[(1, "a", true), (8, "(uint64_t)(i + 1)", true)])))
        );
        assert_eq!(
            read("p + (c << 2)"),
            Some((0, terms(&[(1, "p", true), (4, "(c << 2)", false)])))
        );
        assert_eq!(read("i + 8"), None);
    }

    #[test]
    fn what_the_text_does_not_say_ends_the_reading() {
        for text in [
            "a + unknown * 8",
            "a + f(b)",
            "a + (b ? 8 : 16)",
            "a + (float)b",
            "p + p",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
        // One term, whatever it is.
        assert_eq!(
            read("a + (b & 0xff) * 4"),
            Some((0, terms(&[(1, "a", true), (4, "b & 0xff", true)])))
        );
        assert_eq!(
            read("a + b * a"),
            Some((0, terms(&[(1, "a", true), (1, "b * a", true)])))
        );
    }

    #[test]
    fn a_load_through_a_sum_is_whole() {
        let found = |text: &str, at: usize| {
            let code = operand::code(text).unwrap();
            access(&code, at, &Declared, |name| {
                (name == "p").then(|| "uint32_t".to_owned())
            })
            .map(|access| {
                (
                    text[access.start..access.end].to_owned(),
                    access.spelled,
                    access.sum.offset,
                    access.sum.terms.len(),
                )
            })
        };
        assert_eq!(
            found("j = *(uint16_t*)(a + b * 2 + 4) + 1;", 4),
            Some((
                "*(uint16_t*)(a + b * 2 + 4)".to_owned(),
                "uint16_t".to_owned(),
                4,
                2
            ))
        );
        assert_eq!(
            found("p[b + 1] = 0;", 0),
            Some(("p[b + 1]".to_owned(), "uint32_t".to_owned(), 4, 2))
        );
        // The load is of what the next one adds to, or is called.
        assert_eq!(found("*(uint64_t*)(a + b)[1] = 0;", 0), None);
        assert_eq!(found("p[b](1);", 0), None);
    }
}
