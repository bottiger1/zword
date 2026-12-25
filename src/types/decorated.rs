//! The prototype a Microsoft-decorated name states.
//!
//! `?f@C@@QEAAXHPEAD@Z` says that `f` is a member of `C` that is not
//! static, takes an `int` and a `char *` and returns nothing. For a function
//! of which a PDB has its public symbol alone, that is all there is.
//!
//! What the name leaves open gives no prototype at all: a constructor (one
//! of a class with a virtual base takes a flag the name does not have), a
//! thunk, a structure by value as a parameter (whether the register has it or
//! its address depends on its size), a pointer to a member (its size depends
//! on the class), and any form the decoder does not know. A structure as the
//! result is stated: a member function returns it through a hidden pointer
//! whatever it is, and of another function the reader of the signature
//! decides by the size.
//!
//! A virtual member may override a function of a base that is not at the
//! start of its class. It is then called with the address of that base in
//! the object, and the name does not say so: its `this` has the class only
//! where the class has one table.

use super::model::{DefKind, Encoding, Signature, Ty};
use crate::demangle_display::{NAME_FLAGS, with_deep_stack};
use msvc_demangler::{
    FuncClass, Name, NameSequence, Operator, ParseResult, StorageClass, Symbol, Type,
};

/// Longest name read.
const MAX_NAME_BYTES: usize = 4096;
/// Longest type name kept.
const MAX_TYPE_NAME_BYTES: usize = 512;
const POINTER: u32 = 8;

/// The prototype each of `names` states, of an x64 image. `one_table` tells
/// whether a class is known to have no second base and no virtual one.
pub(super) fn prototypes(
    names: &[String],
    one_table: &(dyn Fn(&str) -> bool + Sync),
) -> Vec<Option<Signature>> {
    with_deep_stack(|| {
        (names.iter())
            .map(|name| prototype(name, one_table).filter(|_| !name.starts_with("??0")))
            .collect()
    })
    .unwrap_or_else(|| vec![None; names.len()])
}

/// The parameters the decorated name of a constructor lists. No prototype to
/// call it by: where the class has a virtual base it takes a flag as well,
/// which the name does not say.
pub(super) fn constructor(name: &str) -> Option<Signature> {
    if !name.starts_with("??0") {
        return None;
    }
    with_deep_stack(|| prototype(name, &|_| false)).flatten()
}

/// Whether the decorated `name` of an x64 function says that it returns a
/// vector of 16 bytes in XMM0.
pub(crate) fn returns_vector(name: &str) -> bool {
    if !name.starts_with('?') || name.len() > MAX_NAME_BYTES || !name.is_ascii() {
        return false;
    }
    with_deep_stack(|| {
        let spelled = of_vectorcall(name);
        let name = spelled.as_deref().unwrap_or(name);
        let parsed = msvc_demangler::parse(name).ok()?;
        let result = match &parsed.symbol_type {
            Type::NonMemberFunction(_, _, _, result) => result,
            Type::MemberFunction(class, _, _, _, result) if !class.contains(FuncClass::THUNK) => {
                result
            }
            _ => return None,
        };
        match &**result {
            Type::Union(symbol, _) | Type::Struct(symbol, _) => {
                match named(DefKind::Struct, symbol)? {
                    Ty::Named { name, .. } => {
                        matches!(&*name, "__m128" | "__m128d" | "__m128i").then_some(())
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    })
    .flatten()
    .is_some()
}

/// The name the `__vectorcall` function `name` would have as a `__cdecl` one,
/// `None` where it is none: the decoder does not know the letter `Q` for the
/// convention, which stands behind `Y` or a member's access and qualifiers.
fn of_vectorcall(name: &str) -> Option<String> {
    name.match_indices("@@").find_map(|(at, _)| {
        let from = at + 2;
        let kind = name[from..].bytes().next()?;
        let qualifiers = match kind {
            // Not a member, or a static one.
            b'Y' | b'C' | b'D' | b'K' | b'L' | b'S' | b'T' => 0,
            b'A' | b'B' | b'E' | b'F' | b'I' | b'J' | b'M' | b'N' | b'Q' | b'R' | b'U' | b'V' => {
                let rest = name[from + 1..].trim_start_matches(['E', 'F', 'G', 'H', 'I']);
                name.len() - (from + 1) - rest.len() + 1
            }
            _ => return None,
        };
        let convention = from + 1 + qualifiers;
        name.get(convention..)?.strip_prefix('Q')?;
        let mut spelled = name.to_owned();
        spelled.replace_range(convention..=convention, "A");
        msvc_demangler::parse(&spelled).is_ok().then_some(spelled)
    })
}

fn prototype(name: &str, one_table: &dyn Fn(&str) -> bool) -> Option<Signature> {
    // The decoder reads no further than it needs to: its last byte is the
    // name's where it cannot do without it.
    let short = name.strip_suffix('Z')?;
    if !name.starts_with('?')
        || name.len() > MAX_NAME_BYTES
        || !name.is_ascii()
        || msvc_demangler::parse(short).is_ok()
    {
        return None;
    }
    // `PEIAX`, a `__restrict` pointer, or `PEFAX`, an `__unaligned` one: the
    // decoder takes the letter after `E` for a parameter of its own.
    let misread =
        |at: &[u8]| at[0].is_ascii_uppercase() && at[1] == b'E' && matches!(at[2], b'F' | b'I');
    if name.as_bytes().windows(3).any(misread) {
        return None;
    }
    let parsed = msvc_demangler::parse(name).ok()?;
    // Neither has a result.
    let lifetime = matches!(
        parsed.symbol.name,
        Name::Operator(Operator::Ctor | Operator::Dtor)
    );
    let (member, parameters, result) = match &parsed.symbol_type {
        Type::NonMemberFunction(_, parameters, _, result) => (None, parameters, result),
        Type::MemberFunction(class, _, parameters, object, result) => {
            if class.contains(FuncClass::THUNK) {
                return None;
            }
            let object = (!class.contains(FuncClass::STATIC)).then_some(object);
            let object = object.map(|object| (object, class.contains(FuncClass::VIRTUAL)));
            (object, parameters, result)
        }
        _ => return None,
    };
    let mut signature = Signature::default();
    if let Some((object, is_virtual)) = member {
        // The innermost scope is the class.
        let (class, scope) = parsed.symbol.scope.names.split_first()?;
        let class = Symbol {
            name: class.clone(),
            scope: NameSequence {
                names: scope.to_vec(),
            },
        };
        let this = match named(DefKind::Struct, &class) {
            Some(Ty::Named { name, .. }) if is_virtual && !one_table(&name) => Ty::Void,
            class => qualified(class.unwrap_or(Ty::Void), *object),
        };
        let this = pointer(this, false);
        signature.params.push(("this".to_owned(), this));
    }
    let types = match parameters.types.as_slice() {
        [Type::Void(_)] => &[][..],
        [types @ .., Type::VarArgs] => {
            signature.variadic = true;
            types
        }
        [] => return None,
        types => types,
    };
    for ty in types {
        signature.params.push((String::new(), value(ty)?));
    }
    signature.ret = match &**result {
        Type::Void(_) => None,
        Type::None if lifetime => None,
        ty => Some(result_type(ty)?),
    };
    Some(signature)
}

/// The type of a result: one that takes a register, or a structure. The
/// vector types come back in XMM0.
fn result_type(ty: &Type<'_>) -> Option<Ty> {
    let record = match ty {
        Type::Struct(symbol, _) | Type::Class(symbol, _) => named(DefKind::Struct, symbol)?,
        Type::Union(symbol, _) => named(DefKind::Union, symbol)?,
        _ => return value(ty),
    };
    let vector = matches!(&record, Ty::Named { name, .. } if name.starts_with("__m"));
    (!vector).then_some(record)
}

fn pointer(to: Ty, reference: bool) -> Ty {
    Ty::Pointer {
        to: Box::new(to),
        size: POINTER,
        reference,
    }
}

/// The type of a parameter or result that takes one register for certain.
fn value(ty: &Type<'_>) -> Option<Ty> {
    match ty {
        Type::Ptr(to, _) => Some(pointer(pointee(to), false)),
        Type::Ref(to, _) | Type::RValueRef(to, _) => Some(pointer(pointee(to), true)),
        Type::Enum(symbol, _) => named(DefKind::Enum, symbol),
        _ => base(ty),
    }
}

/// What a pointer points to: nothing about it changes how it is passed, so
/// whatever is not said here is `void`.
fn pointee(ty: &Type<'_>) -> Ty {
    let (known, class) = match ty {
        Type::Ptr(to, class) => (Some(pointer(pointee(to), false)), class),
        Type::Struct(symbol, class) | Type::Class(symbol, class) => {
            (named(DefKind::Struct, symbol), class)
        }
        Type::Union(symbol, class) => (named(DefKind::Union, symbol), class),
        Type::Enum(symbol, class) => (named(DefKind::Enum, symbol), class),
        Type::Void(class)
        | Type::Bool(class)
        | Type::Char(class)
        | Type::Schar(class)
        | Type::Uchar(class)
        | Type::Short(class)
        | Type::Ushort(class)
        | Type::Int(class)
        | Type::Uint(class)
        | Type::Long(class)
        | Type::Ulong(class)
        | Type::Int64(class)
        | Type::Uint64(class)
        | Type::Wchar(class)
        | Type::Char16(class)
        | Type::Char32(class)
        | Type::Float(class)
        | Type::Double(class) => (base(ty), class),
        _ => return Ty::Void,
    };
    qualified(known.unwrap_or(Ty::Void), *class)
}

fn qualified(ty: Ty, class: StorageClass) -> Ty {
    let is_const = class.contains(StorageClass::CONST);
    let is_volatile = class.contains(StorageClass::VOLATILE);
    if is_const || is_volatile {
        Ty::Qualified {
            ty: Box::new(ty),
            is_const,
            is_volatile,
        }
    } else {
        ty
    }
}

/// A base type, named as a PDB's types are.
fn base(ty: &Type<'_>) -> Option<Ty> {
    let (name, encoding, size) = match ty {
        Type::Bool(_) => ("bool", Encoding::Bool, 1),
        Type::Char(_) => ("char", Encoding::SignedChar, 1),
        Type::Schar(_) => ("signed char", Encoding::SignedChar, 1),
        Type::Uchar(_) => ("unsigned char", Encoding::UnsignedChar, 1),
        Type::Short(_) => ("short", Encoding::Signed, 2),
        Type::Ushort(_) => ("unsigned short", Encoding::Unsigned, 2),
        Type::Int(_) => ("int", Encoding::Signed, 4),
        Type::Uint(_) => ("unsigned int", Encoding::Unsigned, 4),
        Type::Long(_) => ("long", Encoding::Signed, 4),
        Type::Ulong(_) => ("unsigned long", Encoding::Unsigned, 4),
        Type::Int64(_) => ("long long", Encoding::Signed, 8),
        Type::Uint64(_) => ("unsigned long long", Encoding::Unsigned, 8),
        Type::Wchar(_) => ("wchar_t", Encoding::Unsigned, 2),
        Type::Char16(_) => ("char16_t", Encoding::Unsigned, 2),
        Type::Char32(_) => ("char32_t", Encoding::Unsigned, 4),
        Type::Float(_) => ("float", Encoding::Float, 4),
        Type::Double(_) => ("double", Encoding::Float, 8),
        Type::Ldouble(_) => ("long double", Encoding::Float, 8),
        Type::Void(_) => return Some(Ty::Void),
        _ => return None,
    };
    Some(Ty::Base {
        name: name.to_owned(),
        encoding,
        size,
    })
}

/// The type `symbol` names, spelled as a PDB spells it.
fn named(kind: DefKind, symbol: &Symbol<'_>) -> Option<Ty> {
    let whole = ParseResult {
        symbol: symbol.clone(),
        symbol_type: Type::None,
    };
    let name = msvc_demangler::serialize(&whole, NAME_FLAGS);
    (!name.is_empty() && !name.contains('?') && name.len() <= MAX_TYPE_NAME_BYTES)
        .then_some(Ty::Named { kind, name })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names cl gives `float`, `double`, `__m128`, `__m128d` and
    /// `__m128i` functions and members, and results that are no such value.
    #[test]
    fn a_decorated_name_says_whether_its_result_is_a_vector() {
        for (name, vector) in [
            ("?a@@YAMPEBM@Z", false),
            ("?b@@YANPEBN@Z", false),
            ("?c@C@@QEBAMXZ", false),
            ("?d@@YA?AT__m128@@PEBM@Z", true),
            ("?e@@YA?AU__m128d@@PEBN@Z", true),
            ("?f@@YA?AT__m128i@@PEBH@Z", true),
            ("?g@C@@QEBA?AT__m128@@XZ", true),
            // `__vectorcall`, of a member, a static one and a template too.
            ("?m@@YQ?AT__m128@@PEBM@Z", true),
            ("?n@C@@QEBQ?AT__m128@@XZ", true),
            ("?o@C@@SQ?AU__m128d@@PEBN@Z", true),
            ("??$p@M@@YQMPEBM@Z", false),
            ("?q@@YQ?AUPair@@XZ", false),
            // `__m128` of a namespace, a structure, a pointer, an integer.
            ("?h@@YA?AT__m128@n@@PEBM@Z", false),
            ("?i@@YA?AUPair@@XZ", false),
            ("?j@@YAPEAMPEBM@Z", false),
            ("?k@@YAHM@Z", false),
            // Data, and names that are no decorated ones.
            ("?l@@3MA", false),
            ("l", false),
            ("?", false),
        ] {
            assert_eq!(returns_vector(name), vector, "{name}");
        }
    }

    /// The names cl gives the functions of `tests/fixtures/typed_public`
    /// (`lib.h`) and a few more, against their declarations.
    #[test]
    fn a_decorated_name_states_what_was_declared() {
        let text = |name: &str| {
            let one_table = |class: &str| class == "Pool::Node";
            let signature = prototypes(&[name.to_owned()], &one_table).remove(0)?;
            let of = |ty: &Ty| crate::types::c::render(ty, "");
            let mut params: Vec<String> = signature.params.iter().map(|(_, ty)| of(ty)).collect();
            if signature.variadic {
                params.push("...".to_owned());
            }
            Some(format!("{} ({})", of(&signature.ret()), params.join(", ")))
        };
        for (name, declared) in [
            ("?one@@YAXH@Z", "void (int)"),
            (
                "?add@Pool@@QEAAXPEAUItem@@@Z",
                "void (struct Pool *, struct Item *)",
            ),
            ("?count@Pool@@QEBAHXZ", "int (const struct Pool *)"),
            // static
            ("?trim@Pool@@SAXH@Z", "void (int)"),
            // A type named before is a digit.
            (
                "?link@@YAHPEAUItem@@0PEBD0@Z",
                "int (struct Item *, struct Item *, const char *, struct Item *)",
            ),
            ("?scale@@YAXMH@Z", "void (float, int)"),
            ("?mode@@YAXW4Mode@@P6AXH@Z@Z", "void (enum Mode, void *)"),
            ("?logged@@YAXPEBDZZ", "void (const char *, ...)"),
            // int *Pool::Node::next(const Pool &, unsigned __int64), virtual
            (
                "?next@Node@Pool@@UEAAPEAHAEBV2@_K@Z",
                "int * (struct Pool::Node *, const struct Pool &, unsigned long long)",
            ),
            ("??1Pool@@QEAA@XZ", "void (struct Pool *)"),
            // Structures returned.
            (
                "?sizes@Pool@@QEAA?AULarge@@H@Z",
                "struct Large (struct Pool *, int)",
            ),
            ("?large@@YA?AULarge@@H@Z", "struct Large (int)"),
            ("?small@@YA?AVSmall@@H@Z", "struct Small (int)"),
            ("?either@@YA?ATEither@@H@Z", "union Either (int)"),
            // virtual: private, protected and public, of a class that may
            // have a second base.
            ("?f@Pool@@EEAAHH@Z", "int (void *, int)"),
            ("?f@Pool@@MEBAHH@Z", "int (void *, int)"),
            ("?f@Pool@@UEAAHH@Z", "int (void *, int)"),
            ("??1Pool@@UEAA@XZ", "void (void *)"),
        ] {
            assert_eq!(text(name).as_deref(), Some(declared), "{name}");
        }
        for name in [
            // A constructor may take a flag for its virtual bases.
            "??0Joined@@QEAA@H@Z",
            // A structure as a parameter, a vector returned.
            "?whole@@YAXUSmall@@@Z",
            "?vector@@YA?AU__m128@@H@Z",
            // __restrict, which the decoder takes for an `unsigned int`.
            "?copy@@YAXPEIADH@Z",
            // A pointer to a member, __vectorcall.
            "?through@@YAXP8Pool@@EBAHXZ@Z",
            "?fast@@YQXH@Z",
            // No function, no C++ name, one with more behind it, one cut off.
            "?calls@@3HA",
            "one",
            "?one@@YAXH@ZH@Z",
            "?one@@YAXH@",
            "?",
            "",
        ] {
            assert_eq!(text(name), None, "{name}");
        }
    }

    /// A constructor's name lists what the source declares, and no more.
    #[test]
    fn the_name_of_a_constructor_lists_its_parameters() {
        let listed = |name: &str| {
            let signature = constructor(name)?;
            let of = |ty: &Ty| crate::types::c::render(ty, "");
            let params: Vec<String> = signature.params.iter().map(|(_, ty)| of(ty)).collect();
            Some(params.join(", "))
        };
        // shop::Note(shop::Level, const char *, int)
        assert_eq!(
            listed("??0Note@shop@@QEAA@W4Level@1@PEBDH@Z").as_deref(),
            Some("struct shop::Note *, enum shop::Level, const char *, int")
        );
        // No constructor, and one that takes a structure by value.
        for name in [
            "??1Note@shop@@QEAA@XZ",
            "?one@@YAXH@Z",
            "??0Note@@QEAA@USmall@@@Z",
        ] {
            assert_eq!(listed(name), None, "{name}");
        }
    }
}
