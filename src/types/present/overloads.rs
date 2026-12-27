//! Arguments that are numbers, given to one of several functions of a name.
//!
//! C++ takes the function whose parameters are nearest to the arguments. A
//! call of `set(long long)` that reads `set(s->count)` is one of `set(int)`
//! where there is one. Here the C++ type of an argument is ranked against
//! what the callee and the other functions of its name take, and the
//! argument is converted where another is as near or nearer:
//! `set((int64_t)s->count)`.
//!
//! A call is written so or it is left as it is: one argument that is not
//! known to fit, or one parameter of which the types do not say what it
//! takes, in any of the functions of the name, and nothing of the call is
//! decided ([`Context::conversions_to_choose`]).

use super::{Context, DefKind, Encoding, Signature, Ty, c};
use super::{globals, steps::Base};
use crate::decompile::guesses::{byte_merge, commentable};
use crate::types::operand;
use crate::types::signs::{Conversion, How, Type};

/// A type of numbers as C++ tells them apart: `long` and `long long` are two
/// also where both have 64 bits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Number {
    Bool,
    /// `char`, `signed char`, `unsigned char`.
    Char(Option<bool>),
    Short(bool),
    Int(bool),
    Long(bool),
    LongLong(bool),
    Float,
    Double,
    /// `wchar_t`, `char16_t`, `long double`: by its name.
    Named(String),
    Enum(String),
}

/// What an argument is.
#[derive(Debug, Clone)]
pub(super) enum Own {
    Number(Number),
    /// A constant 0, which is a null pointer too.
    Zero(Number),
    /// Of what type, where that is known.
    Pointer(Option<Ty>),
    /// An object of a class, of this type with its `const`.
    Object(Ty),
    Unknown,
}

/// What a parameter takes.
enum Takes {
    Number(Number),
    Pointer,
    /// A reference to an object of this class.
    Class(Ty),
    /// A reference to a number or a pointer, a structure by value, a pointer
    /// to a function or to a member, `nullptr_t`, or a type that is not known.
    Unknown,
}

/// How far a conversion goes: none, one that adds `const`, a promotion,
/// another one, one of a pointer to `void *`, one of a pointer to `bool`,
/// one a class may have.
const EXACT: u8 = 0;
const QUALIFIED: u8 = 1;
const PROMOTED: u8 = 2;
const CONVERTED: u8 = 3;
const TO_VOID: u8 = 4;
const TRUTH: u8 = 5;
const BY_CLASS: u8 = 6;

/// How a parameter takes an argument.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    Rank(u8),
    /// C++ has no such conversion.
    Never,
    /// Not known.
    Open,
}

/// What an argument says of two functions.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nearer {
    Callee,
    /// The other one, or that is not known.
    Other,
    /// C++ takes both conversions for as good.
    Neither,
    /// The other function cannot take it.
    Never,
}

/// The rank of the conversion from `own` to `to`; None where C++ has none.
fn rank(own: &Number, to: &Number) -> Option<u8> {
    if own == to {
        return Some(EXACT);
    }
    match (own, to) {
        (_, Number::Enum(_)) => None,
        (Number::Float, Number::Double) => Some(PROMOTED),
        (
            Number::Bool | Number::Char(_) | Number::Short(_) | Number::Named(_) | Number::Enum(_),
            Number::Int(true),
        ) => Some(PROMOTED),
        _ => Some(CONVERTED),
    }
}

/// The type `int32_t`, `uint8_t` and so on stand for.
fn fixed(bits: u32, signed: bool, windows: bool) -> Option<Number> {
    Some(match bits {
        8 => Number::Char(Some(signed)),
        16 => Number::Short(signed),
        32 => Number::Int(signed),
        64 if windows => Number::LongLong(signed),
        64 => Number::Long(signed),
        _ => return None,
    })
}

/// Whether C++ gives `code` the type `bool`: `a < b`, `!a`, `a && b`.
fn is_truth(code: &str) -> bool {
    let code = code.trim();
    if let Ok(Some((0, close))) = operand::enclosing(code, 1, 1)
        && close + 1 == code.len()
    {
        return is_truth(&code[1..close]);
    }
    let operators = operand::operators(code, 0, code.len());
    match operators
        .iter()
        .min_by_key(|operator| operator.precedence())
    {
        Some(operator) => matches!(
            operator.text,
            "<" | ">" | "<=" | ">=" | "==" | "!=" | "&&" | "||"
        ),
        None => code.starts_with('!'),
    }
}

fn is_float(number: &Number) -> bool {
    matches!(number, Number::Float | Number::Double)
}

/// The type of the constant `code` that has no suffix and at most 32 bits.
fn constant(code: &str) -> Option<Number> {
    let code = code.trim();
    if !code.ends_with(|last: char| last.is_ascii_hexdigit()) {
        return None;
    }
    let hex = code.starts_with("0x");
    match operand::number(code)? {
        0..=0x7fff_ffff => Some(Number::Int(true)),
        0x8000_0000..=0xffff_ffff if hex => Some(Number::Int(false)),
        _ => None,
    }
}

/// The number `text` is a constant of, of any type.
fn constant_number(text: &str) -> Option<u64> {
    operand::number(operand::code(text)?.trim())
}

/// Whether `code` is a constant 0.
pub(super) fn is_zero(code: &str) -> bool {
    let digits = code.trim().trim_end_matches(['u', 'U', 'l', 'L']);
    digits.starts_with('0') && operand::number(digits) == Some(0)
}

impl Context<'_> {
    fn number_type(&self, ty: &Ty) -> Option<Number> {
        match self.strip(ty) {
            Ty::Base {
                name,
                size,
                encoding,
            } => {
                let signed = match encoding {
                    Encoding::Bool => return Some(Number::Bool),
                    Encoding::Float => {
                        return Some(match size {
                            4 => Number::Float,
                            8 if name != "long double" => Number::Double,
                            _ => Number::Named(name),
                        });
                    }
                    Encoding::Signed | Encoding::SignedChar => true,
                    Encoding::Unsigned | Encoding::UnsignedChar => false,
                    Encoding::Other => return Some(Number::Named(name)),
                };
                let has = |word: &str| name.split(' ').any(|part| part == word);
                Some(if name == "char" {
                    Number::Char(None)
                } else if name.starts_with("char") || name == "wchar_t" {
                    Number::Named(name)
                } else if has("char") {
                    Number::Char(Some(signed))
                } else if has("short") {
                    Number::Short(signed)
                } else if name.matches("long").count() == 2 || has("__int64") {
                    Number::LongLong(signed)
                } else if has("long") {
                    Number::Long(signed)
                } else {
                    return fixed(size * 8, signed, self.abi.name == "win64");
                })
            }
            Ty::Named {
                kind: DefKind::Enum,
                name,
            } => Some(Number::Enum(name)),
            _ => None,
        }
    }

    fn takes(&self, ty: &Ty) -> Takes {
        if let Some(number) = self.number_type(ty) {
            let null = matches!(self.strip(ty), Ty::Base { name, .. } if name.contains("nullptr"));
            let known = !null && self.size_of(ty).is_some_and(|size| size <= 8);
            return match known {
                true => Takes::Number(number),
                false => Takes::Unknown,
            };
        }
        match self.strip(ty) {
            Ty::Pointer {
                to,
                reference: true,
                ..
            } if self.aggregate(&to).is_some() && self.qualifiers(&to).is_some() => {
                Takes::Class(*to)
            }
            // cl's `nullptr_t` is a `void *` of another size.
            Ty::Pointer {
                to,
                reference: false,
                size,
            } if size == self.abi.pointer_size
                && !matches!(self.strip(&to), Ty::Function(_))
                && self.qualifiers(&to).is_some() =>
            {
                Takes::Pointer
            }
            _ => Takes::Unknown,
        }
    }

    /// Whether two parameters take the same: their types without the `const`
    /// of the parameter itself, but with that of what it points to.
    pub(super) fn alike(&self, one: &Ty, two: &Ty) -> bool {
        let (mut one, mut two) = (self.strip(one), self.strip(two));
        for _ in 0..8 {
            match (&one, &two) {
                (
                    Ty::Pointer {
                        to: from,
                        size,
                        reference,
                    },
                    Ty::Pointer {
                        to: into,
                        size: other,
                        reference: referred,
                    },
                ) => {
                    if (size, reference) != (other, referred)
                        || self.qualifiers(from) != self.qualifiers(into)
                    {
                        return false;
                    }
                    (one, two) = (self.strip(from), self.strip(into));
                }
                _ => {
                    return match (self.number_type(&one), self.number_type(&two)) {
                        (Some(one), Some(two)) => one == two,
                        _ => self.canonical(&one, 0) == self.canonical(&two, 0),
                    };
                }
            }
        }
        false
    }

    /// Whether two functions take the same.
    pub(super) fn takes_alike(&self, one: &Signature, two: &Signature) -> bool {
        one.variadic == two.variadic
            && one.params.len() == two.params.len()
            && (one.params.iter().zip(&two.params)).all(|((name, one), (other, two))| {
                (name == "this") == (other == "this") && self.alike(one, two)
            })
    }

    /// Whether a parameter of type `ty` is a reference to an object.
    pub(super) fn refers_to_object(&self, ty: &Ty) -> bool {
        matches!(self.takes(ty), Takes::Class(_))
    }

    fn to_function(&self, ty: &Ty) -> bool {
        matches!(self.strip(ty), Ty::Pointer { to, .. } if matches!(self.strip(&to), Ty::Function(_)))
    }

    /// The type of `(T)x`, all of `code`.
    pub(super) fn converted_to(&self, code: &str) -> Option<Ty> {
        let code = code.trim();
        if !operand::operators(code, 0, code.len()).is_empty() {
            return None;
        }
        let (0, close) = operand::enclosing(code, 1, 1).ok()?? else {
            return None;
        };
        if !(code[close + 1..]).starts_with(|c: char| c == '(' || c == '*' || c.is_alphanumeric()) {
            return None;
        }
        c::parse_type(&code[1..close], &self.abi, &self.resolvers).ok()
    }

    /// What the argument `text` is, of which the text's own reading says
    /// `said` and the declarations `typed`.
    pub(super) fn own_number(&self, text: &str, said: Type, typed: Option<&Ty>) -> Own {
        let Some(code) = operand::code(text) else {
            return Own::Unknown;
        };
        if is_truth(&code) || matches!(code.trim(), "true" | "false") {
            return Own::Number(Number::Bool);
        }
        // What C++ takes a constant for, whatever it is given to.
        if let Some(number) = constant(&code) {
            return match is_zero(&code) {
                true => Own::Zero(number),
                false => Own::Number(number),
            };
        }
        let windows = self.abi.name == "win64";
        // The bits of a number, not the number.
        for (function, bits) in [("__double_bits(", 64), ("__float_bits(", 32)] {
            if code.trim().starts_with(function)
                && operand::operators(&code, 0, code.len()).is_empty()
            {
                return fixed(bits, false, windows).map_or(Own::Unknown, Own::Number);
            }
        }
        let converted = self.converted_to(&code);
        let typed = typed.or(converted.as_ref());
        match said {
            Type::Int(int) => {
                // A declaration may tell more, `char` from `signed char`.
                let number = typed
                    .filter(|ty| self.said(ty) == said)
                    .and_then(|ty| self.number_type(ty))
                    .or_else(|| fixed(int.bits, int.signed, windows));
                match number {
                    Some(number) if is_zero(&code) => Own::Zero(number),
                    Some(number) => Own::Number(number),
                    None => Own::Unknown,
                }
            }
            Type::Pointer(element) => {
                let literal = code
                    .trim()
                    .starts_with('"')
                    .then_some("const char *".to_owned());
                let element = element.map(|int| format!("{} *", int.spelled()));
                let spelled = literal.or(element);
                Own::Pointer(
                    typed
                        .cloned()
                        .or_else(|| c::parse_type(&spelled?, &self.abi, &self.resolvers).ok()),
                )
            }
            Type::Other if code.trim().starts_with('"') => {
                Own::Pointer(c::parse_type("const char *", &self.abi, &self.resolvers).ok())
            }
            Type::Float | Type::Other => match typed.map(|ty| (self.takes(ty), ty)) {
                Some((Takes::Number(number), _)) => Own::Number(number),
                Some((Takes::Pointer, ty)) => Own::Pointer(Some(self.decayed(ty))),
                _ if (code.trim().trim_start_matches('-'))
                    .starts_with(|first: char| first.is_ascii_digit())
                    && operand::operators(&code, 0, code.len()).is_empty() =>
                {
                    Own::Number(match code.trim().ends_with(['f', 'F']) {
                        true => Number::Float,
                        false => Number::Double,
                    })
                }
                _ => Own::Unknown,
            },
        }
    }

    /// How a parameter of type `to` takes a pointer `own`, both pointers.
    fn pointer_fit(&self, own: &Ty, to: &Ty) -> Fit {
        let (own, to) = (self.decayed(own), self.strip(to));
        let (Ty::Pointer { to: from, .. }, Ty::Pointer { to: into, .. }) = (&own, &to) else {
            return Fit::Open;
        };
        if self.alike(&own, &to) {
            return Fit::Rank(EXACT);
        }
        let (Some(has), Some(gets)) = (self.qualifiers(from), self.qualifiers(into)) else {
            return Fit::Open;
        };
        if has.0 && !gets.0 || has.1 && !gets.1 {
            return Fit::Never;
        }
        let bare = |ty: &Ty| self.pointer_to(self.strip(ty));
        if self.alike(&bare(from), &bare(into)) {
            return Fit::Rank(QUALIFIED);
        }
        let (from, into) = (self.canonical(from, 0), self.canonical(into, 0));
        if into == Ty::Void {
            return match self.to_function(&own) {
                true => Fit::Never,
                false => Fit::Rank(TO_VOID),
            };
        }
        // One has a `const` further in.
        if from == into {
            return Fit::Open;
        }
        match (self.aggregate(&from), self.aggregate(&into)) {
            (Some(_), Some(_)) => match self.base(&own, &to) {
                Base::Begins | Base::Behind => Fit::Rank(CONVERTED),
                Base::Hidden => Fit::Open,
                Base::Not => Fit::Never,
            },
            // A class of which only the name is known.
            _ if [&from, &into]
                .iter()
                .any(|ty| matches!(ty, Ty::Named { .. })) =>
            {
                Fit::Open
            }
            _ => Fit::Never,
        }
    }

    /// How a parameter of type `ty` takes the argument `own`.
    fn fit(&self, own: &Own, ty: &Ty) -> Fit {
        let known = |rank: Option<u8>| rank.map_or(Fit::Never, Fit::Rank);
        match (own, self.takes(ty)) {
            (_, Takes::Unknown) | (Own::Unknown, _) => Fit::Open,
            (Own::Number(own) | Own::Zero(own), Takes::Number(to)) => known(rank(own, &to)),
            (Own::Zero(_), Takes::Pointer) => Fit::Rank(CONVERTED),
            (Own::Number(_), Takes::Pointer) => Fit::Never,
            (Own::Pointer(_), Takes::Number(Number::Bool)) => Fit::Rank(TRUTH),
            (Own::Pointer(_), Takes::Number(_)) => Fit::Never,
            (Own::Pointer(Some(own)), Takes::Pointer) => self.pointer_fit(own, ty),
            (Own::Pointer(None), Takes::Pointer) => Fit::Open,
            (Own::Object(own), Takes::Class(to)) => {
                match self.pointer_fit(&self.pointer_to(own.clone()), &self.pointer_to(to)) {
                    // Its constructor may take the other.
                    Fit::Never => Fit::Rank(BY_CLASS),
                    fit => fit,
                }
            }
            (Own::Object(_), _) | (_, Takes::Class(_)) => Fit::Rank(BY_CLASS),
        }
    }

    fn to_class(&self, ty: &Ty) -> bool {
        matches!(self.strip(ty), Ty::Pointer { to, .. } if self.aggregate(&to).is_some())
    }

    /// What the functions take that C++ may take for a call of the one at
    /// `callee`, which has `signature`: those of its name but for copies of
    /// itself, with as many parameters, or more, of which each may have a
    /// default that no debug information says. None where that is not known.
    /// One without code of its own (inlined everywhere, or only declared) is
    /// not known here.
    pub(super) fn overloads(&self, callee: u64, signature: &Signature) -> Option<Vec<Signature>> {
        let folded = self.folded(callee);
        let callee = self.bound_callees.get(&callee).copied().unwrap_or(callee);
        let mut found = Vec::new();
        for other in globals::namesakes(self.set, callee) {
            if globals::is_variable(self.set, other) {
                continue;
            }
            found.push(self.callee_signature(other)?);
        }
        self.may_take(signature, &mut found);
        // A template of the name takes what is not known.
        let known = found.is_empty() || !folded;
        (known && !globals::is_template(self.set, callee)).then_some(found)
    }

    /// Keeps those of `others` that a call of `signature` may be of too.
    pub(super) fn may_take(&self, signature: &Signature, others: &mut Vec<Signature>) {
        let count = signature.params.len();
        others.retain(|other| {
            (other.params.len() >= count || other.variadic) && !self.takes_alike(signature, other)
        });
    }

    /// What the argument `own` says of `one`, a parameter of the callee, and
    /// `two`, the one of another function there.
    fn nearer(&self, own: &Own, one: &Ty, two: &Ty) -> Nearer {
        if self.alike(one, two) {
            return Nearer::Neither;
        }
        let Fit::Rank(rank) = self.fit(own, one) else {
            return Nearer::Other;
        };
        let there = match self.fit(own, two) {
            Fit::Never => return Nearer::Never,
            _ if rank == EXACT => return Nearer::Callee,
            Fit::Open => return Nearer::Other,
            Fit::Rank(there) => there,
        };
        // The type an enum is stored as is nearer to it than others.
        let own_way = matches!(own, Own::Number(Number::Enum(_) | Number::Named(_)));
        // A 0 for a pointer or for another number: one conversion as well.
        let alike = match (self.takes(one), self.takes(two)) {
            (Takes::Number(_), Takes::Number(_)) => true,
            (Takes::Pointer, Takes::Number(other)) => other != Number::Bool,
            (Takes::Number(one), Takes::Pointer) => one != Number::Bool,
            _ => false,
        };
        match rank.cmp(&there) {
            _ if own_way => Nearer::Other,
            std::cmp::Ordering::Less => Nearer::Callee,
            std::cmp::Ordering::Equal if alike => Nearer::Neither,
            std::cmp::Ordering::Equal if self.first_of(one, two) => Nearer::Callee,
            _ => Nearer::Other,
        }
    }

    /// Whether a pointer or reference that converts as far to `one` as to
    /// `two` goes to `one`: the same class with less `const`, or one derived
    /// from the other.
    fn first_of(&self, one: &Ty, two: &Ty) -> bool {
        let (Ty::Pointer { to: one, .. }, Ty::Pointer { to: two, .. }) =
            (self.strip(one), self.strip(two))
        else {
            return false;
        };
        let (Some(has), Some(other)) = (self.qualifiers(&one), self.qualifiers(&two)) else {
            return false;
        };
        let (one, two) = (
            self.pointer_to(self.strip(&one)),
            self.pointer_to(self.strip(&two)),
        );
        match self.alike(&one, &two) {
            true => has != other && has.0 <= other.0 && has.1 <= other.1,
            false => has == other && matches!(self.base(&one, &two), Base::Begins | Base::Behind),
        }
    }

    /// The conversions with which C++ takes `callee`, and none of `others`,
    /// for what each parameter is `given`: the text, and what that is. One
    /// for each argument that does not fit its parameter or that another
    /// function is nearer to. None where C++ might still take another, or
    /// where that is not known: the call is to stay as it is.
    pub(super) fn conversions_to_choose(
        &self,
        callee: &Signature,
        others: &[Signature],
        given: &[(&str, Own)],
    ) -> Option<Vec<Option<Conversion>>> {
        let params = &callee.params;
        if given.len() != params.len() || callee.variadic {
            return None;
        }
        let member = |signature: &Signature| {
            (signature.params.first()).is_some_and(|(name, _)| name == "this")
        };
        // What is passed for `this` is no argument.
        let first = usize::from(member(callee));
        let unknown = |signature: &Signature| {
            (signature.params.iter().skip(first)).any(|(_, ty)| {
                matches!(self.takes(ty), Takes::Unknown) || self.qualifiers(ty).is_none()
            })
        };
        // Which is nearer to the object it is called of is not asked here.
        let (of_this, qualified) = (
            |signature: &Signature| signature.params[0].1.clone(),
            |ty: &Ty| match self.strip(ty) {
                Ty::Pointer { to, .. } => self.qualifiers(&to),
                _ => None,
            },
        );
        let elsewhere = |other: &Signature| {
            member(other) != member(callee)
                || first == 1 && {
                    let (one, two) = (of_this(callee), of_this(other));
                    qualified(&one).is_none()
                        || qualified(&one) != qualified(&two)
                        // It hides those of its bases.
                        || self.base(&two, &one) != Base::Not
                }
        };
        // `T &&` reads as `T &`, and takes no object that has a name.
        let moves = (params.iter().skip(first)).any(|(_, ty)| {
            matches!(self.takes(ty), Takes::Class(to)
                if self.qualifiers(&to).is_none_or(|has| !has.0))
        });
        if moves
            || unknown(callee)
            || others
                .iter()
                .any(|other| unknown(other) || elsewhere(other))
        {
            return None;
        }
        let mut own: Vec<Own> = given.iter().map(|(_, own)| own.clone()).collect();
        let mut out: Vec<Option<Conversion>> = vec![None; params.len()];
        for index in first..params.len() {
            let (text, ty) = (given[index].0, &params[index].1);
            if self.is_enumerator(text, ty) {
                own[index] = Own::Number(self.number_type(ty)?);
            }
            match (self.takes(ty), &own[index]) {
                (_, Own::Unknown) => return None,
                // The address of an object, and no object.
                (Takes::Class(_), Own::Number(_) | Own::Zero(_)) => return None,
                (_, Own::Pointer(None))
                    if (others.iter()).all(|other| {
                        (other.params.get(index)).is_none_or(|(_, two)| self.alike(ty, two))
                    }) =>
                {
                    return None;
                }
                // C++ would give the address of the base.
                (Takes::Pointer, Own::Pointer(Some(own)))
                    if self.base(&self.decayed(own), ty) == Base::Behind =>
                {
                    return None;
                }
                (Takes::Class(to), Own::Object(own))
                    if self.base(&self.pointer_to(own.clone()), &self.pointer_to(to.clone()))
                        == Base::Behind =>
                {
                    return None;
                }
                // C++ would convert the number, where the code passes its bits.
                (Takes::Number(to), Own::Number(number))
                    if constant_number(text).is_none()
                        && (is_float(number) && *number != to
                            || is_float(&to)
                                && !is_float(number)
                                && !matches!(
                                    self.conversion((text, &own[index]), ty)?.how,
                                    How::Bits(_)
                                )) =>
                {
                    return None;
                }
                (Takes::Pointer, Own::Number(number))
                    if constant_number(text).is_none()
                        && !matches!(number, Number::Long(_) | Number::LongLong(_)) =>
                {
                    return None;
                }
                _ => {}
            }
            let bits = matches!((self.takes(ty), &own[index]), (Takes::Number(to), Own::Number(number))
                if is_float(&to) && !is_float(number) && constant_number(text).is_none());
            if bits
                || !matches!(self.fit(&own[index], ty), Fit::Rank(..BY_CLASS))
                || self.reads_low_byte(text, &own[index], ty)
            {
                self.convert((text, ty), &mut own[index], &mut out[index])?;
            }
        }
        'again: loop {
            for other in others {
                let near: Vec<Nearer> = (first..params.len())
                    .map(|index| match other.params.get(index) {
                        Some((_, two)) => self.nearer(&own[index], &params[index].1, two),
                        None => Nearer::Callee,
                    })
                    .collect();
                if near.contains(&Nearer::Never) {
                    continue;
                }
                let further: Vec<usize> = (first..params.len())
                    .filter(|&index| near[index - first] == Nearer::Other)
                    .collect();
                for &index in &further {
                    let (text, ty) = (given[index].0, &params[index].1);
                    self.convert((text, ty), &mut own[index], &mut out[index])?;
                }
                if !further.is_empty() {
                    continue 'again;
                }
                if !near.contains(&Nearer::Callee) {
                    let index = (first..params.len()).find(|&index| {
                        let ty = &params[index].1;
                        self.fit(&own[index], ty) != Fit::Rank(EXACT)
                            && (other.params.get(index))
                                .is_some_and(|(_, two)| !self.alike(ty, two))
                    })?;
                    let (text, ty) = (given[index].0, &params[index].1);
                    self.convert((text, ty), &mut own[index], &mut out[index])?;
                    continue 'again;
                }
            }
            let fits = |index: usize| {
                matches!(
                    self.fit(&own[index], &params[index].1),
                    Fit::Rank(..BY_CLASS)
                )
            };
            return (first..params.len()).all(fits).then_some(out);
        }
    }

    /// Converts the argument `text`, `own`, to a parameter of type `ty`,
    /// more plainly each time. None where nothing is left to write.
    fn convert(
        &self,
        (text, ty): (&str, &Ty),
        own: &mut Own,
        out: &mut Option<Conversion>,
    ) -> Option<()> {
        let Takes::Class(class) = self.takes(ty) else {
            if out.is_some() {
                return None;
            }
            *out = Some(self.conversion((text, own), ty)?);
            *own = match self.takes(ty) {
                Takes::Number(number) => Own::Number(number),
                _ => Own::Pointer(Some(self.strip(ty))),
            };
            return Some(());
        };
        let text = text.trim();
        let single = |text: &str| {
            operand::code(text)
                .is_some_and(|code| operand::operators(&code, 0, code.len()).is_empty())
        };
        let object = |low: Option<String>| Conversion {
            to: c::render(&self.pointer_to(class.clone()), ""),
            how: How::Object,
            low,
        };
        *out = Some(match &*own {
            // `&p->at` of the object itself.
            Own::Pointer(Some(of))
                if let Ty::Pointer { to, .. } = self.strip(of)
                    && self.canonical(&to, 0) == self.canonical(&class, 0)
                    && self.qualifiers(&to).is_some()
                    && let Some(place) = text.strip_prefix('&')
                    && single(place) =>
            {
                let place = Conversion {
                    to: String::new(),
                    how: How::Place,
                    low: Some(place.to_owned()),
                };
                *own = Own::Object(*to);
                *out = Some(place);
                return Some(());
            }
            Own::Pointer(_) => object(None),
            Own::Object(_)
                if matches!(
                    out,
                    Some(Conversion {
                        how: How::Place,
                        ..
                    })
                ) =>
            {
                object(None)
            }
            Own::Object(_) if out.is_none() => match text.strip_prefix('*') {
                Some(pointer) if single(pointer) => object(Some(pointer.trim().to_owned())),
                None if single(text) && !text.ends_with(')') => object(Some(format!("&{text}"))),
                _ => return None,
            },
            _ => return None,
        });
        *own = Own::Object(class.clone());
        Some(())
    }

    /// Whether `text` is an enumerator of the enum `ty`.
    fn is_enumerator(&self, text: &str, ty: &Ty) -> bool {
        self.enum_of_type(ty).is_some_and(|values| {
            operand::code(text).is_some_and(|code| {
                (values.enumerators.iter())
                    .any(|(name, _)| crate::ident::display(name) == code.trim())
            })
        })
    }

    /// Whether a `bool` is given a wider number: the callee reads the low
    /// byte of it, and a conversion to `bool` asks whether any bit is set.
    fn reads_low_byte(&self, text: &str, own: &Own, ty: &Ty) -> bool {
        matches!(own, Own::Number(_)) && self.low_byte(text, own, ty).1
    }

    /// The part of `text` that is the low byte of it, and whether a
    /// conversion to a `bool` has to take the low byte first.
    fn low_byte(&self, text: &str, own: &Own, ty: &Ty) -> (Option<String>, bool) {
        let one_byte = self.size_of(ty) == Some(1);
        let low = byte_merge(text).filter(|(upper, _)| one_byte && commentable(upper));
        let shown = low.map_or(text, |(_, low)| low);
        let number = operand::code(shown).and_then(|code| operand::number(code.trim()));
        let byte = !matches!(
            own,
            Own::Number(Number::Bool | Number::Char(_)) | Own::Zero(_)
        ) && !low.is_some_and(|(_, low)| is_truth(low))
            && number.is_none_or(|number| number > 0xff)
            && matches!(self.takes(ty), Takes::Number(Number::Bool));
        (low.map(|(_, low)| low.to_owned()), byte)
    }

    /// The conversion of the argument `text`, `own`, to a parameter of type
    /// `ty`; None where it has the type, or none is known to keep its value.
    fn conversion(&self, (text, own): (&str, &Own), ty: &Ty) -> Option<Conversion> {
        let (low, byte) = self.low_byte(text, own, ty);
        let takes = self.takes(ty);
        let how = match (&takes, own) {
            (Takes::Pointer, Own::Number(number)) if is_float(number) => return None,
            (Takes::Pointer, Own::Unknown | Own::Pointer(None)) if self.to_class(ty) => {
                How::Address
            }
            (Takes::Pointer, _) => How::Cast,
            (Takes::Number(to), Own::Number(number)) if is_float(to) && !is_float(number) => {
                match (to, number) {
                    (Number::Float, _) => How::Bits("__float_from_bits"),
                    (_, Number::Long(_) | Number::LongLong(_)) => How::Bits("__double_from_bits"),
                    _ => return None,
                }
            }
            (Takes::Number(to), Own::Unknown) if is_float(to) => return None,
            // As wide as an address.
            (Takes::Number(to), Own::Pointer(_)) => {
                if is_float(to) || self.size_of(ty) != Some(8) {
                    return None;
                }
                How::Cast
            }
            (Takes::Number(to), Own::Number(own) | Own::Zero(own)) if own == to => return None,
            (Takes::Number(_), _) if byte => How::Byte,
            (Takes::Number(_), _) => How::Cast,
            _ => return None,
        };
        // `__double_bits(x)` of the number it is.
        if let How::Bits(_) = how
            && let Some(code) = operand::code(text)
            && let Some((name, _)) = code.split_once('(')
            && matches!(name.trim(), "__double_bits" | "__float_bits")
            && let Ok(Some((open, close))) =
                operand::enclosing(&code, name.len() + 1, name.len() + 1)
            && open == name.len()
            && code[close + 1..].trim().is_empty()
            && (name.trim() == "__double_bits") == (self.size_of(ty) == Some(8))
        {
            return Some(Conversion {
                to: c::render(&self.strip(ty), ""),
                how: How::Cast,
                low: Some(text[open + 1..close].to_owned()),
            });
        }
        let to = match self.said(ty) {
            Type::Int(int)
                if self.number_type(ty)
                    == fixed(int.bits, int.signed, self.abi.name == "win64") =>
            {
                int.spelled()
            }
            _ => c::render(&self.strip(ty), ""),
        };
        Some(Conversion { to, how, low })
    }
}
