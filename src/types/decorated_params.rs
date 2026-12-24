//! The prototype a Microsoft decorated function name spells
//! (`?set@Door@@QEAAXW4State@1@H@Z`): what a PDB's public symbol still says
//! of a function that has no type record of its own.
//!
//! Read are x64 functions of the default calling convention whose return
//! type and parameters are fundamental types, enumerations, classes named
//! without templates, and pointers and references to those. Anything else
//! ends the list: the parameters before it stand. `decorated` gives the
//! prototype a call can be shown by, and none where a name leaves something
//! open; here constructors and the start of a list say what is passed.

use super::model::{DefKind, Encoding, Signature, Ty};
use crate::demangle_msvc::{MAX_INPUT_BYTES, name_parts, special_length};

/// The most parameters read.
const MAX_PARAMS: usize = 64;
/// The most pointers to pointers.
const MAX_DEPTH: usize = 8;

/// What a decorated name says of a function.
#[derive(Debug, Clone, PartialEq)]
pub struct Decorated {
    /// The parameters read, `this` first. An unknown one (`this` of a
    /// virtual function, which may point into the object) is `void *`.
    pub signature: Signature,
    /// The list has every parameter.
    pub whole: bool,
}

/// The prototype the decorated name `name` of an x64 function spells. `None`
/// for any other name, and where the function returns a class by value: the
/// caller passes the place of the result then, which moves the parameters.
pub fn prototype(name: &str) -> Option<Decorated> {
    let bytes = name.as_bytes();
    if bytes.len() > MAX_INPUT_BYTES || bytes.first() != Some(&b'?') {
        return None;
    }
    let mut reader = Reader {
        bytes,
        at: 1,
        names: Vec::new(),
        types: Vec::new(),
    };
    let special = reader.peek() == Some(b'?');
    if special {
        reader.at += 1 + special_length(bytes.get(2..)?)?;
    }
    let mut parts = reader.parts()?;
    if !special {
        parts.remove(0);
    }
    let (member, moved) = match reader.next()? {
        b'A' | b'B' | b'I' | b'J' | b'Q' | b'R' => (true, false),
        b'E' | b'F' | b'M' | b'N' | b'U' | b'V' => (true, true),
        b'C' | b'D' | b'K' | b'L' | b'S' | b'T' | b'Y' | b'Z' => (false, false),
        _ => return None,
    };
    let mut params = Vec::new();
    if member {
        // `E`: a 64-bit `this`; then its const and volatile.
        if reader.next()? != b'E' {
            return None;
        }
        let qualified = reader.qualifiers()?;
        let class = Ty::Named {
            kind: DefKind::Struct,
            name: scoped(&parts)?,
        };
        let to = if moved { Ty::Void } else { qualified(class) };
        params.push(("this".to_owned(), pointer(to, false)));
    }
    if reader.next()? != b'A' {
        return None;
    }
    let ret = if reader.peek()? == b'@' {
        reader.at += 1;
        None
    } else {
        let ret = reader.ty(0)?;
        if matches!(ret, Ty::Named { kind, .. } if kind != DefKind::Enum) {
            return None;
        }
        Some(ret)
    };
    let mut whole = false;
    let mut variadic = false;
    if reader.peek() == Some(b'X') {
        whole = reader.bytes.get(reader.at + 1) == Some(&b'Z');
    } else {
        while params.len() < MAX_PARAMS {
            match reader.peek() {
                Some(b'@') => {
                    whole = true;
                    break;
                }
                Some(b'Z') => {
                    whole = true;
                    variadic = true;
                    break;
                }
                _ => {}
            }
            let Some(ty) = reader.parameter() else {
                break;
            };
            params.push((String::new(), ty));
        }
    }
    Some(Decorated {
        signature: Signature {
            ret,
            params,
            variadic,
            calling_convention: None,
        },
        whole,
    })
}

/// `parts`, innermost first, as a C++ name. `None` for a namespace without a
/// name: the types of two files may differ.
fn scoped(parts: &[&str]) -> Option<String> {
    if parts.is_empty() || parts.contains(&"anonymous_namespace") {
        return None;
    }
    Some(parts.iter().rev().copied().collect::<Vec<_>>().join("::"))
}

fn pointer(to: Ty, reference: bool) -> Ty {
    Ty::Pointer {
        to: Box::new(to),
        size: 8,
        reference,
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    names: Vec<&'a str>,
    /// The parameters of more than one character, which a digit repeats.
    types: Vec<Ty>,
}

impl<'a> Reader<'a> {
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.at).copied()
    }

    fn next(&mut self) -> Option<u8> {
        let byte = self.peek()?;
        self.at += 1;
        Some(byte)
    }

    fn parts(&mut self) -> Option<Vec<&'a str>> {
        let (parts, end) = name_parts(self.bytes, self.at, &mut self.names)?;
        self.at = end;
        (!parts.is_empty()).then_some(parts)
    }

    fn qualifiers(&mut self) -> Option<impl Fn(Ty) -> Ty + use<>> {
        let (is_const, is_volatile) = match self.next()? {
            b'A' => (false, false),
            b'B' => (true, false),
            b'C' => (false, true),
            b'D' => (true, true),
            _ => return None,
        };
        Some(move |ty: Ty| {
            if is_const || is_volatile {
                Ty::Qualified {
                    ty: Box::new(ty),
                    is_const,
                    is_volatile,
                }
            } else {
                ty
            }
        })
    }

    fn parameter(&mut self) -> Option<Ty> {
        if let Some(digit @ b'0'..=b'9') = self.peek() {
            self.at += 1;
            return self.types.get(usize::from(digit - b'0')).cloned();
        }
        let start = self.at;
        let ty = self.ty(0)?;
        if self.at - start > 1 && self.types.len() < 10 {
            self.types.push(ty.clone());
        }
        Some(ty)
    }

    fn ty(&mut self, depth: usize) -> Option<Ty> {
        if depth > MAX_DEPTH {
            return None;
        }
        let base = |name: &str, size, encoding| {
            Some(Ty::Base {
                name: name.to_owned(),
                size,
                encoding,
            })
        };
        let named = |kind, parts: Vec<&str>| {
            Some(Ty::Named {
                kind,
                name: scoped(&parts)?,
            })
        };
        match self.next()? {
            b'X' => Some(Ty::Void),
            b'C' => base("signed char", 1, Encoding::SignedChar),
            b'D' => base("char", 1, Encoding::SignedChar),
            b'E' => base("unsigned char", 1, Encoding::UnsignedChar),
            b'F' => base("short", 2, Encoding::Signed),
            b'G' => base("unsigned short", 2, Encoding::Unsigned),
            b'H' => base("int", 4, Encoding::Signed),
            b'I' => base("unsigned int", 4, Encoding::Unsigned),
            b'J' => base("long", 4, Encoding::Signed),
            b'K' => base("unsigned long", 4, Encoding::Unsigned),
            b'M' => base("float", 4, Encoding::Float),
            b'N' => base("double", 8, Encoding::Float),
            b'_' => match self.next()? {
                b'J' => base("long long", 8, Encoding::Signed),
                b'K' => base("unsigned long long", 8, Encoding::Unsigned),
                b'N' => base("bool", 1, Encoding::Bool),
                b'W' => base("wchar_t", 2, Encoding::Unsigned),
                _ => None,
            },
            b'W' => {
                // `4`: the enumeration is an `int`, as every one is spelled.
                if self.next()? != b'4' {
                    return None;
                }
                let parts = self.parts()?;
                named(DefKind::Enum, parts)
            }
            b'U' | b'V' => {
                let parts = self.parts()?;
                named(DefKind::Struct, parts)
            }
            b'T' => {
                let parts = self.parts()?;
                named(DefKind::Union, parts)
            }
            // A class returned by value: `?A` and its qualifiers.
            b'?' if depth == 0 => {
                let qualified = self.qualifiers()?;
                Some(qualified(self.ty(1)?)).filter(|ty| matches!(ty, Ty::Named { .. }))
            }
            // A pointer, a `const` one, and a reference: 64 bits (`E`), not
            // to a function or a member.
            code @ (b'P' | b'Q' | b'A') => {
                if self.next()? != b'E' {
                    return None;
                }
                let qualified = self.qualifiers()?;
                let to = self.ty(depth + 1)?;
                Some(pointer(qualified(to), code == b'A'))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::c;

    /// `return (parameters)`, `...` where the list goes on unread. The
    /// expected text is the declaration the compiler decorated so.
    fn read(name: &str) -> Option<String> {
        let read = prototype(name)?;
        let mut params: Vec<String> = read
            .signature
            .params
            .iter()
            .map(|(_, ty)| c::render(ty, ""))
            .collect();
        if read.signature.variadic {
            params.push("varargs".to_owned());
        }
        if !read.whole {
            params.push("...".to_owned());
        }
        let ret = read
            .signature
            .ret
            .map_or("-".to_owned(), |ty| c::render(&ty, ""));
        Some(format!("{ret} ({})", params.join(", ")))
    }

    #[test]
    fn reads_members_and_free_functions() {
        for (name, declared) in [
            // struct shop::Note { Note(Level, const char *, int); };
            (
                "??0Note@shop@@QEAA@W4Level@1@PEBDH@Z",
                "- (struct shop::Note *, enum shop::Level, const char *, int)",
            ),
            // ~Note()
            ("??1Note@shop@@QEAA@XZ", "- (struct shop::Note *)"),
            // Note &operator<<(const char *)
            (
                "??6Note@shop@@QEAAAEAV01@PEBD@Z",
                "struct shop::Note & (struct shop::Note *, const char *)",
            ),
            // void f(int, bool, float, double, unsigned __int64)
            (
                "?f@@YAXH_NMN_K@Z",
                "void (int, bool, float, double, unsigned long long)",
            ),
            // int f(Note *, Note *): the second repeats the first
            ("?f@@YAHPEAUNote@@0@Z", "int (struct Note *, struct Note *)"),
            // int f(int, Note *, int, Note *): `int` takes no number
            (
                "?f@@YAHHPEAUNote@@H0@Z",
                "int (int, struct Note *, int, struct Note *)",
            ),
            // static void shop::Note::g(void)
            ("?g@Note@shop@@SAXXZ", "void ()"),
            // int print(const char *, ...)
            ("?print@@YAHPEBDZZ", "int (const char *, varargs)"),
            // int Note::count() const
            ("?count@Note@@QEBAHXZ", "int (const struct Note *)"),
        ] {
            assert_eq!(read(name).as_deref(), Some(declared), "{name}");
        }
    }

    #[test]
    fn stops_where_it_does_not_read_on() {
        for (name, declared) in [
            // A virtual function's `this` may point to a base in the object.
            ("?run@Job@@UEAAXH@Z", Some("void (void *, int)")),
            // A template, a function pointer and an unnamed namespace.
            ("?f@@YAXHAEBV?$vec@H@@H@Z", Some("void (int, ...)")),
            ("?f@@YAXHP6AXXZ@Z", Some("void (int, ...)")),
            ("?f@@YAXPEAUNote@?A0x1234abcd@@H@Z", Some("void (...)")),
            // A class returned by value moves the parameters.
            ("?get@Note@@QEAA?AUPair@@H@Z", None),
            // 32-bit, vectorcall, data, no function.
            ("?set@Note@@QAEXH@Z", None),
            ("?f@@YQXM@Z", None),
            ("?gCount@@3HA", None),
            ("printf", None),
            ("?f@@YA", None),
        ] {
            assert_eq!(read(name).as_deref(), declared, "{name}");
        }
    }
}
