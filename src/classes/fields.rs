//! One structure per class, from the fields every method of the class
//! reads and writes through `this` (read time; stored text is unchanged).
//!
//! A method is a function the class model places in a class at offset 0
//! (`virtual_calls::method_class`: the class whose vtables hold it, the
//! shared base of folded bodies, or the class its symbol names). Each
//! method's stored text is scanned for the accesses made through its first
//! parameter, in the forms the printer writes them:
//!
//! - `*(T*)(p + k /* N bytes */)`, `*(T*)((uint64_t)p + N)`, `*(T*)p`,
//!   `*p`, `p[k]`, `p->field_N` (a structure of the struct-types layer,
//!   with the width its definition gives), and `*(T*)&p[k]`;
//!
//! each an access of `sizeof(T)` bytes at byte offset `N`. A method that
//! the tables place at a non-zero offset (a base subobject) adds its
//! accesses at that offset. The accesses of a class are its methods' and
//! those its bases' methods make (at each non-virtual base's offset); a
//! derived class's or a sibling's methods add none, since they run on
//! objects of other classes. A body placed in the class only as the shared
//! base of the classes whose tables hold it (none of the class's own tables
//! does, as with folded bodies) is a method of each class whose own table
//! holds it, at that table's offset, and not of the shared base. Code a
//! compiler inlined from one function behind a test of a vtable slot of
//! `this` (speculative devirtualization) runs only on objects whose table
//! holds that function: its accesses count only where the function is the
//! class's or a base's.
//!
//! The layout: at each offset the narrowest access width, naturally
//! aligned, not overlapping a field already placed; the class's vtable
//! pointers first (`vftable`, `vftable_<offset>`). Where an access starts
//! inside the bytes of a field placed before it (8 bytes at 0x10 and 4 at
//! 0x14), the accesses do not agree on one field there: those bytes are
//! `uint8_t bytes_<offset>[n]`, the accesses' range, and no field of a
//! type. A field's type is the
//! one type every access there spells, `void *` when they are all
//! different pointers, otherwise the unsigned integer of the width, with
//! the other spellings in a comment. Bytes no access reads are padding.
//! The layout says nothing about bytes no method touches.
//!
//! The text of a method then names its fields: `this->field_10` where the
//! access spells the field's type, `*(float *)&this->field_10` where it
//! spells another, `*(T *)((uint8_t *)this + 0xN)` where no field starts
//! at the offset, and the parameter itself `this` (in a call or a
//! comparison with 0) or `(T)this` with its declared type elsewhere, so
//! each expression keeps its value and type. The declaration becomes
//! `struct Class_<name> *this`.
//!
//! The methods' texts are those of a finished sweep ([`sweep_texts`]).
//! Without one the structure holds what the function shown accesses alone
//! ([`Texts::Shown`]): which methods the store happens to hold never
//! changes a text.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};

use super::{ClassModel, Source, virtual_calls};
use crate::{
    decompile::{
        SourceLine,
        guesses::{Candidate, Guesses, MARKER},
        tokens::TokenKind,
    },
    function_index::FunctionIndex,
    onecall::Session,
};

/// Text of a stored line the layer leaves out (a per-function structure
/// no expression uses any more). The views that print the text drop it.
pub const HIDDEN_LINE: &str = "\u{0}";
/// The end of the highest field (exclusive).
const MAX_OFFSET: i64 = 0x10000;
/// Fields of one class.
const MAX_FIELDS: usize = 1024;
/// Methods of one class whose text is read; a class with more gets no
/// structure.
const MAX_CLASS_FUNCTIONS: usize = 4096;
/// Bases of one class followed (all levels).
const MAX_BASES: usize = 64;
/// Inheritance depth followed.
const MAX_DEPTH: usize = 32;
/// Lines of a function searched for its declaration.
const MAX_HEADER_LINE: usize = 4096;
/// Models whose structures one process keeps.
const MAX_FAMILIES: usize = 4;
/// Classes below one looked through to tell whether a body serves one
/// class and those derived from it ([`Family::folded`]); past it the body
/// counts as folded.
const MAX_FOLD_DESCENDANTS: usize = 4096;
/// GOT slots read for the functions slot tests name ([`Family::got_function`]).
const MAX_GOT_SLOTS: usize = 1 << 22;

const NOTE: &str = "The structure of the class of `this` is inferred: each field is a load or \
    store the methods of the class (and of its bases) make at that offset through `this`, with the narrowest width seen \
    there; bytes no method reads are padding, and a field's type is the one type its accesses \
    spell (other spellings are in a comment). Every expression keeps its offset, width and \
    type. Pass classes false for the text without it.";

/// One load or store through `this`: `bytes` from [`spelling_bytes`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Access {
    pub offset: i64,
    pub spelling: String,
}

/// A field of a class structure: one member, or a union of the views of
/// the same bytes the accesses there take (widths, or a float and an
/// integer of one width), each in its own member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Field {
    pub offset: i64,
    /// The bytes of the widest member.
    pub bytes: u64,
    /// Widest first; the first has the field's plain name.
    pub members: Vec<Member>,
    pub note: Option<String>,
    /// Bytes accesses at different offsets overlap in: `uint8_t
    /// bytes_<offset>[n]`, no field of a type (its one member is that
    /// array).
    pub touched: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Member {
    pub bytes: u64,
    pub ty: String,
    pub name: String,
}

impl Field {
    fn name(&self) -> &str {
        &self.members[0].name
    }
}

/// The structure of one class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Layout {
    pub struct_name: String,
    pub class_name: String,
    /// In offset order; none overlap.
    pub fields: Vec<Field>,
    /// Functions whose accesses the fields come from.
    pub functions: usize,
    /// Non-virtual bases at their offsets.
    pub bases: Vec<(String, i64)>,
    /// Virtual bases (their offset is not fixed; their fields are not
    /// laid out).
    pub virtual_bases: Vec<String>,
    /// The vtable pointers the class's tables may prove, by offset (see
    /// [`vtable_proofs`]).
    pub vtable_proofs: BTreeMap<i64, VtableProof>,
    /// Bases whose layout the loaded types give: no field is laid out in
    /// their bytes ([`without_known_bases`]).
    pub loaded_bases: Vec<String>,
    /// Bases a loaded type of their name does not fit, with what the text
    /// says of it ([`Loaded::line`]).
    pub unloaded_bases: Vec<(String, String)>,
    /// The classes of `bases`, in its order.
    pub base_ids: Vec<usize>,
    /// The accesses (offset, bytes, a float accessed) the fields come
    /// from.
    pub accesses: Vec<(i64, u64, bool)>,
}

/// What shows that a class's objects hold a vtable pointer at an offset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VtableProof {
    /// A table the image proves is the class's places one there.
    Proven,
    /// Only Itanium tables whose extent the image does not show do, at
    /// these address points: an annotated `_ZTV` size covering one proves
    /// it given the annotation ([`annotated_vtables`]).
    Tables(Vec<u64>),
}

/// The offsets at which every object of `class` (and of each class derived
/// from it, whose `class` subobject is at its start) holds a vtable
/// pointer, among the offsets of its vtables at the start or at a
/// non-virtual base (`fixed`; a virtual base's offset differs in derived
/// classes). Proven by an MSVC table read from a complete object locator
/// (whose self RVA no other data holds) or an Itanium table inside the
/// class's `_ZTV` symbol ([`ClassModel::symbol_vtables`]). An Itanium
/// header found elsewhere may be other data shaped like one (an offset
/// word and a `type_info` pointer), and a table found only from code or a
/// symbol proves nothing.
pub(crate) fn vtable_proofs(
    model: &ClassModel,
    class: usize,
    fixed: &BTreeSet<i64>,
) -> BTreeMap<i64, VtableProof> {
    let mut proofs: BTreeMap<i64, VtableProof> = BTreeMap::new();
    for &table in &model.classes[class].vtables {
        let table = &model.vtables[table];
        if table.class != Some(class) || !fixed.contains(&table.offset) {
            continue;
        }
        let proven = match table.source {
            Source::MsvcRtti => true,
            Source::ItaniumRtti => model.symbol_vtables.contains(&table.address),
            _ => continue,
        };
        let proof = proofs
            .entry(table.offset)
            .or_insert(VtableProof::Tables(Vec::new()));
        match proof {
            _ if proven => *proof = VtableProof::Proven,
            VtableProof::Tables(tables) if tables.len() < MAX_VTABLE_PROOF_TABLES => {
                tables.push(table.address)
            }
            _ => {}
        }
    }
    proofs
}

/// Itanium tables at one offset checked against annotated sizes.
const MAX_VTABLE_PROOF_TABLES: usize = 16;

/// The offsets of `layout`'s vtable pointers that only an annotation
/// proves: an annotated `_ZTV` group size (`vtable_size`) covering the
/// header and address point of one of the tables there, when the answer
/// shows annotations; with who stated it.
pub(crate) fn annotated_vtables(session: &Session<'_>, layout: &Layout) -> BTreeMap<i64, String> {
    let mut found = BTreeMap::new();
    if !session.annotations_shown.get()
        || !layout
            .vtable_proofs
            .values()
            .any(|proof| matches!(proof, VtableProof::Tables(tables) if !tables.is_empty()))
    {
        return found;
    }
    let Ok(set) = crate::annotations::load(session.root, session.binary_id) else {
        return found;
    };
    for (&offset, proof) in &layout.vtable_proofs {
        let VtableProof::Tables(tables) = proof else {
            continue;
        };
        if let Some(who) = tables
            .iter()
            .find_map(|&table| virtual_calls::annotated_group(&set, table))
        {
            found.insert(offset, who);
        }
    }
    found
}

/// The size in bytes of an access spelled `spelling`.
pub(crate) fn spelling_bytes(spelling: &str) -> Option<u64> {
    if spelling.ends_with('*') {
        return pointer_spelling(spelling).then_some(8);
    }
    Some(match spelling {
        "uint8_t" | "int8_t" | "char" | "bool" => 1,
        "uint16_t" | "int16_t" => 2,
        "uint32_t" | "int32_t" | "float" => 4,
        "uint64_t" | "int64_t" | "double" => 8,
        "uint128_t" | "__m128" | "__m128d" | "__m128i" | "__m128_u" | "__m128d_u" | "__m128i_u" => {
            16
        }
        _ => return None,
    })
}

/// `T *`, `T **`, ... of a scalar, `void` or a struct-types structure.
fn pointer_spelling(spelling: &str) -> bool {
    let base = spelling.trim_end_matches(['*', ' ']);
    base != spelling
        && (base == "void"
            || spelling_bytes(base).is_some()
            || base
                .strip_prefix("struct s_")
                .is_some_and(|name| !name.is_empty() && name.bytes().all(ident_byte)))
}

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The canonical spelling of a cast's type (`uint64_t*` and `uint64_t *`
/// both read `uint64_t *`).
pub(crate) fn canonical(spelling: &str) -> Option<String> {
    let spelling = spelling.trim();
    let base = spelling.trim_end_matches(['*', ' ']);
    let stars = spelling[base.len()..]
        .bytes()
        .filter(|&b| b == b'*')
        .count();
    if spelling[base.len()..]
        .bytes()
        .any(|b| b != b'*' && b != b' ')
    {
        return None;
    }
    let text = if stars == 0 {
        base.to_owned()
    } else {
        format!("{base} {}", "*".repeat(stars))
    };
    spelling_bytes(&text).map(|_| text)
}

/// A pointer to a struct-types structure of one function.
fn local_struct_pointer(spelling: &str) -> bool {
    spelling.starts_with("struct s_") && spelling.ends_with('*')
}

/// The declared type of the parameter `this` is printed with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Declared {
    /// `uint64_t p`: `p + N` is byte arithmetic.
    Integer(String),
    /// `uintN_t *p`, `float *p`: `p + k` and `p[k]` step by the element.
    Pointer { element: String, bytes: u64 },
    /// `struct s_<entry>_<n> *p`.
    Struct(String),
}

impl Declared {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        if matches!(text, "uint64_t" | "int64_t") {
            return Some(Declared::Integer(text.to_owned()));
        }
        let element = text.strip_suffix('*')?.trim_end();
        if let Some(name) = element.strip_prefix("struct ") {
            return (name.starts_with("s_") && name.bytes().all(ident_byte))
                .then(|| Declared::Struct(name.to_owned()));
        }
        let bytes = match element {
            "uint8_t" | "int8_t" => 1,
            "uint16_t" | "int16_t" => 2,
            "uint32_t" | "int32_t" | "float" => 4,
            "uint64_t" | "int64_t" | "double" => 8,
            _ => return None,
        };
        Some(Declared::Pointer {
            element: element.to_owned(),
            bytes,
        })
    }

    pub(crate) fn spelled(&self) -> String {
        match self {
            Declared::Integer(name) => name.clone(),
            Declared::Pointer { element, .. } => format!("{element} *"),
            Declared::Struct(name) => format!("struct {name} *"),
        }
    }

    /// Bytes `p + 1` steps.
    pub(crate) fn step(&self) -> Option<u64> {
        match self {
            Declared::Integer(_) => Some(1),
            Declared::Pointer { bytes, .. } => Some(*bytes),
            Declared::Struct(_) => None,
        }
    }
}

/// Fields of the struct-types layer's structures: name -> offset -> type.
pub(crate) type LocalStructs = HashMap<String, BTreeMap<i64, String>>;

/// The structures a function's text defines before its declaration.
pub(crate) fn local_structs<'l>(lines: impl Iterator<Item = &'l str>) -> LocalStructs {
    let mut structs = LocalStructs::new();
    let mut current: Option<String> = None;
    for line in lines {
        if let Some(name) = line
            .strip_prefix("struct ")
            .and_then(|rest| rest.strip_suffix(" {"))
            .filter(|name| name.starts_with("s_"))
        {
            current = Some(name.to_owned());
            structs.entry(name.to_owned()).or_default();
            continue;
        }
        let Some(name) = &current else { continue };
        if line == "};" {
            current = None;
            continue;
        }
        let Some(rest) = line.trim().strip_suffix(';') else {
            continue;
        };
        let Some(field) = rest.rfind("field_") else {
            continue;
        };
        let Ok(offset) = i64::from_str_radix(&rest[field + 6..], 16) else {
            continue;
        };
        let Some(ty) = canonical(&rest[..field]) else {
            continue;
        };
        structs.entry(name.clone()).or_default().insert(offset, ty);
    }
    structs
}

/// How an occurrence of the parameter is shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Use {
    /// An access (or with `address`, the address of one) spanning the
    /// occurrence's range.
    Access { access: Access, address: bool },
    /// `p + k` (a pointer `p`) spanning the occurrence's range: the
    /// address of an element at the access's offset.
    Address(Access),
    /// The parameter where its type does not matter (a call argument, a
    /// comparison with 0, after a cast): `this`.
    Plain,
    /// The parameter where its type matters: `(T)this`.
    Typed,
    /// Followed by `[`, `->` or `(`: `((T)this)`.
    Postfix,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Occurrence {
    pub start: usize,
    pub end: usize,
    pub shown: Use,
}

/// Where the identifier `name` occurs in `text` as a parameter: outside
/// comments and literals, not a member name, not a named argument
/// (`rdi=v`).
fn identifier_places(text: &str, name: &str) -> Vec<usize> {
    let bytes = text.as_bytes();
    let mut places = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let rest = &bytes[at..];
        if rest.starts_with(b"/*") {
            match text[at + 2..].find("*/") {
                Some(end) => at += end + 4,
                None => break,
            }
            continue;
        }
        if rest.starts_with(b"//") {
            break;
        }
        if rest[0] == b'"' || rest[0] == b'\'' {
            let quote = rest[0];
            at += 1;
            while at < bytes.len() && bytes[at] != quote {
                at += if bytes[at] == b'\\' { 2 } else { 1 };
            }
            at += 1;
            continue;
        }
        if ident_byte(rest[0]) {
            let start = at;
            while at < bytes.len() && ident_byte(bytes[at]) {
                at += 1;
            }
            let member = text[..start].ends_with('.') || text[..start].ends_with("->");
            let named_argument = bytes.get(at) == Some(&b'=') && bytes.get(at + 1) != Some(&b'=');
            if &text[start..at] == name
                && !bytes[start].is_ascii_digit()
                && !member
                && !named_argument
            {
                places.push(start);
            }
            continue;
        }
        at += 1;
    }
    places
}

/// A number the printer writes (`0x1c`, `28`) at the start of `text`, and
/// its length.
fn number(text: &str) -> Option<(u64, usize)> {
    if let Some(hex) = text.strip_prefix("0x") {
        let digits = hex.bytes().take_while(u8::is_ascii_hexdigit).count();
        let value = u64::from_str_radix(&hex[..digits], 16).ok()?;
        return (!hex[digits..].starts_with(|c: char| ident_byte(c as u8)))
            .then_some((value, 2 + digits));
    }
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    let value = text[..digits].parse().ok()?;
    (!text[digits..].starts_with(|c: char| ident_byte(c as u8))).then_some((value, digits))
}

/// The byte offset of element `index` of `bytes` each: a product past
/// `i64::MAX` is the negative offset it wraps to (`p + 0xfffffffffffffff8`
/// is `p - 8`), and None when it wraps to a positive one.
fn scaled(index: u64, bytes: u64) -> Option<i64> {
    match index.checked_mul(bytes).and_then(|o| i64::try_from(o).ok()) {
        Some(offset) => Some(offset),
        None => Some(index.wrapping_mul(bytes) as i64).filter(|&offset| offset < 0),
    }
}

/// `*(T*)` ending `before`: the start of the `*` and `T`'s canonical
/// spelling.
fn deref_cast_before(before: &str) -> Option<(usize, String)> {
    let inner = before.strip_suffix(')')?;
    let open = inner.rfind("*(")?;
    let content = &inner[open + 2..];
    if content.contains(['(', ')']) {
        return None;
    }
    let ty = content.trim_end().strip_suffix('*')?;
    // A multiplication `a *(T*)b` is not printed; a dereference `*(` is.
    if open > 0 && ident_byte(inner.as_bytes()[open - 1]) {
        return None;
    }
    Some((open, canonical(ty)?))
}

/// Whether `before` ends with a cast `(T)` (no space before the operand).
fn ends_with_cast(before: &str) -> bool {
    let Some(inner) = before.strip_suffix(')') else {
        return false;
    };
    let Some(open) = inner.rfind('(') else {
        return false;
    };
    let content = &inner[open + 1..];
    canonical(content).is_some() || content.starts_with("struct s_") && content.ends_with('*')
}

/// The first byte after spaces.
fn next_byte(text: &str) -> Option<u8> {
    text.bytes().find(|&byte| byte != b' ')
}

fn last_byte(text: &str) -> Option<u8> {
    text.bytes().rev().find(|&byte| byte != b' ')
}

/// How the occurrence of the parameter at `start` (`len` bytes) in `text`
/// is used.
pub(crate) fn occurrence(
    text: &str,
    start: usize,
    len: usize,
    declared: &Declared,
    structs: &LocalStructs,
) -> Occurrence {
    let end = start + len;
    let after = &text[end..];
    let before = crate::decompile::guesses::before_mark(&text[..start]);
    let bare = |shown| Occurrence { start, end, shown };
    // Postfix forms bind before any prefix.
    let mut inner: Option<(Access, usize)> = None;
    if let Some(subscript) = after.strip_prefix('[') {
        // `p[k]`, and `p[-k]` before the object's start.
        let minus = usize::from(subscript.starts_with('-'));
        if let Declared::Pointer { element, bytes } = declared
            && let Some((index, digits)) = number(&subscript[minus..])
            && after[1 + minus + digits..].starts_with(']')
            && let Some(offset) = scaled(index, *bytes)
            && (minus == 0 || offset >= 0)
        {
            inner = Some((
                Access {
                    offset: if minus == 1 { -offset } else { offset },
                    spelling: element.clone(),
                },
                end + minus + digits + 2,
            ));
        } else {
            return bare(Use::Postfix);
        }
    } else if let Some(rest) = after.strip_prefix("->") {
        if let Declared::Struct(name) = declared
            && let Some(hex) = rest.strip_prefix("field_")
        {
            let digits = hex.bytes().take_while(u8::is_ascii_hexdigit).count();
            if let Ok(offset) = i64::from_str_radix(&hex[..digits], 16)
                && !hex[digits..].starts_with(|c: char| ident_byte(c as u8))
                && let Some(ty) = structs.get(name).and_then(|fields| fields.get(&offset))
            {
                inner = Some((
                    Access {
                        offset,
                        spelling: ty.clone(),
                    },
                    end + 2 + 6 + digits,
                ));
            }
        }
        if inner.is_none() {
            return bare(Use::Postfix);
        }
    } else if after.starts_with('(') {
        return bare(Use::Postfix);
    }
    if let Some((access, access_end)) = inner {
        // `&p[k]`, then `*(T*)&p[k]`.
        if let Some(before_and) = before.strip_suffix('&')
            && !before_and.ends_with('&')
        {
            if let Some((cast, spelling)) = deref_cast_before(before_and) {
                return Occurrence {
                    start: cast,
                    end: access_end,
                    shown: Use::Access {
                        access: Access {
                            offset: access.offset,
                            spelling,
                        },
                        address: false,
                    },
                };
            }
            return Occurrence {
                start: start - 1,
                end: access_end,
                shown: Use::Access {
                    access,
                    address: true,
                },
            };
        }
        return Occurrence {
            start,
            end: access_end,
            shown: Use::Access {
                access,
                address: false,
            },
        };
    }
    // `*(T*)(p + k /* N bytes */)` and `*(T*)(p)`.
    if let Some(open) = before.strip_suffix('(')
        && let Some((cast, spelling)) = deref_cast_before(open)
        && let Some(step) = declared.step()
    {
        let mut rest = after;
        let mut offset = 0i64;
        let mut fits = true;
        if let Some(sign) = [" + ", " - "].iter().find(|sign| rest.starts_with(**sign)) {
            fits = false;
            if let Some((value, digits)) = number(&rest[3..])
                && let Some(bytes) = scaled(value, step)
                && (*sign == " + " || bytes >= 0)
            {
                rest = &rest[3 + digits..];
                fits = true;
                if let Some(comment) = rest.strip_prefix(" /* ") {
                    match number(comment) {
                        Some((said, digits))
                            if said == bytes as u64
                                && comment[digits..].starts_with(" bytes */") =>
                        {
                            rest = &comment[digits + " bytes */".len()..];
                        }
                        _ => fits = false,
                    }
                }
                offset = if *sign == " - " { -bytes } else { bytes };
            }
        }
        if fits && rest.starts_with(')') {
            let access_end = text.len() - rest.len() + 1;
            return Occurrence {
                start: cast,
                end: access_end,
                shown: Use::Access {
                    access: Access { offset, spelling },
                    address: false,
                },
            };
        }
    }
    // `*(T*)((uint64_t)p + N)`.
    if let Some(open) = before.strip_suffix("((uint64_t)")
        && let Some((cast, spelling)) = deref_cast_before(open)
        && let Some(rest) = after.strip_prefix(" + ")
        && let Some((value, digits)) = number(rest)
        && rest[digits..].starts_with(')')
        && let Ok(offset) = i64::try_from(value)
    {
        return Occurrence {
            start: cast,
            end: end + 3 + digits + 1,
            shown: Use::Access {
                access: Access { offset, spelling },
                address: false,
            },
        };
    }
    // `*(T*)p`.
    if let Some((cast, spelling)) = deref_cast_before(before) {
        return Occurrence {
            start: cast,
            end,
            shown: Use::Access {
                access: Access {
                    offset: 0,
                    spelling,
                },
                address: false,
            },
        };
    }
    // `*p`.
    if let Declared::Pointer { element, .. } = declared
        && let Some(star) = before.strip_suffix('*')
        && !star
            .bytes()
            .next_back()
            .is_some_and(|b| ident_byte(b) || b == b')' && !ends_with_cast(star) || b == b']')
    {
        return Occurrence {
            start: start - 1,
            end,
            shown: Use::Access {
                access: Access {
                    offset: 0,
                    spelling: element.clone(),
                },
                address: false,
            },
        };
    }
    // `p + k /* N bytes */` standing alone (an argument, an assignment's
    // value, a return value).
    if let Declared::Pointer { element, bytes } = declared
        && let Some(rest) = after.strip_prefix(" + ")
        && let Some((value, digits)) = number(rest)
        && let Some(offset) = value
            .checked_mul(*bytes)
            .and_then(|o| i64::try_from(o).ok())
        && matches!(last_byte(before), Some(b'(' | b',' | b'='))
    {
        let mut tail = Some(&rest[digits..]);
        if let Some(comment) = rest[digits..].strip_prefix(" /* ") {
            tail = match number(comment) {
                Some((said, digits))
                    if said == offset as u64 && comment[digits..].starts_with(" bytes */") =>
                {
                    Some(&comment[digits + " bytes */".len()..])
                }
                _ => None,
            };
        }
        if let Some(tail) = tail
            && tail.starts_with([')', ',', ';'])
        {
            return Occurrence {
                start,
                end: text.len() - tail.len(),
                shown: Use::Address(Access {
                    offset,
                    spelling: element.clone(),
                }),
            };
        }
    }
    if ends_with_cast(before) {
        return bare(Use::Plain);
    }
    if (after.starts_with(" == 0") || after.starts_with(" != 0"))
        && !after[5..].starts_with(|c: char| ident_byte(c as u8))
    {
        return bare(Use::Plain);
    }
    // A whole argument of a call.
    let closes = matches!(next_byte(after), Some(b')' | b','));
    let opens = match last_byte(before) {
        Some(b',') => true,
        Some(b'(') => {
            let callee = before.trim_end().strip_suffix('(').unwrap_or_default();
            callee.bytes().next_back().is_some_and(ident_byte)
                && !callee.ends_with("if")
                && !callee.ends_with("while")
                && !callee.ends_with("return")
                && !callee.ends_with("switch")
                || callee.ends_with(')') && !ends_with_cast(callee)
        }
        _ => false,
    };
    if opens && closes {
        return bare(Use::Plain);
    }
    bare(Use::Typed)
}

/// The occurrences of the parameter `name` in `text`; `None` when two
/// overlap.
fn occurrences(
    text: &str,
    name: &str,
    declared: &Declared,
    structs: &LocalStructs,
) -> Option<Vec<Occurrence>> {
    let mut found: Vec<Occurrence> = identifier_places(text, name)
        .into_iter()
        .map(|start| occurrence(text, start, name.len(), declared, structs))
        .collect();
    found.sort_by_key(|occurrence| occurrence.start);
    found
        .windows(2)
        .all(|pair| pair[0].end <= pair[1].start)
        .then_some(found)
}

/// The declaration of a function's text and the parts the layer reads.
struct Header {
    /// Line of the declaration.
    line: usize,
    /// The line after the body's closing brace (exclusive end).
    end: usize,
    declared: Declared,
}

/// Each parameter of the declaration of the function at `entry` and where
/// it ends, when `line` is that declaration (comments may lead it).
pub(crate) fn parameter_ends(line: &SourceLine, entry: u64) -> Option<Vec<(&str, usize)>> {
    use crate::decompile::tokens::EntityRef;
    // Comments before the type (`/*?*/ /*float*/ uint32_t f(...)`) hold
    // tokens of their own: the type is the last token before the name.
    let at = line
        .tokens
        .iter()
        .position(|token| token.kind == TokenKind::Function)?;
    let first = &line.tokens[at.checked_sub(1)?];
    let [function, params @ ..] = &line.tokens[at..] else {
        return None;
    };
    let lead = line.text.get(..first.start as usize)?;
    if first.kind != TokenKind::Type
        || !only_comments(lead)
        || function.kind != TokenKind::Function
        || function.entity != Some(EntityRef::Address { address: entry })
        || !line.call_sites.is_empty()
        || !line.text.ends_with(") {")
    {
        return None;
    }
    let mut ends = Vec::with_capacity(params.len());
    for token in params {
        if token.kind != TokenKind::Param {
            return None;
        }
        let start = usize::try_from(token.start).ok()?;
        let end = start + usize::from(token.len);
        ends.push((line.text.get(start..end)?, end));
    }
    Some(ends)
}

/// Whether `text` is nothing but `/* ... */` comments and spaces.
pub(crate) fn only_comments(mut text: &str) -> bool {
    loop {
        text = text.trim_start();
        if text.is_empty() {
            return true;
        }
        let Some(rest) = text.strip_prefix("/*") else {
            return false;
        };
        let Some(end) = rest.find("*/") else {
            return false;
        };
        text = &rest[end + 2..];
    }
}

/// The type of a header parameter without the mark of a doubtful one: a
/// parameter this layer knows an object in is one.
fn settled(declared: &str) -> &str {
    let declared = declared.trim_start();
    declared.strip_prefix("/*?*/ ").unwrap_or(declared)
}

/// The declaration of the function at `entry` whose first parameter is
/// `register`, and the type it declares it with.
fn header(lines: &[SourceLine], entry: u64, register: &str) -> Option<Header> {
    let (line, start) =
        lines
            .iter()
            .enumerate()
            .take(MAX_HEADER_LINE)
            .find_map(|(position, line)| {
                let ends = parameter_ends(line, entry)?;
                let &(name, end) = ends.first()?;
                (name == register).then_some((position, end - name.len()))
            })?;
    let text = &lines[line].text;
    let open = text[..start].rfind('(')?;
    let declared = Declared::parse(settled(&text[open + 1..start]))?;
    let end = line + 1 + lines[line + 1..].iter().position(|line| line.text == "}")? + 1;
    Some(Header {
        line,
        end,
        declared,
    })
}

/// Stored Param tokens naming `register` on `line`.
fn param_tokens(line: &SourceLine, register: &str) -> usize {
    line.tokens
        .iter()
        .filter(|token| {
            token.kind == TokenKind::Param
                && line
                    .text
                    .get(token.start as usize..token.start as usize + usize::from(token.len))
                    == Some(register)
        })
        .count()
}

/// The occurrences on each body line of a function's stored text, checked
/// against the stored tokens: `None` when a line's parameter tokens and the
/// places found differ.
fn body_occurrences(
    lines: &[SourceLine],
    texts: &[&str],
    header: &Header,
    register: &str,
) -> Option<Vec<Vec<Occurrence>>> {
    let structs = local_structs(texts[..header.line].iter().copied());
    let mut out = Vec::with_capacity(header.end - header.line);
    for position in header.line + 1..header.end {
        // The places found must be the stored parameter tokens; layers
        // may have removed some from the shown text (a resolved virtual
        // call), never added one.
        let stored = identifier_places(&lines[position].text, register).len();
        if stored != param_tokens(&lines[position], register) {
            return None;
        }
        let found = occurrences(texts[position], register, &header.declared, &structs)?;
        if found.len() > stored {
            return None;
        }
        out.push(found);
    }
    Some(out)
}

/// The first integer argument register of the image's convention.
fn this_register(model: &ClassModel) -> Option<&'static str> {
    match (model.architecture.as_str(), model.format.as_str()) {
        ("x86_64", "pe") => Some("rcx"),
        ("x86_64", "elf") => Some("rdi"),
        _ => None,
    }
}

/// The accesses through `this` in the stored text of the function at
/// `entry`. Those in code that runs only where a vtable slot of `this`
/// holds one function ([`speculated_lines`], a GOT slot's function read
/// through `got`) are kept only where `keep` holds for that function.
fn function_accesses(
    lines: &[SourceLine],
    entry: u64,
    register: &str,
    keep: &dyn Fn(u64) -> bool,
    got: &dyn Fn(u64) -> Option<u64>,
) -> Option<Vec<Access>> {
    header_accesses(lines, &header(lines, entry, register)?, register, keep, got)
}

/// The same of the parameter `register` anywhere in the declaration
/// `header`.
fn header_accesses(
    lines: &[SourceLine],
    header: &Header,
    register: &str,
    keep: &dyn Fn(u64) -> bool,
    got: &dyn Fn(u64) -> Option<u64>,
) -> Option<Vec<Access>> {
    let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
    let found = body_occurrences(lines, &texts, header, register)?;
    let guarded = speculated_lines(&texts[header.line + 1..header.end], register, got);
    Some(
        found
            .into_iter()
            .enumerate()
            .filter(|(line, _)| {
                guarded
                    .get(line)
                    .is_none_or(|targets| targets.iter().all(|&target| keep(target)))
            })
            .flat_map(|(_, found)| found)
            .filter_map(|occurrence| match occurrence.shown {
                Use::Access {
                    access,
                    address: false,
                } => Some(access),
                _ => None,
            })
            .collect(),
    )
}

/// The lines of a function body (by index in `body`) that run only where
/// a vtable slot of the object `register` points to holds one function,
/// with that function's address: the code a compiler inlines from one
/// override behind a test of the slot (speculative devirtualization), as
/// in `v = *(uint64_t*)(*(uint64_t*)rdi + 0x40); if (v != 0x1234) {
/// call } else { inlined }`. That code may be another class's: it runs
/// only on objects whose table holds the function.
///
/// Read from the text's shape: an `if` that compares a slot of the
/// object's table (loaded inline or into a variable, the table itself
/// inline or into a variable, typed or not) with an address (a constant,
/// a function's `sub_` label, or a GOT slot `g_` whose function `got`
/// gives), and the block that runs when they are equal: the `if` block of
/// `==`, the `else` block of `!=`, or the rest of the enclosing block
/// after a `!=` whose block or statement returns. Guards nest: a line
/// under two has both functions.
fn speculated_lines(
    body: &[&str],
    register: &str,
    got: &dyn Fn(u64) -> Option<u64>,
) -> HashMap<usize, Vec<u64>> {
    // The object's table pointer as the text reads it: through a cast
    // (`*(uint64_t*)R`, `*(struct s **)&R->field_0`), its local
    // structure's first field, or its own pointer type.
    let first_fields = [
        format!("{register}->field_0"),
        format!("{register}->vftable"),
    ];
    let is_table = |text: &str| {
        if first_fields.iter().any(|read| read == text)
            || text == format!("*{register}")
            || text == format!("{register}[0]")
        {
            return true;
        }
        // A cast to a pointer type, then the object or its first field.
        let Some(rest) = text.strip_prefix("*(") else {
            return false;
        };
        let Some(close) = rest.find(')') else {
            return false;
        };
        let (cast, read) = (&rest[..close], &rest[close + 1..]);
        cast.ends_with('*')
            && !cast.contains('(')
            && (read == register
                || read
                    .strip_prefix('&')
                    .is_some_and(|field| first_fields.iter().any(|first| first == field)))
    };
    let mut tables: HashSet<&str> = HashSet::new();
    let mut slots: HashSet<&str> = HashSet::new();
    let mut guarded: HashMap<usize, Vec<u64>> = HashMap::new();
    let indent = |line: &str| line.len() - line.trim_start().len();
    // `*(uint64_t*)(T + 0x..)` with T the table of the object, or
    // `T->field_..` with T a variable holding it as a typed pointer.
    let is_slot = |expression: &str, tables: &HashSet<&str>| {
        if let Some((base, field)) = expression.split_once("->field_")
            && tables.contains(base)
            && !field.is_empty()
            && field.bytes().all(|byte| byte.is_ascii_hexdigit())
        {
            return true;
        }
        let Some(inner) = expression
            .strip_prefix("*(uint64_t*)(")
            .and_then(|rest| rest.strip_suffix(')'))
        else {
            return false;
        };
        let Some((base, offset)) = inner.rsplit_once(" + 0x") else {
            return false;
        };
        !offset.is_empty()
            && offset.bytes().all(|byte| byte.is_ascii_hexdigit())
            && (is_table(base) || tables.contains(base))
    };
    for (at, line) in body.iter().enumerate() {
        let text = line.trim();
        if let Some((target, rest)) = text.strip_suffix(';').and_then(|statement| {
            let (left, right) = statement.split_once(" = ")?;
            let name = left.rsplit(' ').next()?.trim_start_matches('*');
            (name.starts_with('v') && name[1..].bytes().all(|byte| byte.is_ascii_digit()))
                .then_some((name, right))
        }) {
            tables.remove(target);
            slots.remove(target);
            if is_table(rest) {
                tables.insert(target);
            } else if is_slot(rest, &tables) {
                slots.insert(target);
            }
            continue;
        }
        let Some(condition) = text
            .strip_prefix("if (")
            .or_else(|| text.strip_prefix("} else if ("))
        else {
            continue;
        };
        let Some(close) = closing_paren(condition) else {
            continue;
        };
        let (test, after) = (&condition[..close], condition[close + 1..].trim());
        let Some((value, equal, address)) =
            [(" == ", true), (" != ", false)]
                .into_iter()
                .find_map(|(operator, equal)| {
                    let (value, address) = test.split_once(operator)?;
                    Some((value, equal, guarded_function(address, got)?))
                })
        else {
            continue;
        };
        if !slots.contains(value) && !is_slot(value, &tables) {
            continue;
        }
        let level = indent(line);
        // The end of the block that starts after `from` at this level.
        let block_end = |from: usize| {
            (from..body.len()).find(|&next| {
                indent(body[next]) == level && body[next].trim_start().starts_with('}')
            })
        };
        // The rest of the enclosing block after `from`.
        let rest_of_block = |from: usize| {
            let end = (from..body.len())
                .find(|&next| indent(body[next]) < level)
                .unwrap_or(body.len());
            from..end
        };
        let lines = if after == "{" {
            let Some(end) = block_end(at + 1) else {
                continue;
            };
            if equal {
                at + 1..end
            } else if body[end].trim() == "} else {" {
                match block_end(end + 1) {
                    Some(last) => end + 1..last,
                    None => continue,
                }
            } else if body[end].trim() == "}"
                && end > at + 1
                && body[end - 1].trim_start().starts_with("return")
                && indent(body[end - 1]) == level + 4
            {
                rest_of_block(end + 1)
            } else {
                continue;
            }
        } else if equal {
            at..at + 1
        } else if after.starts_with("return") {
            rest_of_block(at + 1)
        } else {
            continue;
        };
        for line in lines {
            guarded.entry(line).or_default().push(address);
        }
    }
    guarded
}

/// The function an address in a slot test names: a constant (`0x1234`), a
/// function's label (`sub_1234`), an address an image the loader moves is
/// printed with (`((uint64_t)&__ehdr_start + 0x1234) /* 0x1234 */`), or a GOT
/// slot (`g_1234`) whose function `got` gives.
fn guarded_function(text: &str, got: &dyn Fn(u64) -> Option<u64>) -> Option<u64> {
    let hex = |digits: &str| {
        (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .then(|| u64::from_str_radix(digits, 16).ok())
            .flatten()
    };
    let text = match text.split_once(" /* ") {
        Some((name, "inferred function start */")) => {
            name.strip_prefix("(uint64_t)").unwrap_or(name)
        }
        Some((name, address)) if name.starts_with("((uint64_t)&__") => {
            address.strip_suffix(" */")?
        }
        _ => text,
    };
    if let Some(digits) = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("sub_"))
    {
        return hex(digits);
    }
    got(hex(text.strip_prefix("g_")?)?)
}

/// The index of the `)` that closes the `(` before `text`.
fn closing_paren(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    for (at, byte) in text.bytes().enumerate() {
        match byte {
            b'(' => depth += 1,
            b')' if depth == 0 => return Some(at),
            b')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// The unsigned integer of `bytes`.
fn integer(bytes: u64) -> &'static str {
    match bytes {
        1 => "uint8_t",
        2 => "uint16_t",
        4 => "uint32_t",
        8 => "uint64_t",
        _ => "uint128_t",
    }
}

fn float_spelling(spelling: &str) -> bool {
    matches!(spelling, "float" | "double")
}

/// The member types of one width from the spellings of its accesses: the
/// one type they all spell; `void *` when they are all pointers;
/// otherwise the unsigned integer, and the float type beside it when some
/// accesses are of a float and others not.
fn member_types(bytes: u64, spellings: &BTreeSet<&str>) -> Vec<String> {
    let all: Vec<&str> = spellings.iter().copied().collect();
    match all.as_slice() {
        [] => vec!["void *".to_owned()],
        [one] if !local_struct_pointer(one) => vec![(*one).to_owned()],
        all if all.iter().all(|spelling| spelling.ends_with('*')) => vec!["void *".to_owned()],
        all => {
            let floats: Vec<&&str> = all.iter().filter(|s| float_spelling(s)).collect();
            let mut types = vec![integer(bytes).to_owned()];
            if let [float] = floats.as_slice() {
                types.push((**float).to_owned());
            }
            types
        }
    }
}

/// The fields of a layout from the accesses its class's functions make
/// and the offsets of the class's vtable pointers.
pub(crate) fn select(accesses: &BTreeSet<Access>, vtables: &BTreeSet<i64>) -> Vec<Field> {
    let mut by_offset: BTreeMap<i64, BTreeMap<u64, BTreeSet<&str>>> = BTreeMap::new();
    for access in accesses {
        if !(0..MAX_OFFSET).contains(&access.offset) {
            continue;
        }
        let Some(bytes) = spelling_bytes(&access.spelling) else {
            continue;
        };
        by_offset
            .entry(access.offset)
            .or_default()
            .entry(bytes)
            .or_default()
            .insert(&access.spelling);
    }
    let empty = BTreeMap::new();
    let aligned = |offset: i64, bytes: u64| {
        offset % (if bytes == 16 { 16 } else { bytes.min(8) as i64 }) == 0
    };
    // A field at `offset` with members of `widths` (ascending), named
    // `base` (the widest), `base_<bits>` (narrower), `base_f` (a float of
    // the widest width).
    let field = |offset: i64, widths: &[u64], base: String| {
        let seen = by_offset.get(&offset).unwrap_or(&empty);
        let widest = *widths.last().unwrap_or(&8);
        let mut members = Vec::new();
        for &bytes in widths.iter().rev() {
            let spellings = seen.get(&bytes).cloned().unwrap_or_default();
            for (number, ty) in member_types(bytes, &spellings).into_iter().enumerate() {
                let mut name = base.clone();
                if bytes != widest {
                    name.push_str(&format!("_{}", bytes * 8));
                }
                if number > 0 {
                    name.push('f');
                    if bytes == widest {
                        name.insert(name.len() - 1, '_');
                    }
                }
                members.push(Member { bytes, ty, name });
            }
        }
        let mut others: Vec<String> = Vec::new();
        for (&width, set) in seen {
            for &spelling in set {
                let shown = if local_struct_pointer(spelling) {
                    "a pointer".to_owned()
                } else {
                    spelling.to_owned()
                };
                let member = members
                    .iter()
                    .any(|member| member.bytes == width && member.ty == spelling);
                if !member && !others.contains(&shown) {
                    others.push(shown);
                }
            }
        }
        let note = (!others.is_empty()).then(|| format!("also accessed as {}", others.join(", ")));
        Field {
            offset,
            bytes: widest,
            members,
            note,
            touched: false,
        }
    };
    let mut fields: Vec<Field> = vtables
        .iter()
        .filter(|&&offset| (0..MAX_OFFSET).contains(&offset) && offset % 8 == 0)
        .map(|&offset| {
            let name = if offset == 0 {
                "vftable".to_owned()
            } else {
                format!("vftable_{offset:x}")
            };
            field(offset, &[8], name)
        })
        .collect();
    let forced: Vec<(i64, i64)> = fields
        .iter()
        .map(|field| (field.offset, field.offset + 8))
        .collect();
    let overlaps = |offset: i64, bytes: u64| {
        forced
            .iter()
            .any(|&(start, end)| offset < end && start < offset + bytes as i64)
    };
    let starts: Vec<i64> = by_offset
        .keys()
        .copied()
        .chain(forced.iter().map(|&(start, _)| start))
        .collect::<BTreeSet<i64>>()
        .into_iter()
        .collect();
    let mut placed_end = 0i64;
    for (&offset, widths) in &by_offset {
        if fields.len() >= MAX_FIELDS {
            break;
        }
        if vtables.contains(&offset) {
            continue;
        }
        let (Some((&narrowest, _)), Some((&widest, _))) =
            (widths.iter().next(), widths.iter().last())
        else {
            continue;
        };
        // An access inside the bytes of the field placed last: the
        // accesses there do not agree on one field, and the bytes they
        // reach together are no field of a type.
        if offset < placed_end
            && let Some(last) = fields.last_mut()
            && last.offset < offset
        {
            let end = placed_end.max(offset + widest as i64);
            let end = if overlaps(last.offset, (end - last.offset) as u64) {
                placed_end
            } else {
                end
            };
            last.bytes = (end - last.offset) as u64;
            last.members = vec![Member {
                bytes: last.bytes,
                ty: "uint8_t".to_owned(),
                name: format!("bytes_{:x}", last.offset),
            }];
            last.touched = true;
            placed_end = end;
            continue;
        }
        if !aligned(offset, narrowest) || offset < placed_end || overlaps(offset, narrowest) {
            continue;
        }
        // Wider views of the same bytes join a union while they reach no
        // other accessed offset.
        let next = starts
            .iter()
            .copied()
            .find(|&start| start > offset)
            .unwrap_or(MAX_OFFSET);
        let kept: Vec<u64> = widths
            .keys()
            .copied()
            .filter(|&bytes| {
                bytes == narrowest
                    || (aligned(offset, bytes)
                        && offset + bytes as i64 <= next
                        && !overlaps(offset, bytes))
            })
            .collect();
        let widest = *kept.last().unwrap_or(&narrowest);
        placed_end = offset + widest as i64;
        fields.push(field(offset, &kept, format!("field_{offset:x}")));
    }
    // What the accesses that reach touched bytes are (one that starts
    // before them, a wide store over two arrays, too).
    for field in fields.iter_mut().filter(|field| field.touched) {
        let (start, end) = (field.offset, field.offset + field.bytes as i64);
        let seen: Vec<String> = by_offset
            .range(..end)
            .flat_map(|(&offset, widths)| {
                widths
                    .keys()
                    .filter(move |&&bytes| offset + bytes as i64 > start)
                    .map(move |&bytes| format!("{bytes} at {offset:#x}"))
            })
            .collect();
        field.note = Some(format!(
            "accessed at different offsets ({}), so no one field",
            seen.join(", ")
        ));
    }
    fields.sort_by_key(|field| field.offset);
    fields
}

/// A structure name for each class: `Class_` and the class's name spelled
/// as an identifier, made unique within the model.
fn struct_names(model: &ClassModel) -> Vec<String> {
    let spelled: Vec<String> = model
        .classes
        .iter()
        .map(|class| {
            let mut out = String::from("Class_");
            let mut gap = false;
            for c in class.name.chars() {
                if c.is_ascii_alphanumeric() {
                    if gap && !out.ends_with('_') {
                        out.push('_');
                    }
                    gap = false;
                    out.push(c);
                } else {
                    gap = true;
                }
            }
            if out.len() > 96 {
                // Long template names: a prefix and a hash of the name.
                let mut hash = 0xcbf29ce484222325u64;
                for byte in class.name.bytes() {
                    hash = (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
                }
                let mut cut = 64;
                while !out.is_char_boundary(cut) {
                    cut -= 1;
                }
                out.truncate(cut);
                out.push_str(&format!("_{:08x}", hash as u32));
            }
            out
        })
        .collect();
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for name in &spelled {
        *counts.entry(name.as_str()).or_default() += 1;
    }
    spelled
        .iter()
        .enumerate()
        .map(|(index, name)| {
            if counts[name.as_str()] > 1 {
                format!("{name}_{index}")
            } else {
                name.clone()
            }
        })
        .collect()
}

/// The accesses that place the fields of one class.
#[derive(Debug, Default)]
struct Accesses {
    set: BTreeSet<Access>,
    functions: BTreeSet<u64>,
}

impl Accesses {
    fn add_shifted(&mut self, other: &Accesses, by: i64) {
        self.functions.extend(other.functions.iter().copied());
        self.set.extend(other.set.iter().map(|access| Access {
            offset: access.offset + by,
            spelling: access.spelling.clone(),
        }));
    }
}

type Slot<T> = Arc<OnceLock<T>>;

/// The structures of one class model, built class by class as rows ask.
struct Family {
    methods_of: Arc<Methods>,
    /// The texts the accesses are read from.
    texts: Texts,
    /// Accesses of each class's own methods.
    own: Mutex<HashMap<usize, Slot<Arc<Accesses>>>>,
    /// What the loaded types of one annotation revision say of each class
    /// ([`class_loaded`]), and each class's layout without the bases they
    /// lay out ([`shown_layout`]): every row of a class asks again.
    loaded: Mutex<(TypesKey, HashMap<usize, Option<Loaded>>)>,
    shown: Mutex<(TypesKey, HashMap<usize, Arc<Layout>>)>,
    layouts: Mutex<HashMap<usize, Slot<Option<Arc<Layout>>>>>,
}

impl std::ops::Deref for Family {
    type Target = Methods;

    fn deref(&self) -> &Methods {
        &self.methods_of
    }
}

/// The methods of each class of one model: no function's text is read.
struct Methods {
    binary_id: String,
    model: Arc<ClassModel>,
    register: &'static str,
    /// Class -> its methods and the subobject offset the tables place
    /// each at.
    methods: HashMap<usize, Vec<(u64, i64)>>,
    /// Methods placed in a class only as the base shared by the classes
    /// whose tables hold them: they run on objects of those classes, not
    /// of the class.
    shared: HashSet<u64>,
    /// The `shared` methods of each class whose own tables hold them, and
    /// the folded bodies no class places that its tables hold, at each
    /// table's offset.
    held: HashMap<usize, Vec<(u64, i64)>>,
    names: Vec<String>,
    /// The classes of each name ([`Family::namesakes`]).
    by_name: OnceLock<HashMap<String, Vec<usize>>>,
    /// The classes a symbol names each function a member of.
    named: OnceLock<HashMap<u64, Vec<usize>>>,
    /// The class each placed method is placed in ([`Family::placed_class`]).
    placed: OnceLock<HashMap<u64, usize>>,
    /// The function each GOT slot of the image holds ([`Family::got_function`]).
    got: OnceLock<HashMap<u64, u64>>,
    /// The classes [`class_header`] considers, in its order
    /// ([`Family::header_order`]).
    header: OnceLock<(Vec<usize>, HashSet<usize>)>,
}

fn slot<T>(map: &Mutex<HashMap<usize, Slot<T>>>, class: usize) -> Slot<T> {
    map.lock()
        .unwrap_or_else(|error| error.into_inner())
        .entry(class)
        .or_default()
        .clone()
}

fn families() -> &'static Mutex<Vec<Arc<Family>>> {
    static FAMILIES: OnceLock<Mutex<Vec<Arc<Family>>>> = OnceLock::new();
    FAMILIES.get_or_init(Default::default)
}

fn all_methods() -> &'static Mutex<Vec<Arc<Methods>>> {
    static METHODS: OnceLock<Mutex<Vec<Arc<Methods>>>> = OnceLock::new();
    METHODS.get_or_init(Default::default)
}

/// The constructors and destructors a symbol of the image names for
/// `class`: their first parameter points to the class at offset 0.
fn structors(class: &super::Class) -> impl Iterator<Item = u64> + '_ {
    class
        .constructors
        .iter()
        .chain(&class.destructors)
        .filter(|(_, source)| *source == super::Source::Symbol)
        .map(|(address, _)| *address)
}

/// The class whose structure the first parameter of the function at
/// `entry` points into, and the offset there: a method
/// ([`virtual_calls::method_class`]), or else a constructor or destructor
/// a symbol names for exactly one class.
fn function_class(model: &ClassModel, index: &FunctionIndex, entry: u64) -> Option<(usize, i64)> {
    if let Some(found) = virtual_calls::method_class(model, index, entry) {
        return Some(found);
    }
    let mut classes = model
        .classes
        .iter()
        .enumerate()
        .filter(|(_, class)| structors(class).any(|address| address == entry))
        .map(|(number, _)| number);
    let class = classes.next()?;
    classes.next().is_none().then_some((class, 0))
}

/// The structures of the classes of `model` as an answer that shows the
/// function at `shown` reads them.
fn family(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &Arc<ClassModel>,
    shown: u64,
) -> Option<Arc<Family>> {
    let methods_of = methods(session, index, model)?;
    let texts = Texts::of(session, shown);
    let mut known = families().lock().unwrap_or_else(|error| error.into_inner());
    if let Some(family) = known
        .iter()
        .find(|family| Arc::ptr_eq(&family.methods_of, &methods_of) && family.texts.same(&texts))
    {
        return Some(family.clone());
    }
    let family = Arc::new(Family {
        methods_of,
        texts,
        own: Mutex::default(),
        loaded: Mutex::default(),
        shown: Mutex::default(),
        layouts: Mutex::default(),
    });
    if known.len() >= MAX_FAMILIES {
        known.remove(0);
    }
    known.push(family.clone());
    Some(family)
}

fn methods(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &Arc<ClassModel>,
) -> Option<Arc<Methods>> {
    let register = this_register(model)?;
    let mut known = all_methods()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if let Some(methods) = known.iter().find(|methods| {
        methods.binary_id == session.binary_id && Arc::ptr_eq(&methods.model, model)
    }) {
        return Some(methods.clone());
    }
    let mut entries: BTreeSet<u64> = model.slot_functions.keys().copied().collect();
    for class in &model.classes {
        entries.extend(class.methods.iter().map(|(address, _)| *address));
    }
    // Constructors and destructors a symbol names, by entry: the class,
    // or `None` when it names several.
    let mut structor_classes: HashMap<u64, Option<usize>> = HashMap::new();
    for (number, class) in model.classes.iter().enumerate() {
        for entry in structors(class) {
            structor_classes
                .entry(entry)
                .and_modify(|known| {
                    if *known != Some(number) {
                        *known = None;
                    }
                })
                .or_insert(Some(number));
        }
    }
    entries.extend(structor_classes.keys().copied());
    let mut methods: HashMap<usize, Vec<(u64, i64)>> = HashMap::new();
    let mut shared = HashSet::new();
    let mut held: HashMap<usize, Vec<(u64, i64)>> = HashMap::new();
    for entry in entries {
        let found = virtual_calls::method_class(model, index, entry).or_else(|| {
            structor_classes
                .get(&entry)
                .copied()
                .flatten()
                .map(|class| (class, 0))
        });
        if let Some((class, offset)) = found {
            // Placed in the class only as the base its holders share: none
            // of the class's own tables holds it.
            let held_by = model.slot_functions.get(&entry);
            if let Some(holders) = held_by.filter(|holders| {
                !holders
                    .iter()
                    .any(|&(table, _)| model.vtables[table].class == Some(class))
            }) {
                shared.insert(entry);
                for &(table, _) in holders {
                    let table = &model.vtables[table];
                    if let Some(holder) = table.class {
                        let list = held.entry(holder).or_default();
                        if !list.contains(&(entry, table.offset)) {
                            list.push((entry, table.offset));
                        }
                    }
                }
            }
            methods.entry(class).or_default().push((entry, offset));
        } else if let Some(holders) = model.slot_functions.get(&entry) {
            // A body no class places: the linker folded methods of classes
            // that share no base (or of one class at two subobjects) into
            // it. Each table that holds it calls it on an object of its
            // class at the table's offset, and the code is what that
            // class's own method compiled to: its accesses are each
            // holder's, at that offset.
            for &(table, _) in holders {
                let table = &model.vtables[table];
                if let Some(holder) = table.class {
                    let list = held.entry(holder).or_default();
                    if !list.contains(&(entry, table.offset)) {
                        list.push((entry, table.offset));
                    }
                }
            }
        }
    }
    let methods_of = Arc::new(Methods {
        binary_id: session.binary_id.to_owned(),
        model: model.clone(),
        register,
        methods,
        shared,
        held,
        names: struct_names(model),
        by_name: OnceLock::new(),
        named: OnceLock::new(),
        placed: OnceLock::new(),
        got: OnceLock::new(),
        header: OnceLock::new(),
    });
    if known.len() >= MAX_FAMILIES {
        known.remove(0);
    }
    known.push(methods_of.clone());
    Some(methods_of)
}

impl Family {
    /// The non-virtual bases of `class` at all levels with their offsets
    /// (a base placed twice is left out), and its virtual bases' names.
    fn bases(&self, class: usize) -> (Vec<(usize, i64)>, Vec<String>) {
        let model = &self.model;
        let mut found: BTreeMap<usize, Option<i64>> = BTreeMap::new();
        let mut virtuals = Vec::new();
        let mut work = vec![(class, 0i64, 0usize)];
        while let Some((current, at, depth)) = work.pop() {
            if depth >= MAX_DEPTH || found.len() >= MAX_BASES {
                break;
            }
            for base in model.classes[current]
                .bases
                .iter()
                .filter(|base| base.direct)
            {
                if base.virtual_base {
                    if !virtuals.contains(&base.name) {
                        virtuals.push(base.name.clone());
                    }
                    continue;
                }
                let Some(base_class) = base.class.filter(|&b| b != class) else {
                    continue;
                };
                let offset = at + base.offset;
                match found.get(&base_class) {
                    Some(Some(known)) if *known == offset => continue,
                    Some(_) => {
                        found.insert(base_class, None);
                        continue;
                    }
                    None => {
                        found.insert(base_class, Some(offset));
                    }
                }
                work.push((base_class, offset, depth + 1));
            }
        }
        let mut bases: Vec<(usize, i64)> = found
            .into_iter()
            .filter_map(|(base, offset)| Some((base, offset?)))
            .collect();
        bases.sort_by_key(|&(base, offset)| (offset, base));
        (bases, virtuals)
    }

    /// Offsets of `class`'s subobjects that do not move in derived
    /// classes: 0 and its non-virtual bases'.
    fn fixed_offsets(&self, class: usize) -> BTreeSet<i64> {
        std::iter::once(0)
            .chain(self.bases(class).0.into_iter().map(|(_, offset)| offset))
            .collect()
    }

    /// The accesses of the methods of `class`, each at its subobject
    /// offset.
    fn own(&self, session: &Session<'_>, class: usize) -> Arc<Accesses> {
        slot(&self.own, class)
            .get_or_init(|| Arc::new(self.methods_accesses(session, class)))
            .clone()
    }

    /// The classes of the image whose name is `class`'s (canonically, with
    /// literal suffixes kept: `U<1>` and `U<1l>` are two names), `class`
    /// among them.
    fn namesakes(&self, class: usize) -> Vec<usize> {
        let by_name = self.by_name.get_or_init(|| {
            let mut by_name: HashMap<String, Vec<usize>> = HashMap::new();
            for (index, class) in self.model.classes.iter().enumerate() {
                by_name
                    .entry(canonical_spelling(&class.name, true))
                    .or_default()
                    .push(index);
            }
            by_name
        });
        by_name
            .get(&canonical_spelling(&self.model.classes[class].name, true))
            .cloned()
            .unwrap_or_else(|| vec![class])
    }

    /// The class the method at `entry` is placed in, if any.
    /// The function a GOT slot holds: the address a dynamic relocation
    /// binds it to, in the image itself. `None` where none does, where the
    /// slot is not in `.got` or `.got.plt` (a pointer variable the program
    /// may change), or where the image cannot be read.
    fn got_function(&self, session: &Session<'_>, slot: u64) -> Option<u64> {
        self.got
            .get_or_init(|| match session.image() {
                Ok(Ok((_, image))) => image.elf_got_slots(MAX_GOT_SLOTS),
                _ => HashMap::new(),
            })
            .get(&slot)
            .copied()
    }

    fn placed_class(&self, entry: u64) -> Option<usize> {
        self.placed
            .get_or_init(|| {
                let mut placed = HashMap::new();
                for (&class, methods) in &self.methods {
                    for &(address, _) in methods {
                        placed.insert(address, class);
                    }
                }
                placed
            })
            .get(&entry)
            .copied()
    }

    /// Whether the code at `entry` serves classes of which none is a base
    /// of all the others: a body the linker folded from methods of two
    /// classes (their tables, or the symbols naming it, say so), which
    /// ties a loaded type to neither.
    fn folded(&self, entry: u64) -> bool {
        let model = &self.model;
        let named = self.named.get_or_init(|| {
            let mut named: HashMap<u64, Vec<usize>> = HashMap::new();
            for (index, class) in model.classes.iter().enumerate() {
                for &(address, _) in &class.methods {
                    named.entry(address).or_default().push(index);
                }
            }
            named
        });
        let mut classes: BTreeSet<usize> =
            named.get(&entry).into_iter().flatten().copied().collect();
        if let Some(held) = model.slot_functions.get(&entry) {
            if held.len() >= crate::classes::MAX_HELD {
                return true;
            }
            for &(table, _) in held {
                match model.vtables[table].class {
                    Some(class) => classes.insert(class),
                    None => return true,
                };
            }
        }
        classes.len() > 1
            && !classes.iter().any(|&candidate| {
                let below = model.descendants(candidate, MAX_FOLD_DESCENDANTS);
                below.len() < MAX_FOLD_DESCENDANTS
                    && classes
                        .iter()
                        .all(|other| *other == candidate || below.contains(other))
            })
    }

    /// The classes [`class_header`] considers, and the same as a set:
    /// those with methods and their bases, bases first (depth-first, the
    /// order of the model within one level).
    fn header_order(&self) -> &(Vec<usize>, HashSet<usize>) {
        self.header.get_or_init(|| {
            let model = &self.model;
            let mut order: Vec<usize> = Vec::new();
            let mut state = vec![0u8; model.classes.len()];
            // Classes with methods or with folded bodies their tables hold.
            let roots: Vec<usize> = self
                .methods
                .keys()
                .chain(self.held.keys())
                .copied()
                .collect::<BTreeSet<usize>>()
                .into_iter()
                .collect();
            for root in roots {
                let mut work = vec![(root, false, 0usize)];
                while let Some((class, done, depth)) = work.pop() {
                    if done {
                        state[class] = 2;
                        order.push(class);
                        continue;
                    }
                    if state[class] != 0 {
                        continue;
                    }
                    state[class] = 1;
                    work.push((class, true, depth));
                    if depth >= MAX_DEPTH {
                        continue;
                    }
                    let bases: Vec<usize> = model.classes[class]
                        .bases
                        .iter()
                        .filter(|base| base.direct)
                        .filter_map(|base| base.class)
                        .filter(|&base| state[base] == 0)
                        .collect();
                    for base in bases.into_iter().rev() {
                        work.push((base, false, depth + 1));
                    }
                }
            }
            let set = order.iter().copied().collect();
            (order, set)
        })
    }

    /// The code of `class`'s methods: what its own tables hold and what
    /// is placed in it.
    fn class_addresses(&self, class: usize) -> HashSet<u64> {
        let model = &self.model;
        let mut addresses: HashSet<u64> = model.classes[class]
            .vtables
            .iter()
            .flat_map(|&table| &model.vtables[table].slots)
            .filter_map(|slot| match slot {
                crate::classes::SlotTarget::Code(address) => Some(*address),
                _ => None,
            })
            .collect();
        for list in [self.methods.get(&class), self.held.get(&class)]
            .into_iter()
            .flatten()
        {
            addresses.extend(list.iter().map(|&(entry, _)| entry));
        }
        addresses.extend(model.classes[class].methods.iter().map(|&(entry, _)| entry));
        addresses
    }

    /// The accesses of the methods of `class`: those placed in it but
    /// for the ones only other classes' tables hold (`shared`), and the
    /// `shared` ones its own tables hold.
    fn methods_accesses(&self, session: &Session<'_>, class: usize) -> Accesses {
        let mut accesses = Accesses::default();
        let placed = self.methods.get(&class).map_or(&[][..], Vec::as_slice);
        let held = self.held.get(&class).map_or(&[][..], Vec::as_slice);
        if placed.len() + held.len() > MAX_CLASS_FUNCTIONS {
            return accesses;
        }
        // A method of a subobject a virtual base places is left out: that
        // offset holds only in the complete object.
        let fixed = self.fixed_offsets(class);
        let methods = placed
            .iter()
            .filter(|(entry, _)| !self.shared.contains(entry))
            .chain(held);
        for &(entry, offset) in methods {
            if !fixed.contains(&offset) {
                continue;
            }
            let Some(lines) = self.texts.lines(session, entry) else {
                continue;
            };
            let keep = |target: u64| self.runs_on(target, class);
            let got = |slot: u64| self.got_function(session, slot);
            let Some(found) = function_accesses(&lines, entry, self.register, &keep, &got) else {
                continue;
            };
            if !found.is_empty() {
                accesses.functions.insert(entry);
            }
            accesses.set.extend(found.into_iter().map(|access| Access {
                offset: access.offset + offset,
                spelling: access.spelling,
            }));
        }
        accesses
    }

    /// Whether code inlined behind a test of a vtable slot for the function
    /// `target` runs on objects of `class`: only where the function is this
    /// class's or a base's.
    fn runs_on(&self, target: u64, class: usize) -> bool {
        self.placed_class(target).is_some_and(|owner| {
            owner == class || self.bases(class).0.iter().any(|&(base, _)| base == owner)
        })
    }

    /// `layout` with the fields the function at `entry` (`lines`) accesses through
    /// `registers`, objects of `class`, in bytes no field of it has. The
    /// layout comes from the methods the model places in the class; a class
    /// the readable view gives by a guess has none of the function's own
    /// accesses. Each field says that it is this function's alone.
    fn with_own(
        &self,
        session: &Session<'_>,
        layout: Arc<Layout>,
        class: usize,
        (entry, lines): (u64, &[SourceLine]),
        registers: &[&str],
    ) -> Arc<Layout> {
        // The bytes of a base with a loaded layout get no field.
        if !layout.loaded_bases.is_empty() {
            return layout;
        }
        let keep = |target: u64| self.runs_on(target, class);
        let got = |slot: u64| self.got_function(session, slot);
        let end = |access: &Access| {
            let bytes = spelling_bytes(&access.spelling)?;
            access.offset.checked_add(i64::try_from(bytes).ok()?)
        };
        let own: BTreeSet<Access> = registers
            .iter()
            .filter_map(|register| {
                let header = parameter_header(lines, entry, register)?;
                header_accesses(lines, &header, register, &keep, &got)
            })
            .flatten()
            .filter(|access| {
                end(access).is_some_and(|end| {
                    layout.fields.iter().all(|field| {
                        end <= field.offset || field.offset + field.bytes as i64 <= access.offset
                    })
                })
            })
            .collect();
        let mut fields = select(&own, &BTreeSet::new());
        if fields.is_empty() {
            return layout;
        }
        for field in &mut fields {
            let own = "from this function's own accesses";
            field.note = Some(match &field.note {
                Some(note) => format!("{own}; {note}"),
                None => own.to_owned(),
            });
        }
        let mut layout = (*layout).clone();
        layout.fields.extend(fields);
        layout.fields.sort_by_key(|field| field.offset);
        Arc::new(layout)
    }

    /// The structure of `class`.
    fn layout(&self, session: &Session<'_>, class: usize) -> Option<Arc<Layout>> {
        slot(&self.layouts, class)
            .get_or_init(|| {
                if self
                    .methods
                    .get(&class)
                    .is_some_and(|methods| methods.len() > MAX_CLASS_FUNCTIONS)
                {
                    return None;
                }
                let model = &self.model;
                let (bases, virtual_bases) = self.bases(class);
                let mut accesses = Accesses::default();
                accesses.add_shifted(&self.own(session, class), 0);
                for &(base, offset) in &bases {
                    accesses.add_shifted(&self.own(session, base), offset);
                }
                let fixed = self.fixed_offsets(class);
                let vtables: BTreeSet<i64> = model.classes[class]
                    .vtables
                    .iter()
                    .map(|&table| model.vtables[table].offset)
                    .filter(|offset| fixed.contains(offset))
                    .collect();
                let vtable_proofs = vtable_proofs(model, class, &fixed);
                Some(Arc::new(Layout {
                    vtable_proofs,
                    loaded_bases: Vec::new(),
                    unloaded_bases: Vec::new(),
                    base_ids: bases.iter().map(|&(base, _)| base).collect(),
                    accesses: accesses
                        .set
                        .iter()
                        .filter_map(|access| {
                            Some((
                                access.offset,
                                spelling_bytes(&access.spelling)?,
                                float_spelling(&access.spelling),
                            ))
                        })
                        .collect(),
                    struct_name: self.names[class].clone(),
                    class_name: model.classes[class].name.clone(),
                    fields: select(&accesses.set, &vtables),
                    functions: accesses.functions.len(),
                    bases: bases
                        .iter()
                        .map(|&(base, offset)| (model.classes[base].name.clone(), offset))
                        .collect(),
                    virtual_bases,
                }))
            })
            .clone()
    }
}

/// Decompilation and graph artifacts of each function of a sweep, by
/// binary: what an export shows for each row.
type Pins = HashMap<u64, (String, String)>;

/// A finished sweep and what it says of each function.
///
/// The read-time layers read other functions' texts and graphs only from
/// one: what single `decompile` calls left in the store depends on what was
/// asked before, and an answer would change with it.
#[derive(Debug)]
pub(crate) struct SweepTexts {
    pub sweep_id: String,
    pins: Pins,
}

impl SweepTexts {
    /// The decompilation and graph artifacts of the function at `entry`.
    pub(crate) fn pin(&self, entry: u64) -> Option<&(String, String)> {
        self.pins.get(&entry)
    }
}

type Pinned = Mutex<Option<(String, Arc<SweepTexts>)>>;

fn pins() -> &'static Pinned {
    static PINS: OnceLock<Pinned> = OnceLock::new();
    PINS.get_or_init(Default::default)
}

/// The artifacts a sweep export shows for each function of `binary_id`:
/// methods' texts are then read from them, not looked up one by one.
pub(crate) fn use_sweep_pins(binary_id: &str, sweep_id: &str, pins_of: Pins) {
    *pins().lock().unwrap_or_else(|error| error.into_inner()) = Some((
        binary_id.to_owned(),
        Arc::new(SweepTexts {
            sweep_id: sweep_id.to_owned(),
            pins: pins_of,
        }),
    ));
}

/// Drops what [`use_sweep_pins`] registered for `binary_id`.
pub(crate) fn forget_sweep_pins(binary_id: &str) {
    let mut pins = pins().lock().unwrap_or_else(|error| error.into_inner());
    if pins.as_ref().is_some_and(|(pinned, _)| pinned == binary_id) {
        *pins = None;
    }
}

/// The finished sweep the layers of `session` read other functions from:
/// the exported one during an export, else the newest finished one, so
/// that `decompile` shows what that sweep's export shows. `None` when the
/// store has no finished sweep: other functions are then not read.
pub(crate) fn sweep_texts(session: &Session<'_>) -> Option<Arc<SweepTexts>> {
    let registered = pins()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .as_ref()
        .filter(|(binary_id, _)| binary_id == session.binary_id)
        .map(|(_, texts)| texts.clone());
    registered.or_else(|| {
        session
            .sweep_texts
            .get_or_init(|| latest_sweep_texts(session))
            .clone()
    })
}

/// Sweeps of one binary tried, newest first, for [`latest_sweep_texts`].
const MAX_SWEEPS_TRIED: usize = 3;
/// Sweeps whose artifacts one process keeps.
const MAX_KEPT_SWEEPS: usize = 4;

/// The newest finished sweep of the session's binary in its store. A
/// finished sweep's artifacts are read once per process; one still running
/// is looked at again for the next answer.
fn latest_sweep_texts(session: &Session<'_>) -> Option<Arc<SweepTexts>> {
    type Kept = Mutex<Vec<(std::path::PathBuf, Arc<SweepTexts>)>>;
    static KEPT: OnceLock<Kept> = OnceLock::new();
    let directory = session.root.join("sweeps").join(session.binary_id);
    let mut sweeps: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(&directory)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name().into_string().ok()?;
            let modified = entry
                .path()
                .join("manifest.json")
                .metadata()
                .ok()?
                .modified()
                .ok()?;
            Some((modified, name))
        })
        .collect();
    sweeps.sort_by(|a, b| b.cmp(a));
    let kept = KEPT.get_or_init(Default::default);
    let known = |path: &std::path::Path| {
        kept.lock()
            .unwrap_or_else(|error| error.into_inner())
            .iter()
            .find(|(of, _)| of == path)
            .map(|(_, texts)| texts.clone())
    };
    sweeps
        .into_iter()
        .filter(|(_, sweep_id)| {
            known(&directory.join(sweep_id)).is_some()
                || crate::sweep::is_current_sweep(session.root, session.binary_id, sweep_id)
        })
        .take(MAX_SWEEPS_TRIED)
        .find_map(|(_, sweep_id)| {
            let path = directory.join(&sweep_id);
            if let Some(texts) = known(&path) {
                return Some(texts);
            }
            let pins = crate::sweep::sweep_pins(session.root, session.binary_id, &sweep_id)
                .ok()
                .flatten()
                .filter(|pins| !pins.is_empty())?;
            let texts = Arc::new(SweepTexts { sweep_id, pins });
            let mut kept = kept.lock().unwrap_or_else(|error| error.into_inner());
            if kept.len() >= MAX_KEPT_SWEEPS {
                kept.remove(0);
            }
            kept.push((path, texts.clone()));
            Some(texts)
        })
}

/// What an answer's JSON says of where other functions were read from.
pub(crate) fn other_functions(session: &Session<'_>) -> Value {
    match sweep_texts(session) {
        Some(texts) => json!({"sweep_id": texts.sweep_id}),
        None => json!("not read: the store has no finished sweep of this binary"),
    }
}

/// The function texts one [`Family`] reads its accesses from.
#[derive(Clone)]
enum Texts {
    /// A finished sweep's, of every function.
    Sweep(Arc<SweepTexts>),
    /// Without one, only the function the answer shows: its address and
    /// its decompilation and graph artifacts.
    Shown(u64, Option<(String, String)>),
}

impl Texts {
    fn of(session: &Session<'_>, shown: u64) -> Self {
        match sweep_texts(session) {
            Some(texts) => Self::Sweep(texts),
            None => Self::Shown(shown, shown_pin(session, shown)),
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Sweep(a), Self::Sweep(b)) => Arc::ptr_eq(a, b),
            (Self::Shown(a, pin), Self::Shown(b, other)) => a == b && pin == other,
            _ => false,
        }
    }

    /// The stored lines of the function at `entry`, when it is one of these.
    fn lines(&self, session: &Session<'_>, entry: u64) -> Option<Vec<SourceLine>> {
        let (artifact, graph) = match self {
            Self::Sweep(texts) => texts.pin(entry)?,
            Self::Shown(shown, pin) if *shown == entry => pin.as_ref()?,
            Self::Shown(..) => return None,
        };
        pinned_lines(session, entry, artifact, graph).map(|(_, lines)| lines)
    }
}

/// The decompilation and graph artifacts of the text shown for the
/// function at `entry` itself: the sweep's, else the store's current ones.
pub(crate) fn shown_pin(session: &Session<'_>, entry: u64) -> Option<(String, String)> {
    match sweep_texts(session) {
        Some(texts) => texts.pin(entry).cloned(),
        None => crate::lookup::stored_current(session.root, session.binary_id, entry).ok()?,
    }
}

/// The lines of decompilation `artifact` of the function at `entry`.
pub(crate) fn pinned_lines(
    session: &Session<'_>,
    entry: u64,
    artifact: &str,
    graph: &str,
) -> Option<(crate::decompile::DecompilationStatus, Vec<SourceLine>)> {
    let (summary, _, lines) = crate::decomp_store::read_pseudocode_source_lines(
        session.root,
        session.binary_id,
        entry,
        artifact,
        Some(graph),
    )
    .ok()?;
    Some((summary.status, lines))
}

/// Whether the definition shown before a method holds every field of its
/// class rather than only those the method uses.
static FULL_DEFINITIONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Show the whole structure of the class of `this` before each method
/// (`zword decompile --class-definition`), not only the fields the method
/// uses.
pub fn show_full_definitions(full: bool) {
    FULL_DEFINITIONS.store(full, std::sync::atomic::Ordering::Relaxed);
}

/// The text an access is shown as, and the field it names.
fn access_text(
    layout: &Layout,
    access: &Access,
    address: bool,
    name: &str,
) -> (String, Option<usize>) {
    let spelling = &access.spelling;
    let pointer = if spelling.ends_with('*') {
        format!("{spelling}*")
    } else {
        format!("{spelling} *")
    };
    let star = if address { "" } else { "*" };
    let exact = layout
        .fields
        .iter()
        .position(|field| field.offset == access.offset);
    if let Some(index) = exact
        && layout.fields[index].touched
    {
        let field = &layout.fields[index];
        return (
            format!("{star}({pointer})&{name}->{}", field.name()),
            Some(index),
        );
    }
    if let Some(index) = exact {
        let field = &layout.fields[index];
        let bytes = spelling_bytes(spelling);
        let text = match field.members.iter().find(|member| member.ty == *spelling) {
            Some(member) => {
                let amp = if address { "&" } else { "" };
                format!("{amp}{name}->{}", member.name)
            }
            None => {
                let member = field
                    .members
                    .iter()
                    .find(|member| Some(member.bytes) == bytes)
                    .unwrap_or(&field.members[0]);
                format!("{star}({pointer})&{name}->{}", member.name)
            }
        };
        return (text, Some(index));
    }
    let inside = layout.fields.iter().position(|field| {
        field.offset < access.offset && access.offset < field.offset + field.bytes as i64
    });
    if let Some(index) = inside {
        let field = &layout.fields[index];
        let text = format!(
            "{star}({pointer})((uint8_t *)&{name}->{} + {})",
            field.name(),
            access.offset - field.offset
        );
        return (text, Some(index));
    }
    let offset = if access.offset < 0 {
        format!("- {:#x}", access.offset.unsigned_abs())
    } else {
        format!("+ {:#x}", access.offset)
    };
    (
        format!("{star}({pointer})((uint8_t *){name} {offset})"),
        None,
    )
}

/// Whether text that follows an expression applies a postfix operator to
/// it.
fn postfix_follows(after: &str) -> bool {
    after.starts_with(['[', '(', '.'])
        || after.starts_with("->")
        || after.starts_with("++")
        || after.starts_with("--")
}

/// The definition lines of `layout` showing the fields at `used`, or every
/// field when `full`.
fn definition(
    layout: &Layout,
    annotated: &BTreeMap<i64, String>,
    used: &BTreeSet<usize>,
    full: bool,
) -> Vec<String> {
    let all: BTreeSet<usize>;
    let used = if full {
        all = (0..layout.fields.len()).collect();
        &all
    } else {
        used
    };
    let shown = if full {
        format!("all {} fields known", layout.fields.len())
    } else {
        format!("fields this function uses, {} known", layout.fields.len())
    };
    let mut about = format!(
        "// {}: {} (inferred from the accesses through `this` of {} function{}; {shown}",
        layout.struct_name,
        layout.class_name,
        layout.functions,
        if layout.functions == 1 { "" } else { "s" },
    );
    if !layout.bases.is_empty() {
        let bases: Vec<String> = layout
            .bases
            .iter()
            .map(|(name, offset)| {
                if layout.loaded_bases.contains(name) {
                    format!("{name} at {offset:#x}, its layout loaded")
                } else if let Some((_, why)) =
                    layout.unloaded_bases.iter().find(|(base, _)| base == name)
                {
                    format!("{name} at {offset:#x} ({why})")
                } else {
                    format!("{name} at {offset:#x}")
                }
            })
            .collect();
        about.push_str(&format!("; bases: {}", bases.join(", ")));
    }
    if !layout.virtual_bases.is_empty() {
        about.push_str(&format!(
            "; virtual bases not laid out: {}",
            layout.virtual_bases.join(", ")
        ));
    }
    about.push(')');
    // No field of it used here: declared, not defined.
    if used.is_empty() {
        return vec![about, format!("struct {};", layout.struct_name)];
    }
    let mut lines = vec![about, format!("struct {} {{", layout.struct_name)];
    let mut at = 0i64;
    for &index in used {
        let field = &layout.fields[index];
        if field.offset > at {
            let gap = (field.offset - at) as u64;
            let size = if gap < 10 {
                gap.to_string()
            } else {
                format!("{gap:#x}")
            };
            lines.push(format!("    uint8_t pad_{at:x}[{size}];"));
        }
        let declare = |member: &Member| {
            let space = if member.ty.ends_with('*') { "" } else { " " };
            format!("{}{space}{};", member.ty, member.name)
        };
        let vtable = field
            .members
            .first()
            .is_some_and(|member| member.name.starts_with("vftable"));
        let given = match (
            layout.vtable_proofs.get(&field.offset),
            annotated.get(&field.offset),
        ) {
            _ if !vtable => None,
            (Some(VtableProof::Proven), _) => Some(":".to_owned()),
            (_, Some(who)) => Some(format!(" given annotation {who}:")),
            _ => None,
        };
        let proven = given.map(|given| {
            format!(
                "vtable pointer (proven{given} the RTTI of {} places one at {:#x})",
                layout.class_name, field.offset
            )
        });
        let note = match (proven, &field.note) {
            (Some(proven), Some(note)) => format!("  // {proven}; {note}"),
            (Some(proven), None) => format!("  // {proven}"),
            (None, Some(note)) => format!("  // {note}"),
            (None, None) => String::new(),
        };
        if field.touched {
            let size = if field.bytes < 10 {
                field.bytes.to_string()
            } else {
                format!("{:#x}", field.bytes)
            };
            lines.push(format!("    uint8_t {}[{size}];{note}", field.name()));
        } else if let [member] = field.members.as_slice() {
            lines.push(format!("    {}{note}", declare(member)));
        } else {
            lines.push(format!("    union {{{note}"));
            for member in &field.members {
                lines.push(format!("        {}", declare(member)));
            }
            lines.push("    };".to_owned());
        }
        at = field.offset + field.bytes as i64;
    }
    lines.push("};".to_owned());
    lines
}

/// The structure names the definitions of `texts[..end]` declare, and the
/// lines of each definition.
fn local_definitions(texts: &[String], end: usize) -> Vec<(String, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut position = 0;
    while position < end {
        if let Some(name) = texts[position]
            .strip_prefix("struct ")
            .and_then(|rest| rest.strip_suffix(" {"))
            .filter(|name| name.starts_with("s_"))
            && let Some(length) = texts[position..end].iter().position(|text| text == "};")
        {
            out.push((name.to_owned(), position..position + length + 1));
            position += length + 1;
            continue;
        }
        position += 1;
    }
    out
}

/// Whether `text` names the identifier `name`.
fn names(text: &str, name: &str) -> bool {
    text.match_indices(name).any(|(at, _)| {
        !text[..at].bytes().next_back().is_some_and(ident_byte)
            && !text[at + name.len()..]
                .bytes()
                .next()
                .is_some_and(ident_byte)
    })
}

/// The structure the classes header ([`class_header`]) defines for
/// `class` (`Class_<name>`) as the answer that shows the function at
/// `shown` reads it, or why it defines none: `Err(Some(name))`
/// where the loaded type `name` gives its layout, `Err(None)` where the
/// header lays out no structure for it or only declares one without
/// fields. `None` without a class family.
pub(crate) fn header_struct(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &Arc<ClassModel>,
    class: usize,
    shown: u64,
) -> Option<Result<String, Option<String>>> {
    let family = family(session, index, model, shown)?;
    if !family.header_order().1.contains(&class) {
        return Some(Err(None));
    }
    if let Some(Loaded::Fits(known)) = class_loaded(session, &family, class) {
        return Some(Err(Some(known.name)));
    }
    // A layout without a field is only declared there (`struct X;`).
    if shown_layout(session, &family, class).is_none_or(|layout| layout.fields.is_empty()) {
        return Some(Err(None));
    }
    Some(family.names.get(class).cloned().ok_or(None))
}

/// The register [`apply`] shows as `this` of a class in the function at
/// `entry` whose whole text is `lines`.
pub(crate) fn class_register(
    session: &Session<'_>,
    entry: u64,
    lines: &[SourceLine],
) -> Option<&'static str> {
    if ["rcx", "rdi"]
        .iter()
        .all(|register| header(lines, entry, register).is_none())
    {
        return None;
    }
    let (index, model) = super::tools::prepared(session, false).ok()?.ok()?;
    if model.is_empty() {
        return None;
    }
    let (class, offset) = function_class(&model, &index, entry)?;
    if offset != 0 {
        return None;
    }
    let family = family(session, &index, &model, entry)?;
    // A class the loaded types lay out is left to the types layer.
    if matches!(class_loaded(session, &family, class), Some(Loaded::Fits(_))) {
        return None;
    }
    let register = family.register;
    header(lines, entry, register)?;
    Some(register)
}

/// A parameter the layer declares as a pointer to a class's structure.
struct Typing {
    register: &'static str,
    /// The name the text gives it: `this`, or the register's.
    name: &'static str,
    class: usize,
    /// The `--readable` guess that chose the class, if one did.
    guess: Option<Candidate>,
}

/// Candidate classes of a function several unrelated classes' vtables
/// hold whose layouts a `--readable` guess compares.
const MAX_GUESSED_CANDIDATES: usize = 16;

/// Show the fields the function at `entry` uses through `this` as members
/// of its class's structure, in `texts` (the shown text of the stored
/// `lines`, the whole function). The rows of `classes.fields`, with the
/// definition lines the text prints before the function.
///
/// `before` is the text the other layers showed, before this layer's
/// changes: a parameter whose type they changed keeps it.
///
/// Without guesses only a proven `this` is typed: the class
/// [`virtual_calls::proven_vtable_class`] gives at offset 0.
///
/// With `readable` (the `--readable` view, `crate::decompile::guesses`),
/// it also makes guesses, each marked `/*~*/` after the parameter:
/// `this` of a function the model places in a class without proof (its
/// class, [`function_class`]), `this` of a function the model places in no
/// class, when it stores the vtables of classes at offset 0 of it (the
/// class every other one stored is a base of) or when the vtables of
/// several unrelated classes hold it (the one whose fields more of its
/// accesses fit than any other's; the others stay in the declaration's
/// comment), and each parameter of `readable` (its number, from 1, and the
/// class every caller passes an object of, at offset 0). The answer's
/// `readable` counts them.
pub(super) fn apply(
    session: &Session<'_>,
    entry: u64,
    lines: &[SourceLine],
    texts: &mut [String],
    changed: &mut BTreeSet<usize>,
    hide_unused: bool,
    before: &[String],
    readable: Option<&[(u32, String)]>,
) -> Option<Value> {
    if texts.len() != lines.len() {
        return None;
    }
    let parameters: Vec<(u32, &str, Candidate)> = readable
        .unwrap_or_default()
        .iter()
        .map(|(parameter, class)| (*parameter, class.as_str(), Candidate::ParameterClass))
        .collect();
    // Only a function whose first parameter is the register of `this`, or
    // with parameters to type, needs the class model.
    if parameters.is_empty()
        && ["rcx", "rdi"]
            .iter()
            .all(|register| header(lines, entry, register).is_none())
    {
        return None;
    }
    let (index, model) = super::tools::prepared(session, false).ok()?.ok()?;
    if model.is_empty() {
        return None;
    }
    let (index, model) = (index.as_ref(), &model);
    let family = family(session, index, model, entry)?;
    let register = family.register;
    let mut typings = Vec::new();
    if header(lines, entry, register).is_some() {
        if let Some((class, 0)) = virtual_calls::proven_vtable_class(model, entry).or_else(|| {
            virtual_calls::annotated_vtable_class(session, model, entry)
                .map(|(class, offset, _)| (class, offset))
        }) {
            typings.push(Typing {
                register,
                name: "this",
                class,
                guess: None,
            });
        } else if readable.is_some() {
            let guessed = match function_class(model, index, entry) {
                Some((class, 0)) => Some((class, Candidate::InferredThis)),
                Some(_) => None,
                None => guessed_this(session, &family, model, index, entry, lines, register),
            };
            if let Some((class, guess)) = guessed {
                typings.push(Typing {
                    register,
                    name: "this",
                    class,
                    guess: Some(guess),
                });
            }
        }
    }
    let registers: &[&'static str] = match (model.architecture.as_str(), model.format.as_str()) {
        ("x86_64", "pe") => &["rcx", "rdx", "r8", "r9"],
        ("x86_64", _) => &["rdi", "rsi", "rdx", "rcx", "r8", "r9"],
        _ => &[],
    };
    for (parameter, class_name, guess) in parameters {
        let Some(&register) = (parameter as usize)
            .checked_sub(1)
            .and_then(|at| registers.get(at))
        else {
            continue;
        };
        if typings.iter().any(|typing| typing.register == register) {
            continue;
        }
        let Some(class) = model.class(class_name) else {
            continue;
        };
        typings.push(Typing {
            register,
            name: register,
            class,
            guess: Some(guess),
        });
    }
    // Without guesses, a `this` the layer cannot type leaves the text as
    // it is; another parameter it cannot type is left as it is.
    let strict = readable.is_none();
    let mut classes: Vec<(usize, Arc<Layout>, BTreeSet<usize>)> = Vec::new();
    // The layouts with what this function alone accesses, by class.
    let mut own_layouts: HashMap<usize, Arc<Layout>> = HashMap::new();
    let mut this_layout = None;
    let mut declaration = None;
    let mut accesses = 0usize;
    let mut guesses = Guesses::default();
    let mut guessed = Vec::new();
    let mut kept = Vec::new();
    let mut known = Vec::new();
    let mut unloaded = Vec::new();
    let mut loaded_lines = Vec::new();
    for typing in &typings {
        // A class whose layout the loaded types give (debug information,
        // a types-only import, a declared type) gets no inferred one; one
        // a loaded type of its name does not fit keeps its inferred one,
        // and the text says why.
        let class_name = &model.classes[typing.class].name;
        let loaded = class_loaded(session, &family, typing.class);
        if let Some(loaded) = &loaded {
            let line = loaded.line(class_name);
            if !loaded_lines.contains(&line) {
                loaded_lines.push(line.clone());
                match loaded {
                    Loaded::Fits(fits) => known.push(json!({
                        "class": class_name,
                        "type": fits.name,
                        "source": fits.source,
                    })),
                    _ => unloaded.push(json!({"class": class_name, "line": line})),
                }
            }
        }
        if let Some(Loaded::Fits(_)) = loaded {
            continue;
        }
        let header = if typing.name == "this" {
            header(lines, entry, typing.register)
        } else {
            parameter_header(lines, entry, typing.register)
        };
        // A type another layer gave the parameter (a saved signature or
        // variable type) is the user's statement: it is kept.
        if stated_variable(session, entry, typing.register)
            || header
                .as_ref()
                .is_some_and(|header| retyped(lines, before, header.line, typing.register))
        {
            kept.push(typing.register);
            continue;
        }
        let done = header.as_ref().and_then(|header| {
            let layout = match own_layouts.get(&typing.class) {
                Some(layout) => Arc::clone(layout),
                None => {
                    let layout = shown_layout(session, &family, typing.class)?;
                    let registers: Vec<&str> = typings
                        .iter()
                        .filter(|other| other.class == typing.class)
                        .map(|other| other.register)
                        .collect();
                    if strict {
                        layout
                    } else {
                        let function = (entry, lines);
                        family.with_own(session, layout, typing.class, function, &registers)
                    }
                }
            };
            own_layouts.insert(typing.class, Arc::clone(&layout));
            let done = rewrite(lines, texts, changed, header, typing, &layout)?;
            Some((layout, done))
        });
        let Some((layout, (used, count))) = done else {
            if strict && typing.name == "this" {
                return None;
            }
            continue;
        };
        declaration = header.map(|header| header.line);
        accesses += count;
        if typing.name == "this" {
            this_layout = Some((layout.clone(), used.len()));
        }
        if let Some(guess) = typing.guess {
            guesses.add(guess, 1);
            guessed.push(json!({
                "parameter": typing.register,
                "struct": layout.struct_name,
                "class": layout.class_name,
                "guess": guess.key(),
            }));
        }
        match classes
            .iter_mut()
            .find(|(class, ..)| *class == typing.class)
        {
            Some((_, _, known)) => known.extend(used),
            None => classes.push((typing.class, layout, used)),
        }
    }
    let Some(declaration) = declaration else {
        return (!known.is_empty()).then(|| {
            json!({
                "accesses": 0,
                "definition": loaded_lines,
                "known_layouts": known,
                "inferred": true,
                "note": NOTE,
            })
        });
    };
    let hidden = if hide_unused {
        hide_unused_structures(texts, declaration, changed)
    } else {
        0
    };
    let full = FULL_DEFINITIONS.load(std::sync::atomic::Ordering::Relaxed);
    let mut lines_before = loaded_lines;
    for (_, layout, used) in &classes {
        let annotated = annotated_vtables(session, layout);
        lines_before.extend(definition(layout, &annotated, used, full));
    }
    let mut value = match this_layout {
        Some((layout, used)) => json!({
            "struct": layout.struct_name,
            "class": layout.class_name,
            "fields_known": layout.fields.len(),
            "fields_used": used,
            "accesses": accesses,
            "functions": layout.functions,
            "hidden_lines": hidden,
            "definition": lines_before,
            "inferred": true,
            "note": NOTE,
        }),
        None => json!({
            "accesses": accesses,
            "hidden_lines": hidden,
            "definition": lines_before,
            "inferred": true,
            "note": NOTE,
        }),
    };
    value["other_functions"] = other_functions(session);
    if guesses.total() > 0 {
        value["readable"] = guesses.candidates_json();
        value["guessed"] = json!(guessed);
    }
    if !kept.is_empty() {
        value["kept_stated_types"] = json!(kept);
    }
    if !known.is_empty() {
        value["known_layouts"] = json!(known);
    }
    if !unloaded.is_empty() {
        value["loaded_types_not_used"] = json!(unloaded);
    }
    Some(value)
}

/// The loaded struct and union types with a layout by [`canonical_name`].
type KnownLayouts = HashMap<String, Vec<KnownLayout>>;

/// A loaded type's name, kind, source and size.
#[derive(Debug, Clone)]
pub(crate) struct KnownLayout {
    pub name: String,
    /// The type as its member functions' linkage names spell it, when the
    /// loaded type records one.
    pub identity: Option<String>,
    /// The addresses of its member functions' code, from a debug file of
    /// this binary.
    pub addresses: Vec<u64>,
    pub kind: crate::types::model::DefKind,
    pub source: &'static str,
    pub size: u64,
}

/// What the loaded types say of a class's layout.
#[derive(Debug, Clone)]
pub(crate) enum Loaded {
    /// The one loaded type of its name, and it fits every access the
    /// class's methods make.
    Fits(KnownLayout),
    /// The one loaded type of its name, which an access contradicts (the
    /// reason).
    Misfit(KnownLayout, String),
    /// Several loaded types of its name (a debug file that defines two
    /// types of one name keeps the second as `Name#2`): none is chosen.
    Ambiguous(Vec<String>),
    /// The one loaded type of its name, which its member functions' linkage
    /// names show is another type (`U<1>` that is `U<1l>`).
    Other(KnownLayout, String),
    /// The one loaded type of its name, whose name has a template argument
    /// literal whose type it does not say (the debug information writes
    /// `U<1>` for `U<1l>`), and no member function's linkage name to tell.
    Unconfirmed(KnownLayout),
    /// Loaded types of its name, none of which its member functions'
    /// addresses tie to this class, where several classes of the image
    /// share the name (`count`) or the name has internal linkage; `true`
    /// when one would but for an address another class's code shares.
    Untied(Vec<String>, usize, bool),
}

impl Loaded {
    /// The line the text prints for it, about the class `class`.
    fn line(&self, class: &str) -> String {
        match self {
            Loaded::Fits(known) => format!(
                "// {class}: the loaded type {} gives its layout ({}); no structure is inferred",
                known.name, known.source
            ),
            Loaded::Misfit(known, why) => format!(
                "// {class}: the loaded type {} ({}) does not fit: {why}; its structure is inferred",
                known.name, known.source
            ),
            Loaded::Ambiguous(names) => format!(
                "// {class}: the loaded types {} share its name; neither is chosen, and its \
                 structure is inferred",
                names.join(", ")
            ),
            Loaded::Other(known, other) => format!(
                "// {class}: the loaded type {} ({}) is {other}, as its member functions' \
                 linkage names spell it; its structure is inferred",
                known.name, known.source
            ),
            Loaded::Untied(names, count, shared) => {
                let why = if *count > 1 {
                    format!("{count} classes of the image have its name")
                } else {
                    "its name has internal linkage, so another unit may define another class of \
                     it"
                    .to_owned()
                };
                let names = names.join(", ");
                let tie = if *shared {
                    format!(
                        "the code of a member function of the loaded type {names} is also another \
                         class's (one of that name, or a body the linker folded), so its \
                         addresses do not tie it to this one"
                    )
                } else {
                    format!(
                        "the addresses of the member functions of the loaded type {names} do not \
                         tie it to this one"
                    )
                };
                format!("// {class}: {why}, and {tie}; its structure is inferred")
            }
            Loaded::Unconfirmed(known) => format!(
                "// {class}: the loaded type {} ({}) does not say the types of its template \
                 arguments, so it may be another instance; its structure is inferred",
                known.name, known.source
            ),
        }
    }
}

/// The loaded types whose [`canonical_name`] is that of `class_name`; none
/// where the answer does not show annotations. Declarations without a
/// layout (`struct S;`) are left out.
fn loaded_types(session: &Session<'_>, class_name: &str) -> Vec<KnownLayout> {
    if !session.annotations_shown.get() || !session.types_shown.get() {
        return Vec::new();
    }
    let Ok(set) = crate::annotations::load(session.root, session.binary_id) else {
        return Vec::new();
    };
    let known = set.memo("classes.known_layouts", || {
        let mut known = KnownLayouts::new();
        for (kind, kind_name) in [
            (
                crate::types::model::DefKind::Struct,
                crate::types::store::STRUCT,
            ),
            (
                crate::types::model::DefKind::Union,
                crate::types::store::UNION,
            ),
        ] {
            for (name, entry) in set.kind(kind_name) {
                let value = crate::types::store::unpack(&entry.value);
                let Some(size) = value["size"].as_u64() else {
                    continue;
                };
                if value["declaration_only"] == true {
                    continue;
                }
                let source = crate::types::store::provenance(&set, &entry.value);
                let identity = value["member_linkage"]
                    .as_str()
                    .and_then(crate::classes::demangle::itanium_symbol)
                    .and_then(|symbol| symbol.scope);
                // A linker that drops a folded or unused function's code
                // writes a tombstone (0, or all ones) for its address in the
                // debug information: no code is there.
                let addresses = if value["forced"] == true {
                    Vec::new()
                } else {
                    crate::types::store::member_addresses(&value)
                        .into_iter()
                        .filter(|&address| address != 0 && address < u64::MAX - 1)
                        .collect()
                };
                known
                    .entry(canonical_name(name))
                    .or_default()
                    .push(KnownLayout {
                        name: name.to_owned(),
                        identity,
                        addresses,
                        kind,
                        source,
                        size,
                    });
            }
        }
        known
    });
    known
        .get(&canonical_name(class_name))
        .cloned()
        .unwrap_or_default()
}

/// The loaded structures that are classes of the image.
#[derive(Default)]
struct ClassTypes {
    /// By the address the class's objects begin with.
    tables: HashMap<u64, String>,
    /// By the address of its type information; None where two classes share
    /// one.
    described: HashMap<u64, Option<String>>,
}

/// The classes of the image that are one loaded structure each, by the name
/// their type information gives; none where another class or another type has
/// the name.
fn class_types(session: &Session<'_>) -> Option<std::sync::Arc<ClassTypes>> {
    if !session.annotations_shown.get() || !session.types_shown.get() {
        return None;
    }
    let (_, model) = super::tools::prepared(session, false).ok()?.ok()?;
    let set = crate::annotations::load(session.root, session.binary_id).ok()?;
    Some(set.memo("classes.class_types", || {
        let mut classes: HashMap<&str, usize> = HashMap::new();
        for class in &model.classes {
            *classes.entry(class.name.as_str()).or_default() += 1;
        }
        let types: Vec<Option<String>> = model
            .classes
            .iter()
            .map(|class| {
                if !class.demangled
                    || class.source.inferred()
                    || internal_linkage(&class.name)
                    || classes[class.name.as_str()] != 1
                {
                    return None;
                }
                let mut found = loaded_types(session, &class.name).into_iter();
                let (Some(known), None) = (found.next(), found.next()) else {
                    return None;
                };
                let exact = canonical_spelling(&class.name, true);
                let named = |name: &str| canonical_spelling(name, true) == exact;
                (known.kind == crate::types::model::DefKind::Struct
                    && known.identity.as_deref().is_none_or(named)
                    && (!has_literal(&class.name) || named(&known.name)))
                .then_some(known.name)
            })
            .collect();
        let mut out = ClassTypes::default();
        for table in &model.vtables {
            if table.offset == 0
                && !table.source.inferred()
                && let Some(name) = table.class.and_then(|class| types[class].clone())
            {
                out.tables.insert(table.address, name);
            }
        }
        for (class, name) in model.classes.iter().zip(&types) {
            if let Some(at) = class.type_info {
                out.described
                    .entry(at)
                    .and_modify(|known| *known = None)
                    .or_insert_with(|| name.clone());
            }
        }
        out
    }))
}

/// The loaded structure whose objects begin with the address of the table at
/// `address`: the class the type information before the table names. The
/// table a base's constructor gives an object of a derived class while it
/// runs is the base's too.
pub(crate) fn type_of_table(session: &Session<'_>, address: u64) -> Option<String> {
    class_types(session)?.tables.get(&address).cloned()
}

/// The loaded structure a call of the runtime's `dynamic_cast` with the
/// addresses of `globals` returns a pointer to: the last of the two classes
/// whose type information it is given
/// (`__RTDynamicCast(p, 0, &from, &to, 0)`, `__dynamic_cast(p, &from, &to, n)`).
pub(crate) fn type_converted_to(session: &Session<'_>, globals: &[Option<u64>]) -> Option<String> {
    let mut given = globals.iter().flatten();
    let (Some(_), Some(to), None) = (given.next(), given.next(), given.next()) else {
        return None;
    };
    class_types(session)?.described.get(to).cloned()?
}

/// The loaded type that may be the class `class_name`, or what the text
/// says instead (`Err`), before its accesses are compared with it; None
/// when no loaded type has its name.
///
/// A loaded type whose member functions' linkage names spell another type
/// is not the class. Of the rest, one spelled as the class is chosen; else
/// one alone, unless its name has a template argument literal: the debug
/// information writes `U<1>` for `U<1l>` too, so without the spelling the
/// type of that literal, and so the instance, is unknown.
fn chosen_type(
    session: &Session<'_>,
    family: &Family,
    class: usize,
) -> Option<Result<KnownLayout, Loaded>> {
    let class_name = &family.model.classes[class].name;
    let mut found = loaded_types(session, class_name);
    // The debug information names a class with ABI tags (`T[abi:x]`)
    // without them: of the loaded types of the plain name, only one whose
    // member functions' linkage names spell the tagged name is the class.
    if found.is_empty()
        && let Some(plain) = without_abi_tags(class_name)
    {
        let exact = canonical_spelling(class_name, true);
        found = loaded_types(session, &plain)
            .into_iter()
            .filter(|known| {
                known
                    .identity
                    .as_deref()
                    .is_some_and(|identity| canonical_spelling(identity, true) == exact)
            })
            .collect();
    }
    if found.is_empty() {
        return None;
    }
    // A name several classes of the image have (two units' classes of an
    // anonymous namespace mangle alike), or one with internal linkage
    // that another unit may define again: only a loaded type whose member
    // functions' code is this class's and no namesake's is chosen.
    //
    // One of its addresses that is also a namesake's, that another loaded
    // type of the name also gives (the linker folded the two types'
    // methods into one body), or a body the linker folded from two
    // classes' methods, ties it to no class: the other definition's code
    // may be the one at that address.
    let namesakes = family.namesakes(class);
    if namesakes.len() > 1 || internal_linkage(class_name) {
        let mine = family.class_addresses(class);
        let others: HashSet<u64> = namesakes
            .iter()
            .filter(|&&other| other != class)
            .flat_map(|&other| family.class_addresses(other))
            .collect();
        // How many loaded types of the name give each address.
        let mut given: HashMap<u64, usize> = HashMap::new();
        for known in &found {
            let mut seen: HashSet<u64> = HashSet::new();
            for &address in &known.addresses {
                if seen.insert(address) {
                    *given.entry(address).or_default() += 1;
                }
            }
        }
        // A body the tables of every class of the name hold (a trivial
        // destructor the linker folded for all of them) is each class's
        // alike: it neither ties a loaded type nor keeps one from tying.
        let model = &family.model;
        let common = |address: u64| {
            namesakes.len() > 1
                && model.slot_functions.get(&address).is_some_and(|held| {
                    namesakes.iter().all(|&namesake| {
                        held.iter()
                            .any(|&(table, _)| model.vtables[table].class == Some(namesake))
                    })
                })
        };
        let mut shared = false;
        let tied: Vec<KnownLayout> = found
            .iter()
            .filter(|known| {
                let telling = || known.addresses.iter().copied().filter(|&a| !common(a));
                let ours = telling().any(|address| mine.contains(&address));
                let theirs = telling().any(|address| {
                    others.contains(&address)
                        || given.get(&address).is_some_and(|&count| count > 1)
                        || family.folded(address)
                });
                shared |= ours && theirs;
                ours && !theirs
            })
            .cloned()
            .collect();
        let mut names: Vec<String> = found.iter().map(|known| known.name.clone()).collect();
        names.sort();
        return Some(match tied.as_slice() {
            [one] => Ok(one.clone()),
            [] => Err(Loaded::Untied(names, namesakes.len(), shared)),
            _ => Err(Loaded::Ambiguous(names)),
        });
    }
    let exact = canonical_spelling(class_name, true);
    let (spelled, rest): (Vec<KnownLayout>, Vec<KnownLayout>) =
        found.iter().cloned().partition(|known| {
            known
                .identity
                .as_deref()
                .is_some_and(|identity| canonical_spelling(identity, true) == exact)
        });
    if let [one] = spelled.as_slice() {
        return Some(Ok(one.clone()));
    }
    let names = |list: &[KnownLayout]| {
        let mut names: Vec<String> = list.iter().map(|known| known.name.clone()).collect();
        names.sort();
        names
    };
    if spelled.len() > 1 {
        return Some(Err(Loaded::Ambiguous(names(&spelled))));
    }
    let unspelled: Vec<KnownLayout> = rest
        .iter()
        .filter(|known| known.identity.is_none())
        .cloned()
        .collect();
    match unspelled.as_slice() {
        [] => {
            let other = rest.first()?.clone();
            let identity = other.identity.clone().unwrap_or_default();
            Some(Err(Loaded::Other(other, identity)))
        }
        [one] if has_literal(&one.name) || has_literal(class_name) => {
            Some(Err(Loaded::Unconfirmed(one.clone())))
        }
        [one] => Some(Ok(one.clone())),
        _ => Some(Err(Loaded::Ambiguous(names(&unspelled)))),
    }
}

/// What the loaded types say of the layout of `class_name`, whose methods
/// make `accesses` (offset, bytes and whether a float is accessed) through
/// `this`: None when no loaded type has its name.
fn loaded_layout(
    session: &Session<'_>,
    family: &Family,
    class: usize,
    accesses: &[(i64, u64, bool)],
) -> Option<Loaded> {
    let known = match chosen_type(session, family, class)? {
        Ok(known) => known,
        Err(loaded) => return Some(loaded),
    };
    Some(match misfit(session, &known, accesses) {
        Some(why) => Loaded::Misfit(known, why),
        None => Loaded::Fits(known),
    })
}

/// [`loaded_layout`] for the class `class` of `family`, with the accesses
/// its structure comes from.
fn class_loaded(session: &Session<'_>, family: &Family, class: usize) -> Option<Loaded> {
    let revision = types_revision(session)?;
    if let Ok(cache) = family.loaded.lock()
        && cache.0 == revision
        && let Some(known) = cache.1.get(&class)
    {
        return known.clone();
    }
    let accesses = family
        .layout(session, class)
        .map(|layout| layout.accesses.clone())
        .unwrap_or_default();
    let loaded = loaded_layout(session, family, class, &accesses);
    if let Ok(mut cache) = family.loaded.lock() {
        if cache.0 != revision {
            *cache = (revision, HashMap::new());
        }
        cache.1.insert(class, loaded.clone());
    }
    loaded
}

/// The annotation set whose types an answer shows. A set is one state of
/// one store: another revision, or a store made again at the same path,
/// is another set, so the key compares the set itself, not its path and
/// revision number.
#[derive(Clone, Default)]
struct TypesKey(Option<Arc<crate::annotations::AnnotationSet>>);

impl PartialEq for TypesKey {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(mine), Some(theirs)) => Arc::ptr_eq(mine, theirs),
            _ => false,
        }
    }
}

/// The annotations whose types the answer shows; None when it shows none
/// (no loaded type is then used).
fn types_revision(session: &Session<'_>) -> Option<TypesKey> {
    if !session.annotations_shown.get() || !session.types_shown.get() {
        return None;
    }
    crate::annotations::load(session.root, session.binary_id)
        .ok()
        .map(|set| TypesKey(Some(set)))
}

/// The layout of `class` as the text shows it: without the bases the
/// loaded types lay out ([`without_known_bases`]).
fn shown_layout(session: &Session<'_>, family: &Family, class: usize) -> Option<Arc<Layout>> {
    let layout = family.layout(session, class)?;
    let Some(revision) = types_revision(session) else {
        return Some(layout);
    };
    if let Ok(cache) = family.shown.lock()
        && cache.0 == revision
        && let Some(known) = cache.1.get(&class)
    {
        return Some(known.clone());
    }
    let shown = without_known_bases(session, family, layout);
    if let Ok(mut cache) = family.shown.lock() {
        if cache.0 != revision {
            *cache = (revision, HashMap::new());
        }
        cache.1.insert(class, shown.clone());
    }
    Some(shown)
}

/// A part of a loaded type no access may start or end inside of except at
/// an element boundary.
#[derive(Debug, Clone)]
enum Leaf {
    /// A scalar member, the elements of an array of scalars (`elem` bytes
    /// each), or an integer or a bitfield's unit (its bytes).
    /// `float`: a floating-point member (or a vector), which a float or
    /// vector access may read; an integer or pointer member may not be.
    Scalar {
        start: u64,
        end: u64,
        elem: u64,
        float: bool,
    },
    /// A union: an access fits it when it covers it or fits one of its
    /// members. An opaque member is a union of one member without leaves.
    Union {
        start: u64,
        end: u64,
        members: Vec<Vec<Leaf>>,
    },
}

/// Leaves of one loaded type.
const MAX_LEAVES: usize = 65_536;
/// Nesting of loaded types followed.
const MAX_LEAF_DEPTH: usize = 32;

/// Why `known` cannot be the layout of a class whose methods make
/// `accesses` (offset and bytes), or None when it fits: an access past its
/// size, or one that starts or ends inside a float or pointer member, other
/// than a narrower access at the member's start. An integer's bytes may be
/// accessed alone. An access over several whole members (a copy of two
/// adjacent floats in one move) fits. A member whose type cannot be laid
/// out takes any access inside its bytes. A float access (a scalar SSE load
/// or store) does not fit an integer or pointer member, and an access
/// before the object's start (`this[-1]`) fits no type.
fn misfit(
    session: &Session<'_>,
    known: &KnownLayout,
    accesses: &[(i64, u64, bool)],
) -> Option<String> {
    use crate::types::c::Resolver;
    let Ok(set) = crate::annotations::load(session.root, session.binary_id) else {
        return Some("its definition cannot be read".to_owned());
    };
    let (abi, platform) = crate::types::store::config_of(&set).unwrap_or((
        crate::types::model::Abi::SYSV_X86_64,
        crate::types::builtin::Platform::Posix,
    ));
    let resolvers = crate::types::store::Resolvers::new(&set, &abi, platform);
    let Some(def) = resolvers.lookup(known.kind, &known.name) else {
        return Some("its definition cannot be read".to_owned());
    };
    let mut leaves = Vec::new();
    let mut count = 0usize;
    if def_leaves(&def, 0, &abi, &resolvers, 0, &mut count, &mut leaves).is_none() {
        return Some("a member's type cannot be laid out".to_owned());
    }
    let size = known.size;
    for &(offset, bytes, float) in accesses {
        if offset < 0 {
            return Some(format!(
                "{bytes} bytes at -{:#x} lie before its start",
                offset.unsigned_abs()
            ));
        }
        let end = offset.checked_add(i64::try_from(bytes).unwrap_or(i64::MAX));
        let Some(end) = end.filter(|&end| end as u64 <= size) else {
            return Some(format!(
                "{bytes} bytes at {offset:#x} reach past its {size:#x} bytes"
            ));
        };
        if let Some(why) = access_misfit(&leaves, offset as u64, end as u64, float) {
            return Some(format!("{bytes} bytes at {offset:#x} {why}"));
        }
    }
    None
}

/// Why the access over `start..end` (of a float: `float`) contradicts
/// `leaves`, or None.
fn access_misfit(leaves: &[Leaf], start: u64, end: u64, float: bool) -> Option<String> {
    for leaf in leaves {
        match leaf {
            Leaf::Scalar {
                start: from,
                end: to,
                elem,
                float: holds_float,
            } => {
                if end <= *from || *to <= start {
                    continue;
                }
                if float && !holds_float {
                    return Some(format!(
                        "are a float, but its member at {from:#x} is an integer or pointer"
                    ));
                }
                let element = |at: u64| from + (at - from) / elem * elem;
                if *from <= start && element(start) != start {
                    return Some(format!("start inside its member at {:#x}", element(start)));
                }
                if end < *to && element(end) != end && element(end - 1) != start {
                    return Some(format!("end inside its member at {:#x}", element(end - 1)));
                }
            }
            Leaf::Union {
                start: from,
                end: to,
                members,
            } => {
                if end <= *from || *to <= start || start <= *from && *to <= end {
                    continue;
                }
                let mut first = None;
                let fits = members.iter().any(|member| {
                    let why = access_misfit(member, start, end, float);
                    let fits = why.is_none();
                    first = first.take().or(why);
                    fits
                });
                if !fits {
                    return first;
                }
            }
        }
    }
    None
}

/// The leaves of `def` laid out at `base`; None when a member cannot be.
fn def_leaves(
    def: &crate::types::model::TypeDef,
    base: u64,
    abi: &crate::types::model::Abi,
    r: &dyn crate::types::c::Resolver,
    depth: usize,
    count: &mut usize,
    out: &mut Vec<Leaf>,
) -> Option<()> {
    use crate::types::model::DefKind;
    if depth > MAX_LEAF_DEPTH || *count > MAX_LEAVES || def.declaration_only {
        return None;
    }
    let mut members = Vec::new();
    for field in &def.fields {
        let at = base.checked_add(field.offset)?;
        let mut leaves = Vec::new();
        if field.bits.is_some() {
            // A bitfield's unit is read and written a byte or more at a
            // time, at any byte.
            let (size, _) = crate::types::layout::size_align(&field.ty, abi, r)?;
            if size > 0 {
                *count += 1;
                leaves.push(Leaf::Scalar {
                    start: at,
                    end: at.checked_add(size)?,
                    elem: 1,
                    float: false,
                });
            }
        } else if ty_leaves(&field.ty, at, abi, r, depth + 1, count, &mut leaves).is_none() {
            // A member whose type cannot be laid out (a declaration, a
            // type the producer could not express) is opaque: its bytes,
            // as the type's own layout bounds them, take any access.
            leaves.clear();
            let extent = crate::types::layout::size_align(&field.ty, abi, r)
                .map(|(size, _)| size)
                .or_else(|| {
                    def.fields
                        .iter()
                        .map(|other| other.offset)
                        .filter(|&offset| offset > field.offset)
                        .min()
                        .or(def.size)
                        .and_then(|end| end.checked_sub(field.offset))
                })?;
            if extent > 0 {
                *count += 1;
                leaves.push(Leaf::Union {
                    start: at,
                    end: at.checked_add(extent)?,
                    members: vec![Vec::new()],
                });
            }
        }
        if def.kind == DefKind::Union {
            members.push(leaves);
        } else {
            out.extend(leaves);
        }
    }
    if def.kind == DefKind::Union {
        let size = def.size?;
        out.push(Leaf::Union {
            start: base,
            end: base.checked_add(size)?,
            members,
        });
    }
    Some(())
}

/// The leaves of a member of type `ty` at `at`.
fn ty_leaves(
    ty: &crate::types::model::Ty,
    at: u64,
    abi: &crate::types::model::Abi,
    r: &dyn crate::types::c::Resolver,
    depth: usize,
    count: &mut usize,
    out: &mut Vec<Leaf>,
) -> Option<()> {
    use crate::types::model::{DefKind, Encoding, Ty};
    if depth > MAX_LEAF_DEPTH || *count > MAX_LEAVES {
        return None;
    }
    let mut ty = ty.clone();
    for _ in 0..MAX_LEAF_DEPTH {
        ty = match ty {
            Ty::Qualified { ty, .. } => *ty,
            Ty::Named {
                kind: DefKind::Typedef,
                name,
            } => r.lookup(DefKind::Typedef, &name)?.target?,
            other => {
                ty = other;
                break;
            }
        };
    }
    // An integer's bytes are read and written alone (a flag tested in
    // its second byte, a masked store to its low half): an access inside
    // one fits it. A float or a pointer is read whole.
    // A float (or a vector, a complex) may be read by float accesses.
    let scalar = |size: u64, integer: bool, float: bool, count: &mut usize, out: &mut Vec<Leaf>| {
        if size > 0 {
            *count += 1;
            out.push(Leaf::Scalar {
                start: at,
                end: at.checked_add(size)?,
                elem: if integer { 1 } else { size },
                float,
            });
        }
        Some(())
    };
    match &ty {
        Ty::Base { size, encoding, .. } => {
            let integer = !matches!(encoding, Encoding::Float | Encoding::Other);
            scalar(u64::from(*size), integer, !integer, count, out)?;
        }
        Ty::Pointer { size, .. } => scalar(u64::from(*size), false, false, count, out)?,
        Ty::Named {
            kind: DefKind::Enum,
            ..
        } => {
            let (size, _) = crate::types::layout::size_align(&ty, abi, r)?;
            scalar(size, true, false, count, out)?;
        }
        Ty::Named {
            kind: kind @ (DefKind::Struct | DefKind::Union),
            name,
        } => {
            let def = r.lookup(*kind, name)?;
            def_leaves(&def, at, abi, r, depth + 1, count, out)?;
        }
        Ty::Array { of, count: n } => {
            let n = (*n)?;
            let (elem, _) = crate::types::layout::size_align(of, abi, r)?;
            if elem == 0 || n == 0 {
                return Some(());
            }
            let mut inner = Vec::new();
            ty_leaves(of, 0, abi, r, depth + 1, count, &mut inner)?;
            if let [
                Leaf::Scalar {
                    start: 0,
                    end,
                    elem: one,
                    float,
                },
            ] = inner.as_slice()
                && *end == elem
                && (*one == elem || *one == 1)
            {
                *count += 1;
                out.push(Leaf::Scalar {
                    start: at,
                    end: at.checked_add(elem.checked_mul(n)?)?,
                    elem: *one,
                    float: *float,
                });
            } else {
                if n.saturating_mul(inner.len() as u64) > MAX_LEAVES as u64 {
                    return None;
                }
                *count += (n as usize).saturating_mul(inner.len());
                for index in 0..n {
                    let shift = at.checked_add(index.checked_mul(elem)?)?;
                    out.extend(inner.iter().map(|leaf| shifted(leaf, shift)));
                }
            }
        }
        _ => return None,
    }
    Some(())
}

/// `leaf` moved `by` bytes on.
fn shifted(leaf: &Leaf, by: u64) -> Leaf {
    match leaf {
        Leaf::Scalar {
            start,
            end,
            elem,
            float,
        } => Leaf::Scalar {
            start: start + by,
            end: end + by,
            elem: *elem,
            float: *float,
        },
        Leaf::Union {
            start,
            end,
            members,
        } => Leaf::Union {
            start: start + by,
            end: end + by,
            members: members
                .iter()
                .map(|member| member.iter().map(|leaf| shifted(leaf, by)).collect())
                .collect(),
        },
    }
}

/// `layout` without the fields inside a non-virtual base whose layout the
/// loaded types give, which the base's accesses and the class's accesses
/// there fit: those bytes are
/// the base's, as its type lays them out, and the accesses there are shown
/// at their offsets. The definition says so after the base (`Base at 0x0,
/// its layout loaded`), or why a loaded type of the base's name was not
/// used.
fn without_known_bases(session: &Session<'_>, family: &Family, layout: Arc<Layout>) -> Arc<Layout> {
    let mut known: Vec<(i64, i64)> = Vec::new();
    let mut loaded_bases = Vec::new();
    let mut unloaded_bases = Vec::new();
    for ((name, offset), &base) in layout.bases.iter().zip(&layout.base_ids) {
        // The accesses over the bytes of the base (of its one loaded
        // type), from the base's start.
        let size = match chosen_type(session, family, base) {
            Some(Ok(one)) => i64::try_from(one.size).unwrap_or(MAX_OFFSET),
            _ => 0,
        };
        let accesses: Vec<(i64, u64, bool)> = layout
            .accesses
            .iter()
            .filter(|&&(start, bytes, _)| start < offset + size && *offset < start + bytes as i64)
            .map(|&(start, bytes, float)| (start - offset, bytes, float))
            .collect();
        // The base's own methods' accesses must fit it too.
        let loaded = match class_loaded(session, family, base) {
            Some(Loaded::Fits(_)) | None => loaded_layout(session, family, base, &accesses),
            other => other,
        };
        match loaded {
            Some(Loaded::Fits(fits)) => {
                known.push((*offset, offset + i64::try_from(fits.size).unwrap_or(0)));
                loaded_bases.push(name.clone());
            }
            Some(other) => {
                let line = other.line(name);
                let why = line
                    .strip_prefix(&format!("// {name}: "))
                    .unwrap_or(&line)
                    .to_owned();
                unloaded_bases.push((name.clone(), why));
            }
            None => {}
        }
    }
    if loaded_bases.is_empty() && unloaded_bases.is_empty() {
        return layout;
    }
    let mut layout = (*layout).clone();
    layout.fields.retain(|field| {
        let end = field.offset + field.bytes as i64;
        !known
            .iter()
            .any(|&(start, stop)| field.offset < stop && start < end)
    });
    layout.loaded_bases = loaded_bases;
    layout.unloaded_bases = unloaded_bases;
    Arc::new(layout)
}

/// A token of a C++ type name.
#[derive(Debug, Clone, PartialEq, Eq)]
enum NameToken {
    Word(String),
    Number(String),
    Punct(char),
}

/// The canonical spelling of a C++ type name, so two spellings of one type
/// compare equal: what demanglers, debug information producers and source
/// write differently for the same type.
///
/// - Spaces only between two words or numbers (`a<b<int> >` is
///   `a<b<int>>`).
/// - An integer literal without its suffix (`64u`, `64ul` are `64`). This
///   joins the demangled `T<64u>` with the debug information's `T<64>`,
///   but also two instances (`T<64>` and `T<64u>`): a match through a
///   literal is used only where the loaded type's member functions spell
///   it ([`chosen_type`]).
/// - The integer type specifiers in one order (`long unsigned int`,
///   `unsigned long` are `unsigned long`; `short int` is `short`;
///   `signed` alone is `int`).
/// - `const` before the type it qualifies (`char const` is `const char`,
///   `T<int> const *` is `const T<int> *`); a `const` after `*` or `&`
///   qualifies the pointer and stays.
/// - A `#N` suffix (a name a debug file defines twice, the second kept as
///   `#2`) is dropped, so both spellings meet and neither is chosen.
/// - An anonymous namespace is `(anonymous namespace)` however a tool
///   spells it (MSVC's RTTI `` `anonymous namespace' ``, a PDB's
///   `` `anonymous-namespace' ``).
///
/// Default template arguments are not supplied or removed: a name that
/// spells one matches only a name that spells it too.
pub(crate) fn canonical_name(name: &str) -> String {
    canonical_spelling(name, false)
}

/// Whether `name` is in an anonymous namespace: another unit may define
/// another class of it.
fn internal_linkage(name: &str) -> bool {
    ANONYMOUS_NAMESPACES
        .iter()
        .any(|spelling| name.contains(spelling))
}

/// `name` without its ABI tags (`[abi:x]`, as the demangler prints them),
/// or `None` when it has none.
fn without_abi_tags(name: &str) -> Option<String> {
    if !name.contains("[abi:") {
        return None;
    }
    let mut plain = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(at) = rest.find("[abi:") {
        plain.push_str(&rest[..at]);
        let end = rest[at..].find(']')?;
        rest = &rest[at + end + 1..];
    }
    plain.push_str(rest);
    Some(plain)
}

/// The spellings of an anonymous namespace: the Itanium demangler's, the
/// MSVC demangler's (RTTI) and a PDB's. [`canonical_name`] writes the
/// first.
const ANONYMOUS_NAMESPACES: [&str; 3] = [
    "(anonymous namespace)",
    "`anonymous namespace'",
    "`anonymous-namespace'",
];

/// Whether `name` has a number (a template argument literal) in it.
fn has_literal(name: &str) -> bool {
    name_tokens(name, false)
        .iter()
        .any(|token| matches!(token, NameToken::Number(_)))
}

/// [`canonical_name`], keeping literal suffixes where `suffixes`: the same
/// type only.
fn canonical_spelling(name: &str, suffixes: bool) -> String {
    let tokens = integer_specifiers(name_tokens(name, suffixes));
    let tokens = const_first(tokens);
    let mut out = String::with_capacity(name.len());
    let mut last_word = false;
    for token in &tokens {
        match token {
            NameToken::Word(text) | NameToken::Number(text) => {
                if last_word {
                    out.push(' ');
                }
                out.push_str(text);
                last_word = true;
            }
            NameToken::Punct(c) => {
                out.push(*c);
                last_word = false;
            }
        }
    }
    out
}

/// The tokens of `name` (without a `#N` suffix), literal suffixes kept
/// where `suffixes`.
fn name_tokens(name: &str, suffixes: bool) -> Vec<NameToken> {
    let name = match name.rsplit_once('#') {
        Some((head, tail)) if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) => head,
        _ => name,
    };
    let mut spelled = name.to_owned();
    for other in &ANONYMOUS_NAMESPACES[1..] {
        if spelled.contains(other) {
            spelled = spelled.replace(other, ANONYMOUS_NAMESPACES[0]);
        }
    }
    let name = spelled.as_str();
    let bytes = name.as_bytes();
    let word_byte = |b: u8| b.is_ascii_alphanumeric() || b == b'_' || b == b'$';
    let mut tokens: Vec<NameToken> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let b = bytes[at];
        if b.is_ascii_whitespace() {
            at += 1;
        } else if b.is_ascii_digit() {
            let start = at;
            let hex = b == b'0' && matches!(bytes.get(at + 1), Some(b'x' | b'X'));
            at += if hex { 2 } else { 0 };
            while at < bytes.len()
                && (bytes[at].is_ascii_digit() || hex && bytes[at].is_ascii_hexdigit())
            {
                at += 1;
            }
            let digits = &name[start..at];
            let mut end = at;
            while end < bytes.len() && matches!(bytes[end], b'u' | b'U' | b'l' | b'L') {
                end += 1;
            }
            if end < bytes.len() && word_byte(bytes[end]) {
                // Not a suffixed literal: keep the whole word.
                while end < bytes.len() && word_byte(bytes[end]) {
                    end += 1;
                }
                tokens.push(NameToken::Word(name[start..end].to_owned()));
            } else if suffixes {
                tokens.push(NameToken::Number(name[start..end].to_ascii_lowercase()));
            } else {
                tokens.push(NameToken::Number(digits.to_owned()));
            }
            at = end;
        } else if word_byte(b) {
            let start = at;
            while at < bytes.len() && word_byte(bytes[at]) {
                at += 1;
            }
            tokens.push(NameToken::Word(name[start..at].to_owned()));
        } else {
            let c = name[at..].chars().next().unwrap_or('?');
            tokens.push(NameToken::Punct(c));
            at += c.len_utf8();
        }
    }
    tokens
}

/// Runs of integer type specifiers (`long unsigned int`) in one spelling
/// (`unsigned long`).
fn integer_specifiers(tokens: Vec<NameToken>) -> Vec<NameToken> {
    const SPECIFIERS: [&str; 6] = ["signed", "unsigned", "short", "long", "int", "char"];
    let is_specifier = |token: &NameToken| matches!(token, NameToken::Word(word) if SPECIFIERS.contains(&word.as_str()));
    let mut out = Vec::with_capacity(tokens.len());
    let mut at = 0;
    while at < tokens.len() {
        if !is_specifier(&tokens[at]) {
            out.push(tokens[at].clone());
            at += 1;
            continue;
        }
        let start = at;
        while at < tokens.len() && is_specifier(&tokens[at]) {
            at += 1;
        }
        let count = |name: &str| {
            tokens[start..at]
                .iter()
                .filter(|token| matches!(token, NameToken::Word(word) if word == name))
                .count()
        };
        let (signed, unsigned, short, long, int, char) = (
            count("signed"),
            count("unsigned"),
            count("short"),
            count("long"),
            count("int"),
            count("char"),
        );
        let words: Vec<&str> = if char > 0 {
            match (signed, unsigned, short + long + int) {
                (0, 0, 0) if char == 1 => vec!["char"],
                (1, 0, 0) if char == 1 => vec!["signed", "char"],
                (0, 1, 0) if char == 1 => vec!["unsigned", "char"],
                // Not a type C++ spells: kept as written.
                _ => Vec::new(),
            }
        } else if signed + unsigned > 1 || short > 1 || long > 2 || int > 1 || short > 0 && long > 0
        {
            Vec::new()
        } else {
            let mut words = Vec::new();
            if unsigned == 1 {
                words.push("unsigned");
            }
            if short == 1 {
                words.push("short");
            }
            words.extend(std::iter::repeat_n("long", long));
            if words.is_empty() || words == ["unsigned"] {
                words.push("int");
            }
            words
        };
        if words.is_empty() {
            out.extend(tokens[start..at].iter().cloned());
        } else {
            out.extend(
                words
                    .into_iter()
                    .map(|word| NameToken::Word(word.to_owned())),
            );
        }
    }
    out
}

/// Each `const` that follows the type it qualifies (`char const`,
/// `T<int> const`) moved before it.
fn const_first(tokens: Vec<NameToken>) -> Vec<NameToken> {
    let mut out: Vec<NameToken> = Vec::with_capacity(tokens.len());
    for token in tokens {
        if token != NameToken::Word("const".to_owned()) {
            out.push(token);
            continue;
        }
        // The start of the type before it: back over words, `::` and
        // balanced template arguments, to `<`, `,`, `(` or the start.
        let mut depth = 0usize;
        let mut start = out.len();
        let mut movable = true;
        while start > 0 {
            match &out[start - 1] {
                NameToken::Punct('>') => depth += 1,
                NameToken::Punct('<') if depth > 0 => depth -= 1,
                NameToken::Punct('<' | ',' | '(') if depth == 0 => break,
                NameToken::Punct('*' | '&' | ')' | '[' | ']') if depth == 0 => {
                    movable = false;
                    break;
                }
                _ => {}
            }
            start -= 1;
        }
        if movable && start < out.len() && depth == 0 {
            out.insert(start, token);
        } else {
            out.push(token);
        }
    }
    out
}

/// Whether the declaration at `line` as `texts` show it gives parameter
/// `register` another type than the stored one, or no longer names it:
/// another layer (a saved signature, type or name) changed it.
/// Whether the set states a type for the variable `register` of the
/// function at `entry` (for the text the store holds, when pinned).
fn stated_variable(session: &Session<'_>, entry: u64, register: &str) -> bool {
    let Ok(set) = crate::annotations::load(session.root, session.binary_id) else {
        return false;
    };
    let key = crate::types::store::variable_key(entry, register);
    let Some(stated) = set.get(crate::types::store::VARIABLE, &key) else {
        return false;
    };
    let value = crate::types::store::unpack(&stated.value);
    value["pin"].as_str().is_none()
        || shown_pin(session, entry)
            .is_some_and(|(artifact, _)| set.pin_holds(entry, &value["pin"], &artifact))
}

fn retyped(lines: &[SourceLine], texts: &[String], line: usize, register: &str) -> bool {
    let typed = |text: &str| -> Option<String> {
        let place = *identifier_places(text, register).first()?;
        let open = text[..place].rfind(['(', ','])?;
        Some(text[open + 1..place].trim().to_owned())
    };
    let (Some(stored), Some(shown)) = (lines.get(line), texts.get(line)) else {
        return false;
    };
    stored.text != *shown && typed(&stored.text) != typed(shown)
}

/// The class a `--readable` guess gives `this` (in `register`) of the
/// function at `entry`, which the model places in no class.
fn guessed_this(
    session: &Session<'_>,
    family: &Family,
    model: &ClassModel,
    index: &FunctionIndex,
    entry: u64,
    lines: &[SourceLine],
    register: &str,
) -> Option<(usize, Candidate)> {
    if let Some(class) = stored_class(family, model, lines, register) {
        return Some((class, Candidate::ConstructorClass));
    }
    let Some(candidates) = virtual_calls::holder_classes(model, entry) else {
        // A member of the class the symbol names, unless it is static.
        return virtual_calls::symbol_scope_class(model, index, entry)
            .map(|class| (class, Candidate::MemberSymbol));
    };
    // Code inlined behind a test of a vtable slot may be another class's.
    let accesses = function_accesses(lines, entry, register, &|_| false, &|_| None)?;
    // The class with the most fitting accesses, and the most any other
    // candidate has.
    let mut best: Option<(usize, usize)> = None;
    let mut runner_up = 0;
    for &class in candidates.iter().take(MAX_GUESSED_CANDIDATES) {
        let Some(layout) = family.layout(session, class) else {
            continue;
        };
        let fits = accesses
            .iter()
            .filter(|access| {
                layout.fields.iter().any(|field| {
                    field.offset == access.offset
                        && !field.touched
                        && field
                            .members
                            .iter()
                            .any(|member| member.ty == access.spelling)
                })
            })
            .count();
        match best {
            Some((_, most)) if fits <= most => runner_up = runner_up.max(fits),
            _ => {
                runner_up = best.map_or(0, |(_, most)| most);
                best = Some((class, fits));
            }
        }
    }
    // A tie says nothing about which class it is.
    best.filter(|&(_, most)| most > runner_up)
        .map(|(class, _)| (class, Candidate::ClassCandidate))
}

/// The class whose vtable (its own, at offset 0) the function stores at
/// offset 0 of the parameter `register`, which it never writes, as a
/// constructor or destructor does: of the classes stored there, the one
/// every other is a base of at offset 0.
fn stored_class(
    family: &Family,
    model: &ClassModel,
    lines: &[SourceLine],
    register: &str,
) -> Option<usize> {
    let written = format!("{register} = ");
    let targets = [
        format!("*{register} = "),
        format!("{register}->field_0 = "),
        format!("*(uint64_t*){register} = "),
    ];
    let mut stored = BTreeSet::new();
    for line in lines {
        let text = line.text.trim_start();
        if text.starts_with(&written) {
            return None;
        }
        let Some(value) = targets
            .iter()
            .find_map(|target| text.strip_prefix(target.as_str()))
        else {
            continue;
        };
        let Some(address) = value
            .strip_prefix("(uint64_t)&g_")
            .and_then(|rest| rest.strip_suffix(';'))
            .and_then(|hex| u64::from_str_radix(hex, 16).ok())
        else {
            continue;
        };
        let Some(&table) = model.by_address.get(&address) else {
            continue;
        };
        let table = &model.vtables[table];
        if table.offset == 0
            && table.address == address
            && let Some(class) = table.class
        {
            stored.insert(class);
        }
    }
    stored.iter().copied().find(|&class| {
        let (bases, _) = family.bases(class);
        stored
            .iter()
            .all(|&other| other == class || bases.contains(&(other, 0)))
    })
}

/// The declaration of the function at `entry` with a parameter
/// `register` (anywhere in the list), and the type it declares it with.
fn parameter_header(lines: &[SourceLine], entry: u64, register: &str) -> Option<Header> {
    let (line, start) =
        lines
            .iter()
            .enumerate()
            .take(MAX_HEADER_LINE)
            .find_map(|(position, line)| {
                let ends = parameter_ends(line, entry)?;
                let &(name, end) = ends.iter().find(|(name, _)| *name == register)?;
                Some((position, end - name.len()))
            })?;
    let text = &lines[line].text;
    let open = text[..start].rfind(['(', ','])?;
    let declared = Declared::parse(settled(&text[open + 1..start]))?;
    let end = line + 1 + lines[line + 1..].iter().position(|line| line.text == "}")? + 1;
    Some(Header {
        line,
        end,
        declared,
    })
}

/// Declare the parameter of `typing` as a pointer to `layout`'s
/// structure in `texts` and show its accesses in the body as members: the
/// fields used and the number of accesses shown. `None` (and `texts`
/// unchanged) when a line does not read as expected.
fn rewrite(
    lines: &[SourceLine],
    texts: &mut [String],
    changed: &mut BTreeSet<usize>,
    header: &Header,
    typing: &Typing,
    layout: &Layout,
) -> Option<(BTreeSet<usize>, usize)> {
    let (register, name) = (typing.register, typing.name);
    let shown: Vec<&str> = texts.iter().map(String::as_str).collect();
    let found = body_occurrences(lines, &shown, header, register)?;
    // The declaration: `T p` becomes `struct Class_X *this`.
    let declaration = &texts[header.line];
    let place = *identifier_places(declaration, register).first()?;
    let open = declaration[..place].rfind(['(', ',']).map(|at| at + 1)?;
    if Declared::parse(settled(&declaration[open..place])).as_ref() != Some(&header.declared) {
        return None;
    }
    let lead = if declaration[open..].starts_with(' ') {
        " "
    } else {
        ""
    };
    let marker = if typing.guess.is_some() {
        format!(" {MARKER}")
    } else {
        String::new()
    };
    let mut new_declaration = declaration.clone();
    new_declaration.replace_range(
        open..place + register.len(),
        &format!("{lead}struct {} *{name}{marker}", layout.struct_name),
    );
    let spelled = header.declared.spelled();
    let mut used = BTreeSet::new();
    let mut accesses = 0usize;
    let mut rewritten = Vec::new();
    for (position, occurrences) in (header.line + 1..header.end).zip(&found) {
        if occurrences.is_empty() {
            continue;
        }
        let mut text = texts[position].clone();
        for occurrence in occurrences.iter().rev() {
            let replacement = match &occurrence.shown {
                Use::Access { access, address } => {
                    let (shown, field) = access_text(layout, access, *address, name);
                    used.extend(field);
                    accesses += 1;
                    if shown.starts_with(['*', '(']) && postfix_follows(&text[occurrence.end..]) {
                        format!("({shown})")
                    } else {
                        shown
                    }
                }
                Use::Address(access) => {
                    let exact = layout.fields.iter().position(|field| {
                        field.offset == access.offset
                            && !field.touched
                            && field
                                .members
                                .iter()
                                .any(|member| member.ty == access.spelling)
                    });
                    match exact {
                        Some(index) => {
                            used.insert(index);
                            access_text(layout, access, true, name).0
                        }
                        None => format!(
                            "({spelled}){name}{}",
                            &text[occurrence.start + register.len()..occurrence.end]
                        ),
                    }
                }
                Use::Plain => name.to_owned(),
                Use::Typed => format!("({spelled}){name}"),
                Use::Postfix => format!("(({spelled}){name})"),
            };
            text.replace_range(occurrence.start..occurrence.end, &replacement);
        }
        rewritten.push((position, text));
    }
    texts[header.line] = new_declaration;
    changed.insert(header.line);
    for (position, text) in rewritten {
        texts[position] = text;
        changed.insert(position);
    }
    Some((used, accesses))
}

/// Leave out the structures of the function (defined before its
/// declaration at `declaration`) that no expression names any more: the
/// number of lines left out.
pub(crate) fn hide_unused_structures(
    texts: &mut [String],
    declaration: usize,
    changed: &mut BTreeSet<usize>,
) -> usize {
    let mut hidden = 0usize;
    let definitions = local_definitions(texts, declaration);
    let mut unused: Vec<bool> = vec![true; definitions.len()];
    // A structure is used by the text outside the definitions or by
    // the definition of a used one.
    let outside = |position: usize| {
        !definitions
            .iter()
            .any(|(_, range)| range.contains(&position))
    };
    for (number, (name, _)) in definitions.iter().enumerate() {
        if texts
            .iter()
            .enumerate()
            .any(|(position, text)| outside(position) && names(text, name))
        {
            unused[number] = false;
        }
    }
    loop {
        let mut more = false;
        for (number, (name, _)) in definitions.iter().enumerate() {
            if !unused[number] {
                continue;
            }
            let needed = definitions.iter().enumerate().any(|(other, (_, range))| {
                !unused[other] && texts[range.clone()].iter().any(|text| names(text, name))
            });
            if needed {
                unused[number] = false;
                more = true;
            }
        }
        if !more {
            break;
        }
    }
    for (number, (_, range)) in definitions.iter().enumerate() {
        if unused[number] {
            for position in range.clone() {
                texts[position] = HIDDEN_LINE.to_owned();
                changed.insert(position);
                hidden += 1;
            }
        }
    }
    hidden
}

/// Whether a member type spelled `ty` compiles with the header's
/// includes; `struct` names it uses are added to `structs`.
fn header_type(ty: &str, structs: &mut BTreeSet<String>) -> bool {
    const KNOWN: &[&str] = &[
        "void",
        "char",
        "wchar_t",
        "bool",
        "float",
        "double",
        "const",
        "unsigned",
        "signed",
        "int",
        "long",
        "short",
        "size_t",
        "intptr_t",
        "uintptr_t",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "int128_t",
        "uint128_t",
        "__m128",
        "__m128d",
        "__m128i",
        "__m128_u",
        "__m128d_u",
        "__m128i_u",
    ];
    let mut tokens = ty
        .split(|c: char| c.is_ascii_whitespace() || c == '*')
        .filter(|token| !token.is_empty());
    while let Some(token) = tokens.next() {
        if token == "struct" {
            match tokens.next() {
                Some(name) if name.bytes().all(ident_byte) => {
                    structs.insert(name.to_owned());
                }
                _ => return false,
            }
        } else if !KNOWN.contains(&token) {
            return false;
        }
    }
    true
}

/// The lines of a header holding the whole structure of every class the
/// methods of the session's binary lay out (`<output>.classes.h` of a
/// sweep export): bases before the classes derived from them, each a
/// complete definition with every field its accesses place (a derived
/// structure repeats its bases' fields at their offsets). `None` without
/// a class model.
pub(crate) fn class_header(session: &Session<'_>) -> Option<Vec<String>> {
    let (index, model) = super::tools::prepared(session, false).ok()?.ok()?;
    if model.is_empty() {
        return None;
    }
    // An export reads every function from its sweep: none is shown alone.
    let family = family(session, index.as_ref(), &model, 0)?;
    let mut structs = BTreeSet::new();
    let mut bodies = Vec::new();
    let mut vectors = false;
    for &class in &family.header_order().0 {
        let loaded = class_loaded(session, &family, class);
        if let Some(Loaded::Fits(_)) = &loaded {
            bodies.push(String::new());
            bodies.extend(loaded.map(|loaded| loaded.line(&model.classes[class].name)));
            continue;
        }
        let Some(layout) = shown_layout(session, &family, class) else {
            continue;
        };
        if let Some(loaded) = &loaded {
            bodies.push(String::new());
            bodies.push(loaded.line(&model.classes[class].name));
        }
        let mut layout = (*layout).clone();
        for field in &mut layout.fields {
            for member in &mut field.members {
                if !header_type(&member.ty, &mut structs) {
                    let note = format!("accessed as {}", member.ty);
                    field.note = Some(match field.note.take() {
                        Some(other) => format!("{note}; {other}"),
                        None => note,
                    });
                    member.ty = integer(member.bytes).to_owned();
                }
                vectors |= member.ty.starts_with("__m128");
            }
        }
        structs.insert(layout.struct_name.clone());
        bodies.push(String::new());
        let annotated = annotated_vtables(session, &layout);
        bodies.extend(definition(&layout, &annotated, &BTreeSet::new(), true));
    }
    let mut lines = vec![
        "// Class structures inferred by zword from the loads and stores each class's methods \
         (and its bases' methods) make through \
         `this`."
            .to_owned(),
        "// Bases come before the classes derived from them; a derived structure repeats its \
         bases' fields at their offsets. Bytes no method accesses are padding."
            .to_owned(),
        "#pragma once".to_owned(),
        "#include <stdbool.h>".to_owned(),
        "#include <stdint.h>".to_owned(),
    ];
    if vectors {
        lines.push("#include <emmintrin.h>".to_owned());
    }
    lines.push("typedef unsigned __int128 uint128_t;".to_owned());
    lines.push("typedef __int128 int128_t;".to_owned());
    lines.push(String::new());
    lines.extend(structs.iter().map(|name| format!("struct {name};")));
    lines.extend(bodies);
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declared(text: &str) -> Declared {
        Declared::parse(text).expect("declared type")
    }

    fn shown(text: &str, declared: &Declared) -> Vec<(String, Use)> {
        let structs = local_structs(
            [
                "struct s_1_1 {",
                "    struct s_1_1 *field_0;",
                "    uint8_t pad_8[8];",
                "    uint32_t field_10;",
                "};",
            ]
            .into_iter(),
        );
        occurrences(text, "rcx", declared, &structs)
            .expect("no overlap")
            .into_iter()
            .map(|occurrence| {
                (
                    text[occurrence.start..occurrence.end].to_owned(),
                    occurrence.shown,
                )
            })
            .collect()
    }

    fn access(offset: i64, spelling: &str) -> Use {
        Use::Access {
            access: Access {
                offset,
                spelling: spelling.to_owned(),
            },
            address: false,
        }
    }

    #[test]
    fn the_printed_access_forms_are_read() {
        let words = declared("uint32_t *");
        assert_eq!(
            shown(
                "    v = rcx[4] + *(uint64_t*)(rcx + 6 /* 0x18 bytes */);",
                &words
            ),
            vec![
                ("rcx[4]".to_owned(), access(0x10, "uint32_t")),
                (
                    "*(uint64_t*)(rcx + 6 /* 0x18 bytes */)".to_owned(),
                    access(0x18, "uint64_t")
                ),
            ]
        );
        assert_eq!(
            shown(
                "    x = *(float*)((uint64_t)rcx + 0x14) + *(float*)&rcx[2];",
                &words
            ),
            vec![
                (
                    "*(float*)((uint64_t)rcx + 0x14)".to_owned(),
                    access(0x14, "float")
                ),
                ("*(float*)&rcx[2]".to_owned(), access(8, "float")),
            ]
        );
        assert_eq!(
            shown("    p = *(uint64_t **)rcx; *rcx = 1;", &words),
            vec![
                ("*(uint64_t **)rcx".to_owned(), access(0, "uint64_t *")),
                ("*rcx".to_owned(), access(0, "uint32_t")),
            ]
        );
        let integer = declared("uint64_t");
        assert_eq!(
            shown("    *(uint8_t*)(rcx + 0x2c) = 0;", &integer),
            vec![(
                "*(uint8_t*)(rcx + 0x2c)".to_owned(),
                access(0x2c, "uint8_t")
            )]
        );
        let local = declared("struct s_1_1 *");
        assert_eq!(
            shown("    v = rcx->field_10 + rcx->field_0->field_10;", &local),
            vec![
                ("rcx->field_10".to_owned(), access(0x10, "uint32_t")),
                ("rcx->field_0".to_owned(), access(0, "struct s_1_1 *")),
            ]
        );
    }

    /// An access before the start (`rcx[-1]`) is read as one, and a
    /// constant that wraps past the top of the address space is the
    /// negative offset it wraps to.
    #[test]
    fn accesses_before_the_start_are_read_wrapped_or_not() {
        let words = declared("uint64_t *");
        assert_eq!(
            shown(
                "    v = rcx[-1] + *(uint32_t*)(rcx + 0x1fffffffffffffff);",
                &words
            ),
            vec![
                ("rcx[-1]".to_owned(), access(-8, "uint64_t")),
                (
                    "*(uint32_t*)(rcx + 0x1fffffffffffffff)".to_owned(),
                    access(-8, "uint32_t")
                ),
            ]
        );
        let bytes = declared("uint64_t");
        assert_eq!(
            shown(
                "    *(uint8_t*)(rcx + 0xfffffffffffffff0) = *(uint8_t*)(rcx - 0x10);",
                &bytes
            ),
            vec![
                (
                    "*(uint8_t*)(rcx + 0xfffffffffffffff0)".to_owned(),
                    access(-0x10, "uint8_t")
                ),
                (
                    "*(uint8_t*)(rcx - 0x10)".to_owned(),
                    access(-0x10, "uint8_t")
                ),
            ]
        );
        // A product that wraps to a positive offset is not an access.
        assert_eq!(
            shown("    v = *(uint32_t*)(rcx + 0x2000000000000001);", &words),
            vec![("rcx".to_owned(), Use::Typed)]
        );
    }

    #[test]
    fn other_uses_keep_their_type() {
        let words = declared("uint32_t *");
        assert_eq!(
            shown(
                "    f(rcx, rdx); if (rcx == 0) return; g((uint64_t)rcx);",
                &words
            ),
            vec![
                ("rcx".to_owned(), Use::Plain),
                ("rcx".to_owned(), Use::Plain),
                ("rcx".to_owned(), Use::Plain),
            ]
        );
        assert_eq!(
            shown(
                "    v = rcx + 2 /* 8 bytes */; w = rcx[v]; return rcx; x = rcx + 2 /* 8 bytes */ + v;",
                &words
            ),
            vec![
                (
                    "rcx + 2 /* 8 bytes */".to_owned(),
                    Use::Address(Access {
                        offset: 8,
                        spelling: "uint32_t".to_owned()
                    })
                ),
                ("rcx".to_owned(), Use::Postfix),
                ("rcx".to_owned(), Use::Typed),
                ("rcx".to_owned(), Use::Typed),
            ]
        );
        // A variable index, a negative step and a named argument.
        assert_eq!(
            shown("    *(uint32_t*)(rcx + v); __rep_movs(rcx=v);", &words),
            vec![("rcx".to_owned(), Use::Typed)]
        );
        // A comment that disagrees with the step is not an access.
        assert_eq!(
            shown("    *(uint64_t*)(rcx + 6 /* 0x10 bytes */);", &words),
            vec![("rcx".to_owned(), Use::Typed)]
        );
    }

    fn set(accesses: &[(i64, &str)]) -> BTreeSet<Access> {
        accesses
            .iter()
            .map(|&(offset, spelling)| Access {
                offset,
                spelling: spelling.to_owned(),
            })
            .collect()
    }

    #[test]
    fn layouts_keep_the_narrowest_aligned_field() {
        let fields = select(
            &set(&[
                (0, "uint64_t"),
                (8, "uint32_t"),
                (8, "uint64_t"),
                (0xc, "uint32_t"),
                (0x10, "float"),
                (0x10, "uint32_t"),
                (0x14, "float"),
                (0x18, "uint32_t *"),
                (0x20, "uint64_t *"),
                (0x20, "struct s_1_1 *"),
                (0x1a, "uint16_t"),
                (0x28, "uint8_t"),
                (0x28, "uint32_t"),
                (0x35, "uint32_t"),
            ]),
            &BTreeSet::from([0]),
        );
        type Shown<'a> = (i64, Vec<(&'a str, &'a str)>, Option<&'a str>);
        let shown: Vec<Shown<'_>> = fields
            .iter()
            .map(|field| {
                (
                    field.offset,
                    field
                        .members
                        .iter()
                        .map(|member| (member.ty.as_str(), member.name.as_str()))
                        .collect(),
                    field.note.as_deref(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                (0, vec![("uint64_t", "vftable")], None),
                (
                    8,
                    vec![("uint32_t", "field_8")],
                    Some("also accessed as uint64_t")
                ),
                (0xc, vec![("uint32_t", "field_c")], None),
                (
                    0x10,
                    vec![("uint32_t", "field_10"), ("float", "field_10_f")],
                    None
                ),
                (0x14, vec![("float", "field_14")], None),
                // 2 bytes at 0x1a inside the 8 at 0x18: no one field.
                (
                    0x18,
                    vec![("uint8_t", "bytes_18")],
                    Some("accessed at different offsets (8 at 0x18, 2 at 0x1a), so no one field")
                ),
                (
                    0x20,
                    vec![("void *", "field_20")],
                    Some("also accessed as a pointer, uint64_t *")
                ),
                (
                    0x28,
                    vec![("uint32_t", "field_28"), ("uint8_t", "field_28_8")],
                    None
                ),
            ]
        );
    }

    /// Accesses that overlap at different offsets (two floats stored with
    /// one 8-byte move, one of them read alone) make no field of a type:
    /// the bytes they reach together are an array, and each access is
    /// shown at its offset in it. Accesses at one offset of several widths
    /// stay one union, and a wider access that only reaches the next field
    /// leaves both fields.
    /// Inside an integer member any byte access fits (a flag tested in its
    /// second byte); inside a float or pointer only one at its start does,
    /// and one past a member into the next does not. A union takes what one
    /// of its members takes, and an opaque member anything inside it.
    #[test]
    fn accesses_fit_integers_bytewise_and_floats_whole() {
        let int = Leaf::Scalar {
            start: 8,
            end: 0xc,
            elem: 1,
            float: false,
        };
        let float = Leaf::Scalar {
            start: 0xc,
            end: 0x10,
            elem: 4,
            float: true,
        };
        let leaves = [int.clone(), float.clone()];
        assert_eq!(access_misfit(&leaves, 9, 0xa, false), None);
        assert_eq!(access_misfit(&leaves, 8, 0x10, false), None);
        assert_eq!(access_misfit(&leaves, 0xc, 0xe, false), None);
        assert_eq!(access_misfit(&leaves, 0xc, 0x10, true), None);
        assert_eq!(
            access_misfit(&leaves, 8, 0xc, true).as_deref(),
            Some("are a float, but its member at 0x8 is an integer or pointer")
        );
        assert_eq!(
            access_misfit(&leaves, 0xd, 0xe, false).as_deref(),
            Some("start inside its member at 0xc")
        );
        assert_eq!(
            access_misfit(&leaves, 8, 0xe, false).as_deref(),
            Some("end inside its member at 0xc")
        );
        let union = [Leaf::Union {
            start: 8,
            end: 0x10,
            members: vec![vec![shifted(&float, 0)], vec![]],
        }];
        assert_eq!(access_misfit(&union, 0xd, 0xe, false), None);
        let union = [Leaf::Union {
            start: 0xc,
            end: 0x10,
            members: vec![vec![float]],
        }];
        assert_eq!(
            access_misfit(&union, 0xd, 0xe, false).as_deref(),
            Some("start inside its member at 0xc")
        );
    }

    /// A wide store over two byte arrays is in both arrays' notes.
    #[test]
    fn a_wide_access_over_two_byte_arrays_is_noted_in_both() {
        let fields = select(
            &set(&[
                (8, "uint64_t"),
                (8, "uint128_t"),
                (0xc, "uint32_t"),
                (0x10, "uint64_t"),
                (0x12, "uint16_t"),
            ]),
            &BTreeSet::from([0]),
        );
        let notes: Vec<(i64, u64, Option<&str>)> = fields
            .iter()
            .filter(|field| field.touched)
            .map(|field| (field.offset, field.bytes, field.note.as_deref()))
            .collect();
        assert_eq!(
            notes,
            vec![
                (
                    8,
                    8,
                    Some(
                        "accessed at different offsets (8 at 0x8, 16 at 0x8, 4 at 0xc), so no one \
                         field"
                    )
                ),
                (
                    0x10,
                    8,
                    Some(
                        "accessed at different offsets (16 at 0x8, 8 at 0x10, 2 at 0x12), so no \
                         one field"
                    )
                ),
            ]
        );
    }

    #[test]
    fn accesses_at_different_offsets_over_the_same_bytes_make_no_field() {
        let fields = select(
            &set(&[
                (8, "uint64_t"),
                (0xc, "float"),
                (0xc, "uint32_t"),
                (0x10, "uint32_t"),
                (0x10, "uint64_t"),
                (0x14, "uint32_t"),
                (0x18, "uint64_t"),
                (0x20, "uint32_t"),
            ]),
            &BTreeSet::from([0]),
        );
        let shown: Vec<(i64, u64, bool, Vec<&str>)> = fields
            .iter()
            .map(|field| {
                (
                    field.offset,
                    field.bytes,
                    field.touched,
                    field
                        .members
                        .iter()
                        .map(|member| member.name.as_str())
                        .collect(),
                )
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                (0, 8, false, vec!["vftable"]),
                (8, 8, true, vec!["bytes_8"]),
                (0x10, 4, false, vec!["field_10"]),
                (0x14, 4, false, vec!["field_14"]),
                (0x18, 8, false, vec!["field_18"]),
                (0x20, 4, false, vec!["field_20"]),
            ]
        );
        assert_eq!(
            fields[1].note.as_deref(),
            Some("accessed at different offsets (8 at 0x8, 4 at 0xc), so no one field")
        );
        let layout = Layout {
            struct_name: "Class_Timer".to_owned(),
            class_name: "Timer".to_owned(),
            fields,
            functions: 2,
            bases: Vec::new(),
            virtual_bases: Vec::new(),
            vtable_proofs: BTreeMap::new(),
            loaded_bases: Vec::new(),
            unloaded_bases: Vec::new(),
            base_ids: Vec::new(),
            accesses: Vec::new(),
        };
        let text = |offset: i64, spelling: &str, address: bool| {
            access_text(
                &layout,
                &Access {
                    offset,
                    spelling: spelling.to_owned(),
                },
                address,
                "this",
            )
            .0
        };
        assert_eq!(text(8, "uint64_t", false), "*(uint64_t *)&this->bytes_8");
        assert_eq!(text(8, "uint8_t", false), "*(uint8_t *)&this->bytes_8");
        assert_eq!(text(8, "uint64_t", true), "(uint64_t *)&this->bytes_8");
        assert_eq!(
            text(0xc, "float", false),
            "*(float *)((uint8_t *)&this->bytes_8 + 4)"
        );
        assert_eq!(text(0x10, "uint32_t", false), "this->field_10");
        let lines = definition(
            &layout,
            &BTreeMap::new(),
            &(0..layout.fields.len()).collect(),
            true,
        );
        assert!(
            lines.contains(
                &"    uint8_t bytes_8[8];  // accessed at different offsets (8 at 0x8, 4 at 0xc), \
                  so no one field"
                    .to_owned()
            ),
            "{lines:?}"
        );
    }

    /// Spellings of one type meet in one canonical name; different types
    /// never do.
    #[test]
    fn canonical_names_join_spellings_of_one_type_only() {
        let same = [
            (
                "ns::Hash<unsigned int, ns::Order<ns::Byte, 1>, 64u, ns::Base>",
                "ns::Hash<unsigned int, ns::Order<ns::Byte, 1>, 64, ns::Base>",
            ),
            ("A<B<int> >", "A<B<int>>"),
            ("V<long unsigned int, 0x10ul>", "V<unsigned long, 0x10>"),
            ("V<short int, long long int>", "V<short, long long>"),
            ("V<unsigned>", "V<unsigned int>"),
            ("V<signed>", "V<int>"),
            ("V<char const*>", "V<const char *>"),
            ("V<W<int> const&>", "V<const W<int>&>"),
            ("S#2", "S"),
            ("`anonymous namespace'::An", "`anonymous-namespace'::An"),
            ("`anonymous-namespace'::An", "(anonymous namespace)::An"),
            (
                "ns::`anonymous namespace'::T<int>",
                "ns::`anonymous-namespace'::T<int>",
            ),
        ];
        for (a, b) in same {
            assert_eq!(canonical_name(a), canonical_name(b), "{a} / {b}");
        }
        let different = [
            ("V<64>", "V<65>"),
            ("V<unsigned int>", "V<int>"),
            ("V<signed char>", "V<char>"),
            ("V<unsigned char>", "V<char>"),
            ("V<long>", "V<long long>"),
            ("V<char* const>", "V<const char*>"),
            ("V<int>", "V<int, A<int>>"),
            ("V<(E)1>", "V<1>"),
            ("ns::V", "V"),
            ("V<1.5f>", "V<1.5>"),
            ("`anonymous namespace'::An", "An"),
            ("`anonymous-namespace'::An", "ns::`anonymous-namespace'::An"),
            ("`anonymous-namespace'::An", "`anonymous-namespace'::Bn"),
        ];
        for (a, b) in different {
            assert_ne!(canonical_name(a), canonical_name(b), "{a} / {b}");
        }
        for spelling in ANONYMOUS_NAMESPACES {
            assert!(internal_linkage(&format!("{spelling}::An")), "{spelling}");
        }
        assert!(!internal_linkage("ns::An"));
        assert_eq!(
            canonical_name("A<B<unsigned int, 64u> const *, 1ul>"),
            "A<const B<unsigned int,64>*,1>"
        );
        // The suffix decides the instance: kept, `U<1>` and `U<1l>` (and
        // `V<1.5>` and `V<1.5l>`) differ; only their names with a literal
        // need that spelling to be chosen.
        for (a, b) in [
            ("U<1>", "U<1l>"),
            ("V<1.5>", "V<1.5l>"),
            ("U<1u>", "U<1ul>"),
        ] {
            assert_eq!(canonical_name(a), canonical_name(b), "{a} / {b}");
            assert_ne!(
                canonical_spelling(a, true),
                canonical_spelling(b, true),
                "{a} / {b}"
            );
        }
        assert_eq!(
            canonical_spelling("U<long unsigned int, 1UL> const", true),
            canonical_spelling("const U<unsigned long, 1ul>", true)
        );
        assert!(has_literal("U<1>") && has_literal("Ring<long int, 8>"));
        assert!(!has_literal("Box<int>") && !has_literal("Wide") && !has_literal("S#2"));
    }

    #[test]
    fn accesses_name_fields_with_their_own_type() {
        let layout = Layout {
            struct_name: "Class_Dog".to_owned(),
            class_name: "Dog".to_owned(),
            fields: select(
                &set(&[(8, "uint32_t"), (8, "float"), (0x10, "uint64_t")]),
                &BTreeSet::from([0]),
            ),
            functions: 2,
            bases: vec![("Animal".to_owned(), 0)],
            virtual_bases: Vec::new(),
            vtable_proofs: BTreeMap::from([(0, VtableProof::Proven)]),
            loaded_bases: Vec::new(),
            unloaded_bases: Vec::new(),
            base_ids: Vec::new(),
            accesses: Vec::new(),
        };
        let text = |offset: i64, spelling: &str, address: bool| {
            access_text(
                &layout,
                &Access {
                    offset,
                    spelling: spelling.to_owned(),
                },
                address,
                "this",
            )
            .0
        };
        assert_eq!(text(8, "uint32_t", false), "this->field_8");
        assert_eq!(text(8, "float", false), "this->field_8_f");
        assert_eq!(text(8, "int32_t", false), "*(int32_t *)&this->field_8");
        assert_eq!(text(8, "uint32_t", true), "&this->field_8");
        assert_eq!(
            text(0x14, "uint32_t", false),
            "*(uint32_t *)((uint8_t *)&this->field_10 + 4)"
        );
        assert_eq!(
            text(0x20, "uint64_t *", false),
            "*(uint64_t **)((uint8_t *)this + 0x20)"
        );
        assert_eq!(
            text(-8, "uint64_t", false),
            "*(uint64_t *)((uint8_t *)this - 0x8)"
        );
        let used = BTreeSet::from([0, 2]);
        assert_eq!(
            definition(&layout, &BTreeMap::new(), &used, false),
            vec![
                "// Class_Dog: Dog (inferred from the accesses through `this` of 2 functions; \
                 fields this function uses, 3 known; bases: Animal at 0x0)",
                "struct Class_Dog {",
                "    void *vftable;  // vtable pointer (proven: the RTTI of Dog places one at 0x0)",
                "    uint8_t pad_8[8];",
                "    uint64_t field_10;",
                "};",
            ]
        );
        assert_eq!(
            definition(&layout, &BTreeMap::new(), &BTreeSet::new(), false)[1..],
            ["struct Class_Dog;"]
        );
    }

    #[test]
    fn code_behind_a_test_of_a_vtable_slot_is_found() {
        let lines = |text: &str| -> Vec<String> { text.lines().map(str::to_owned).collect() };
        let found = |text: &str| {
            let body = lines(text);
            let body: Vec<&str> = body.iter().map(String::as_str).collect();
            let mut guarded: Vec<(usize, Vec<u64>)> =
                speculated_lines(&body, "rdi", &|slot| (slot == 0x4fa0).then_some(0x7000))
                    .into_iter()
                    .collect();
            guarded.sort();
            guarded
        };
        // `!=` with an `else` block: the else block.
        let text = "    v1 = *(uint64_t*)(*(uint64_t*)rdi + 0x9c0);
    if (v1 != 0x5000) {
        v2 = (*v1)(rdi);
    } else {
        v3 = rdi[0x392];
        v4 = v3 + 1;
    }
    v5 = rdi[2];";
        assert_eq!(found(text), vec![(4, vec![0x5000]), (5, vec![0x5000])]);
        // `==` returning on one line, the table read through a variable.
        let text = "    uint64_t v6 = rdi->field_0;
    uint64_t v1 = *(uint64_t*)(v6 + 0x10);
    if (v1 == 0x12a0) return rdi->field_10;
    return rdi->field_8;";
        assert_eq!(found(text), vec![(2, vec![0x12a0])]);
        // `!=` whose block returns: the rest of the enclosing block.
        let text = "    if (rsi != 0) {
        if (*(uint64_t*)(*(uint64_t*)rdi + 0x40) != 0x7000) {
            v1 = rdi[1];
            return v1;
        }
        v2 = rdi[9];
    }
    v3 = rdi[3];";
        assert_eq!(found(text), vec![(5, vec![0x7000])]);
        // Not a slot of this object's table, a slot read reassigned, or a
        // test that is not equality with one address: nothing.
        let text = "    v1 = *(uint64_t*)(*(uint64_t*)rsi + 0x40);
    if (v1 == 0x7000) return rdi[4];
    v2 = *(uint64_t*)(*(uint64_t*)rdi + 0x40);
    v2 = rdi[5];
    if (v2 == 0x7000) return rdi[6];
    v3 = *(uint64_t*)(*(uint64_t*)rdi + 0x48);
    if (v3 != 0x7000 && rdi[7] != 0) return 0;
    if (v3 == rdi[8]) return 1;";
        assert_eq!(found(text), vec![]);
        // A GOT slot whose function is known, and a function's label.
        let text = "    uint64_t v1 = *(uint64_t*)(rdi->field_0 + 0x10);
    if (v1 == g_4fa0) return rdi->field_10;
    if (v1 == sub_2190) return rdi->field_18;
    if (v1 == g_4fb0) return rdi->field_20;
    return rdi->field_8;";
        assert_eq!(found(text), vec![(1, vec![0x7000]), (2, vec![0x2190])]);
        // A typed table pointer and its fields, guards nested: the first
        // `!=` block returns, so the rest is under it; the line under
        // the second has both functions.
        let text = "    struct s_21a0_1 *v1 = *(struct s_21a0_1 **)&rdi->field_0;
    uint64_t v2 = v1->field_10;
    if (v2 != 0x1250) {
        v3 = (*v2)(rdi);
        return v3 + rdi->field_8;
    }
    uint64_t v4 = v1->field_18;
    uint64_t v5 = rdi->field_18;
    if (v4 == 0x1260) return (rdi->field_20 + v5) + rdi->field_8;
    uint64_t v6 = (*v4)(rdi);
    return v6 + v5 + rdi->field_8;";
        assert_eq!(
            found(text),
            vec![
                (6, vec![0x1250]),
                (7, vec![0x1250]),
                (8, vec![0x1250, 0x1260]),
                (9, vec![0x1250]),
                (10, vec![0x1250]),
            ]
        );
        // A field of a pointer that is not the object's table: nothing.
        let text = "    struct s_1 *v1 = *(struct s_1 **)&rdi->field_8;
    uint64_t v2 = v1->field_10;
    if (v2 == 0x1250) return rdi->field_18;";
        assert_eq!(found(text), vec![]);
    }
}
