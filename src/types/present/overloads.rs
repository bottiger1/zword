//! Arguments that are numbers, given to one of several functions of a name.
//!
//! C++ takes the function whose parameters are nearest to the arguments. A
//! call of `set(long long)` that reads `set(s->count)` is one of `set(int)`
//! where there is one. Here the C++ type of an argument is ranked against
//! what the callee and the other functions of its name take, and the
//! argument is converted where another is as near or nearer:
//! `set((int64_t)s->count)`. Pointers are [`steps`](super::steps)' part.

use super::{Context, DefKind, Encoding, Signature, Ty, c};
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
    Unknown,
}

/// What a parameter takes.
enum Takes {
    Number(Number),
    /// A reference that is not to a constant.
    Place,
    Pointer,
    Class,
}

/// How far a conversion goes: none, a promotion, another one, one of a
/// pointer to `bool`, one a class has.
const EXACT: u8 = 0;
const PROMOTED: u8 = 1;
const CONVERTED: u8 = 2;
const TRUTH: u8 = 3;
const BY_CLASS: u8 = 4;

/// How a parameter takes an argument.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Fit {
    Rank(u8),
    /// C++ has no such conversion.
    Never,
    /// Not known.
    Open,
}

/// How near two functions are to one argument.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Nearer {
    Callee,
    Other,
    Neither,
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
        let stripped = self.strip(ty);
        if let Ty::Pointer {
            to,
            reference: true,
            ..
        } = &stripped
        {
            return match self.number_type(to) {
                Some(number) if self.qualifiers(to).is_some_and(|has| has.0) => {
                    Takes::Number(number)
                }
                Some(_) => Takes::Place,
                None => Takes::Class,
            };
        }
        match (self.number_type(ty), stripped) {
            (Some(number), _) => Takes::Number(number),
            (None, Ty::Pointer { .. } | Ty::Array { .. } | Ty::Function(_)) => Takes::Pointer,
            _ => Takes::Class,
        }
    }

    fn to_function(&self, ty: &Ty) -> bool {
        matches!(self.strip(ty), Ty::Pointer { to, .. } if matches!(self.strip(&to), Ty::Function(_)))
    }

    /// The type of `(T)x`, all of `code`.
    fn converted_to(&self, code: &str) -> Option<Ty> {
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
                Some((Takes::Pointer, ty)) => Own::Pointer(Some(ty.clone())),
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

    /// Whether C++ gives a pointer `own` to a parameter `to`, both pointers,
    /// without a cast. True where the types do not say.
    fn converts(&self, own: &Ty, to: &Ty) -> bool {
        let (own, to) = (self.decayed(own), self.decayed(to));
        let (Ty::Pointer { to: from, .. }, Ty::Pointer { to: into, .. }) = (&own, &to) else {
            return true;
        };
        let has = self.qualifiers(from).unwrap_or_default();
        let gets = self.qualifiers(into).unwrap_or_default();
        if has.0 && !gets.0 || has.1 && !gets.1 {
            return false;
        }
        let pointee = self.canonical(into, 0);
        pointee == self.canonical(from, 0)
            || pointee == Ty::Void && !self.to_function(&own)
            || self.derives(&own, &to)
    }

    /// How a parameter of type `ty` takes the argument `own`.
    fn fit(&self, own: &Own, ty: &Ty) -> Fit {
        let known = |rank: Option<u8>| rank.map_or(Fit::Never, Fit::Rank);
        match (own, self.takes(ty)) {
            (Own::Number(own) | Own::Zero(own), Takes::Number(to)) => known(rank(own, &to)),
            (Own::Zero(_), Takes::Pointer) => Fit::Rank(CONVERTED),
            (Own::Number(_), Takes::Pointer) => Fit::Never,
            (Own::Pointer(_), Takes::Number(Number::Bool)) => Fit::Rank(TRUTH),
            (Own::Pointer(_), Takes::Number(_)) => Fit::Never,
            (Own::Pointer(Some(own)), Takes::Pointer) => match self.converts(own, ty) {
                true if self.canonical(own, 0) == self.canonical(ty, 0) => Fit::Rank(EXACT),
                true => Fit::Open,
                false => Fit::Never,
            },
            (Own::Pointer(None) | Own::Unknown, Takes::Pointer) => Fit::Open,
            // The text has the address of the object.
            (Own::Pointer(_) | Own::Number(_), Takes::Class) if self.object_of(ty).is_some() => {
                Fit::Never
            }
            (Own::Unknown, _) | (_, Takes::Place) => Fit::Open,
            (_, Takes::Class) => Fit::Rank(BY_CLASS),
        }
    }

    fn to_class(&self, ty: &Ty) -> bool {
        matches!(self.strip(ty), Ty::Pointer { to, .. } if self.aggregate(&to).is_some())
    }

    /// The class a parameter is a reference to.
    fn object_of(&self, ty: &Ty) -> Option<Ty> {
        match self.strip(ty) {
            Ty::Pointer {
                to,
                reference: true,
                ..
            } if self.aggregate(&to).is_some() => Some(*to),
            _ => None,
        }
    }

    /// Which of `callee` and `other` the argument `index`, `own`, is nearer
    /// to; None where `other` cannot take it.
    fn nearer(
        &self,
        (callee, other): (&Signature, &Signature),
        index: usize,
        own: &Own,
    ) -> Option<Nearer> {
        let (name, one) = &callee.params[index];
        let Some((_, two)) = other.params.get(index) else {
            return Some(Nearer::Callee);
        };
        if name == "this" || self.canonical(one, 0) == self.canonical(two, 0) {
            return Some(Nearer::Neither);
        }
        let null = matches!(own, Own::Zero(_));
        let (takes, there) = (self.takes(one), self.takes(two));
        // What is not known is no address that is given as a number.
        let mixed = matches!(
            (&takes, &there),
            (Takes::Number(_), Takes::Pointer) | (Takes::Pointer, Takes::Number(_))
        );
        // No pointer to a function converts to another pointer.
        let functions = matches!((&takes, &there), (Takes::Pointer, Takes::Pointer))
            && (self.to_function(one) || self.to_function(two));
        if mixed && matches!(own, Own::Unknown) && !matches!(takes, Takes::Pointer)
            || functions && !null
        {
            return None;
        }
        // An object given for a class C++ may make from a number.
        let there = match (own, self.fit(own, two)) {
            (_, Fit::Never) if matches!(there, Takes::Class) => Fit::Rank(BY_CLASS),
            (_, there) => there,
        };
        Some(match (self.fit(own, one), there) {
            (_, Fit::Never) => return None,
            (Fit::Never, _) => Nearer::Other,
            (Fit::Rank(one), Fit::Rank(two)) => match one.cmp(&two) {
                std::cmp::Ordering::Less => Nearer::Callee,
                std::cmp::Ordering::Equal => Nearer::Neither,
                std::cmp::Ordering::Greater => Nearer::Other,
            },
            (Fit::Rank(EXACT), Fit::Open) if matches!(takes, Takes::Pointer) => Nearer::Callee,
            // What is not known may be another pointer, or an address as a
            // number, which that function takes.
            (Fit::Open, _)
                if matches!(
                    (&takes, self.takes(two)),
                    (Takes::Pointer, Takes::Number(_))
                ) =>
            {
                Nearer::Other
            }
            // A number of a type not known here: another function may take
            // just that one.
            _ if matches!(own, Own::Unknown)
                && matches!(takes, Takes::Number(ref to)
                    if !matches!(to, Number::Float | Number::Double))
                && !matches!(self.takes(two), Takes::Class) =>
            {
                Nearer::Other
            }
            _ => Nearer::Neither,
        })
    }

    /// The conversions the arguments of a call of `callee` need, or C++ need
    /// not take `callee` but may take one of `others`, which take as many
    /// arguments: of the text each parameter is given, and what that is. One
    /// conversion for each that `others` are nearer to, and where they are
    /// as near by all of them one for the first.
    pub(super) fn conversions_to_choose(
        &self,
        callee: &Signature,
        others: &[Signature],
        given: &[(&str, Own)],
    ) -> Vec<Option<Conversion>> {
        let params = &callee.params;
        let mut own: Vec<Own> = given.iter().map(|(_, own)| own.clone()).collect();
        let mut out: Vec<Option<Conversion>> = vec![None; params.len()];
        if own.len() != params.len() {
            return out;
        }
        let convert = |index: usize, own: &mut [Own], out: &mut [Option<Conversion>]| {
            let ty = &params[index].1;
            let conversion = (out[index].is_none())
                .then(|| self.conversion((given[index].0, &own[index]), ty))
                .flatten();
            let Some(conversion) = conversion else {
                return false;
            };
            own[index] = match (self.number_type(ty), self.takes(ty)) {
                (Some(number), _) => Own::Number(number),
                (None, Takes::Pointer) => Own::Pointer(Some(ty.clone())),
                _ => Own::Unknown,
            };
            out[index] = Some(conversion);
            true
        };
        for index in 0..params.len() {
            let ty = &params[index].1;
            // An address as a number, and the bits of a floating-point one:
            // C++ converts neither to what it stands for.
            let stands = matches!(own[index], Own::Pointer(_)) && self.object_of(ty).is_some()
                || matches!(own[index], Own::Number(ref number) if !is_float(number))
                    && match self.takes(ty) {
                        Takes::Pointer => params[index].0 != "this",
                        Takes::Number(number) => is_float(&number),
                        Takes::Class => true,
                        Takes::Place => false,
                    };
            if stands || self.reads_low_byte(given[index].0, &own[index], ty) {
                convert(index, &mut own, &mut out);
            }
        }
        loop {
            let mut changed = false;
            for other in others {
                let near: Option<Vec<Nearer>> = (0..params.len())
                    .map(|index| self.nearer((callee, other), index, &own[index]))
                    .collect();
                let Some(near) = near else {
                    continue;
                };
                if near.contains(&Nearer::Other) {
                    for index in (0..params.len()).filter(|&at| near[at] == Nearer::Other) {
                        changed |= convert(index, &mut own, &mut out);
                    }
                } else if !near.contains(&Nearer::Callee) {
                    // Which of two pointers is nearer to one the arguments'
                    // own conversions say already (`steps`).
                    let differs = |&index: &usize| {
                        let pointer = matches!(self.takes(&params[index].1), Takes::Pointer)
                            && !matches!(own[index], Own::Zero(_));
                        !pointer
                            && other.params.get(index).is_some_and(|(_, two)| {
                                self.canonical(&params[index].1, 0) != self.canonical(two, 0)
                            })
                    };
                    let open: Vec<usize> = (0..params.len()).filter(differs).collect();
                    changed |= (open.into_iter()).any(|index| convert(index, &mut own, &mut out));
                }
            }
            if !changed {
                return out;
            }
        }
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
        if let Some(object) = self.object_of(ty) {
            let integer = matches!(own, Own::Number(number) if !is_float(number));
            // `&p->at` of the object itself.
            if let Own::Pointer(Some(of)) = own
                && let Ty::Pointer { to, .. } = self.strip(of)
                && self.canonical(&to, 0) == self.canonical(&object, 0)
                && let Some(place) = text.trim().strip_prefix('&')
            {
                return Some(Conversion {
                    to: String::new(),
                    how: How::Place,
                    low: Some(place.to_owned()),
                });
            }
            return (integer || matches!(own, Own::Pointer(_))).then(|| Conversion {
                to: c::render(&self.pointer_to(object), ""),
                how: How::Object,
                low: None,
            });
        }
        if matches!(
            self.strip(ty),
            Ty::Pointer {
                reference: true,
                ..
            }
        ) {
            return None;
        }
        // An enumerator has the type of its enum.
        if let Some(values) = self.enum_of_type(ty)
            && let Some(code) = operand::code(text)
            && (values.enumerators.iter())
                .any(|(name, _)| crate::ident::display(name) == code.trim())
        {
            return None;
        }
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
