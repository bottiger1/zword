//! The integers of the typed text in the types they are declared with.
//!
//! The stored text computes with unsigned integers and says where the code
//! takes one as signed: `(int32_t)v1 < (int32_t)v2`. Once members and
//! parameters stand in their declared types, `(uint32_t)s->count` converts
//! what is an `int` to compare it as `(int32_t)v1` again. Here each line is
//! read as C, and written with the conversions the value needs and no
//! others: `int32_t v1 = s->count;`, `v1 < v2`.
//!
//! What a line computes stays the same number at every place that can tell:
//!
//! - an expression is asked for as many low bits as its reader takes, for
//!   its value, or for its value in its own type ([`Need`]), and a part that
//!   cannot give that keeps a conversion;
//! - a comparison, a division and a shift to the right are done in the type
//!   they had;
//! - a sum, a difference and a product are never signed where they were not:
//!   C has no signed overflow. An operand that is signed only since the
//!   types say so (a member, a global, a parameter, a call's result) says
//!   nothing of the operation, which wraps in the code. The one exception is
//!   a sum or a difference whose operands are all declared signed, given
//!   whole to a place declared signed of the same width: `s->n = s->n + 1;`,
//!   `return n + 1;`, `f(n + 1)`, `int32_t v1 = n + 1;`. `0 - n` is none:
//!   it is how the text negates, and wraps where `n` is the least number;
//! - what is not read here (a pointer, a `bool`, a floating-point number, a
//!   call's result) keeps every conversion around it.
//!
//! A 32-bit local is declared `int32_t` where that leaves fewer conversions
//! in the whole function, and a parameter as its prototype says where the
//! body reads no more of it than that has.

use std::collections::{HashMap, HashSet};

use super::operand::{self, Operator};

/// An integer type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Int {
    pub bits: u32,
    pub signed: bool,
}

const INT: Int = Int {
    bits: 32,
    signed: true,
};

/// What a printed expression is in C.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Type {
    Int(Int),
    /// A pointer, by the integer it points to where it does.
    Pointer(Option<Int>),
    Float,
    Other,
}

impl Type {
    fn int(self) -> Option<Int> {
        match self {
            Type::Int(int) => Some(int),
            _ => None,
        }
    }
}

impl Int {
    fn promoted(self) -> Int {
        if self.bits < 32 { INT } else { self }
    }

    /// The type C computes `self + other` in.
    fn common(self, other: Int) -> Int {
        let (one, two) = (self.promoted(), other.promoted());
        match one.bits.cmp(&two.bits) {
            std::cmp::Ordering::Less => two,
            std::cmp::Ordering::Greater => one,
            std::cmp::Ordering::Equal => Int {
                bits: one.bits,
                signed: one.signed && two.signed,
            },
        }
    }

    fn holds(self, other: Int) -> bool {
        self == other || self.bits > other.bits && (self.signed || !other.signed)
    }

    pub(crate) fn spelled(self) -> String {
        format!("{}int{}_t", if self.signed { "" } else { "u" }, self.bits)
    }
}

/// The least and the greatest number of `ty`.
fn bounds(ty: Int) -> (i128, i128) {
    if ty.signed {
        let half = 1i128 << (ty.bits - 1);
        (-half, half - 1)
    } else {
        (0, (1i128 << ty.bits) - 1)
    }
}

/// The integer type `spelling` names, on x86-64.
pub(crate) fn int(spelling: &str) -> Option<Int> {
    let (bits, signed) = match spelling.trim() {
        "int8_t" | "char" | "signed char" => (8, true),
        "uint8_t" | "unsigned char" => (8, false),
        "int16_t" | "short" => (16, true),
        "uint16_t" | "unsigned short" => (16, false),
        "int32_t" | "int" => (32, true),
        "uint32_t" | "unsigned int" => (32, false),
        "int64_t" | "long long" => (64, true),
        "uint64_t" | "unsigned long long" => (64, false),
        _ => return None,
    };
    Some(Int { bits, signed })
}

fn spelled(spelling: &str) -> Type {
    let spelling = spelling.trim();
    let spelling = spelling.strip_prefix("const ").unwrap_or(spelling);
    if let Some(element) = spelling.strip_suffix('*') {
        return Type::Pointer(int(element));
    }
    match (int(spelling), spelling) {
        (Some(int), _) => Type::Int(int),
        (None, "float" | "double") => Type::Float,
        _ => Type::Other,
    }
}

/// What the types of the set say of the names and places of the text.
pub(crate) trait Places {
    /// The type of the member or global `text` names.
    fn place(&self, text: &str) -> Option<Type>;
    /// Whether `text` calls one of several functions of one name, some of
    /// which return a signed 64-bit integer and some another type.
    fn overloaded(&self, _text: &str) -> bool {
        false
    }
    /// The type the callee named up to `at` of the line `line`, as `callee`
    /// spells it, takes the argument `index` of `count` as.
    fn argument(
        &self,
        callee: &str,
        line: usize,
        at: usize,
        index: usize,
        count: usize,
    ) -> Option<Type>;
    /// What of the `arguments` of the callee named up to `at` of the line
    /// `line`, each with its index and what it is read as, must be converted
    /// to what, or C++ would not take that callee but another function of
    /// its name.
    fn chosen(
        &self,
        _line: usize,
        _at: usize,
        _arguments: &[(usize, &str, Type)],
    ) -> Vec<(usize, Conversion)> {
        Vec::new()
    }
}

/// A conversion that chooses among functions of a name ([`Places::chosen`]).
#[derive(Debug, Clone)]
pub(crate) struct Conversion {
    /// The type of the parameter, or of a pointer to the object it is.
    pub to: String,
    pub how: How,
    /// What the low byte is written as, where that is a part of the text and
    /// all of the argument that is taken.
    pub low: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum How {
    /// `(T)x`.
    Cast,
    /// `(bool)(uint8_t)x`: only the low byte is given.
    Byte,
    /// `(T *)(void *)x`: the address as it is.
    Address,
    /// `*(T *)x`: the address of the object that is given.
    Object,
    /// `x` of `&x`, the object that is given.
    Place,
    /// `__double_from_bits(x)`.
    Bits(&'static str),
}

/// How much of an expression's number its reader takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Need {
    /// The number modulo two to the power of this.
    Low(u32),
    /// The same, for a store into a member that is signed.
    Stored(u32),
    /// The number.
    Same,
    /// The number, in the type the expression has (promoted).
    Typed,
}

impl Need {
    fn low(self) -> Option<u32> {
        match self {
            Need::Low(bits) | Need::Stored(bits) => Some(bits),
            _ => None,
        }
    }
}

/// An argument or a subscript of a path, and of an argument where the
/// callee's name ends, its index and their count.
type Part = (usize, Option<(usize, usize, usize)>);

#[derive(Debug, Clone)]
enum Kind {
    Name,
    Number(u64),
    /// Not read any further.
    Opaque,
    Group(usize),
    Cast(Type, usize),
    Unary(u8, usize),
    /// `f(x)[i].m`: its arguments and subscripts.
    Path(Vec<Part>),
    Binary(&'static str, usize, usize),
    Choice(usize, usize, usize),
    Assign(usize, usize),
}

#[derive(Debug, Clone)]
struct Node {
    from: usize,
    to: usize,
    kind: Kind,
    ty: Type,
    /// `f(x)` of a function declared to return a signed 64-bit integer: the
    /// line computes with all of the register, `ty`, and C has this. `ty`
    /// itself where C may have any type: then a conversion always says it.
    call: Option<Int>,
}

/// An expression written anew.
#[derive(Debug, Clone)]
struct Out {
    text: String,
    ty: Type,
    /// It binds as a conversion does, or tighter.
    tight: bool,
    /// The whole of it is one pair of parentheses.
    group: bool,
    /// It has the number the expression had, not only its low bits.
    same: bool,
    casts: usize,
    /// How many of its parts are written otherwise than before.
    changes: usize,
    /// It has a conversion that says which function of a name is called.
    chooses: bool,
}

/// Where an expression of a line stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// Its number is compared with 0.
    Truth,
    /// It is converted to a type: that of a variable where it has a name.
    Given(usize, usize, Type),
    Returned,
    /// A statement.
    Whole,
    /// `switch (x)`.
    Switched,
}

#[derive(Debug, Clone, Default)]
struct Line {
    text: String,
    nodes: Vec<Node>,
    /// The expressions of the line.
    roots: Vec<(usize, Role)>,
    /// The type of each declaration, and the names it declares.
    declares: Vec<((usize, usize), Vec<String>)>,
    /// Names in it that no part read here accounts for.
    unread: HashSet<String>,
}

const MAX_DEPTH: usize = 48;
/// What is left of a register whose low byte is written.
const BYTE_KEEPS: &str = "& 0xffffffffffffff00)";
/// Longer lines stay as they are.
const MAX_LINE: usize = 4000;

/// The variables and parameters of a function the text declares.
#[derive(Default)]
struct Names {
    /// None for a name declared as two types.
    types: HashMap<String, Option<Type>>,
    declared: HashMap<String, usize>,
    /// Those the text itself declares `int32_t`, from how it uses them: no
    /// declaration says that the code computes with them signed.
    used: HashSet<String>,
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && text.bytes().all(word)
        && !text.as_bytes()[0].is_ascii_digit()
        && !matches!(
            text,
            "return" | "else" | "do" | "goto" | "break" | "continue" | "case" | "sizeof"
        )
}

/// The words of `code` that may be names.
fn words(code: &str) -> impl Iterator<Item = &str> {
    code.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(|word| is_name(word))
}

struct Reader<'t> {
    text: &'t str,
    code: String,
    names: &'t Names,
    places: &'t dyn Places,
    nodes: Vec<Node>,
}

impl Reader<'_> {
    fn trimmed(&self, from: usize, to: usize) -> (usize, usize) {
        let part = &self.code[from..to];
        let start = from + part.len() - part.trim_start().len();
        (start, start + part.trim().len())
    }

    fn add(&mut self, from: usize, to: usize, kind: Kind, ty: Type) -> usize {
        self.nodes.push(Node {
            from,
            to,
            kind,
            ty,
            call: None,
        });
        self.nodes.len() - 1
    }

    fn opaque(&mut self, from: usize, to: usize) -> usize {
        self.add(from, to, Kind::Opaque, Type::Other)
    }

    fn close(&self, open: usize) -> Option<usize> {
        let (found, close) = operand::enclosing(&self.code, open + 1, open + 1).ok()??;
        (found == open).then_some(close)
    }

    fn read(&mut self, from: usize, to: usize, depth: usize) -> usize {
        let (from, to) = self.trimmed(from, to);
        if from >= to || depth > MAX_DEPTH {
            return self.opaque(from, to);
        }
        let code = self.code.clone();
        let operators = operand::operators(&code, from, to);
        if operators.is_empty() {
            return self.tight(from, to, depth);
        }
        self.loose(&operators, (from, to), depth)
            .unwrap_or_else(|| self.opaque(from, to))
    }

    fn loose(
        &mut self,
        operators: &[Operator<'_>],
        (from, to): (usize, usize),
        depth: usize,
    ) -> Option<usize> {
        let loosest = operators
            .iter()
            .map(|operator| operator.precedence())
            .min()?;
        let last = operators
            .iter()
            .rfind(|operator| operator.precedence() == loosest)?;
        match loosest {
            operand::COMMA => None,
            operand::ASSIGN => {
                let first = operators
                    .iter()
                    .find(|operator| operator.precedence() == operand::ASSIGN)?;
                if first.text != "=" {
                    return None;
                }
                let place = self.read(from, first.at, depth + 1);
                let value = self.read(first.end(), to, depth + 1);
                let ty = self.nodes[place].ty;
                Some(self.add(from, to, Kind::Assign(place, value), ty))
            }
            operand::CONDITION => {
                let mut open = 0usize;
                let (mut asks, mut other) = (None, None);
                for operator in operators {
                    match operator.text {
                        "?" => {
                            asks.get_or_insert(*operator);
                            open += 1;
                        }
                        ":" => {
                            open = open.checked_sub(1)?;
                            if open == 0 {
                                other = Some(*operator);
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                let (asks, other) = (asks?, other?);
                let test = self.read(from, asks.at, depth + 1);
                let one = self.read(asks.end(), other.at, depth + 1);
                let two = self.read(other.end(), to, depth + 1);
                let ty = match (self.nodes[one].ty, self.nodes[two].ty) {
                    (Type::Int(one), Type::Int(two)) => Type::Int(one.common(two)),
                    _ => Type::Other,
                };
                Some(self.add(from, to, Kind::Choice(test, one, two), ty))
            }
            _ => {
                let text = [
                    "*", "/", "%", "+", "-", "<<", ">>", "<", ">", "<=", ">=", "==", "!=", "&",
                    "^", "|", "&&", "||",
                ]
                .into_iter()
                .find(|text| *text == last.text)?;
                let one = self.read(from, last.at, depth + 1);
                let two = self.read(last.end(), to, depth + 1);
                let ty = match (text, self.nodes[one].ty, self.nodes[two].ty) {
                    ("<" | ">" | "<=" | ">=" | "==" | "!=" | "&&" | "||", ..) => Type::Int(INT),
                    ("<<" | ">>", Type::Int(one), Type::Int(_)) => Type::Int(one.promoted()),
                    (_, Type::Int(one), Type::Int(two)) => Type::Int(one.common(two)),
                    ("+" | "-", Type::Pointer(element), Type::Int(_)) => Type::Pointer(element),
                    _ => Type::Other,
                };
                Some(self.add(from, to, Kind::Binary(text, one, two), ty))
            }
        }
    }

    /// A type between parentheses that converts what comes after them.
    fn converts(&self, inner: &str, after: usize) -> bool {
        let inner = inner.trim();
        if spelled(inner) != Type::Other {
            return true;
        }
        let keyword = ["struct ", "union ", "enum ", "class ", "const "]
            .iter()
            .any(|word| inner.starts_with(word));
        // `(name)x`, but `(name)(x)` may be a call.
        keyword
            || !inner.is_empty()
                && inner
                    .bytes()
                    .all(|byte| word(byte) || byte == b' ' || byte == b':')
                && self.code.as_bytes().get(after).copied().is_some_and(word)
    }

    /// An expression without a binary operator at its top.
    fn tight(&mut self, from: usize, to: usize, depth: usize) -> usize {
        let bytes = self.code.as_bytes();
        let first = bytes[from];
        if first == b'(' {
            let Some(close) = self.close(from).filter(|close| *close < to) else {
                return self.opaque(from, to);
            };
            if close + 1 == to {
                let first = self.nodes.len();
                let inner = self.read(from + 1, close, depth + 1);
                // A comment beside the value stays where it is. Behind a
                // compare of such a call it leaves that to be read.
                // Nothing converts what is no integer, so it is no other
                // text there: `((float)p->n - 0.1f /* 0x2000 */)`.
                let called = (self.nodes[first..].iter()).any(|node| {
                    node.call.is_some()
                        || matches!(&node.kind, Kind::Path(parts)
                            if parts.iter().any(|(_, argument)| argument.is_some()))
                }) || matches!(self.nodes[inner].kind, Kind::Binary(..))
                    && matches!(self.nodes[inner].ty, Type::Other);
                if self.text[from + 1..self.nodes[inner].from].contains("/*")
                    || !called && self.text[self.nodes[inner].to..close].contains("/*")
                {
                    return self.opaque(from, to);
                }
                let ty = self.nodes[inner].ty;
                return self.add(from, to, Kind::Group(inner), ty);
            }
            let inner = self.code[from + 1..close].to_owned();
            if self.converts(&inner, close + 1) {
                let value = self.read(close + 1, to, depth + 1);
                if self.text[close + 1..self.nodes[value].from].contains("/*") {
                    return self.opaque(from, to);
                }
                let ty = spelled(&inner);
                return self.add(from, to, Kind::Cast(ty, value), ty);
            }
            return self.path(from, close + 1, to, depth);
        }
        if first.is_ascii_digit() {
            let digits = &self.code[from..to];
            let plain = digits.trim_end_matches(['u', 'U', 'l', 'L']);
            let suffix = digits[plain.len()..].to_ascii_lowercase();
            let hex = plain.starts_with("0x");
            let Some(value) = operand::number(plain) else {
                return self.opaque(from, to);
            };
            let unsigned = suffix.contains('u');
            let long = suffix.contains('l');
            let types = [(32, true), (32, false), (64, true), (64, false)];
            let ty = types.into_iter().find(|&(bits, signed)| {
                !(long && bits == 32)
                    && !(unsigned && signed)
                    && (signed || unsigned || hex)
                    && value <= u64::MAX >> (64 - bits + u32::from(signed))
            });
            let Some((bits, signed)) = ty else {
                return self.opaque(from, to);
            };
            return self.add(
                from,
                to,
                Kind::Number(value),
                Type::Int(Int { bits, signed }),
            );
        }
        if matches!(first, b'!' | b'~' | b'-' | b'*' | b'&') {
            if bytes.get(from + 1) == Some(&first) && first != b'*' && first != b'!' {
                return self.opaque(from, to);
            }
            let value = self.read(from + 1, to, depth + 1);
            if self.text[from + 1..self.nodes[value].from].contains("/*") {
                return self.opaque(from, to);
            }
            let ty = match (first, self.nodes[value].ty) {
                (b'!', _) => Type::Int(INT),
                (b'~' | b'-', Type::Int(int)) => Type::Int(int.promoted()),
                (b'*', Type::Pointer(Some(element))) => Type::Int(element),
                (b'&', _) => Type::Pointer(None),
                _ => Type::Other,
            };
            return self.add(from, to, Kind::Unary(first, value), ty);
        }
        let end = self.code[from..to]
            .find(['(', '[', '.'])
            .into_iter()
            .chain(self.code[from..to].find("->"))
            .min()
            .map_or(to, |end| from + end);
        if end == to {
            let name = &self.code[from..to];
            if !is_name(name) {
                return self.opaque(from, to);
            }
            let ty = match self.names.types.get(name) {
                Some(ty) => ty.unwrap_or(Type::Other),
                None => self.places.place(name).unwrap_or(Type::Other),
            };
            return self.add(from, to, Kind::Name, ty);
        }
        self.path(from, end, to, depth)
    }

    /// `f(x)`, `p->a[i].b`: what comes after the name or group up to `at`.
    fn path(&mut self, from: usize, mut at: usize, to: usize, depth: usize) -> usize {
        let name = at;
        let mut parts = Vec::new();
        while at < to {
            let rest = &self.code[at..to];
            if rest.starts_with(['(', '[']) {
                let call = rest.starts_with('(');
                let Some(close) = self.close(at).filter(|close| *close < to) else {
                    return self.opaque(from, to);
                };
                if call {
                    let mut starts = vec![at + 1];
                    let code = self.code.clone();
                    let all = operand::operators(&code, at + 1, close);
                    starts.extend(
                        (all.iter())
                            .filter(|operator| operator.text == ",")
                            .map(Operator::end),
                    );
                    if self.code[at + 1..close].trim().is_empty() {
                        starts.clear();
                    }
                    let count = starts.len();
                    for (index, start) in starts.iter().copied().enumerate() {
                        let end = starts.get(index + 1).map_or(close, |next| next - 1);
                        let value = self.read(start, end, depth + 1);
                        parts.push((value, Some((at, index, count))));
                    }
                } else {
                    let value = self.read(at + 1, close, depth + 1);
                    parts.push((value, None));
                }
                at = close + 1;
                continue;
            }
            let step = match (rest.starts_with("->"), rest.starts_with('.')) {
                (true, _) => 2,
                (_, true) => 1,
                _ => return self.opaque(from, to),
            };
            let length = rest[step..].bytes().take_while(|byte| word(*byte)).count();
            if length == 0 {
                return self.opaque(from, to);
            }
            at += step + length;
        }
        let code = &self.code[from..to];
        let base = &self.code[from..name];
        let element = match self.names.types.get(base) {
            // `p[i]` of a pointer to integers.
            Some(Some(Type::Pointer(Some(element))))
                if self.code[name..].starts_with('[') && self.close(name) == Some(to - 1) =>
            {
                Some(Type::Int(*element))
            }
            _ => None,
        };
        let ty = element
            .or_else(|| self.places.place(code))
            .unwrap_or(Type::Other);
        let register = Int {
            bits: 64,
            signed: false,
        };
        let called = code.ends_with(')');
        // `v->at(x)` of an `at(int)` and an `at(char)` that return different
        // types: whatever converts it stays, and where nothing does an
        // operand has to say that it is all of the register.
        let before = &self.code[..from];
        let overloaded =
            ty == Type::Other && called && !before.ends_with(')') && self.places.overloaded(code);
        let value = ["= ", "return ", "(", ", "]
            .iter()
            .any(|left| before.ends_with(left))
            && self.code[to..].starts_with([';', ',', ')']);
        let ty = match overloaded {
            true => Type::Int(Int {
                signed: value,
                ..register
            }),
            false => ty,
        };
        let node = self.add(from, to, Kind::Path(parts), ty);
        if overloaded && !value {
            self.nodes[node].call = Some(register);
        }
        if let Type::Int(
            int @ Int {
                bits: 64,
                signed: true,
            },
        ) = ty
            && called
        {
            self.nodes[node].ty = Type::Int(register);
            self.nodes[node].call = Some(int);
        }
        node
    }
}

/// The declaration `code[from..to]` begins with: where its type ends, what
/// the type is, and the names it declares.
fn declaration(code: &str, from: usize) -> Option<(usize, Type, Vec<String>)> {
    let rest = &code[from..];
    let rest = rest.trim_end().strip_suffix(';')?;
    let end = rest.find(" = ").unwrap_or(rest.len());
    // `struct S<a, b> *p`: what the angles hold names nothing here.
    let mut angles = 0i32;
    let named = ["struct ", "const ", "class ", "union ", "enum "]
        .iter()
        .any(|word| rest.starts_with(word));
    let masked: String = rest[..end]
        .chars()
        .map(|c| {
            angles += i32::from(named && c == '<') - i32::from(named && c == '>');
            match angles > 0 && c.is_ascii() || c == '>' && named {
                true => 'x',
                false => c,
            }
        })
        .collect();
    let head = masked.trim_end();
    if head.contains(['(', '[', '.', '{']) || head.contains("->") {
        return None;
    }
    let first = head.split(',').next()?;
    let name = &first[first
        .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_')
        .len()..];
    let lead = &first[..first.len() - name.len()];
    let ty = lead.trim_end();
    if !is_name(name) || ty.is_empty() || !lead.ends_with([' ', '*']) || ty.starts_with("return") {
        return None;
    }
    let last = ty.trim_end_matches(['*', ' ']);
    if !last.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '>')
        || matches!(last, "goto" | "else" | "case")
    {
        return None;
    }
    let names: Option<Vec<String>> = head[lead.len()..]
        .split(',')
        .enumerate()
        .map(|(index, name)| {
            // `struct T *v1, *v2;`: the star of the first is in the type.
            let name = match index {
                0 => name.trim(),
                _ => name
                    .trim()
                    .strip_prefix(&ty[last.len()..].replace(' ', ""))?,
            };
            is_name(name).then(|| name.to_owned())
        })
        .collect();
    Some((from + ty.len(), spelled(ty), names?))
}

/// A declaration in a line: where its type starts and ends, what the type is,
/// and the names it declares.
type Declaration = (usize, usize, Type, Vec<String>);

/// The declarations of `code` from `from` on, where it is nothing but some of
/// several types: `uint32_t v1, v2; struct T *v3;`.
fn declarations(code: &str, from: usize) -> Option<Vec<Declaration>> {
    let mut at = from;
    let mut out = Vec::new();
    for one in code[from..].trim_end().split_inclusive("; ") {
        let (end, ty, names) = declaration(&code[..at + one.trim_end().len()], at)?;
        if one.contains(" = ") {
            return None;
        }
        out.push((at, end, ty, names));
        at += one.len();
    }
    (out.len() > 1).then_some(out)
}

/// The line `text` read as a statement.
fn line(text: &str, names: &Names, places: &dyn Places) -> Option<Line> {
    if text.len() > MAX_LINE {
        return None;
    }
    let code = operand::code(text)?;
    let mut reader = Reader {
        text,
        code: code.clone(),
        names,
        places,
        nodes: Vec::new(),
    };
    let mut out = Line {
        text: text.to_owned(),
        ..Line::default()
    };
    let mut at = code.len() - code.trim_start().len();
    let end = code.trim_end().len();
    let mut covered: Vec<(usize, usize)> = Vec::new();
    // `} else `, `else `, `do {`.
    loop {
        let rest = &code[at..end.max(at)];
        let step = ["} ", "else ", "{ "]
            .iter()
            .find(|word| rest.starts_with(**word))
            .map(|word| word.len());
        match step {
            Some(step) => at += step,
            None => break,
        }
    }
    loop {
        let rest = &code[at..end.max(at)];
        let role = match rest {
            _ if rest.starts_with("if (") => Some((4, Role::Truth)),
            _ if rest.starts_with("while (") => Some((7, Role::Truth)),
            _ if rest.starts_with("switch (") => Some((8, Role::Switched)),
            _ => None,
        };
        let Some((step, role)) = role else {
            break;
        };
        let close = reader.close(at + step - 1)?;
        let root = reader.read(at + step, close, 0);
        out.roots.push((root, role));
        covered.push((at, close + 1));
        at = close + 1;
        at += code[at..].len() - code[at..].trim_start().len();
        at = at.min(end);
    }
    let rest = &code[at.min(end)..end];
    if rest.starts_with("for (") {
        let close = reader.close(at + 4)?;
        let inside = at + 5;
        let ends: Vec<usize> = code[inside..close]
            .match_indices(';')
            .map(|(found, _)| inside + found)
            .collect();
        let [first, second] = ends.as_slice() else {
            return None;
        };
        let head = &code[inside..=*first];
        if let Some((ty_end, ty, declared)) = declaration(head, 0) {
            let equals = head.find(" = ")?;
            let [name] = declared.as_slice() else {
                return None;
            };
            let name_at = inside + head[..equals].rfind(name.as_str())?;
            let root = reader.read(inside + equals + 3, *first, 0);
            let role = Role::Given(name_at, name_at + name.len(), ty);
            out.roots.push((root, role));
            out.declares.push(((inside, inside + ty_end), declared));
        } else if *first > inside {
            let root = reader.read(inside, *first, 0);
            out.roots.push((root, Role::Whole));
        }
        for (from, to, role) in [
            (first + 1, *second, Role::Truth),
            (second + 1, close, Role::Whole),
        ] {
            if !code[from..to].trim().is_empty() {
                let root = reader.read(from, to, 0);
                out.roots.push((root, role));
            }
        }
        covered.push((at, close + 1));
        if code[close + 1..end].trim() == "{" {
            covered.push((close + 1, end));
        }
    } else if matches!(
        rest,
        "" | "{" | "}" | ";" | "do {" | "break;" | "continue;" | "return;" | "} else {"
    ) {
        covered.push((at.min(end), end));
    } else if let Some(value) = rest.strip_prefix("return ") {
        if let Some(value) = value.strip_suffix(';') {
            let start = at + "return ".len();
            let root = reader.read(start, start + value.len(), 0);
            out.roots.push((root, Role::Returned));
            covered.push((at, end));
        }
    } else if let Some(all) = declarations(&code, at) {
        out.declares = (all.into_iter())
            .map(|(from, to, _, declared)| ((from, to), declared))
            .collect();
        covered.push((at, end));
    } else if let Some((ty_end, ty, declared)) = declaration(&code, at) {
        out.declares.push(((at, ty_end), declared.clone()));
        covered.push((at, end));
        if let Some(equals) = code[at..end].find(" = ") {
            let [name] = declared.as_slice() else {
                return None;
            };
            let name_at = at + code[at..at + equals].rfind(name.as_str())?;
            let root = reader.read(at + equals + 3, end - 1, 0);
            out.roots
                .push((root, Role::Given(name_at, name_at + name.len(), ty)));
        }
    } else if rest.ends_with(';') && !rest[..rest.len() - 1].contains(';') {
        let root = reader.read(at, end - 1, 0);
        out.roots.push((root, Role::Whole));
        covered.push((at, end));
    }
    for (index, _) in code.char_indices().filter(|(at, _)| {
        word(code.as_bytes()[*at]) && (*at == 0 || !word(code.as_bytes()[at - 1]))
    }) {
        if !covered
            .iter()
            .any(|(from, to)| *from <= index && index < *to)
            && let Some(name) = words(&code[index..]).next()
        {
            out.unread.insert(name.to_owned());
        }
    }
    out.nodes = reader.nodes;
    for node in &out.nodes {
        if matches!(node.kind, Kind::Opaque) {
            out.unread
                .extend(words(&code[node.from..node.to]).map(str::to_owned));
        }
    }
    Some(out)
}

/// Writes a line with its variables in the types `now`.
struct Writer<'l> {
    line: &'l Line,
    index: usize,
    /// The names that are declared otherwise than before.
    now: &'l HashMap<String, Int>,
    /// Those of them a prototype gives the type of.
    stated: &'l HashSet<String>,
    /// Parameters that are `int` to the header and unsigned in the code.
    wrapping: &'l HashSet<String>,
    /// The names the text declares; any other has its type by the types.
    declares: &'l HashMap<String, Option<Type>>,
    used: &'l HashSet<String>,
    places: &'l dyn Places,
    returns: Type,
    returns_declared: bool,
    known: HashMap<(usize, Need), Option<Out>>,
}

impl<'l> Writer<'l> {
    fn new(
        text: &'l Text,
        names: &'l Names,
        places: &'l dyn Places,
        (line, index): (&'l Line, usize),
        (now, stated): (&'l HashMap<String, Int>, &'l HashSet<String>),
    ) -> Self {
        Writer {
            line,
            index,
            now,
            stated,
            wrapping: &text.wrapping,
            declares: &names.types,
            used: &names.used,
            places,
            returns: text.returns,
            returns_declared: text.returns_declared,
            known: HashMap::new(),
        }
    }

    fn node(&self, node: usize) -> &Node {
        &self.line.nodes[node]
    }

    fn text(&self, node: usize) -> &str {
        let node = self.node(node);
        &self.line.text[node.from..node.to]
    }

    /// The type C gives `node` as it stands.
    fn shown(&self, node: usize) -> Type {
        let node = self.node(node);
        node.call.map_or(node.ty, Type::Int)
    }

    /// The text of `node` with `parts` of it written anew.
    fn with(&self, node: usize, parts: &[(usize, &Out)], ty: Type, tight: bool) -> Out {
        let Node { from, to, .. } = *self.node(node);
        self.spliced((from, to), parts, ty, tight)
    }

    fn spliced(
        &self,
        (from, to): (usize, usize),
        parts: &[(usize, &Out)],
        ty: Type,
        tight: bool,
    ) -> Out {
        let mut text = String::new();
        let mut at = from;
        for (part, out) in parts {
            let part = self.node(*part);
            text.push_str(&self.line.text[at..part.from]);
            text.push_str(&out.text);
            at = part.to;
        }
        text.push_str(&self.line.text[at..to]);
        Out {
            text,
            ty,
            tight,
            group: false,
            same: parts.iter().all(|(_, out)| out.same),
            casts: parts.iter().map(|(_, out)| out.casts).sum(),
            changes: parts.iter().map(|(_, out)| out.changes).sum(),
            chooses: parts.iter().any(|(_, out)| out.chooses),
        }
    }

    fn cast(&self, to: Int, out: &Out, (before, same): (bool, bool)) -> Out {
        let spelled = to.spelled();
        Out {
            text: match out.tight {
                true => format!("({spelled}){}", out.text),
                false => format!("({spelled})({})", out.text),
            },
            ty: Type::Int(to),
            tight: true,
            group: false,
            same,
            casts: out.casts + 1,
            changes: out.changes + usize::from(!before),
            chooses: out.chooses,
        }
    }

    fn best(found: Vec<Out>) -> Option<Out> {
        found
            .into_iter()
            .min_by_key(|out| (out.casts, out.changes, out.text.len()))
    }

    /// `node` written so that its reader gets what it takes.
    fn write(&mut self, node: usize, need: Need) -> Option<Out> {
        // What has no integer type is kept as it is, but for its parts.
        let need = match self.node(node).ty {
            Type::Int(_) => need,
            _ => Need::Typed,
        };
        if let Some(known) = self.known.get(&(node, need)) {
            return known.clone();
        }
        let out = self.written(node, need);
        self.known.insert((node, need), out.clone());
        out
    }

    fn written(&mut self, node: usize, need: Need) -> Option<Out> {
        let Node { kind, ty, .. } = self.node(node).clone();
        match kind {
            Kind::Opaque => {
                let known = words(self.text(node)).any(|name| self.now.contains_key(name));
                (!known).then(|| self.with(node, &[], ty, false))
            }
            Kind::Number(_) => Some(self.with(node, &[], ty, true)),
            Kind::Name => self.name(node, need),
            Kind::Group(inner) => {
                let out = self.write(inner, need)?;
                // A comment behind the value stays where it is.
                let noted = self.line.text[self.node(inner).to..self.node(node).to].contains("/*");
                if out.changes > 0 && self.plain(&out) && !noted {
                    return Some(out);
                }
                let mut whole = self.with(node, &[(inner, &out)], out.ty, true);
                whole.group = true;
                Some(whole)
            }
            Kind::Cast(to, value) => self.converted(node, (to, value), need),
            Kind::Unary(operator, value) => self.unary(node, (operator, value), need),
            Kind::Path(parts) => {
                let mut at = self.node(node).from;
                let mut beside = String::new();
                for (part, _) in &parts {
                    beside.push_str(&self.line.text[at..self.node(*part).from]);
                    at = self.node(*part).to;
                }
                beside.push_str(&self.line.text[at..self.node(node).to]);
                if words(&beside).any(|name| self.now.contains_key(name)) {
                    return None;
                }
                let mut written = Vec::new();
                for (part, argument) in &parts {
                    let mut out = match argument {
                        None => self.write(*part, Need::Same)?,
                        Some(argument) => {
                            let from = self.node(node).from;
                            self.argument(*part, from, *argument)?
                        }
                    };
                    let from = self.node(*part);
                    out = ungrouped(out, &from.kind);
                    written.push((*part, out));
                }
                self.choose(&parts, &mut written);
                let parts: Vec<(usize, &Out)> =
                    written.iter().map(|(part, out)| (*part, out)).collect();
                let mut whole = self.with(node, &parts, ty, true);
                whole.same = true;
                let (Some(now), Type::Int(was)) = (self.node(node).call, ty) else {
                    return Some(whole);
                };
                whole.ty = Type::Int(now);
                whole.same = false;
                if now != was && need.low().is_some_and(|low| low <= now.bits) {
                    return Some(whole);
                }
                Some(self.cast(was, &whole, (false, true)))
            }
            Kind::Binary(operator, one, two) => self.binary(node, operator, (one, two), need),
            Kind::Choice(test, one, two) => {
                let test_out = self.truth(test)?;
                let (Type::Int(a), Type::Int(b)) = (self.node(one).ty, self.node(two).ty) else {
                    let (one_out, two_out) =
                        (self.write(one, Need::Typed)?, self.write(two, Need::Typed)?);
                    let parts = [(test, &test_out), (one, &one_out), (two, &two_out)];
                    return Some(self.with(node, &parts, ty, false));
                };
                let of = a.common(b);
                let low = need.low().filter(|low| *low <= of.bits);
                let bits = low.unwrap_or(of.bits);
                let mut found = Vec::new();
                let ones = self.sides(one, bits, of);
                let twos = self.sides(two, bits, of);
                for a in &ones {
                    for b in &twos {
                        let Some(now) = common(a, b) else { continue };
                        if now.bits < bits || low.is_none() && now != of {
                            continue;
                        }
                        let parts = [(test, &test_out), (one, a), (two, b)];
                        let mut whole = self.with(node, &parts, Type::Int(now), false);
                        whole.same = now == of && (bits == of.bits || a.same && b.same);
                        found.push(whole);
                    }
                }
                Self::best(found)
            }
            Kind::Assign(place, value) => {
                let (place_out, value_out) = self.assigned(place, value)?;
                let now = place_out.ty;
                if now != ty
                    && !need
                        .low()
                        .is_some_and(|low| now.int().is_some_and(|now| low <= now.bits))
                {
                    return None;
                }
                let parts = [(place, &place_out), (value, &value_out)];
                let mut whole = self.with(node, &parts, now, false);
                whole.same = now == ty;
                Some(whole)
            }
        }
    }

    /// Converts what decides which function of a name each call of a path
    /// takes ([`Places::chosen`]).
    fn choose(&self, parts: &[Part], written: &mut [(usize, Out)]) {
        let mut calls: Vec<usize> = parts
            .iter()
            .filter_map(|(_, one)| Some((*one)?.0))
            .collect();
        calls.dedup();
        for call in calls {
            let index = |at: usize| parts[at].1.filter(|one| one.0 == call).map(|one| one.1);
            let list: Vec<(usize, &str, Type)> = (written.iter().enumerate())
                .filter_map(|(at, (_, out))| Some((index(at)?, out.text.as_str(), out.ty)))
                .collect();
            for (argument, conversion) in self.places.chosen(self.index, call, &list) {
                let Some(at) = (0..parts.len()).find(|&at| index(at) == Some(argument)) else {
                    continue;
                };
                let out = &mut written[at].1;
                let Conversion { to, how, low } = conversion;
                let cast = format!("({to})");
                // `(long)v1` says it already.
                if matches!(how, How::Cast | How::Byte | How::Address)
                    && out.tight
                    && out.text.starts_with(&cast)
                {
                    continue;
                }
                let text = low.as_ref().unwrap_or(&out.text);
                let tight = low.is_none() && out.tight
                    || operand::code(text)
                        .is_some_and(|code| operand::operators(&code, 0, code.len()).is_empty());
                let text = match tight || matches!(how, How::Bits(_) | How::Place) {
                    true => text.clone(),
                    false => format!("({text})"),
                };
                *out = Out {
                    text: match how {
                        How::Cast => cast + &text,
                        How::Byte => cast + "(uint8_t)" + &text,
                        How::Address => cast + "(void *)" + &text,
                        How::Object => format!("*{cast}{text}"),
                        How::Place => text,
                        How::Bits(function) => format!("{function}({text})"),
                    },
                    ty: match how {
                        How::Object | How::Place => Type::Other,
                        _ => spelled(&to),
                    },
                    tight: true,
                    group: false,
                    casts: out.casts + 1,
                    changes: out.changes + 1,
                    chooses: true,
                    ..out.clone()
                };
            }
        }
    }

    /// A name, a number or a path: what needs no parentheses anywhere.
    fn plain(&self, out: &Out) -> bool {
        out.tight && !out.text.starts_with(['(', '-', '~', '!', '*', '&'])
    }

    fn name(&mut self, node: usize, need: Need) -> Option<Out> {
        let ty = self.node(node).ty;
        let name = self.text(node);
        let Some(&now) = self.now.get(name) else {
            return Some(self.with(node, &[], ty, true));
        };
        let was = ty.int()?;
        let mut out = self.with(node, &[], Type::Int(now), true);
        out.same = now == was;
        if now == was || need.low().is_some_and(|low| low <= now.bits.min(was.bits)) {
            return Some(out);
        }
        // What is above the bits of its type is not known.
        (now.bits >= was.bits).then(|| self.cast(was, &out, (false, true)))
    }

    fn converted(&mut self, node: usize, (to, value): (Type, usize), need: Need) -> Option<Out> {
        let from = self.node(value).ty;
        let keep = |this: &Self, out: &Out| {
            let mut kept = this.with(node, &[(value, out)], to, true);
            // What is below its bits decides the number it has.
            kept.same = true;
            kept.casts += 1;
            kept
        };
        let Type::Int(to_int) = to else {
            let need = match (to, from) {
                (Type::Pointer(_), Type::Int(_)) => Need::Low(64),
                (Type::Float, Type::Int(_)) => Need::Same,
                _ => Need::Typed,
            };
            let out = self.write(value, need)?;
            return Some(keep(self, &out));
        };
        let Type::Int(from) = from else {
            // `(uint64_t)(struct s_1 *)p`: the address, whatever it is of.
            if to_int.bits == 64
                && let Kind::Cast(Type::Pointer(_), inner) = self.node(value).kind
                && matches!(self.node(inner).ty, Type::Pointer(_))
            {
                let out = self.write(inner, Need::Typed)?;
                let mut out = self.cast(to_int, &out, (true, true));
                out.changes += 1;
                return Some(out);
            }
            let out = self.write(value, Need::Typed)?;
            return Some(keep(self, &out));
        };
        let mut found = Vec::new();
        let low = need.low().filter(|low| *low <= to_int.bits);
        let whole = self.write(value, Need::Low(to_int.bits));
        if let Some(low) = low {
            let need = match need {
                Need::Stored(_) => Need::Stored(low),
                _ => Need::Low(low),
            };
            found.extend(self.write(value, need));
        } else {
            found.extend(whole.clone().filter(|out| out.ty == to));
            if need != Need::Typed && to_int.holds(from) {
                found.extend(self.write(value, Need::Same));
            }
        }
        // `(int32_t)*(uint32_t*)p` is `*(int32_t*)p`.
        if let Kind::Unary(b'*', address) = self.node(value).kind
            && let Kind::Cast(Type::Pointer(Some(_)), inner) = self.node(address).kind
            && (from.bits, from.signed) == (to_int.bits, !to_int.signed)
            && let Some(inner_out) = self.write(inner, Need::Low(64))
            && let Some(at) = self.text(address).find('*')
        {
            let kept = self.with(value, &[(inner, &inner_out)], to, true);
            let lead = self.node(address).from - self.node(value).from;
            let mut text = kept.text;
            text.replace_range(lead + 1..lead + at, &to_int.spelled());
            found.push(Out { text, ..kept });
        }
        for out in &mut found {
            out.changes += 1;
            out.same = out.ty == to && low.is_none_or(|low| low == to_int.bits)
                || out.same && to_int.holds(from);
        }
        if let Some(whole) = whole {
            found.push(keep(self, &whole));
        }
        Self::best(found)
    }

    /// The ways to write an operand C converts to `of`, of which the low
    /// `bits` bits are read: as it is, in its own type, and converted.
    fn sides(&mut self, node: usize, bits: u32, of: Int) -> Vec<Out> {
        let mut found: Vec<Out> = Vec::new();
        found.extend(self.write(node, Need::Low(bits)));
        let was = self.node(node).ty.int();
        let same = bits == of.bits && was.is_some_and(|was| of.holds(was));
        let unsigned = Int {
            bits: 32,
            signed: false,
        };
        let converted = found.first().map(|out| match self.node(node).kind {
            // `v1 + 1u`, not `v1 + (uint32_t)1`.
            Kind::Number(value)
                if of == unsigned && u32::try_from(value).is_ok() && out.ty == Type::Int(INT) =>
            {
                Out {
                    text: format!("{}u", out.text),
                    ty: Type::Int(of),
                    changes: out.changes + 1,
                    ..out.clone()
                }
            }
            // Rather the other side: `(uint64_t)f(x) - 3`.
            Kind::Number(_) => {
                let mut out = self.cast(of, out, (false, same));
                out.changes += 1;
                out
            }
            _ => self.cast(of, out, (false, same)),
        });
        found.extend(self.write(node, Need::Typed));
        found.extend(converted);
        found
    }

    fn unary(&mut self, node: usize, (operator, value): (u8, usize), need: Need) -> Option<Out> {
        let ty = self.node(node).ty;
        match operator {
            b'!' => {
                let out = self.truth(value)?;
                let mut whole = self.with(node, &[(value, &out)], ty, true);
                whole.same = true;
                Some(whole)
            }
            b'~' | b'-' if ty.int().is_some() => {
                let of = ty.int()?;
                let wraps = operator == b'-' && of.signed && self.negates(value);
                if wraps && need.low().is_none_or(|low| low > of.bits) {
                    let whole = self.write(node, Need::Low(of.bits))?;
                    return Some(self.cast(of, &whole, (false, true)));
                }
                let low = need.low().filter(|low| *low <= of.bits);
                let bits = low.unwrap_or(of.bits);
                let unsigned = Int {
                    bits: of.bits,
                    signed: false,
                };
                let to = if low.is_some() { unsigned } else { of };
                let mut found = Vec::new();
                for out in self.sides(value, bits, to) {
                    let Some(now) = out.ty.int().map(Int::promoted) else {
                        continue;
                    };
                    if now.bits < bits
                        || low.is_none() && now != of
                        || operator == b'-'
                            && now.signed
                            && (wraps || !(now == of && (bits == of.bits || out.same)))
                    {
                        continue;
                    }
                    let mut whole = self.with(node, &[(value, &out)], Type::Int(now), true);
                    whole.same = now == of && (bits == of.bits || out.same);
                    found.push(whole);
                }
                Self::best(found)
            }
            _ => {
                if operator == b'&' && self.now.contains_key(self.text(value)) {
                    return None;
                }
                let out = self.write(value, Need::Typed)?;
                Some(self.with(node, &[(value, &out)], ty, true))
            }
        }
    }

    fn binary(
        &mut self,
        node: usize,
        operator: &'static str,
        (one, two): (usize, usize),
        need: Need,
    ) -> Option<Out> {
        let ty = self.node(node).ty;
        if matches!(operator, "&&" | "||") {
            let (a, b) = (self.truth(one)?, self.truth(two)?);
            let mut whole = self.with(node, &[(one, &a), (two, &b)], ty, false);
            whole.same = true;
            return Some(whole);
        }
        let (Type::Int(a), Type::Int(b)) = (self.node(one).ty, self.node(two).ty) else {
            let (a, b) = (self.write(one, Need::Typed)?, self.write(two, Need::Typed)?);
            return Some(self.with(node, &[(one, &a), (two, &b)], ty, false));
        };
        let mut found = Vec::new();
        let result = if operator == "<<" {
            a.promoted()
        } else {
            a.common(b)
        };
        let wraps = result.signed && self.wraps(node, operator, one);
        if wraps && need.low().is_none_or(|low| low > result.bits) {
            // The number it wraps to, in the type it had.
            let whole = self.write(node, Need::Low(result.bits))?;
            return Some(self.cast(result, &whole, (false, true)));
        }
        if matches!(operator, "<<" | ">>") {
            let of = a.promoted();
            let left = operator == "<<";
            let low = need.low().filter(|low| left && *low <= of.bits);
            let bits = low.unwrap_or(of.bits);
            let to = Int {
                signed: of.signed && low.is_none(),
                ..of
            };
            let count = self.write(two, Need::Same)?;
            for a in self.sides(one, bits, to) {
                let Some(now) = a.ty.int().map(Int::promoted) else {
                    continue;
                };
                if now.bits != of.bits
                    || (!left || low.is_none()) && now != of
                    || left && now.signed && (wraps || !(now == of && (bits == of.bits || a.same)))
                {
                    continue;
                }
                let parts = [(one, &a), (two, &count)];
                let mut whole = self.with(node, &parts, Type::Int(now), false);
                whole.same = now == of && (bits == of.bits || a.same);
                found.push(whole);
            }
            return Self::best(found);
        }
        let of = a.common(b);
        let relation = matches!(operator, "<" | ">" | "<=" | ">=" | "==" | "!=");
        let equality = matches!(operator, "==" | "!=");
        let arithmetic = matches!(operator, "+" | "-" | "*");
        let low = need
            .low()
            .filter(|low| *low <= of.bits && !relation && !matches!(operator, "/" | "%"));
        let bits = low.unwrap_or(of.bits);
        let to = Int {
            bits: if bits > 32 { 64 } else { 32 },
            signed: of.signed && low.is_none(),
        };
        let to = if low.is_none() { of } else { to };
        let stored =
            matches!(need, Need::Stored(_)) && low.is_some() && matches!(operator, "+" | "-");
        let sides = |this: &mut Self, side: usize| {
            let mut found = this.sides(side, bits, to);
            if stored {
                found.extend(this.write(side, Need::Stored(bits)));
            }
            found
        };
        let ones = sides(self, one);
        let twos = sides(self, two);
        for a in &ones {
            for b in &twos {
                let Some(now) = common(a, b) else { continue };
                // `v & 2` is no less than 0 whatever `v` is.
                let masked = operator == "&"
                    && need == Need::Same
                    && now.bits == of.bits
                    && [one, two].iter().any(|side| {
                        matches!(self.node(*side).kind, Kind::Number(value) if value < 1 << 31)
                    });
                let equal = now == of && (bits == of.bits || a.same && b.same);
                let fits = if equality {
                    now.bits == of.bits
                } else if low.is_none() {
                    now == of || masked
                } else {
                    now.bits >= bits
                };
                let overflows = arithmetic
                    && now.signed
                    && (!equal || wraps)
                    && !(stored && self.declared(node));
                // `(uint32_t)n < m`: that it is no comparison of `int` is said.
                let ordered = matches!(operator, "<" | ">" | "<=" | ">=" | "/" | "%");
                let unsaid = |side: usize, out: &Out| {
                    let signed = out.ty.int().is_some_and(|ty| ty.promoted().signed);
                    let narrow = self.node(side).ty.int().is_some_and(|ty| ty.bits < 32);
                    signed && !narrow && !matches!(self.node(side).kind, Kind::Number(_))
                };
                let hidden =
                    ordered && !now.signed && !of.signed && (unsaid(one, a) || unsaid(two, b));
                if !fits || overflows || hidden {
                    continue;
                }
                let (mut a, mut b) = (a.clone(), b.clone());
                if equality && now.bits == 32 {
                    self.negative(two, &a, &mut b);
                    self.negative(one, &b, &mut a);
                }
                let ty = if relation { ty } else { Type::Int(now) };
                let mut whole = self.with(node, &[(one, &a), (two, &b)], ty, false);
                whole.same = relation || equal || masked;
                found.push(whole);
            }
        }
        Self::best(found)
    }

    /// Whether `operator` at `node`, of which `one` is the left side, computes
    /// with a parameter that is signed only since the header says so.
    fn wraps(&self, node: usize, operator: &str, one: usize) -> bool {
        match operator {
            "+" | "-" | "*" => self.retyped(node) && !self.fits(node),
            "<<" => self.retyped(one) && !self.fits(node),
            _ => false,
        }
    }

    /// Whether `-node` wraps where `node` is the least of its type.
    fn negates(&self, node: usize) -> bool {
        let Some(ty) = self.node(node).ty.int().map(Int::promoted) else {
            return false;
        };
        let least = bounds(ty).0;
        self.retyped(node) && self.range(node).is_none_or(|(low, _)| low <= least)
    }

    /// Whether no operand can make the number of `node` leave its type.
    fn fits(&self, node: usize) -> bool {
        let Some(ty) = self.node(node).ty.int().map(Int::promoted) else {
            return false;
        };
        let (least, most) = bounds(ty);
        self.range(node)
            .is_some_and(|(low, high)| least <= low && high <= most)
    }

    /// The least and the greatest number `node` can have, if none of its
    /// parts leaves its own type.
    fn range(&self, node: usize) -> Option<(i128, i128)> {
        let all = bounds(self.node(node).ty.int()?);
        let within =
            |(low, high): (i128, i128)| (all.0 <= low && high <= all.1).then_some((low, high));
        let of = |low: &[i128]| Some((*low.iter().min()?, *low.iter().max()?));
        match self.node(node).kind {
            Kind::Number(value) => Some((i128::from(value), i128::from(value))),
            Kind::Group(inner) => self.range(inner),
            Kind::Cast(_, inner) => Some(
                self.range(inner)
                    .filter(|(low, high)| all.0 <= *low && *high <= all.1)
                    .unwrap_or(all),
            ),
            Kind::Binary(operator @ ("+" | "-" | "*" | "<<" | "&"), one, two) => {
                let (a, b) = (self.range(one)?, self.range(two)?);
                match operator {
                    "+" => Some((a.0 + b.0, a.1 + b.1)),
                    "-" => Some((a.0 - b.1, a.1 - b.0)),
                    "*" => of(&[
                        a.0.checked_mul(b.0)?,
                        a.0.checked_mul(b.1)?,
                        a.1.checked_mul(b.0)?,
                        a.1.checked_mul(b.1)?,
                    ]),
                    "<<" if a.0 >= 0 && b.0 == b.1 && (0..64).contains(&b.0) => {
                        Some((a.0.checked_mul(1 << b.0)?, a.1.checked_mul(1 << b.0)?))
                    }
                    // A negative number has no shift to the left.
                    "<<" => None,
                    "&" if b.0 >= 0 => Some((0, b.1)),
                    "&" if a.0 >= 0 => Some((0, a.1)),
                    _ => Some(all),
                }
                .and_then(within)
            }
            _ => Some(all),
        }
    }

    /// Whether `node` is signed, or a part of it that decides its type is,
    /// only since the types say so: the code computes with the register or
    /// the memory, whose sign nothing there tells. A conversion the text
    /// writes is the code's own.
    fn retyped(&self, node: usize) -> bool {
        let signed = self.node(node).ty.int().is_some_and(|ty| ty.signed);
        match self.node(node).kind {
            Kind::Group(inner) | Kind::Unary(b'-' | b'~', inner) => self.retyped(inner),
            Kind::Binary("<<" | ">>", one, _) => self.retyped(one),
            Kind::Binary("+" | "-" | "*" | "/" | "%" | "&" | "|" | "^", one, two) => {
                self.retyped(one) || self.retyped(two)
            }
            Kind::Choice(_, one, two) => self.retyped(one) || self.retyped(two),
            Kind::Path(_) | Kind::Unary(b'*', _) => signed,
            Kind::Name => {
                let name = self.text(node);
                signed && (self.wrapping.contains(name) || !self.declares.contains_key(name))
            }
            _ => false,
        }
    }

    /// Whether `node` is a sum or a difference of nothing but values that are
    /// declared as `to`, or signed and narrower.
    fn signed_sum(&self, node: usize, to: Int) -> bool {
        let of = |ty: Type| ty.int().is_some_and(|ty| ty.signed && ty.bits <= to.bits);
        match self.node(node).kind {
            Kind::Group(inner) => self.signed_sum(inner, to),
            // `(uint64_t)(int32_t)v1 + 1`: a register, of which `to` takes
            // the low half.
            Kind::Cast(Type::Int(cast), inner)
                if cast.bits >= to.bits && (to == INT || cast.signed) =>
            {
                self.signed_sum(inner, to)
            }
            // `0 - n` is what the code negates, no difference of the source.
            Kind::Binary("-", one, _) if self.zero(one) => false,
            Kind::Binary("+" | "-", one, two) => {
                self.signed_sum(one, to) && self.signed_sum(two, to)
            }
            Kind::Number(value) => value < 1 << 31,
            Kind::Path(_) => of(self.shown(node)),
            // `*p` as `p[1]`: of a variable declared a pointer.
            Kind::Unary(b'*', pointer) if matches!(self.node(pointer).kind, Kind::Name) => {
                of(self.node(node).ty)
            }
            Kind::Name => match self.now.get(self.text(node)) {
                Some(now) => of(Type::Int(*now)),
                None => !self.used.contains(self.text(node)) && of(self.node(node).ty),
            },
            _ => false,
        }
    }

    /// Whether `node` is the number 0, converted or not.
    fn zero(&self, node: usize) -> bool {
        match self.node(node).kind {
            Kind::Group(inner) | Kind::Cast(_, inner) => self.zero(inner),
            Kind::Number(value) => value == 0,
            _ => false,
        }
    }

    /// Whether every variable in `node` has the type a prototype gives it.
    fn declared(&self, node: usize) -> bool {
        words(self.text(node))
            .all(|name| !self.now.contains_key(name) || self.stated.contains(name))
    }

    /// `0xffffffff`, beside or given to an `int`, as the -1 it is there.
    fn negative(&self, node: usize, beside: &Out, out: &mut Out) {
        let int = Type::Int(INT);
        if let Kind::Number(value) = self.node(node).kind
            && beside.ty == int
            && out.ty != int
            && out.casts == 0
            && (0xffff_ff00..=0xffff_ffff).contains(&value)
        {
            out.text = format!("-{}", 0x1_0000_0000 - value);
            out.ty = int;
            out.changes += 1;
        }
    }

    /// `node` for a reader that compares all of the `bits` bits of its
    /// promoted type: with as many bits that are right, or its number.
    fn whole_number(&mut self, node: usize, bits: u32) -> Option<Out> {
        let of = self.node(node).ty.int()?;
        if of.bits < bits {
            return self.write(node, Need::Typed);
        }
        self.write(node, Need::Low(bits))
            .filter(|out| out.ty.int().is_some_and(|now| now.bits == bits))
            .or_else(|| self.write(node, Need::Typed))
    }

    fn truth(&mut self, node: usize) -> Option<Out> {
        let Type::Int(of) = self.node(node).ty else {
            return self.write(node, Need::Typed);
        };
        let mut found = Vec::new();
        found.extend(
            self.write(node, Need::Low(of.bits))
                .filter(|out| out.ty.int().is_some_and(|now| now.bits == of.bits)),
        );
        found.extend(self.write(node, Need::Same));
        Self::best(found)
    }

    /// The argument `node` of the call that begins at `from`.
    fn argument(
        &mut self,
        node: usize,
        from: usize,
        (at, index, count): (usize, usize, usize),
    ) -> Option<Out> {
        // `(uint32_t)(((uint64_t)v1 & 0xffffffffffffff00) | 1)`: without the
        // conversion the readable view would take the byte alone for the
        // argument, which is a guess (`guesses::byte_merge`).
        if self.text(node).contains(BYTE_KEEPS) {
            let Node { from, to, ty, .. } = *self.node(node);
            let known = words(&self.line.text[from..to]).any(|name| self.now.contains_key(name));
            return (!known).then(|| self.with(node, &[], ty, false));
        }
        let callee = &self.line.text[from..at];
        let need = match (self.places).argument(callee, self.index, at, index, count) {
            Some(Type::Int(to)) => self.taken(node, to, true),
            _ => self.kept(node),
        };
        self.write(node, need)
    }

    /// `place = value`, both written anew.
    fn assigned(&mut self, place: usize, value: usize) -> Option<(Out, Out)> {
        let name = self.text(place);
        let changed = self.now.get(name).copied();
        let place_out = match changed {
            Some(now) => self.with(place, &[], Type::Int(now), true),
            None => self.write(place, Need::Typed)?,
        };
        let value_out = self.given(value, place_out.ty, changed.is_none())?;
        Some((place_out, value_out))
    }

    /// What a place of the type `to` takes of `node`, all of it: where
    /// `declared` says that the type is the code's or a declaration's own, a
    /// sum of values declared signed may be the signed sum it reads as.
    fn taken(&self, node: usize, to: Int, declared: bool) -> Need {
        if declared && to.signed && to.bits >= 32 && self.signed_sum(node, to) {
            Need::Stored(to.bits)
        } else {
            Need::Low(to.bits)
        }
    }

    /// What a reader takes of `node` whose type is not known. A call given
    /// whole gives it the register, whatever the sign.
    fn kept(&self, node: usize) -> Need {
        match self.node(node).kind {
            Kind::Group(inner) => self.kept(inner),
            _ if self.node(node).call.is_some() => Need::Low(64),
            _ => Need::Typed,
        }
    }

    /// `node`, converted to `to` as an assignment does; `declared` as in
    /// [`taken`](Self::taken).
    fn given(&mut self, node: usize, to: Type, declared: bool) -> Option<Out> {
        let need = match to {
            Type::Int(to) => self.taken(node, to, declared),
            Type::Float => Need::Same,
            _ => self.kept(node),
        };
        let mut out = self.write(node, need)?;
        let beside = Out {
            ty: to,
            ..out.clone()
        };
        self.negative(node, &beside, &mut out);
        Some(ungrouped(out, &self.node(node).kind))
    }

    /// The whole line.
    fn whole(&mut self) -> Option<Out> {
        if self
            .line
            .unread
            .iter()
            .any(|name| self.now.contains_key(name))
        {
            return None;
        }
        let mut parts: Vec<(usize, usize, Out)> = Vec::new();
        for ((from, to), names) in &self.line.declares {
            let now: Vec<Option<&Int>> = names.iter().map(|name| self.now.get(name)).collect();
            if let Some(Some(first)) = now.first() {
                if now.iter().any(|now| *now != Some(first)) {
                    return None;
                }
                let mut out = self.spliced((*from, *to), &[], Type::Other, true);
                out.text = first.spelled();
                parts.push((*from, *to, out));
            } else if now.iter().any(Option::is_some) {
                return None;
            }
        }
        for (root, role) in self.line.roots.clone() {
            let out = match role {
                Role::Truth => self.truth(root)?,
                Role::Whole => self.write(root, Need::Low(8))?,
                Role::Switched => match self.node(root).ty {
                    // The labels are converted to its promoted type, which
                    // compares all of its bits: those above a narrow value
                    // are read too.
                    Type::Int(of) => self.whole_number(root, of.promoted().bits)?,
                    _ => self.write(root, Need::Typed)?,
                },
                Role::Returned => self.given(root, self.returns, self.returns_declared)?,
                Role::Given(from, to, ty) => {
                    let name = &self.line.text[from..to];
                    let now = self.now.get(name);
                    let ty = now.map_or(ty, |now| Type::Int(*now));
                    self.given(root, ty, now.is_none())?
                }
            };
            let node = self.node(root);
            let out = ungrouped(out, &node.kind);
            parts.push((node.from, node.to, out));
        }
        let mut whole = self.spliced((0, 0), &[], Type::Other, false);
        let mut at = 0;
        for (from, to, out) in parts {
            whole.text.push_str(&self.line.text[at..from]);
            whole.text.push_str(&out.text);
            whole.casts += out.casts;
            whole.changes += out.changes;
            whole.chooses |= out.chooses;
            at = to;
        }
        whole.text.push_str(&self.line.text[at..]);
        Some(whole)
    }
}

/// The type C computes the two in.
fn common(one: &Out, two: &Out) -> Option<Int> {
    Some(one.ty.int()?.common(two.ty.int()?))
}

/// Without the parentheses a conversion left around the whole value.
fn ungrouped(mut out: Out, was: &Kind) -> Out {
    if out.group && !matches!(was, Kind::Group(_)) {
        out.text = out.text[1..out.text.len() - 1].to_owned();
        out.group = false;
        out.tight = false;
    }
    out
}

/// What a function's text shows, from its header line on.
pub(crate) struct Text<'t> {
    pub lines: Vec<&'t str>,
    /// Its result's type, [`Type::Other`] where that is not known.
    pub returns: Type,
    /// A prototype says so.
    pub returns_declared: bool,
    /// The parameters as the header declares them: where in the line, the
    /// type and the name.
    pub parameters: Vec<(String, String)>,
    /// What the prototype declares a parameter as, where the header does not.
    pub stated: HashMap<String, Int>,
    /// The parameters the header has the prototype's signed type for already,
    /// where the stored text computes with an unsigned register: a sum, a
    /// product or a shift to the left with one wraps.
    pub wrapping: HashSet<String>,
    /// The parameters that are `int32_t` from how the code uses them: no
    /// prototype gives them a type.
    pub used: HashSet<String>,
}

/// The lines of `text` written anew, by their place, and the parameters
/// that have the type of the prototype now.
pub(crate) fn settle(
    text: &Text<'_>,
    places: &dyn Places,
) -> (HashMap<usize, String>, HashSet<String>) {
    let mut names = Names::default();
    let mut declare = |name: &str, ty: Type| {
        *names.declared.entry(name.to_owned()).or_default() += 1;
        names
            .types
            .entry(name.to_owned())
            .and_modify(|known| *known = known.filter(|known| *known == ty))
            .or_insert(Some(ty));
    };
    let mut used = text.used.clone();
    for (name, ty) in &text.parameters {
        declare(name, spelled(ty));
    }
    let codes: Vec<Option<String>> = text.lines.iter().map(|line| operand::code(line)).collect();
    for code in codes.iter().flatten() {
        let at = code.len() - code.trim_start().len();
        let head = match code[at..].strip_prefix("for (") {
            Some(first) => first.split_inclusive(';').next().unwrap_or_default(),
            // `extern uint32_t g;` is a place, not a variable.
            None if code[at..].starts_with("extern ") => continue,
            None => &code[at..],
        };
        let one = || declaration(head, 0).map(|(end, ty, names)| vec![(0, end, ty, names)]);
        for (from, end, ty, declared) in declarations(head, 0).or_else(one).unwrap_or_default() {
            for name in &declared {
                declare(name, ty);
            }
            if &head[from..end] == "int32_t" {
                used.extend(declared);
            }
        }
    }
    names.used = used;
    let lines: Vec<Option<Line>> = (text.lines.iter())
        .map(|text| line(text, &names, places))
        .collect();
    // The lines that have each name.
    let mut having: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, code) in codes.iter().enumerate() {
        let whole = code.as_deref().unwrap_or(text.lines[index]);
        for name in words(whole) {
            let at = having.entry(name).or_default();
            if at.last() != Some(&index) {
                at.push(index);
            }
        }
    }
    let mut now: HashMap<String, Int> = HashMap::new();
    let mut stated: HashSet<String> = HashSet::new();
    let write = |index: usize, now: &HashMap<String, Int>, stated: &HashSet<String>| {
        let Some(line) = &lines[index] else {
            // A line that is not read keeps its names as they are.
            let code = codes[index].as_deref().unwrap_or(text.lines[index]);
            return (!words(code).any(|name| now.contains_key(name))).then_some(None);
        };
        Writer::new(text, &names, places, (line, index), (now, stated))
            .whole()
            .map(Some)
    };
    let mut casts: Vec<Option<usize>> = (0..lines.len())
        .map(|index| write(index, &now, &stated).map(|out| out.map_or(0, |out| out.casts)))
        .collect();
    // The names to declare anew: a parameter alone, a local with those its
    // declaration has besides.
    let mut candidates: Vec<(Vec<String>, Int, bool)> = Vec::new();
    for (name, ty) in &text.parameters {
        if let (Some(int), Type::Int(was)) = (text.stated.get(name), spelled(ty))
            && *int != was
            && int.bits <= was.bits
            && names.declared.get(name) == Some(&1)
        {
            candidates.push((vec![name.clone()], *int, true));
        }
    }
    let unsigned = Int {
        bits: 32,
        signed: false,
    };
    for (_, declared) in lines.iter().flatten().flat_map(|line| &line.declares) {
        if declared.iter().all(|name| {
            names.types.get(name) == Some(&Some(Type::Int(unsigned)))
                && names.declared.get(name) == Some(&1)
                && text.parameters.iter().all(|(other, _)| other != name)
        }) {
            candidates.push((declared.clone(), INT, false));
        }
    }
    for _ in 0..2 {
        let mut changed = false;
        for (group, int, parameter) in &candidates {
            if now.contains_key(&group[0]) {
                continue;
            }
            let mut at: Vec<usize> = group
                .iter()
                .filter_map(|name| having.get(name.as_str()))
                .flatten()
                .copied()
                .collect();
            at.sort_unstable();
            at.dedup();
            for name in group {
                now.insert(name.clone(), *int);
                if *parameter {
                    stated.insert(name.clone());
                }
            }
            let written: Option<Vec<(usize, usize)>> = at
                .iter()
                .map(|&index| {
                    let out = write(index, &now, &stated)?;
                    Some((index, out.map_or(0, |out| out.casts)))
                })
                .collect();
            let before: usize = at.iter().filter_map(|index| casts[*index]).sum();
            let better = written.filter(|written| {
                let after: usize = written.iter().map(|(_, casts)| casts).sum();
                after < before || *parameter && after == before
            });
            match better {
                Some(written) => {
                    changed = true;
                    for (index, count) in written {
                        casts[index] = Some(count);
                    }
                }
                None => {
                    for name in group {
                        now.remove(name);
                        stated.remove(name);
                    }
                }
            }
        }
        if !changed {
            break;
        }
    }
    // Whether the line computes something that wraps and is signed by the
    // types alone: that takes conversions the line did not have.
    let wraps = |index: usize, now: &HashMap<String, Int>, stated: &HashSet<String>| {
        lines[index].as_ref().is_some_and(|line| {
            let writer = Writer::new(text, &names, places, (line, index), (now, stated));
            (0..line.nodes.len()).any(|node| {
                let signed = line.nodes[node].ty.int().is_some_and(|ty| ty.signed);
                signed
                    && match line.nodes[node].kind {
                        Kind::Binary(operator, one, _) => writer.wraps(node, operator, one),
                        Kind::Unary(b'-', value) => writer.negates(value),
                        _ => false,
                    }
            })
        })
    };
    // `f(x) < 9` of a `long long`: the line has the register, without a sign,
    // and no conversion yet that says so.
    let calls = |index: usize| {
        (lines[index].iter())
            .flat_map(|line| &line.nodes)
            .any(|node| node.call.is_some())
    };
    let mut out = HashMap::new();
    for (index, was) in text.lines.iter().enumerate() {
        if let Some(Some(new)) = write(index, &now, &stated)
            && new.text != *was
            && (new.casts <= conversions_of(&lines[index]) && new.changes > 0
                || new.chooses
                || having_changed(&codes[index], &now)
                || calls(index)
                || wraps(index, &now, &stated))
        {
            out.insert(index, new.text);
        }
    }
    (out, stated)
}

/// The conversions the line had as it was read.
fn conversions_of(line: &Option<Line>) -> usize {
    line.as_ref().map_or(0, |line| {
        line.nodes
            .iter()
            .filter(|node| matches!(node.kind, Kind::Cast(..)))
            .count()
    })
}

fn having_changed(code: &Option<String>, now: &HashMap<String, Int>) -> bool {
    code.as_deref()
        .is_some_and(|code| words(code).any(|name| now.contains_key(name)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `s->n`, `s->m` and `g_n` are `int`, `s->u` is `unsigned`, `s->w` is
    /// `long long`, `s->c` is `signed char`; `f(int, unsigned, long long)`.
    struct Set;

    impl Places for Set {
        fn place(&self, text: &str) -> Option<Type> {
            let int = |bits, signed| Some(Type::Int(Int { bits, signed }));
            match text {
                "s->n" | "s->m" | "g_n" => int(32, true),
                "s->u" => int(32, false),
                "s->w" | "wide(s)" => int(64, true),
                "s->c" => int(8, true),
                "s->x" => Some(Type::Float),
                _ => None,
            }
        }

        fn argument(
            &self,
            _callee: &str,
            _line: usize,
            _at: usize,
            index: usize,
            count: usize,
        ) -> Option<Type> {
            let types = [(32, true), (32, false), (64, true)];
            let (bits, signed) = *types.get(index)?;
            (count == 3).then_some(Type::Int(Int { bits, signed }))
        }
    }

    fn settled(returns: &str, lines: &[&str]) -> Vec<String> {
        let text = Text {
            lines: lines.to_vec(),
            returns: spelled(returns),
            returns_declared: true,
            parameters: vec![("s".to_owned(), "struct rec *".to_owned())],
            stated: HashMap::new(),
            wrapping: HashSet::new(),
            used: HashSet::new(),
        };
        let (written, _) = settle(&text, &Set);
        (lines.iter().enumerate())
            .map(|(index, line)| written.get(&index).cloned().unwrap_or((*line).to_owned()))
            .collect()
    }

    /// The stored text has the register a call returns, 64 bits without a
    /// sign: `seen(wide(s) < 1)` is `cmp rax, 1; setb`. `wide` returns a
    /// `long long`, so C compares, divides, shifts right and widens it as
    /// signed unless the text says otherwise.
    #[test]
    fn a_call_that_returns_a_long_long_is_the_register() {
        for (stored, shown) in [
            ("v = wide(s) < 1;", "v = (uint64_t)wide(s) < 1;"),
            ("v = (int64_t)wide(s) < 1;", "v = wide(s) < 1;"),
            ("if (wide(s) > 9) {", "if ((uint64_t)wide(s) > 9) {"),
            (
                "if (wide(s) - 3 <= 6) {",
                "if ((uint64_t)wide(s) - 3 <= 6) {",
            ),
            (
                "v = 0 - (s->u < wide(s) /* note */);",
                "v = 0 - (s->u < (uint64_t)wide(s) /* note */);",
            ),
            ("v = wide(s) / 3;", "v = (uint64_t)wide(s) / 3;"),
            ("v = wide(s) >> 3;", "v = (uint64_t)wide(s) >> 3;"),
            ("v = (int64_t)wide(s) >> 3;", "v = wide(s) >> 3;"),
            ("s->x = (float)wide(s);", "s->x = (float)(uint64_t)wide(s);"),
            ("s->x = (float)(int64_t)wide(s);", "s->x = (float)wide(s);"),
            // The same either way.
            ("v = wide(s) == 1;", "v = wide(s) == 1;"),
            ("if (wide(s)) {", "if (wide(s)) {"),
            ("v = wide(s);", "v = wide(s);"),
            ("s->n = wide(s);", "s->n = wide(s);"),
            ("seen(wide(s));", "seen(wide(s));"),
            ("return wide(s);", "return wide(s);"),
        ] {
            let lines = settled("int64_t", &["    uint64_t v;", &format!("    {stored}")]);
            assert_eq!(lines[1].trim(), shown, "{stored}");
        }
    }

    /// A local that is only compared, divided and shifted as an `int` is
    /// one. The sums stay unsigned: C has no signed overflow.
    #[test]
    fn a_local_used_as_an_int_is_declared_as_one() {
        assert_eq!(
            settled(
                "int",
                &[
                    "    uint32_t v1 = (uint32_t)s->n;",
                    "    uint32_t v2 = (uint32_t)s->m;",
                    "    if ((int32_t)v1 < (int32_t)v2) {",
                    "        v1 = v1 + 1;",
                    "        v1 = (uint32_t)((int32_t)v1 / 2);",
                    "        v2 = (uint32_t)((int32_t)v1 >> 3);",
                    "        s->w = (uint64_t)(int32_t)v2;",
                    "        v1 = 0xffffffff;",
                    "    }",
                    "    return v1;",
                ],
            ),
            [
                "    int32_t v1 = s->n;",
                "    int32_t v2 = s->m;",
                "    if (v1 < v2) {",
                "        v1 = v1 + 1u;",
                "        v1 = v1 / 2;",
                "        v2 = v1 >> 3;",
                "        s->w = v2;",
                "        v1 = -1;",
                "    }",
                "    return v1;",
            ]
        );
    }

    /// The conversions that decide a value stay: an unsigned comparison,
    /// division and shift of a signed member, its zero extension, the low
    /// byte of it, and what a floating-point number is made from.
    #[test]
    fn what_decides_a_value_stays() {
        for line in [
            "    if ((uint32_t)s->n < (uint32_t)s->m) return 1;",
            "    s->m = (uint32_t)s->n / 3;",
            "    s->m = (uint32_t)s->n >> 3;",
            "    s->w = (uint32_t)s->n;",
            "    s->w = (uint64_t)(uint32_t)s->n * 2;",
            "    s->w = (uint8_t)s->n;",
            "    s->x = (float)(uint32_t)s->n;",
            "    if ((int32_t)s->u < 0) return 1;",
            "    s->w = (int32_t)s->u;",
            "    s->u = (uint32_t)s->x;",
            "    unknown((uint32_t)s->n, (int32_t)s->u);",
        ] {
            assert_eq!(settled("int", &[line]), [line]);
        }
    }

    /// Where C gives the same number the conversion goes: in what is stored
    /// in 32 bits, compared for equality with 32 bits, or passed as the
    /// type the prototype gives. A 64-bit sum still extends the member as
    /// the code does.
    #[test]
    fn what_decides_no_value_goes() {
        for (line, expected) in [
            ("    s->m = (uint32_t)s->n;", "    s->m = s->n;"),
            ("    s->u = (uint32_t)s->n | 8;", "    s->u = s->n | 8;"),
            (
                "    if ((uint32_t)s->n == s->u) return 1;",
                "    if (s->n == s->u) return 1;",
            ),
            (
                "    if ((uint32_t)s->n != 0) return 1;",
                "    if (s->n != 0) return 1;",
            ),
            (
                "    s->w = (uint64_t)(int32_t)s->n * 8 + s->w;",
                "    s->w = (uint64_t)s->n * 8 + s->w;",
            ),
            (
                "    f((uint32_t)s->n, (uint32_t)s->m, (uint32_t)s->n);",
                "    f(s->n, s->m, (uint32_t)s->n);",
            ),
            (
                "    if ((int32_t)*(uint32_t*)(v9 + 8) < 3) return 1;",
                "    if (*(int32_t*)(v9 + 8) < 3) return 1;",
            ),
            (
                "    s->m = (uint32_t)s->n + (uint32_t)g_n;",
                "    s->m = s->n + g_n;",
            ),
            (
                "    s->u = (uint32_t)(int32_t)s->x;",
                "    s->u = (int32_t)s->x;",
            ),
            // In no member: the sum of two `int` may overflow.
            (
                "    if ((uint32_t)s->n + (uint32_t)s->m == 3) return 1;",
                "    if (s->n + (uint32_t)s->m == 3) return 1;",
            ),
            // The comment is on the number, inside the parentheses.
            (
                "    s->x = ((float)(int32_t)s->n - 0.1f /* 0x2000 */) * s->x;",
                "    s->x = ((float)s->n - 0.1f /* 0x2000 */) * s->x;",
            ),
            (
                "    s->x = ((float)(uint32_t)s->n - 0.1f /* 0x2000 */) * s->x;",
                "    s->x = ((float)(uint32_t)s->n - 0.1f /* 0x2000 */) * s->x;",
            ),
        ] {
            assert_eq!(settled("int", &[line]), [expected]);
        }
    }

    /// A variable whose address is taken, that a line this does not read
    /// names, or that is compared as unsigned keeps its type.
    #[test]
    fn a_variable_seen_otherwise_keeps_its_type() {
        for lines in [
            &[
                "    uint32_t v1;",
                "    g(&v1);",
                "    if ((int32_t)v1 < 0) return 1;",
            ][..],
            &[
                "    uint32_t v1 = s->u;",
                "    asm { v1 }",
                "    if ((int32_t)v1 < 0) return 1;",
            ],
            &[
                "    uint32_t v1 = s->u;",
                "    if (v1 < 3) return 1;",
                "    if ((int32_t)v1 < 0) return 1;",
                "    if (v1 / 3 == 7) return 2;",
            ],
        ] {
            assert_eq!(settled("int", lines), lines);
        }
    }

    /// A declaration names what stands behind its type, whatever the type's
    /// arguments are called.
    #[test]
    fn a_type_with_arguments_declares_one_name() {
        assert_eq!(
            settled(
                "int",
                &[
                    "    uint32_t v1 = s->n;",
                    "    struct list<int,item<int> > *v2 = at(v1);",
                    "    if ((int32_t)v1 < 3) return 1;",
                    "    if ((int32_t)v1 > 9) return 2;",
                ],
            ),
            [
                "    int32_t v1 = s->n;",
                "    struct list<int,item<int> > *v2 = at((uint32_t)v1);",
                "    if (v1 < 3) return 1;",
                "    if (v1 > 9) return 2;",
            ]
        );
    }

    /// The types applied put variables of several types on one line; each is
    /// declared as it says, and only the group read as signed is changed.
    #[test]
    fn a_line_declares_the_variables_of_several_types() {
        let body = [
            "    v1 = (uint32_t)s->n;",
            "    v3 = (uint32_t)s->u;",
            "    v4 = (uint64_t)(uint32_t)((int32_t)v1 >> 31);",
            "    v2 = at(v4);",
            "    if ((int32_t)v1 < 3) return 1;",
            "    return v3 / 3 + (v3 < 9);",
        ];
        let settled_with = |declared: &str| {
            let mut lines = vec![declared];
            lines.extend(body);
            settled("int", &lines)
        };
        assert_eq!(
            settled_with(
                "    uint32_t v1; struct list<int,item<int> > *v2; uint32_t v3; uint64_t v4;"
            ),
            [
                "    int32_t v1; struct list<int,item<int> > *v2; uint32_t v3; uint64_t v4;",
                "    v1 = s->n;",
                "    v3 = s->u;",
                "    v4 = (uint32_t)(v1 >> 31);",
                "    v2 = at(v4);",
                "    if (v1 < 3) return 1;",
                "    return v3 / 3 + (v3 < 9);",
            ]
        );
        let pointers = "    struct item *v2, *v5; uint32_t v1, v3; uint64_t v4;";
        assert_eq!(
            settled_with(pointers)[3],
            "    v4 = (uint32_t)((int32_t)v1 >> 31);"
        );
        // A pointer beside what is none has another type than the line says.
        let mixed = "    uint32_t v1, *v2; uint32_t v3; uint64_t v4;";
        assert_eq!(settled_with(mixed)[3], body[2]);
        // Beside a statement it is not read: what it declares is not known.
        let kept = settled_with("    uint32_t v1, v3; uint64_t v4; v2 = at(v4);");
        assert_eq!(kept[3], body[2]);
    }

    /// A parameter the prototype declares `int` and the stored text reads
    /// from the whole register is one where no more than its low half is
    /// read, and stays where the upper half is.
    #[test]
    fn a_parameter_has_the_declared_type_where_the_text_reads_no_more() {
        let settled = |line: &str| {
            let text = Text {
                lines: vec![line],
                returns: Type::Int(INT),
                returns_declared: true,
                parameters: vec![("n".to_owned(), "uint64_t".to_owned())],
                stated: HashMap::from([("n".to_owned(), INT)]),
                wrapping: HashSet::new(),
                used: HashSet::new(),
            };
            let (mut written, stated) = settle(&text, &Set);
            (
                written.remove(&0).unwrap_or(line.to_owned()),
                stated.contains("n"),
            )
        };
        assert_eq!(
            settled("    s->m = (int32_t)n / 2;"),
            ("    s->m = n / 2;".to_owned(), true)
        );
        assert_eq!(
            settled("    s->w = n;"),
            ("    s->w = n;".to_owned(), false)
        );
    }

    /// `/*?*/` says that the callee may not take the argument, not what the
    /// register holds: `v1` was loaded with 32 bits, the upper half zero.
    #[test]
    fn a_mark_changes_no_argument() {
        for call in [
            "    (*v2)(s, /*?*/ v1);",
            "    (*v2)(/*?*/ v1);",
            "    (*v2)(/*?*/ (uint32_t)v1, /*?*/ v1);",
            "    v3 = f(/*?*/ v1, /*?*/ v1, /*?*/ v1);",
        ] {
            let lines = |call: &str| {
                settled(
                    "int",
                    &[
                        "    uint32_t v1 = (uint32_t)s->n;",
                        "    if ((int32_t)v1 < 3) s->m = (uint32_t)((int32_t)v1 / 3);",
                        call,
                    ],
                )
            };
            let marked = lines(call);
            let plain = lines(&call.replace("/*?*/ ", ""));
            let unmarked: Vec<String> = (marked.iter())
                .map(|line| line.replace("/*?*/ ", ""))
                .collect();
            assert_eq!(unmarked, plain);
            if marked[0].contains(" int32_t v1") && call.contains("(*v2)") {
                assert!(!marked[2].contains("/*?*/ v1"), "{marked:?}");
            }
        }
    }

    /// The header has `int n` and the code computes with an unsigned register:
    /// 0x7fffffff + 1 is 0x80000000 there, and not defined for an `int`. What
    /// reads the sum as signed still does.
    #[test]
    fn a_sum_with_a_parameter_the_header_makes_signed_wraps() {
        for (line, expected) in [
            (
                "    uint32_t v1 = (n * 8) | 2;",
                "    uint32_t v1 = (n * 8u) | 2;",
            ),
            // Given whole to what is declared signed, as the source has it.
            ("    int32_t v1 = n - 1;", "    int32_t v1 = n - 1;"),
            ("    return n + 1;", "    return n + 1;"),
            ("    f(n + 1, 2, 3);", "    f(n + 1, 2, 3);"),
            ("    f(1, n + 1, 3);", "    f(1, n + 1u, 3);"),
            // The code negates a register, which wraps where `n` is the least.
            ("    return 0 - n;", "    return 0u - n;"),
            ("    int32_t v1 = 0 - n;", "    int32_t v1 = 0u - n;"),
            ("    f(0 - n, 2, 3);", "    f(0u - n, 2, 3);"),
            ("    s->n = 0 - n;", "    s->n = 0u - n;"),
            ("    return (0 - n) + 1;", "    return (0u - n) + 1;"),
            ("    return 1 - n;", "    return 1 - n;"),
            ("    uint32_t v1 = n - 1;", "    uint32_t v1 = n - 1u;"),
            (
                "    int64_t v1 = n + 1;",
                "    int64_t v1 = (int32_t)(n + 1u);",
            ),
            ("    return n * 2;", "    return n * 2u;"),
            ("    return s->u + n + 1;", "    return s->u + n + 1;"),
            (
                "    if (n + 1 == 3) return 1;",
                "    if (n + 1u == 3) return 1;",
            ),
            ("    s->x = n + 1;", "    s->x = (int32_t)(n + 1u);"),
            (
                "    if (n + 1 < 3) return 1;",
                "    if ((int32_t)(n + 1u) < 3) return 1;",
            ),
            ("    s->w = n + 1;", "    s->w = (int32_t)(n + 1u);"),
            // Into a member declared signed, as the source has it.
            ("    s->n = n + 1;", "    s->n = n + 1;"),
            // No sum of the parameter.
            ("    if (n < 3) return n;", "    if (n < 3) return n;"),
            ("    s->n = n / 2;", "    s->n = n / 2;"),
        ] {
            let text = Text {
                lines: vec![line],
                returns: Type::Int(INT),
                returns_declared: true,
                parameters: vec![("n".to_owned(), "int".to_owned())],
                stated: HashMap::new(),
                wrapping: HashSet::from(["n".to_owned()]),
                used: HashSet::new(),
            };
            let (mut written, _) = settle(&text, &Set);
            assert_eq!(written.remove(&0).as_deref().unwrap_or(line), expected);
        }
    }

    /// `(unsigned)s->n * (unsigned)s->m`: the code multiplies two registers,
    /// and that the members are `int` says nothing of the product. So for
    /// every operator that can leave its type, and every operand: a member,
    /// a global, a call, a parameter of either width. One that cannot leave
    /// it needs no conversion.
    #[test]
    fn what_wraps_in_the_code_is_no_signed_operation() {
        let said = |line: &str, k: &str| {
            let text = Text {
                lines: vec![line],
                returns: Type::Int(INT),
                returns_declared: true,
                parameters: vec![("k".to_owned(), k.to_owned())],
                stated: HashMap::new(),
                wrapping: HashSet::from(["k".to_owned()]),
                used: HashSet::new(),
            };
            let (mut written, _) = settle(&text, &Set);
            written.remove(&0).unwrap_or(line.to_owned())
        };
        for (k, line, expected) in [
            (
                "int",
                "s->n = s->n * s->m;",
                "s->n = s->n * (uint32_t)s->m;",
            ),
            (
                "int",
                "s->n = s->u + k * 2 + k;",
                "s->n = s->u + k * 2u + k;",
            ),
            (
                "int",
                "s->n = (s->m ^ 5) + k * 3;",
                "s->n = (s->m ^ 5) + k * 3u;",
            ),
            ("int", "s->n = s->m << 3;", "s->n = (uint32_t)s->m << 3;"),
            ("int", "s->u = -s->m;", "s->u = -(uint32_t)s->m;"),
            ("int", "return g_n * 3;", "return g_n * 3u;"),
            (
                "int",
                "if (g_n * 3 < 4) return 1;",
                "if ((int32_t)(g_n * 3u) < 4) return 1;",
            ),
            // The low half of a product of 64 bits.
            (
                "int64_t",
                "s->n = k * k * (uint32_t)s->m;",
                "s->n = (uint32_t)k * (uint32_t)k * s->m;",
            ),
            // The numbers a `signed char` has, and a masked one.
            ("int", "s->n = s->c * 4 + 1;", "s->n = s->c * 4 + 1;"),
            ("int", "s->u = (k & 1) << 3;", "s->u = (k & 1) << 3;"),
        ] {
            let line = format!("    {line}");
            assert_eq!(said(&line, k).trim(), expected, "{line}");
        }
    }

    /// `*p` of an `int *` is a number as `p[1]` is: `imul`, `shl` and `neg`
    /// wrap, and the `int` they are written to asks for no conversion that
    /// says so. A sum of nothing but `int` may be the signed one it reads as.
    #[test]
    fn what_a_pointer_leads_to_wraps_as_an_element_does() {
        for (line, expected) in [
            ("g_n = *p * 0x14a1;", "g_n = *p * 0x14a1u;"),
            ("g_n = p[1] * 0x14a1;", "g_n = p[1] * 0x14a1u;"),
            ("s->n = *p * *p;", "s->n = *p * (uint32_t)*p;"),
            ("g_n = *p * 3 + s->n;", "g_n = *p * 3u + s->n;"),
            ("g_n = *p << 3;", "g_n = (uint32_t)*p << 3;"),
            ("g_n = -*p;", "g_n = -(uint32_t)*p;"),
            ("s->u = *p + 1;", "s->u = *p + 1u;"),
            ("return *p * 3;", "return *p * 3u;"),
            ("g_n = *(int32_t*)p * 3;", "g_n = *(int32_t*)p * 3u;"),
            ("g_n = *p + 1;", "g_n = *p + 1;"),
            ("g_n = *p - s->n;", "g_n = *p - s->n;"),
            ("g_n = *q * 3;", "g_n = *q * 3;"),
        ] {
            let now = settled(
                "int",
                &[
                    "    int32_t *p = s->p;",
                    "    uint32_t *q = s->q;",
                    &format!("    {line}"),
                ],
            );
            assert_eq!(now[2].trim(), expected, "{line}");
        }
    }

    /// `int32_t` in the stored text is a type from use: that `v1` is compared
    /// with its sign says nothing of `v1 + 1u`, which wraps in the code.
    #[test]
    fn a_variable_signed_by_its_use_wraps() {
        for line in [
            "    v1 = v1 + 1u;",
            "    v1 = 0 - (uint32_t)v1;",
            "    s->n = v1 - 3u;",
            "    v1 = v1 * 3u;",
            "    return v1 + 1u;",
        ] {
            let now = settled(
                "int",
                &["    int32_t v1 = s->n;", "    if (v1 < 0) return 1;", line],
            );
            let kept = now[2].contains("1u")
                || now[2].contains("3u")
                || now[2].contains("0u - v1")
                || now[2].contains("(uint32_t)v1");
            assert!(kept, "{line} became {}", now[2]);
        }
    }

    /// An argument that is a register with its low byte written has the
    /// upper bits too, which no conversion left out may hide.
    #[test]
    fn a_register_with_its_low_byte_written_stays_whole() {
        for lines in [
            &["    unknown((uint32_t)(((uint64_t)s->u & 0xffffffffffffff00) | (uint8_t)s->n));"][..],
            &[
                "    uint32_t v1 = s->u;",
                "    if ((int32_t)v1 < 3) return 1;",
                "    f(1, (uint32_t)(((uint64_t)v1 & 0xffffffffffffff00) | 1), 2);",
            ],
        ] {
            assert_eq!(settled("int", lines), lines);
        }
    }

    /// A type spelled as debug information spells it (`long unsigned int`)
    /// is one this does not know: a value of it, converted to it or read
    /// through a pointer to it keeps the conversions its reader needs.
    #[test]
    fn a_type_spelled_another_way_keeps_every_conversion() {
        for ty in [
            "short unsigned int",
            "short int",
            "long int",
            "long unsigned int",
            "long long int",
            "long long unsigned int",
            "int unsigned",
            "const unsigned",
        ] {
            assert_eq!(spelled(ty), Type::Other, "{ty}");
            assert_eq!(spelled(&format!("{ty} *")), Type::Pointer(None), "{ty}");
            for line in [
                "    return (uint64_t)(int32_t)k >> 3;".to_owned(),
                "    return (uint64_t)(uint32_t)k / 3;".to_owned(),
                "    return (uint64_t)(int32_t)*p >> 3;".to_owned(),
                "    return (uint64_t)(int32_t)p[1] >> 3;".to_owned(),
                "    return (uint64_t)(int32_t)v1 >> 3;".to_owned(),
                format!("    return (uint64_t)(int32_t)({ty})(n) >> 3;"),
                format!("    return (uint64_t)(int32_t)*({ty} *)(n) >> 3;"),
            ] {
                let declares = format!("    {ty} v1 = f(n);");
                let text = Text {
                    lines: vec![&declares, &line],
                    returns: Type::Other,
                    returns_declared: true,
                    parameters: vec![
                        ("k".to_owned(), ty.to_owned()),
                        ("p".to_owned(), format!("{ty} *")),
                        ("n".to_owned(), "uint64_t".to_owned()),
                    ],
                    stated: HashMap::new(),
                    wrapping: HashSet::new(),
                    used: HashSet::new(),
                };
                let (written, restated) = settle(&text, &Set);
                assert!(
                    written.is_empty() && restated.is_empty(),
                    "{ty}: {written:?}"
                );
            }
        }
    }

    /// `switch ((unsigned char)v)` takes `case 0` for 256: what stands above
    /// a narrow value is no part of it, and a `switch` reads all of what it
    /// is given. One on 32 bits compares the same bits as an `int`.
    #[test]
    fn a_switch_reads_the_whole_of_its_value() {
        let head = ["    uint32_t v1 = s->u;", "    uint64_t v2 = s->w;"];
        for line in [
            "    switch ((uint8_t)v1) {",
            "    switch ((int8_t)v1) {",
            "    switch ((uint16_t)v2) {",
            "    switch ((uint8_t)(v1 + 1)) {",
            "    switch ((uint8_t)s->n) {",
            "    switch ((uint8_t)s->c) {",
            "    switch ((uint32_t)v2) {",
        ] {
            let lines = [&head[..], &[line]].concat();
            assert_eq!(settled("int", &lines), lines);
        }
        assert_eq!(
            settled("int", &["    switch ((uint32_t)s->n) {"]),
            ["    switch (s->n) {"]
        );
    }

    /// What C gives for a node: its number, or None where it has none (a
    /// division by zero, a shift by the width), and whether an `int` of it
    /// overflowed on the way.
    struct Value<'l> {
        line: &'l Line,
        bits: &'l HashMap<&'static str, u64>,
        overflows: bool,
    }

    fn converted(value: i128, to: Int) -> i128 {
        let low = value & ((1i128 << to.bits) - 1);
        match to.signed && low >> (to.bits - 1) != 0 {
            true => low - (1i128 << to.bits),
            false => low,
        }
    }

    impl Value<'_> {
        fn of(&mut self, node: usize) -> Option<i128> {
            let Node {
                from, to, kind, ty, ..
            } = self.line.nodes[node].clone();
            // An address is a number of 64 bits here.
            let whole = Int {
                bits: 64,
                signed: false,
            };
            let own = ty.int().unwrap_or(whole);
            Some(match kind {
                Kind::Name | Kind::Path(_) => {
                    converted(self.bits[&self.line.text[from..to]].into(), own)
                }
                Kind::Number(value) => value.into(),
                Kind::Group(inner) => self.of(inner)?,
                Kind::Cast(_, inner) => converted(self.of(inner)?, own),
                Kind::Unary(b'!', inner) => i128::from(self.of(inner)? == 0),
                Kind::Unary(operator, inner) => {
                    let value = converted(self.of(inner)?, own);
                    let value = if operator == b'-' { -value } else { !value };
                    self.kept(value, own)
                }
                Kind::Choice(test, one, two) => {
                    let arm = if self.of(test)? != 0 { one } else { two };
                    converted(self.of(arm)?, own)
                }
                Kind::Binary(operator @ ("&&" | "||"), one, two) => {
                    let one = self.of(one)? != 0;
                    let decided = one == (operator == "||");
                    i128::from(if decided { one } else { self.of(two)? != 0 })
                }
                Kind::Binary(operator @ ("<<" | ">>"), one, two) => {
                    let (one, two) = (converted(self.of(one)?, own), self.of(two)?);
                    if !(0..own.bits.into()).contains(&two) {
                        return None;
                    }
                    match operator {
                        "<<" => converted(one << two, own),
                        _ => one >> two,
                    }
                }
                Kind::Binary(operator, one, two) => {
                    let ty = |node: usize| self.line.nodes[node].ty.int().unwrap_or(whole);
                    let of = ty(one).common(ty(two));
                    let one = converted(self.of(one)?, of);
                    let two = converted(self.of(two)?, of);
                    let value = match operator {
                        "+" => one + two,
                        "-" => one - two,
                        "*" => one.wrapping_mul(two),
                        "/" => one.checked_div(two)?,
                        "%" => one.checked_rem(two)?,
                        "&" => one & two,
                        "|" => one | two,
                        "^" => one ^ two,
                        "<" => i128::from(one < two),
                        ">" => i128::from(one > two),
                        "<=" => i128::from(one <= two),
                        ">=" => i128::from(one >= two),
                        "==" => i128::from(one == two),
                        "!=" => i128::from(one != two),
                        _ => unreachable!("{operator}"),
                    };
                    self.kept(value, of)
                }
                Kind::Opaque | Kind::Assign(..) => unreachable!("{}", self.line.text),
            })
        }

        fn kept(&mut self, value: i128, ty: Int) -> i128 {
            let kept = converted(value, ty);
            self.overflows |= ty.signed && kept != value;
            kept
        }

        /// Whether `node` is a sum of names and numbers.
        fn sum(&self, node: usize) -> bool {
            match self.line.nodes[node].kind {
                Kind::Group(inner) | Kind::Cast(_, inner) => self.sum(inner),
                Kind::Binary("+" | "-", one, two) => self.sum(one) && self.sum(two),
                Kind::Number(_) | Kind::Path(_) | Kind::Name => true,
                _ => false,
            }
        }

        /// The number of `node` given whole to a place declared `to`. A sum
        /// that is signed there too, as `s->n = s->n + 1;` is shown, may
        /// overflow.
        fn given(&mut self, node: usize, to: Int) -> Option<i128> {
            let before = self.overflows;
            let value = converted(self.of(node)?, to);
            if to.signed && to.bits >= 32 && self.sum(node) {
                self.overflows = before;
            }
            Some(value)
        }

        /// What the reader of each expression of the line gets, and whether
        /// an `int` overflowed elsewhere than in [`given`](Self::given).
        fn read(&mut self) -> Option<Vec<(i128, Option<Int>)>> {
            let int = Type::int;
            let mut out = Vec::new();
            for (root, role) in self.line.roots.clone() {
                let ty = int(self.line.nodes[root].ty);
                match role {
                    Role::Truth => out.push((i128::from(self.of(root)? != 0), None)),
                    Role::Switched => {
                        // Labels are converted to the type: the same bits
                        // of as wide a type take the same one.
                        let of = ty?.promoted();
                        let bits = Int {
                            signed: false,
                            ..of
                        };
                        out.push((converted(self.of(root)?, bits), Some(bits)));
                    }
                    Role::Returned => {
                        out.push((self.given(root, INT)?, None));
                    }
                    Role::Given(..) => out.push((self.of(root)?, None)),
                    Role::Whole => match self.line.nodes[root].kind.clone() {
                        Kind::Assign(place, value) => {
                            let to = int(self.line.nodes[place].ty)?;
                            out.push((self.given(value, to)?, None));
                        }
                        Kind::Path(parts) => {
                            let known = self.line.text.trim().starts_with("f(");
                            for (index, (part, _)) in parts.iter().enumerate() {
                                let own = int(self.line.nodes[*part].ty);
                                let to = Set.argument("f", 0, 0, index, 3).and_then(Type::int);
                                out.push(match to.filter(|_| known) {
                                    Some(to) => (self.given(*part, to)?, None),
                                    None => (self.of(*part)?, own.map(Int::promoted)),
                                });
                            }
                        }
                        _ => unreachable!(),
                    },
                }
            }
            Some(out)
        }
    }

    struct Random(u64);

    impl Random {
        fn below(&mut self, count: usize) -> usize {
            self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005) + 1_442_695_040_888_963_407;
            ((self.0 >> 33) as usize) % count
        }

        fn one<'s>(&mut self, of: &[&'s str]) -> &'s str {
            of[self.below(of.len())]
        }

        fn expression(&mut self, depth: usize) -> String {
            let casts = [
                "uint8_t", "int8_t", "uint16_t", "int16_t", "uint32_t", "int32_t", "uint32_t",
                "int32_t", "uint64_t", "int64_t",
            ];
            let kind = if depth == 0 { 0 } else { self.below(12) };
            match kind {
                0 | 1 => self.one(&LEAVES).to_owned(),
                2 => {
                    let numbers = ["0", "1", "2", "3", "7", "31", "0xff", "0xffffffff"];
                    self.one(&numbers).to_owned()
                }
                3..=6 => {
                    let ty = self.one(&casts);
                    format!("({ty})({})", self.expression(depth - 1))
                        .replace("((uint32_t)(v1))", "((uint32_t)v1)")
                }
                7 => format!(
                    "{}({})",
                    self.one(&["-", "~", "!"]),
                    self.expression(depth - 1)
                ),
                8 => format!(
                    "(({}) ? ({}) : ({}))",
                    self.expression(depth - 1),
                    self.expression(depth - 1),
                    self.expression(depth - 1)
                ),
                _ => {
                    let operators = [
                        "+", "-", "*", "+", "-", "/", "%", "&", "|", "^", "<<", ">>", ">>", "<",
                        ">", "<=", ">=", "==", "!=", "&&", "||",
                    ];
                    format!(
                        "(({}) {} ({}))",
                        self.expression(depth - 1),
                        self.one(&operators),
                        self.expression(depth - 1)
                    )
                }
            }
        }
    }

    const LEAVES: [&str; 12] = [
        "v1", "v2", "v3", "v4", "v5", "n", "s->n", "s->m", "g_n", "s->u", "s->w", "s->c",
    ];

    /// The lines as C reads them, with the parameter `n` declared as `n`.
    fn read_back(lines: &[String], n: Int) -> Vec<Line> {
        let mut names = Names::default();
        names.types.insert("n".to_owned(), Some(Type::Int(n)));
        for text in lines {
            if let Some((_, ty, declared)) = declaration(&operand::code(text).unwrap(), 4) {
                for name in declared {
                    names.types.insert(name, Some(ty));
                }
            }
        }
        (lines.iter())
            .map(|text| line(text, &names, &Set).unwrap())
            .collect()
    }

    /// Whatever a line computes, its reader gets the same as before, for
    /// every kind of reader and values at the ends of the types; and no
    /// `int` overflows that did not.
    #[test]
    fn every_reader_gets_what_it_got() {
        let mut random = Random(7);
        let ends = [
            0,
            1,
            2,
            0x7f,
            0x80,
            0xff,
            0x100,
            0x7fff_ffff,
            0x8000_0000,
            0xffff_ffff,
            0x1_0000_0000,
            u64::MAX,
            1 << 63,
        ];
        let mut compared = 0;
        let mut rewritten = 0;
        let mut parameters = 0;
        for round in 0..18_000 {
            // The header has the type of the prototype already.
            let headed = round >= 12_000;
            let mut lines: Vec<String> = [
                "    uint32_t v1 = s->u;",
                "    uint32_t v2 = s->u;",
                "    uint64_t v3 = s->w;",
                "    uint8_t v4 = s->c;",
                "    int64_t v5 = s->w;",
            ]
            .map(str::to_owned)
            .to_vec();
            for _ in 0..3 {
                let value = random.expression(4);
                lines.push(match random.below(8) {
                    0 => format!("    if ({value}) {{"),
                    1 => format!("    switch ({value}) {{"),
                    2 => format!("    return {value};"),
                    3 => format!("    s->n = {value};"),
                    4 => format!("    s->w = {value};"),
                    5 => format!("    s->c = {value};"),
                    6 => format!("    unknown({value});"),
                    _ => {
                        let (two, three) = (random.expression(2), random.expression(2));
                        format!("    f({value}, {two}, {three});")
                    }
                });
            }
            let old: Vec<&str> = lines.iter().map(String::as_str).collect();
            let whole = if headed {
                INT
            } else {
                int("uint64_t").unwrap()
            };
            let text = Text {
                lines: old,
                returns: Type::Int(INT),
                returns_declared: true,
                parameters: vec![("n".to_owned(), whole.spelled())],
                stated: if headed {
                    HashMap::new()
                } else {
                    HashMap::from([("n".to_owned(), INT)])
                },
                wrapping: headed.then(|| "n".to_owned()).into_iter().collect(),
                used: HashSet::new(),
            };
            let (mut written, stated) = settle(&text, &Set);
            let new: Vec<String> = (lines.iter().enumerate())
                .map(|(index, line)| written.remove(&index).unwrap_or(line.clone()))
                .collect();
            let n = if stated.contains("n") { INT } else { whole };
            parameters += usize::from(n != whole);
            let (before, after) = (read_back(&lines, whole), read_back(&new, n));
            for index in 5..lines.len() {
                if new[index] == lines[index] && new[..5] == lines[..5] && n == whole {
                    continue;
                }
                rewritten += 1;
                for _ in 0..12 {
                    let bits: HashMap<&'static str, u64> = LEAVES
                        .iter()
                        .map(|name| {
                            let value = ends[random.below(ends.len())];
                            (*name, value ^ random.below(3) as u64)
                        })
                        .collect();
                    let read = |line| {
                        let mut value = Value {
                            line,
                            bits: &bits,
                            overflows: false,
                        };
                        let read = value.read();
                        (read, value.overflows)
                    };
                    let (was, overflowed) = read(&before[index]);
                    if was.is_none() || overflowed {
                        continue;
                    }
                    compared += 1;
                    assert_eq!(
                        (was, false),
                        read(&after[index]),
                        "{}\n{}\n{:#?}\n{bits:?}",
                        lines[index],
                        new[index],
                        &new[..5]
                    );
                }
            }
        }
        assert!(
            rewritten > 5_000 && compared > 20_000 && parameters > 500,
            "{rewritten} {compared} {parameters}"
        );
    }
}
