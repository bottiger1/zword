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
use crate::types::signs::{Conversion, Type};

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
    Pointer,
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

/// How far a conversion goes: none, a promotion, another of numbers, one a
/// class has.
const PROMOTED: u8 = 1;
const CONVERTED: u8 = 2;
const BY_CLASS: u8 = 3;

/// The rank of the conversion from `own` to `to`; None where C++ has none.
fn rank(own: &Number, to: &Number) -> Option<u8> {
    if own == to {
        return Some(0);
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
            Type::Pointer(_) => Own::Pointer,
            Type::Float | Type::Other => match typed.map(|ty| (self.takes(ty), ty)) {
                Some((Takes::Number(number), _)) => Own::Number(number),
                Some((Takes::Pointer, _)) => Own::Pointer,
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

    /// The conversion the argument `own` for the parameter `index` of
    /// `callee` needs, or C++ need not take `callee` but may take one of
    /// `others`, which take as many arguments. `given` says what each of the
    /// arguments is.
    pub(super) fn conversion_to_choose(
        &self,
        callee: &Signature,
        others: &[Signature],
        index: usize,
        (text, own): (&str, &Own),
        given: impl Fn(usize) -> Option<Own>,
    ) -> Option<Conversion> {
        let ty = &callee.params.get(index)?.1;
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
        let to = self.takes(ty);
        let how = |takes: &Takes| match (own, takes) {
            (Own::Pointer, Takes::Number(Number::Bool)) => Some(CONVERTED),
            (Own::Pointer, _) => None,
            (Own::Zero(_), Takes::Pointer) => Some(CONVERTED),
            (Own::Number(own) | Own::Zero(own), Takes::Number(to)) => rank(own, to),
            (Own::Unknown, Takes::Number(_)) => Some(0),
            (_, Takes::Class) => Some(BY_CLASS),
            _ => None,
        };
        let far = match (&to, own) {
            (Takes::Pointer, Own::Zero(_)) => Some(CONVERTED),
            (Takes::Number(Number::Float | Number::Double), Own::Unknown) => return None,
            (Takes::Number(_), Own::Unknown) => Some(CONVERTED),
            (Takes::Number(_), Own::Number(_) | Own::Zero(_)) => how(&to),
            _ => return None,
        };
        if far == Some(0) {
            return None;
        }
        let nearer = others.iter().any(|other| {
            let Some((_, there)) = other.params.get(index) else {
                return false;
            };
            if self.canonical(there, 0) == self.canonical(ty, 0) {
                return false;
            }
            // Another argument the other function cannot take, or one it is
            // further from: as near as each other here, C++ takes `callee`.
            // An argument it is nearer to has its own conversion.
            let mut surer = false;
            for (at, ((_, one), (_, other))) in callee.params.iter().zip(&other.params).enumerate()
            {
                if at == index || self.canonical(one, 0) == self.canonical(other, 0) {
                    continue;
                }
                let own = given(at);
                let null = matches!(own, Some(Own::Zero(_)));
                match (self.takes(one), self.takes(other)) {
                    (Takes::Number(_), Takes::Pointer) | (Takes::Pointer, Takes::Number(_))
                        if !null =>
                    {
                        return false;
                    }
                    // No pointer to a function converts to another pointer.
                    (Takes::Pointer, Takes::Pointer)
                        if own.is_some()
                            && !null
                            && (self.to_function(one) || self.to_function(other)) =>
                    {
                        return false;
                    }
                    (Takes::Number(one), Takes::Number(other)) => {
                        if let Some(Own::Number(own) | Own::Zero(own)) = own {
                            match (rank(&own, &one), rank(&own, &other)) {
                                (Some(_), None) => return false,
                                (Some(one), Some(other)) => surer |= one < other,
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            how(&self.takes(there))
                .is_some_and(|there| far.is_none_or(|far| there < far || there == far && !surer))
        });
        // The callee reads the low byte of what it is given, and a
        // conversion to `bool` asks whether any bit is set.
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
        // `v1` whose upper bytes are another's is true whatever the low is.
        if !nearer && !(byte && matches!(own, Own::Number(_))) {
            return None;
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
        Some(Conversion {
            to,
            byte,
            low: low.map(|(_, low)| low.to_owned()),
        })
    }
}
