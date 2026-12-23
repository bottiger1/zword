//! The C type of a printed expression, as far as it decides what the text
//! computes: whether a returned value is a floating-point number or its
//! bits, and where a value that is a pointer in C reaches arithmetic the
//! text does on integers. Works on the printer's own spelling, like
//! [`operand`](super::operand).

use super::operand::{self, Operator};

/// What a printed expression is in C.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// An integer: under a floating-point prototype, the bits of the value.
    Integer,
    /// A `float` (4) or `double` (8).
    Float(u64),
    /// An `__m128`, `__m128d` or `__m128i`.
    Vector,
    Unknown,
}

/// The kind of the type `spelling` names.
pub(super) fn spelled(spelling: &str) -> Kind {
    let spelling = spelling.trim();
    match spelling {
        "float" => Kind::Float(4),
        "double" => Kind::Float(8),
        "bool" | "_Bool" | "char" => Kind::Integer,
        _ if operand::integer(spelling).is_some() => Kind::Integer,
        _ if spelling.starts_with("__m128") && !spelling.ends_with('*') => Kind::Vector,
        _ => Kind::Unknown,
    }
}

/// What the text and the prototypes say of the names in an expression.
pub(super) struct Names<'n> {
    /// A variable, parameter, global or register.
    pub variable: &'n dyn Fn(&str) -> Kind,
    /// What a variable the text declares as a pointer or an array holds.
    pub element: &'n dyn Fn(&str) -> Kind,
    /// A field of an inferred structure.
    pub field: &'n dyn Fn(&str, &str) -> Kind,
    /// A function's result.
    pub result: &'n dyn Fn(&str) -> Kind,
}

/// The result of a helper or intrinsic the printer writes, or of a C
/// library function it writes for an instruction.
fn helper(name: &str) -> Option<Kind> {
    Some(match name {
        "__float_from_bits" | "_mm_cvtss_f32" => Kind::Float(4),
        "__double_from_bits" | "_mm_cvtsd_f64" => Kind::Float(8),
        "sqrt" | "fabs" | "floor" | "ceil" | "trunc" | "rint" | "nearbyint" | "roundeven"
        | "fma" => Kind::Float(8),
        "sqrtf" | "fabsf" | "floorf" | "ceilf" | "truncf" | "rintf" | "nearbyintf"
        | "roundevenf" | "fmaf" => Kind::Float(4),
        _ if name.starts_with("_mm_") => {
            if ["_si32", "_si64", "_si64x"]
                .iter()
                .any(|end| name.ends_with(end))
                || name.starts_with("_mm_movemask_")
                || name.starts_with("_mm_extract_epi")
            {
                Kind::Integer
            } else {
                Kind::Vector
            }
        }
        "__float_bits" | "__double_bits" | "__result_xmm0" | "__result_rax" => Kind::Integer,
        _ if ["__insert", "__extract", "__rotate", "__shift", "__multiply"]
            .iter()
            .any(|start| name.starts_with(start)) =>
        {
            Kind::Integer
        }
        _ => return None,
    })
}

/// `from..to` without the spaces around it.
fn trimmed(code: &str, from: usize, to: usize) -> (usize, usize) {
    let text = &code[from..to];
    let start = from + text.len() - text.trim_start().len();
    (start, start + text.trim().len())
}

/// Where the group opening at `open` closes.
fn closing(code: &str, open: usize) -> Option<usize> {
    match operand::enclosing(code, open + 1, open + 1) {
        Ok(Some((_, close))) => Some(close),
        _ => None,
    }
}

/// The operands of the operators of the loosest precedence among `all`,
/// which stand at the top level of `from..to`.
fn split(all: &[Operator<'_>], from: usize, to: usize, loosest: i8) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut start = from;
    for operator in all.iter().filter(|op| op.precedence() == loosest) {
        spans.push((start, operator.at));
        start = operator.end();
    }
    spans.push((start, to));
    spans
}

/// The arms of the conditional expression `all` are the operators of: the
/// operands no `?` follows.
fn arms(all: &[Operator<'_>], from: usize, to: usize) -> Vec<(usize, usize)> {
    split(all, from, to, operand::CONDITION)
        .into_iter()
        .filter(|&(_, end)| !all.iter().any(|op| op.at == end && op.text == "?"))
        .collect()
}

/// The kind of `code[from..to]` ([`operand::code`]).
pub(super) fn kind(code: &str, from: usize, to: usize, names: &Names<'_>, depth: usize) -> Kind {
    let (from, to) = trimmed(code, from, to);
    if depth > 32 || from >= to {
        return Kind::Unknown;
    }
    let of = |(from, to): (usize, usize)| kind(code, from, to, names, depth + 1);
    let all = operand::operators(code, from, to);
    if let Some(loosest) = all.iter().map(Operator::precedence).min() {
        let operands = split(&all, from, to, loosest);
        let kinds = || operands.iter().map(|&operand| of(operand));
        return match loosest {
            operand::COMMA => of(operands[operands.len() - 1]),
            // The value has the type of the place.
            operand::ASSIGN => of(operands[0]),
            operand::CONDITION => {
                let mut kinds = arms(&all, from, to).into_iter().map(of);
                let first = kinds.next().unwrap_or(Kind::Unknown);
                if kinds.all(|kind| kind == first) {
                    first
                } else {
                    Kind::Unknown
                }
            }
            operand::RELATION | operand::EQUALITY | operand::BOTH | operand::EITHER => {
                Kind::Integer
            }
            _ => {
                let kinds: Vec<Kind> = kinds().collect();
                let floats = matches!(loosest, operand::ADD | operand::MULTIPLY);
                if kinds.contains(&Kind::Vector) {
                    Kind::Vector
                } else if kinds.contains(&Kind::Unknown) {
                    Kind::Unknown
                } else {
                    kinds
                        .into_iter()
                        .fold(Kind::Integer, |all, kind| match (all, kind) {
                            (Kind::Float(a), Kind::Float(b)) if floats => Kind::Float(a.max(b)),
                            (Kind::Float(a), Kind::Integer) | (Kind::Integer, Kind::Float(a))
                                if floats =>
                            {
                                Kind::Float(a)
                            }
                            (Kind::Integer, Kind::Integer) => Kind::Integer,
                            _ => Kind::Unknown,
                        })
                }
            }
        };
    }
    let text = &code[from..to];
    match text.as_bytes()[0] {
        b'!' => return Kind::Integer,
        b'-' | b'~' => return of((from + 1, to)),
        b'*' => {
            let rest = &text[1..];
            if rest.starts_with('(')
                && let Some(close) = closing(code, from + 1)
                && close + 1 < to
                && let Some(element) = code[from + 2..close].trim().strip_suffix('*')
            {
                return spelled(element);
            }
            return if word(rest) == rest.len() {
                (names.element)(rest)
            } else {
                Kind::Unknown
            };
        }
        b'(' => {
            let Some(close) = closing(code, from) else {
                return Kind::Unknown;
            };
            if close + 1 >= to {
                return of((from + 1, close));
            }
            let after = &code[close + 1..to];
            if after.starts_with('[') {
                // `((uint64_t *)p)[2]`, `((__m128)v1)[3]`.
                let whole = operand::operators(code, from + 1, close).is_empty();
                return match code[from + 1..close]
                    .trim()
                    .strip_prefix('(')
                    .and_then(|inner| inner.split_once(')'))
                    .and_then(|(cast, _)| match cast.trim() {
                        "__m128" if whole => Some("float"),
                        "__m128d" if whole => Some("double"),
                        cast => cast.strip_suffix('*'),
                    }) {
                    Some(element) if single_subscript(after) => spelled(element),
                    _ => Kind::Unknown,
                };
            }
            if let Some(field) = after.strip_prefix("->") {
                return (names.field)("", field);
            }
            if after.starts_with('.') {
                return Kind::Unknown;
            }
            // A conversion; `(v1)(x)` calls through `v1`.
            return spelled(&code[from + 1..close]);
        }
        first if first.is_ascii_digit() => {
            let hex = text.starts_with("0x");
            return if text.contains(['.', 'p']) || !hex && text.contains('e') {
                Kind::Float(if text.ends_with('f') { 4 } else { 8 })
            } else {
                Kind::Integer
            };
        }
        _ => {}
    }
    let end = word(text);
    let (name, after) = text.split_at(end);
    if name.is_empty() {
        return Kind::Unknown;
    }
    if after.is_empty() {
        return (names.variable)(name);
    }
    if after.starts_with('(') {
        return if closing(code, from + end) == Some(to - 1) {
            helper(name).unwrap_or_else(|| (names.result)(name))
        } else {
            Kind::Unknown
        };
    }
    if after.starts_with('[') && single_subscript(after) {
        return (names.element)(name);
    }
    match after.strip_prefix("->") {
        Some(field) => (names.field)(name, field),
        None => Kind::Unknown,
    }
}

/// The length of the identifier `text` starts with.
fn word(text: &str) -> usize {
    text.find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .unwrap_or(text.len())
}

/// Whether `text`, which starts with `[`, is one subscript and no more.
fn single_subscript(text: &str) -> bool {
    closing(text, 0) == Some(text.len() - 1)
}

/// Whether the value at `start..end` of `code`, a pointer in C, reaches
/// arithmetic as that pointer: through parentheses, as an arm of a
/// conditional, as the place of an assignment whose value is used, or as
/// the last operand of a comma. A conversion, a comparison, an argument and
/// an assignment to another place end its way.
pub(super) fn reaches_arithmetic(code: &str, mut start: usize, mut end: usize) -> bool {
    let name_end = |text: &str| {
        text.ends_with(|last: char| last.is_ascii_alphanumeric() || matches!(last, '_' | ')' | ']'))
    };
    for _ in 0..64 {
        let before = &code[..start];
        if before.ends_with(['~', '*']) || before.ends_with('-') && !before.ends_with("--") {
            return true;
        }
        // A postfix operator binds tighter than what stands before.
        let after = &code[end..];
        if after.starts_with('[') || after.starts_with("->") {
            return true;
        }
        // A conversion, or a call's parenthesis.
        if before.ends_with(['&', '!']) || name_end(before) {
            return false;
        }
        if after.starts_with(['(', '.']) {
            return false;
        }
        let Ok(group) = operand::enclosing(code, start, end) else {
            return false;
        };
        let (from, to) = group.map_or((0, code.len()), |(open, close)| (open + 1, close));
        let all = operand::operators(code, from, to);
        let right = all.partition_point(|operator| operator.at < start);
        let near = [right.checked_sub(1), (right < all.len()).then_some(right)]
            .into_iter()
            .flatten()
            .map(|index| all[index].precedence())
            .max();
        match near {
            Some(operand::RELATION | operand::EQUALITY | operand::BOTH | operand::EITHER) => {
                return false;
            }
            Some(level) if level > operand::CONDITION => return true,
            _ => {}
        }
        // What is tested, and what is stored elsewhere.
        if all.get(right).is_some_and(|next| next.text == "?") {
            return false;
        }
        let next = |loosest: i8| {
            all[right..]
                .iter()
                .find(|operator| operator.precedence() <= loosest)
        };
        if next(operand::COMMA).is_some() {
            return false;
        }
        if let Some(assign) = all[..right]
            .iter()
            .rev()
            .take_while(|operator| operator.precedence() != operand::COMMA)
            .find(|operator| operator.precedence() == operand::ASSIGN)
        {
            // `v1 += p` computes with it.
            return assign.text != "=";
        }
        let Some((open, close)) = group else {
            return false;
        };
        if code.as_bytes()[open] == b'[' {
            return true;
        }
        let head = code[..open].trim_end();
        let keyword = ["if", "while", "switch", "for"].iter().any(|word| {
            head.strip_suffix(word)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with([' ', '}']))
        });
        if keyword {
            return false;
        }
        (start, end) = (open, close + 1);
    }
    // Given up: taken to reach it.
    true
}

/// A pointer shown where the stored text has its address as an integer (or
/// a pointer the text itself declares).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pointer {
    pub start: usize,
    pub end: usize,
    /// The type it points to.
    pub to: String,
    /// Converted to an integer; one the text declares itself is not.
    pub converted: Option<String>,
}

/// Which of `pointers` on the line `code` stand where C has no sum or
/// difference for them: what is subtracted from an integer (`v1 - p`), one
/// of two pointers added, and the difference of pointers to different types.
pub(super) fn unfit(code: &str, pointers: &[Pointer]) -> Vec<usize> {
    // A note after a load (`*(uint64_t*)&g_cur /* 0xd050 */`) may be shown
    // over with it.
    let spans: Vec<(usize, usize)> = pointers
        .iter()
        .map(|pointer| trimmed(code, pointer.start, pointer.end))
        .collect();
    let mut active: Vec<usize> = (0..pointers.len()).collect();
    let mut out = Vec::new();
    let mut groups = vec![(0, code.len())];
    for (open, _) in code.match_indices(['(', '[']) {
        if let Some(close) = closing(code, open) {
            groups.push((open + 1, close));
        }
    }
    // Each round converts one more, which changes the types around it.
    loop {
        let sums = Sums {
            code,
            pointers,
            spans: &spans,
            active: &active,
        };
        let Some(found) = groups
            .iter()
            .find_map(|&(from, to)| sums.first_unfit(from, to))
        else {
            return out;
        };
        active.retain(|index| !found.contains(index));
        out.extend(found);
    }
}

/// Whether the text's spelling of a type and the prototype's name one type.
fn same(left: &str, right: &str) -> bool {
    let plain = |name: &str| {
        match name {
            "uint8_t" => "unsigned char",
            "int8_t" => "signed char",
            other => other,
        }
        .to_owned()
    };
    plain(left) == plain(right)
}

struct Sums<'s> {
    code: &'s str,
    pointers: &'s [Pointer],
    spans: &'s [(usize, usize)],
    active: &'s [usize],
}

impl Sums<'_> {
    /// The pointers to convert at the first sum of the group `from..to` C
    /// does not have.
    fn first_unfit(&self, from: usize, to: usize) -> Option<Vec<usize>> {
        let all = operand::operators(self.code, from, to);
        let mut at = 0;
        let mut start = from;
        while at <= all.len() {
            // The sum up to the next looser operator.
            let next = (at..all.len())
                .find(|&index| all[index].precedence() < operand::ADD)
                .unwrap_or(all.len());
            let end = all.get(next).map_or(to, |operator| operator.at);
            if let Err(found) = self.sum(&all[at..next], start, end, 0) {
                return Some(found);
            }
            if let Some(operator) = all.get(next) {
                start = operator.end();
            }
            at = next + 1;
        }
        None
    }

    /// What the sum `from..to` of the operators `all` points to, `None` for
    /// an integer; the pointers to convert where C has no such sum.
    fn sum(
        &self,
        all: &[Operator<'_>],
        from: usize,
        to: usize,
        depth: usize,
    ) -> Result<Option<String>, Vec<usize>> {
        let mut terms = split(all, from, to, operand::ADD).into_iter();
        let mut value = terms
            .next()
            .and_then(|(from, to)| self.pointee(from, to, depth));
        let mut before = from;
        for (operator, (from, to)) in all
            .iter()
            .filter(|op| op.precedence() == operand::ADD)
            .zip(terms)
        {
            let term = self.pointee(from, to, depth);
            value = match (operator.text, value, term) {
                (_, value, None) => value,
                ("+", None, term) => term,
                ("-", Some(left), Some(right)) if same(&left, &right) => None,
                (operator, left, Some(_)) => {
                    let mut found = self.within(from, to);
                    if left.is_some() && operator == "-" {
                        found.extend(self.within(before, from));
                    }
                    if found.is_empty() {
                        None
                    } else {
                        return Err(found);
                    }
                }
            };
            before = before.min(from);
        }
        Ok(value)
    }

    /// The pointers in `from..to` a conversion can be put on.
    fn within(&self, from: usize, to: usize) -> Vec<usize> {
        self.active
            .iter()
            .copied()
            .filter(|&index| {
                let (start, end) = self.spans[index];
                self.pointers[index].converted.is_some() && from <= start && end <= to
            })
            .collect()
    }

    /// What `code[from..to]` points to, when it is a pointer.
    fn pointee(&self, from: usize, to: usize, depth: usize) -> Option<String> {
        let code = self.code;
        let (from, to) = trimmed(code, from, to);
        let statement = usize::from(code[from..to].ends_with(';'));
        let (mut from, to) = trimmed(code, from, to - statement);
        // The keyword before a statement's first operand.
        if let Some(at) = code[from..to].rfind("return ")
            && let after = from + at + "return ".len()
            && operand::enclosing(code, after, after) == operand::enclosing(code, from, from)
        {
            (from, _) = trimmed(code, after, to);
        }
        if depth > 32 || from >= to {
            return None;
        }
        if let Some(pointer) = self
            .active
            .iter()
            .find(|&&index| self.spans[index] == (from, to))
        {
            return Some(self.pointers[*pointer].to.clone());
        }
        let all = operand::operators(code, from, to);
        if let Some(loosest) = all.iter().map(Operator::precedence).min() {
            let of = |(from, to): (usize, usize)| self.pointee(from, to, depth + 1);
            return match loosest {
                operand::ADD => self.sum(&all, from, to, depth + 1).ok().flatten(),
                operand::CONDITION => arms(&all, from, to).into_iter().find_map(of),
                operand::ASSIGN => of(split(&all, from, to, loosest)[0]),
                operand::COMMA => split(&all, from, to, loosest).pop().and_then(of),
                _ => None,
            };
        }
        if !code[from..].starts_with('(') {
            return None;
        }
        let close = closing(code, from)?;
        if close + 1 == to {
            return self.pointee(from + 1, close, depth + 1);
        }
        if code[close + 1..to].starts_with(['[', '-', '(', '.']) {
            return None;
        }
        code[from + 1..close]
            .trim()
            .strip_suffix('*')
            .map(|to| to.trim_end().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(text: &str) -> Kind {
        kind(
            text,
            0,
            text.len(),
            &Names {
                variable: &|name| match name {
                    "d" => Kind::Float(8),
                    "f" => Kind::Float(4),
                    "m" => Kind::Vector,
                    "x" | "y" => Kind::Integer,
                    _ => Kind::Unknown,
                },
                element: &|name| match name {
                    "p" => Kind::Integer,
                    _ => Kind::Unknown,
                },
                field: &|_, name| match name {
                    "field_8" => Kind::Integer,
                    _ => Kind::Unknown,
                },
                result: &|name| match name {
                    "g" => Kind::Float(8),
                    _ => Kind::Unknown,
                },
            },
            0,
        )
    }

    /// C's types: the usual arithmetic conversions, casts, conditionals.
    #[test]
    fn an_expression_has_the_type_c_gives_it() {
        for (text, expected) in [
            ("x", Kind::Integer),
            ("*(uint64_t*)(x + 0x50)", Kind::Integer),
            ("*(double*)(x + 0x50)", Kind::Float(8)),
            ("*(__m128d*)(x + 0x50)", Kind::Vector),
            ("((uint64_t *)x)[0xa]", Kind::Integer),
            ("p[3]", Kind::Integer),
            ("*p", Kind::Integer),
            ("x->field_8", Kind::Integer),
            ("(uint64_t)m", Kind::Integer),
            ("(uint128_t)d ^ x", Kind::Integer),
            ("d * x + 1", Kind::Float(8)),
            ("f * f", Kind::Float(4)),
            ("f * 2.0", Kind::Float(8)),
            ("f * 2.0f", Kind::Float(4)),
            ("d < 2.0", Kind::Integer),
            ("-d", Kind::Float(8)),
            ("0x1p-149f", Kind::Float(4)),
            ("0x3f", Kind::Integer),
            ("1e300", Kind::Float(8)),
            ("x > 3 ? d : -1.5", Kind::Float(8)),
            ("x > 3 ? x : 0", Kind::Integer),
            ("d > 3 ? x : 1.5", Kind::Unknown),
            ("__double_bits(d)", Kind::Integer),
            ("__insert64_into128_at0(m, __double_bits(d))", Kind::Integer),
            ("__double_from_bits(x)", Kind::Float(8)),
            ("_mm_cvtss_f32(m) * f", Kind::Float(4)),
            ("_mm_sqrt_sd(m, m)", Kind::Vector),
            ("_mm_cvtsi128_si64(m)", Kind::Integer),
            ("g(x)", Kind::Float(8)),
            ("h(x)", Kind::Unknown),
            ("x = d", Kind::Integer),
            ("(x = y, d)", Kind::Float(8)),
            ("", Kind::Unknown),
            ("(", Kind::Unknown),
        ] {
            assert_eq!(of(text), expected, "{text}");
        }
    }

    #[test]
    fn a_pointer_goes_through_conditionals_to_arithmetic() {
        // `@` marks the pointer.
        for (text, expected) in [
            ("v = *(uint64_t*)((c ? @ : n) + 0x40);", true),
            ("v = *(uint64_t*)((c ? n : d ? @ : 0) + 0x40);", true),
            ("v = ((c ? @ : n)) & 7;", true),
            ("v = (@ = x) + 8;", true),
            ("v = (x, @) + 8;", true),
            ("v = ~@;", true),
            ("v = -@;", true),
            ("v = *(c ? @ : n);", true),
            ("v += @;", true),
            ("*(uint64_t*)x -= c ? @ : n;", true),
            ("x[@ + 1] = v;", true),
            ("v = (c ? @ : n)[2];", true),
            ("v = (@, x) + 8;", false),
            ("v = (x = @) + 8;", false),
            ("v = (@ ? x : y) + 8;", false),
            ("v = (@ == n ? x : y) + 8;", false),
            ("v = (uint64_t)(c ? @ : n) + 8;", false),
            ("v = *(uint64_t*)(c ? @ : n);", false),
            ("v = c ? @ : n;", false),
            ("v = f(c ? @ : n) + 8;", false),
            ("return c ? @ : n;", false),
            ("if (@) x = y + 8;", false),
        ] {
            let at = text.find('@').unwrap();
            let text = text.replace('@', "p");
            assert_eq!(reaches_arithmetic(&text, at, at + 1), expected, "{text}");
        }
    }

    /// `p`, `q` are `char *`, `u` is `unsigned char *`: which of them need
    /// a conversion for the sum to be one C has.
    #[test]
    fn sums_c_does_not_have_convert_their_pointers() {
        for (text, expected) in [
            ("return p - q;", ""),
            ("return p - q + x;", ""),
            ("return x + p;", ""),
            ("return x - p;", "p"),
            ("v = x - p - q;", "pq"),
            ("return p - q - q;", "q"),
            ("return p + q;", "q"),
            ("return p - u;", "pu"),
            ("return p + x - q;", ""),
            ("return x - (p - q);", ""),
            ("return x - (c ? p : q);", "pq"),
            ("return (x + y) * 3 - p;", "p"),
            ("return *(uint64_t*)p - q;", "q"),
            ("return p - (uint64_t)q;", ""),
            ("return p < q;", ""),
            ("if (x - p > 3) return p - q;", "p"),
            ("f(x - p, q);", "p"),
        ] {
            let pointers: Vec<Pointer> = text
                .match_indices(['p', 'q', 'u'])
                .filter(|&(at, _)| {
                    let near = |c: Option<char>| c.is_none_or(|c| !c.is_ascii_alphanumeric());
                    near(text[..at].chars().next_back()) && near(text[at + 1..].chars().next())
                })
                .map(|(at, name)| Pointer {
                    start: at,
                    end: at + 1,
                    to: if name == "u" { "unsigned char" } else { "char" }.to_owned(),
                    converted: Some(String::new()),
                })
                .collect();
            let mut found: Vec<&str> = unfit(text, &pointers)
                .into_iter()
                .map(|index| &text[pointers[index].start..pointers[index].end])
                .collect();
            found.sort_unstable();
            assert_eq!(found.concat(), expected, "{text}");
        }
        // A note after the pointer that is shown over with it.
        let pointer = |start, end| Pointer {
            start,
            end,
            to: "char".to_owned(),
            converted: Some(String::new()),
        };
        let text = "return p         - q;";
        assert!(unfit(text, &[pointer(7, 16), pointer(18, 19)]).is_empty());
        let text = "v1 = v2 - q         ;";
        assert_eq!(unfit(text, &[pointer(10, 20)]), [0]);
    }
}
