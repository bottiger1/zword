//! Sizes, alignment and struct/union/bitfield layout under an ABI.
//!
//! Rules (checked against clang's record-layout dumps and GCC, see the
//! tests): natural alignment per [`Abi`]; a member goes at the next multiple
//! of min(its alignment, pack); a struct is aligned to its largest member
//! alignment (capped by pack) and its size rounded up to it. Bitfields follow
//! GCC (System V, AAPCS, Apple) or MSVC (`win64`, `win32-x86`) allocation.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::types::c::{Resolver, render};
use crate::types::model::{Abi, DefKind, Encoding, Field, MAX_TYPE_DEPTH, Ty, TypeDef};
use crate::types::ranges::Bounds;

/// The largest struct, union or variable accepted (4 GiB).
pub const MAX_OBJECT_SIZE: u64 = 1 << 32;

/// Typedef chains and nested aggregates followed at most this deep.
const MAX_RESOLVE_DEPTH: usize = MAX_TYPE_DEPTH;
/// Members [`member_at`] looks at for one lookup. A lookup follows the one
/// member that contains the offset at each level, and every member of a
/// union; with file-supplied offsets every field of every level can
/// overlap, and k overlapping fields over the depth limit are k^32 paths.
/// Real lookups visit tens of members (the widest Windows unions a few
/// hundred); past this many the lookup ends as [`MemberLookupCut`], which
/// [`member_at`] reports as no member (callers show the plain offset).
pub const MAX_MEMBER_STEPS: u32 = 4096;

/// A member lookup that was given up at `MAX_MEMBER_STEPS`: neither a
/// member nor proof that there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemberLookupCut;

/// Per-field attributes the model has no place for (`aligned(n)`, `packed`
/// on one member); used by the parser when it lays out what it read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FieldAttr {
    pub align: Option<u32>,
    pub packed: bool,
}

/// A step of a member access path: `.name` or `[index]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathStep {
    Field(String),
    Index(u64),
}

/// The Windows ABIs, which use MSVC bitfield allocation.
pub fn is_windows(abi: &Abi) -> bool {
    matches!(abi.name, "win64" | "win32-x86") || abi.name.starts_with("win")
}

/// AAPCS (32 and 64-bit Linux ARM): unnamed and zero-width bitfields count
/// toward the struct alignment.
fn unnamed_bitfields_align(abi: &Abi) -> bool {
    abi.name.starts_with("aapcs")
}

fn base_align(name: &str, size: u32, abi: &Abi) -> u32 {
    if name == "long double" {
        return abi.long_double.1.max(1);
    }
    match size {
        0 => 1,
        1 | 2 | 4 => size,
        8 => abi.align_8.max(1),
        16 => 16,
        _ => {
            // Odd sizes (a producer's 3-byte or 12-byte base type): the
            // largest power of two that divides the size, at most 16.
            let p = 1u32 << size.trailing_zeros().min(4);
            p.min(16)
        }
    }
}

fn named_text(kind: DefKind, name: &str) -> String {
    match kind {
        DefKind::Typedef => name.to_string(),
        k => format!("{} {}", k.keyword(), name),
    }
}

/// Size and alignment of a type under the ABI, resolving names through the
/// resolver (bounded depth; None when unknown, incomplete, void or a
/// function).
pub fn size_align(ty: &Ty, abi: &Abi, resolver: &dyn Resolver) -> Option<(u64, u32)> {
    size_align_checked(ty, abi, resolver, 0).ok()
}

/// [`size_align`] with the reason when there is no size.
pub fn size_align_checked(
    ty: &Ty,
    abi: &Abi,
    r: &dyn Resolver,
    depth: usize,
) -> Result<(u64, u32), String> {
    if depth > MAX_RESOLVE_DEPTH {
        return Err("type is nested too deeply (or a typedef refers to itself)".into());
    }
    match ty {
        Ty::Void => Err("'void' has no size".into()),
        Ty::Base { name, size, .. } => Ok((*size as u64, base_align(name, *size, abi))),
        Ty::Named { kind, name } => {
            let missing = || {
                format!(
                    "'{}' is not defined; define it earlier or refer to it through a pointer",
                    named_text(*kind, name)
                )
            };
            if *kind == DefKind::Typedef {
                let def = r.lookup(*kind, name).ok_or_else(missing)?;
                return match &def.target {
                    Some(t) => size_align_checked(t, abi, r, depth + 1),
                    None => Err(format!("typedef '{name}' has no target type")),
                };
            }
            let (size, align, declaration_only) = r.layout_of(*kind, name).ok_or_else(missing)?;
            if declaration_only {
                return Err(format!(
                    "'{}' is only declared, not defined; define it earlier or refer to it through a pointer",
                    named_text(*kind, name)
                ));
            }
            match size {
                Some(s) => Ok((s, align.unwrap_or(1).max(1))),
                None => Err(format!("'{}' has no known size", named_text(*kind, name))),
            }
        }
        Ty::Pointer { size, .. } => Ok((*size as u64, (*size).max(1))),
        Ty::Array { of, count } => {
            let (es, ea) = size_align_checked(of, abi, r, depth + 1)?;
            match count {
                None => Ok((0, ea)),
                Some(n) => match es.checked_mul(*n) {
                    Some(s) if s <= MAX_OBJECT_SIZE => Ok((s, ea)),
                    _ => Err(format!(
                        "array of {n} elements of {es} bytes is larger than 4 GiB"
                    )),
                },
            }
        }
        Ty::Function(_) => Err("a function type has no size; use a pointer to it".into()),
        Ty::Qualified { ty, .. } => size_align_checked(ty, abi, r, depth + 1),
        Ty::Unknown { size: Some(n), .. } => Ok((*n, 1)),
        Ty::Unknown { size: None, .. } => Err("an unknown type of unknown size has no size".into()),
    }
}

/// Size and alignment of an integer type (base integer, `_Bool`, enum, or a
/// typedef or qualified form of one), for bitfields and enum underlying types.
pub fn int_size_align(ty: &Ty, abi: &Abi, r: &dyn Resolver) -> Option<(u64, u32)> {
    let mut t = ty.clone();
    for _ in 0..=MAX_RESOLVE_DEPTH {
        match t {
            Ty::Base {
                ref name,
                size,
                encoding,
            } => {
                return match encoding {
                    Encoding::Float | Encoding::Other => None,
                    _ if size == 0 => None,
                    _ => Some((size as u64, base_align(name, size, abi))),
                };
            }
            Ty::Qualified { ty, .. } => t = *ty,
            Ty::Named {
                kind: DefKind::Typedef,
                ref name,
            } => t = r.lookup(DefKind::Typedef, name)?.target?,
            Ty::Named {
                kind: DefKind::Enum,
                ref name,
            } => {
                let d = r.lookup(DefKind::Enum, name)?;
                let s = d.size.filter(|s| *s > 0)?;
                return Some((s, d.align.unwrap_or(4).max(1)));
            }
            _ => return None,
        }
    }
    None
}

/// Fill size, align and field offsets/bits of a struct or union definition
/// whose fields are in declaration order (a bitfield has `bits: Some((_,
/// width))`). An enum gets its size (4, 8 for GCC when a value needs it, or
/// its underlying type's). A typedef or a declaration is left as it is.
pub fn lay_out(
    def: &mut TypeDef,
    abi: &Abi,
    resolver: &dyn Resolver,
    pack: Option<u32>,
) -> Result<(), String> {
    lay_out_ext(def, abi, resolver, pack, &[], None)
}

fn align_up(v: u64, a: u64) -> Option<u64> {
    if a <= 1 {
        return Some(v);
    }
    v.checked_add(a - 1).map(|x| x / a * a)
}

fn too_big(name: &str) -> String {
    format!("'{name}' is larger than 4 GiB")
}

/// [`lay_out`] with per-field attributes (indexed like `def.fields`; missing
/// entries mean none) and a declared alignment for the whole definition.
pub fn lay_out_ext(
    def: &mut TypeDef,
    abi: &Abi,
    r: &dyn Resolver,
    pack: Option<u32>,
    attrs: &[FieldAttr],
    declared_align: Option<u32>,
) -> Result<(), String> {
    if def.declaration_only {
        return Ok(());
    }
    match def.kind {
        DefKind::Typedef => Ok(()),
        DefKind::Enum => {
            let (s, a) = match &def.target {
                Some(t) => int_size_align(t, abi, r).ok_or_else(|| {
                    format!(
                        "the underlying type of enum '{}' is not an integer type",
                        def.name
                    )
                })?,
                None => {
                    let fits32 = def
                        .enumerators
                        .iter()
                        .all(|(_, v)| *v >= i32::MIN as i64 && *v <= i32::MAX as i64)
                        || def
                            .enumerators
                            .iter()
                            .all(|(_, v)| *v >= 0 && *v <= u32::MAX as i64);
                    if fits32 || is_windows(abi) {
                        (4, 4)
                    } else {
                        (8, abi.align_8)
                    }
                }
            };
            def.size = Some(s);
            def.align = Some(a);
            Ok(())
        }
        DefKind::Struct => lay_out_struct(def, abi, r, pack, attrs, declared_align),
        DefKind::Union => lay_out_union(def, abi, r, pack, attrs, declared_align),
    }
}

fn shown(name: &str) -> &str {
    if name.is_empty() { "(unnamed)" } else { name }
}

/// Effective alignment of a member: natural, 1 when packed, capped by
/// pack, raised by an `aligned(n)` attribute.
fn effective_align(natural: u32, attr: FieldAttr, pack: Option<u32>) -> u32 {
    let mut a = if attr.packed { 1 } else { natural.max(1) };
    if let Some(p) = pack {
        a = a.min(p.max(1));
    }
    if let Some(x) = attr.align {
        a = a.max(x);
    }
    a
}

fn field_size(
    f_name: &str,
    ty: &Ty,
    abi: &Abi,
    r: &dyn Resolver,
    last: bool,
    kind: DefKind,
) -> Result<(u64, u32), String> {
    if let Ty::Array { of, count: None } = ty {
        if !last && kind == DefKind::Struct {
            return Err(format!(
                "flexible array member '{}' must be the last member",
                shown(f_name)
            ));
        }
        let (_, a) = size_align_checked(of, abi, r, 1)
            .map_err(|m| format!("field '{}' has an incomplete type: {m}", shown(f_name)))?;
        return Ok((0, a));
    }
    size_align_checked(ty, abi, r, 0).map_err(|m| {
        format!(
            "field '{}' ({}) has an incomplete type: {m}",
            shown(f_name),
            render(ty, "")
        )
    })
}

fn bitfield_unit(
    f_name: &str,
    ty: &Ty,
    width: u32,
    abi: &Abi,
    r: &dyn Resolver,
) -> Result<(u64, u32), String> {
    let (s, a) = int_size_align(ty, abi, r).ok_or_else(|| {
        format!(
            "bitfield '{}' must have an integer or enum type",
            shown(f_name)
        )
    })?;
    if width as u64 > s * 8 {
        return Err(format!(
            "bitfield '{}' is {width} bits wide but its type has only {} bits",
            shown(f_name),
            s * 8
        ));
    }
    if width == 0 && !f_name.is_empty() {
        return Err(format!(
            "bitfield '{f_name}' has zero width; only unnamed bitfields may be ': 0'"
        ));
    }
    Ok((s, a))
}

fn lay_out_struct(
    def: &mut TypeDef,
    abi: &Abi,
    r: &dyn Resolver,
    pack: Option<u32>,
    attrs: &[FieldAttr],
    declared_align: Option<u32>,
) -> Result<(), String> {
    let msvc = is_windows(abi);
    let aapcs = unnamed_bitfields_align(abi);
    let name = def.name.clone();
    let n = def.fields.len();
    let mut bit: u64 = 0;
    let mut max_align: u32 = 1;
    // MSVC: the open storage unit (byte offset, size in bytes, bits used).
    let mut unit: Option<(u64, u64, u64)> = None;
    let limit_bits = MAX_OBJECT_SIZE * 8;
    for i in 0..n {
        let attr = attrs.get(i).copied().unwrap_or_default();
        let (f_name, f_ty, f_bits) = {
            let f = &def.fields[i];
            (f.name.clone(), f.ty.clone(), f.bits)
        };
        if let Some((_, w)) = f_bits {
            let (s, a) = bitfield_unit(&f_name, &f_ty, w, abi, r)?;
            // GCC ignores `packed` on a bitfield while a pack value is in
            // force: its alignment is min(natural, pack) (gcc 13, clang 18).
            let attr_b = if !msvc && pack.is_some() {
                FieldAttr {
                    packed: false,
                    ..attr
                }
            } else {
                attr
            };
            let eff = effective_align(a, attr_b, pack);
            let w64 = w as u64;
            let (offset, bit_in_unit);
            if msvc {
                if w == 0 {
                    if let Some((uo, us, _)) = unit.take() {
                        bit = (uo + us) * 8;
                        bit = align_up(bit, eff as u64 * 8).ok_or_else(|| too_big(&name))?;
                        max_align = max_align.max(eff);
                    }
                    def.fields[i].offset = bit / 8;
                    def.fields[i].bits = Some((0, 0));
                    continue;
                }
                match unit {
                    Some((uo, us, used)) if us == s && used + w64 <= s * 8 => {
                        offset = uo;
                        bit_in_unit = used;
                        unit = Some((uo, us, used + w64));
                    }
                    _ => {
                        if let Some((uo, us, _)) = unit.take() {
                            bit = (uo + us) * 8;
                        }
                        let off =
                            align_up(bit.div_ceil(8), eff as u64).ok_or_else(|| too_big(&name))?;
                        unit = Some((off, s, w64));
                        offset = off;
                        bit_in_unit = 0;
                        bit = off * 8;
                        max_align = max_align.max(eff);
                    }
                }
            } else {
                if w == 0 {
                    // GCC aligns to the type's natural alignment even under
                    // a pack value (and AAPCS counts it, uncapped).
                    bit = align_up(bit, a as u64 * 8).ok_or_else(|| too_big(&name))?;
                    if aapcs {
                        max_align = max_align.max(a);
                    }
                    def.fields[i].offset = bit / 8;
                    def.fields[i].bits = Some((0, 0));
                    continue;
                }
                // Under a pack value or `packed`, GCC lets a bitfield
                // straddle its type's alignment boundary.
                let packed = pack.is_some() || eff < a;
                if attr.align.is_some() {
                    bit = align_up(bit, eff as u64 * 8).ok_or_else(|| too_big(&name))?;
                } else if !packed && (bit % (a as u64 * 8)) + w64 > s * 8 {
                    bit = align_up(bit, a as u64 * 8).ok_or_else(|| too_big(&name))?;
                }
                // The storage unit: aligned to the type size when the field
                // fits in it, else the byte holding its first bit.
                let mut uo = bit / (s * 8) * s;
                if bit - uo * 8 + w64 > s * 8 {
                    uo = bit / 8;
                }
                offset = uo;
                bit_in_unit = bit - uo * 8;
                bit += w64;
                if !f_name.is_empty() || aapcs {
                    max_align = max_align.max(eff);
                }
            }
            if bit > limit_bits || offset > MAX_OBJECT_SIZE {
                return Err(too_big(&name));
            }
            def.fields[i].offset = offset;
            def.fields[i].bits = Some((bit_in_unit as u32, w));
            continue;
        }
        if let Some((uo, us, _)) = unit.take() {
            bit = (uo + us) * 8;
        }
        let (sz, a) = field_size(&f_name, &f_ty, abi, r, i + 1 == n, DefKind::Struct)?;
        let eff = effective_align(a, attr, pack);
        let off = align_up(bit.div_ceil(8), eff as u64).ok_or_else(|| too_big(&name))?;
        let end = off
            .checked_add(sz)
            .filter(|e| *e <= MAX_OBJECT_SIZE)
            .ok_or_else(|| too_big(&name))?;
        def.fields[i].offset = off;
        def.fields[i].bits = None;
        bit = end * 8;
        max_align = max_align.max(eff);
    }
    if let Some((uo, us, _)) = unit.take() {
        bit = (uo + us) * 8;
    }
    if let Some(d) = declared_align {
        max_align = max_align.max(d);
    }
    let mut size = bit.div_ceil(8);
    if msvc && n == 0 {
        // clang's MSVC-compatible C layout gives an empty struct 4 bytes.
        size = 4;
    }
    let size = align_up(size, max_align as u64)
        .filter(|s| *s <= MAX_OBJECT_SIZE)
        .ok_or_else(|| too_big(&name))?;
    def.size = Some(size);
    def.align = Some(max_align);
    Ok(())
}

fn lay_out_union(
    def: &mut TypeDef,
    abi: &Abi,
    r: &dyn Resolver,
    pack: Option<u32>,
    attrs: &[FieldAttr],
    declared_align: Option<u32>,
) -> Result<(), String> {
    let msvc = is_windows(abi);
    let aapcs = unnamed_bitfields_align(abi);
    let name = def.name.clone();
    let n = def.fields.len();
    let mut max_size: u64 = 0;
    let mut max_align: u32 = 1;
    for i in 0..n {
        let attr = attrs.get(i).copied().unwrap_or_default();
        let (f_name, f_ty, f_bits) = {
            let f = &def.fields[i];
            (f.name.clone(), f.ty.clone(), f.bits)
        };
        def.fields[i].offset = 0;
        if let Some((_, w)) = f_bits {
            let (s, a) = bitfield_unit(&f_name, &f_ty, w, abi, r)?;
            let attr_b = if !msvc && pack.is_some() {
                FieldAttr {
                    packed: false,
                    ..attr
                }
            } else {
                attr
            };
            let eff = effective_align(a, attr_b, pack);
            def.fields[i].bits = Some((0, w));
            if msvc {
                // MSVC ignores bitfield alignment in unions.
                if w > 0 {
                    max_size = max_size.max(s);
                }
            } else {
                if w > 0 {
                    max_size = max_size.max((w as u64).div_ceil(8));
                }
                if (!f_name.is_empty() && w > 0) || aapcs {
                    max_align = max_align.max(eff);
                }
            }
            continue;
        }
        let (sz, a) = field_size(&f_name, &f_ty, abi, r, true, DefKind::Union)?;
        let eff = effective_align(a, attr, pack);
        def.fields[i].bits = None;
        max_size = max_size.max(sz);
        max_align = max_align.max(eff);
    }
    if let Some(d) = declared_align {
        max_align = max_align.max(d);
    }
    let size = align_up(max_size, max_align as u64)
        .filter(|s| *s <= MAX_OBJECT_SIZE)
        .ok_or_else(|| too_big(&name))?;
    def.size = Some(size);
    def.align = Some(max_align);
    Ok(())
}

/// The array a type is (through typedefs and qualifiers).
fn array_of(ty: &Ty, r: &dyn Resolver) -> Option<(Ty, Option<u64>)> {
    let mut t = ty.clone();
    for _ in 0..=MAX_RESOLVE_DEPTH {
        match t {
            Ty::Qualified { ty, .. } => t = *ty,
            Ty::Named {
                kind: DefKind::Typedef,
                ref name,
            } => t = r.lookup(DefKind::Typedef, name)?.target?,
            Ty::Array { of, count } => return Some((*of, count)),
            _ => return None,
        }
    }
    None
}

/// The member reached at exactly `offset` with exactly `size` bytes,
/// descending into nested structs, unions and arrays: the access path (an
/// anonymous member adds no step) and the member's type. The deepest exact
/// match wins (`a.b.c` over `a.b` when both start there with that size);
/// in a union the first member that matches. None when nothing matches
/// exactly (an offset inside a member, a different size, a bitfield).
pub fn member_at(
    def: &TypeDef,
    offset: u64,
    size: u64,
    abi: &Abi,
    resolver: &dyn Resolver,
) -> Option<(Vec<PathStep>, Ty)> {
    member_at_checked(def, offset, size, abi, resolver)
        .ok()
        .flatten()
}

/// [`member_at`], telling a lookup that found no member (`Ok(None)`) from
/// one that was given up because the type's members overlap too much to
/// search (`Err`).
pub fn member_at_checked(
    def: &TypeDef,
    offset: u64,
    size: u64,
    abi: &Abi,
    resolver: &dyn Resolver,
) -> Result<Option<(Vec<PathStep>, Ty)>, MemberLookupCut> {
    member_read_as(def, offset, size, None, abi, resolver)
}

/// What an access takes the bytes it reads or writes as, which says which of
/// the members of a union it is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadAs {
    /// A floating-point number: the first member that is one.
    Float,
    /// An integer that is computed with: the first member that is an
    /// integer, an enum or a `bool`.
    Integer,
}

impl ReadAs {
    fn fits(self, ty: &Ty, r: &dyn Resolver) -> bool {
        match (self, scalar_of(ty, r)) {
            (Self::Float, Some(Ty::Base { encoding, .. })) => encoding == Encoding::Float,
            (Self::Integer, Some(Ty::Base { encoding, .. })) => {
                !matches!(encoding, Encoding::Float | Encoding::Other)
            }
            (Self::Integer, Some(Ty::Named { kind, .. })) => kind == DefKind::Enum,
            _ => false,
        }
    }
}

/// `ty` without its qualifiers and typedefs.
fn scalar_of(ty: &Ty, r: &dyn Resolver) -> Option<Ty> {
    let mut t = ty.clone();
    for _ in 0..=MAX_RESOLVE_DEPTH {
        match t {
            Ty::Qualified { ty, .. } => t = *ty,
            Ty::Named {
                kind: DefKind::Typedef,
                ref name,
            } => t = r.lookup(DefKind::Typedef, name)?.target?,
            other => return Some(other),
        }
    }
    None
}

/// [`member_at_checked`] of the members `read` can be of alone: in a union
/// the first of those, elsewhere the one there is or none.
pub fn member_read_as(
    def: &TypeDef,
    offset: u64,
    size: u64,
    read: Option<ReadAs>,
    abi: &Abi,
    resolver: &dyn Resolver,
) -> Result<Option<(Vec<PathStep>, Ty)>, MemberLookupCut> {
    let mut search = Search {
        size,
        read,
        abi,
        r: resolver,
        steps: MAX_MEMBER_STEPS,
        defs: HashMap::new(),
        failed: HashSet::new(),
        depth_cut: false,
    };
    let mut path = Vec::new();
    match search.in_def(def, offset, 0, &mut path) {
        Some(ty) => Ok(Some((path, ty))),
        None if search.steps == 0 => Err(MemberLookupCut),
        None => Ok(None),
    }
}

/// A step of an access path some of whose indices are computed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScaledStep {
    Field(String),
    /// `at` and each term (by its place in the scales) that many times.
    Index {
        at: i64,
        terms: Vec<(usize, i64)>,
    },
}

/// What is known to be read or written from an address on: `size` bytes at
/// `delta`. `float` where they are computed with as a floating-point number:
/// otherwise they may still be one, which compilers move in integer
/// registers too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Touched {
    pub delta: i64,
    pub size: u64,
    pub float: bool,
    /// Set to 0 or copied, no more: compilers store an integer 0 from a
    /// floating-point register they cleared, and do both to several members
    /// at once, so neither the size nor the kind is known.
    pub moved: bool,
}

/// An index: its constant, the values by their place with what each is
/// multiplied by, and the length of the dimension.
type Indexed = (i64, Vec<(usize, i64)>, Option<i64>);

/// Which members of a size start at a place, and whether smaller ones do.
#[derive(Debug, Clone, Copy, Default)]
struct Kinds {
    float: bool,
    other: bool,
    smaller: bool,
}

/// How the member at a place compares with what is [`Touched`] there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Same,
    /// A floating-point member read or written as an integer.
    Unsure,
    /// A member of another kind computed with as a floating-point number.
    Other,
}

/// What a pointer to `pointee` reaches at `offset` bytes and `scales` times
/// values that are not known: the access path, its first step the index
/// from the pointer, and the type there. With `size`, a member of exactly
/// that many bytes; without, the outermost element or member that starts
/// there.
///
/// The address is the same whichever array the values index, but the name
/// is not, and the constant alone does not say which it is: `a[i - 1]`
/// starts before `a`, where another member lies. So every array that could
/// be indexed is found, and one is taken only where it is
/// - the one the constant is the start of, each value times the size of an
///   element of its own dimension, and no array but it has the kind of
///   member that is read there;
/// - the only one the constant lies in, with none behind it as near as its
///   own start is; or
/// - the only one the constant lies one element before (`a[i - 1]`), where
///   `touched` are members of it and, for values of one size, not of what
///   lies at the constant itself: `(&v.x)[i]` runs over members that are no
///   array.
///
/// An index that is a multiple of a value gives way to one that is the value
/// itself, wherever that array is, is taken only of the one array there is,
/// and is none where the multiple is the array's length or more.
///
/// An array whose elements have no members of the sizes of `touched`, or
/// none that is a floating-point number where one is, is left out where
/// another has.
///
/// `bounds` is what is known of each value, or is empty. An array one of
/// whose indices the code itself says to be outside of it is none of those,
/// and the others it says so of are not named where one is left that all the
/// values lie in. Of one the values are not known to lie in, `a[i]` is only
/// taken where no other array has such a member: `b[i - 8]` is the same
/// address. An array that ends before the constant is none of them, as only
/// values below 0 would index it. Nor is one of a union named where another
/// member of the union has an array that would do as well.
#[allow(clippy::too_many_arguments)]
pub fn scaled_member_at(
    pointee: &Ty,
    offset: i64,
    scales: &[i64],
    size: Option<u64>,
    touched: &[Touched],
    bounds: &[Bounds],
    abi: &Abi,
    resolver: &dyn Resolver,
) -> Option<(Vec<ScaledStep>, Ty)> {
    let lookup = (offset, scales, size, touched, bounds);
    let (path, ty, sole) = first_scaled_at(pointee, lookup, abi, resolver)?;
    sole.then_some((path, ty))
}

/// Whether [`scaled_member_at`] finds something there, be it one of several
/// members of a union.
pub fn has_scaled_member(
    pointee: &Ty,
    (offset, scale, size): (i64, i64, u64),
    touched: &[Touched],
    abi: &Abi,
    resolver: &dyn Resolver,
) -> bool {
    let lookup = (offset, &[scale][..], Some(size), touched, &[][..]);
    first_scaled_at(pointee, lookup, abi, resolver).is_some()
}

/// What [`scaled_member_at`] looks for: its `offset`, `scales`, `size`,
/// `touched` and `bounds`.
type Lookup<'l> = (i64, &'l [i64], Option<u64>, &'l [Touched], &'l [Bounds]);

/// [`scaled_member_at`], of a union the first member that does, with whether
/// no other member of it would do as well.
fn first_scaled_at(
    pointee: &Ty,
    (offset, scales, size, touched, bounds): Lookup<'_>,
    abi: &Abi,
    resolver: &dyn Resolver,
) -> Option<(Vec<ScaledStep>, Ty, bool)> {
    let (element, _) = size_align(pointee, abi, resolver)?;
    let element = i64::try_from(element).ok().filter(|size| *size > 0)?;
    if scales.iter().any(|scale| *scale <= 0) {
        return None;
    }
    let number =
        |touched: &Touched| touched.delta == 0 && Some(touched.size) == size && touched.float;
    let mut scaled = Scaled {
        scales,
        size,
        read: touched.iter().any(number).then_some(ReadAs::Float),
        abi,
        r: resolver,
        steps: MAX_MEMBER_STEPS,
        found: Vec::new(),
        arrays: 0,
        diagonal: false,
    };
    let all: Vec<usize> = (0..scales.len()).collect();
    let (terms, left) = scaled.taken(&all, element);
    let at = offset.div_euclid(element);
    if terms.is_empty() && at != 0 {
        return None;
    }
    let within = offset.rem_euclid(element);
    let mut path = vec![ScaledStep::Index { at, terms }];
    if left.is_empty() {
        let within = u64::try_from(within).ok()?;
        let ty = scaled.settled(pointee, within, &mut path)?;
        return Some((path, ty, true));
    }
    let left_scales: Vec<i64> = left.iter().map(|term| scales[*term]).collect();
    scaled.arrays(pointee, within, 0, &left, 0, &mut path)?;
    let mut found = std::mem::take(&mut scaled.found);
    // An address the text goes on from into other members is not of the array
    // it lies in, but what the addresses of several have in common.
    found.retain(|reach| {
        touched.iter().all(|touched| {
            let at = within
                .saturating_add(touched.delta)
                .saturating_sub(reach.start);
            touched.delta >= 0 && reach.length.is_none_or(|length| at < length)
        })
    });
    let all = found;
    // Where a loop starts or ends may be said of another one: it takes the
    // name from an array, and does not say that another is not meant.
    let found: Vec<&Reached> = (all.iter())
        .filter(|reach| !reach.outside(bounds))
        .collect();
    let fits = |reach: &Reached| {
        !touched.is_empty()
            && touched.iter().all(|touched| {
                within
                    .checked_add(touched.delta)
                    .is_some_and(|at| reach.holds(at, touched, abi, resolver))
            })
    };
    // `b[i][i - 1]` adds the bytes of a row and of an element for each `i`,
    // which is no index of `b` and may be one of another array: a whole
    // number of its elements, or the bytes of one.
    let (alone, diagonal) = (scaled.arrays == 1, scaled.diagonal);
    let kind = |reach: &Reached| reach.kind(within, touched, abi, resolver);
    // `a[i]` and `b[i - 8]` are one address. Which it is, only the values of
    // `i` say, where both have such a member.
    let meant = |reach: &Reached| {
        reach.contains(bounds)
            || !all.iter().any(|other| {
                other.natural
                    && other.ty.is_some()
                    && !other.overlaps(reach)
                    && !other.beyond(bounds)
                    && (touched.is_empty() || fits(other))
                    && matches!(
                        (kind(other), kind(reach)),
                        (Kind::Same, _) | (Kind::Unsure, Kind::Unsure)
                    )
            })
    };
    // Members of one union lie in one place: one the values index as they are
    // before the others.
    let one = |list: &[&Reached]| {
        let first = list.iter().find(|reach| reach.natural).or(list.first())?;
        let sole = !list
            .iter()
            .any(|other| other.natural == first.natural && other.beside(first));
        (list.iter().all(|other| other.overlaps(first)) && meant(first))
            .then(|| Some((first.path.clone(), first.ty.clone()?, sole)))
            .flatten()
    };
    let known: Vec<&Reached> = found
        .iter()
        .copied()
        .filter(|reach| reach.ty.is_some() && reach.contains(bounds) && reach.natural)
        .filter(|reach| touched.is_empty() || fits(reach))
        .collect();
    if !known.is_empty() && !diagonal {
        return one(&known);
    }
    let start: Vec<&Reached> = found
        .iter()
        .copied()
        .filter(|reach| reach.begins() && reach.ty.is_some())
        .filter(|reach| kind(reach) != Kind::Other)
        .collect();
    if !start.is_empty() {
        // An integer read where a floating-point member lies is a copy of
        // it, or an integer of another array.
        let mut others = found.iter().filter(|reach| reach.ty.is_some());
        let sure = start.iter().any(|reach| kind(reach) == Kind::Same)
            || !others.any(|reach| fits(reach) && kind(reach) == Kind::Same);
        return if sure { one(&start) } else { None };
    }
    let mut left: Vec<&Reached> = found.iter().copied().filter(|reach| fits(reach)).collect();
    let fitting = !left.is_empty();
    if !fitting {
        left = found.clone();
    }
    if diagonal || !alone && !left.iter().any(|reach| reach.natural) {
        return None;
    }
    // `a[i * 8]` is the less likely where `e[i - 2]` may be meant.
    let direct = left.iter().any(|reach| reach.natural);
    let (inside, behind): (Vec<&Reached>, Vec<&Reached>) =
        left.into_iter().partition(|reach| reach.at >= 0);
    let less = |list: &[&Reached]| direct && !list.iter().any(|reach| reach.natural);
    if let Some(at) = inside.iter().map(|reach| reach.at).max() {
        // `a[i + 62]` or `b[i - 2]`.
        return if less(&inside) || behind.iter().any(|reach| -reach.at <= at.max(1)) {
            None
        } else {
            one(&inside)
        };
    }
    let near: Vec<&Reached> = behind.into_iter().filter(|reach| reach.at == -1).collect();
    // Values of two sizes run over no plain members.
    let rows = left_scales.iter().any(|scale| *scale != left_scales[0]);
    if !fitting
        || less(&near)
        || !rows
            && touched
                .iter()
                .any(|touched| scaled.plain(pointee, within, touched))
    {
        return None;
    }
    one(&near)
}

/// An array the terms may index.
struct Reached {
    path: Vec<ScaledStep>,
    /// None where nothing of the size asked for is there: a load of fewer
    /// bytes than the member has, or no member.
    ty: Option<Ty>,
    /// The outermost array indexed: where it starts, its length, and the
    /// bytes of its element.
    start: i64,
    length: Option<i64>,
    element: Ty,
    step: i64,
    /// The outermost index the constant gives.
    at: i64,
    /// Every index of more than the constant.
    indexed: Vec<Indexed>,
    /// Every other index the constant gives is 0.
    first: bool,
    /// Every dimension has one value at most, and that as it is.
    natural: bool,
}

impl Reached {
    /// The constant is where it starts, and what is added are indices of
    /// more than one element.
    fn begins(&self) -> bool {
        self.at == 0
            && self.first
            && self.natural
            && self.length.is_none_or(|length| length > self.step)
    }

    fn overlaps(&self, other: &Reached) -> bool {
        let end = |of: &Reached| of.length.map_or(i64::MAX, |length| of.start + length);
        self.start < end(other) && other.start < end(self)
    }

    /// Whether it is in another member of a union than `other`, which it
    /// overlaps.
    fn beside(&self, other: &Reached) -> bool {
        let parts = self.path.iter().zip(&other.path).find(|(a, b)| a != b);
        matches!(parts, Some((ScaledStep::Field(_), ScaledStep::Field(_))))
    }

    /// The indices with the `ends` the bounds have, those that have one.
    fn at_end<'r>(
        &'r self,
        bounds: &'r [Bounds],
        end: fn(&Bounds) -> Option<i64>,
    ) -> impl Iterator<Item = (Option<i64>, Option<i64>)> + 'r {
        self.indexed.iter().map(move |(at, terms, count)| {
            let index = terms.iter().try_fold(*at, |sum, (term, times)| {
                let value = end(bounds.get(*term)?)?;
                sum.checked_add(value.checked_mul(*times)?)
            });
            (index, *count)
        })
    }

    /// Whether the code names a value for an index that no element has.
    fn outside(&self, bounds: &[Bounds]) -> bool {
        [|bounds: &Bounds| bounds.from, |bounds: &Bounds| bounds.to]
            .into_iter()
            .any(|end| {
                self.at_end(bounds, end).any(|(index, count)| {
                    index.is_some_and(|at| at < 0 || count.is_some_and(|count| at >= count))
                })
            })
    }

    /// Whether no value an index may have is that of an element.
    fn beyond(&self, bounds: &[Bounds]) -> bool {
        self.at_end(bounds, |bounds| bounds.most)
            .any(|(index, _)| index.is_some_and(|at| at < 0))
            || self.at_end(bounds, |bounds| bounds.least).any(
                |(index, count)| matches!((index, count), (Some(at), Some(count)) if at >= count),
            )
    }

    /// Whether every value the indices may have is that of an element.
    fn contains(&self, bounds: &[Bounds]) -> bool {
        self.at_end(bounds, |bounds| bounds.least)
            .all(|(index, _)| index.is_some_and(|at| at >= 0))
            && self.at_end(bounds, |bounds| bounds.most).all(
                |(index, count)| matches!((index, count), (Some(at), Some(count)) if at < count),
            )
    }

    /// How the members `touched`, bytes from `within` on, compare with those
    /// of the element. What is not there says nothing.
    fn kind(&self, within: i64, touched: &[Touched], abi: &Abi, r: &dyn Resolver) -> Kind {
        let mut out = Kind::Same;
        for one in touched {
            let Some(kinds) = within
                .checked_add(one.delta)
                .and_then(|at| self.kinds(at, one.size, abi, r))
            else {
                continue;
            };
            if one.float && !kinds.float && kinds.other {
                return Kind::Other;
            }
            if !one.float && !one.moved && kinds.float && !kinds.other {
                out = Kind::Unsure;
            }
        }
        out
    }

    /// The members the element has `at` bytes from where the arrays are
    /// searched; None where the search is cut.
    fn kinds(&self, at: i64, size: u64, abi: &Abi, r: &dyn Resolver) -> Option<Kinds> {
        fn walk(
            ty: &Ty,
            rel: u64,
            size: u64,
            (abi, r): (&Abi, &dyn Resolver),
            steps: &mut u32,
            out: &mut Kinds,
        ) -> Option<()> {
            *steps = steps.checked_sub(1)?;
            if let Some((of, count)) = array_of(ty, r) {
                let (element, _) = size_align(&of, abi, r).filter(|(size, _)| *size > 0)?;
                return match count.is_some_and(|count| rel / element >= count) {
                    true => Some(()),
                    false => walk(&of, rel % element, size, (abi, r), steps, out),
                };
            }
            if let Some(def) = aggregate_of(ty, r) {
                for field in def.fields.iter().filter(|field| field.bits.is_none()) {
                    let (bytes, _) = size_align(&field.ty, abi, r)?;
                    if field.offset <= rel && rel - field.offset < bytes {
                        walk(&field.ty, rel - field.offset, size, (abi, r), steps, out)?;
                    }
                }
            } else if rel == 0 {
                let (bytes, _) = size_align(ty, abi, r)?;
                out.float |= bytes == size && is_float(ty, r);
                out.other |= bytes == size && !is_float(ty, r);
                out.smaller |= bytes < size;
            }
            Some(())
        }
        let rel = u64::try_from((at - self.start).rem_euclid(self.step)).ok()?;
        let mut out = Kinds::default();
        walk(&self.element, rel, size, (abi, r), &mut 4096, &mut out)?;
        Some(out)
    }

    /// Whether the element has a member that can be `touched`, which is `at` bytes from where the arrays are searched.
    /// What the inner dimensions add is a whole number of their elements,
    /// so the place in the innermost one is the same.
    fn holds(&self, at: i64, touched: &Touched, abi: &Abi, r: &dyn Resolver) -> bool {
        let Ok(rel) = u64::try_from((at - self.start).rem_euclid(self.step)) else {
            return false;
        };
        let mut wrapper = TypeDef::new(DefKind::Struct, "");
        wrapper.fields.push(Field {
            name: String::new(),
            ty: self.element.clone(),
            offset: 0,
            bits: None,
        });
        if touched.float {
            return (self.kinds(at, touched.size, abi, r)).is_some_and(|kinds| kinds.float);
        }
        if touched.moved && (self.kinds(at, touched.size, abi, r)).is_none_or(|kinds| kinds.smaller)
        {
            return true;
        }
        // Compilers load only the bytes of a member that count: the low ones
        // for `(int)e->q`.
        member_at(&wrapper, rel, touched.size, abi, r).is_some()
            || [2, 4, 8].into_iter().any(|size| {
                let start = rel - rel % size;
                size > touched.size
                    && rel + touched.size <= start + size
                    && member_at(&wrapper, start, size, abi, r).is_some()
            })
    }
}

/// Whether `ty` is a floating-point type, through typedefs and qualifiers.
fn is_float(ty: &Ty, r: &dyn Resolver) -> bool {
    ReadAs::Float.fits(ty, r)
}

/// State of one [`scaled_member_at`] lookup.
struct Scaled<'a> {
    scales: &'a [i64],
    size: Option<u64>,
    /// What the member is read as, where that is known.
    read: Option<ReadAs>,
    abi: &'a Abi,
    r: &'a dyn Resolver,
    steps: u32,
    found: Vec<Reached>,
    /// The arrays passed, each dimension one.
    arrays: usize,
    /// A scale is the bytes of a row and of its element, of one of them.
    diagonal: bool,
}

impl Scaled<'_> {
    /// The terms that index elements of `element` bytes, and the others.
    fn taken(&self, terms: &[usize], element: i64) -> (Vec<(usize, i64)>, Vec<usize>) {
        let (taken, left): (Vec<usize>, Vec<usize>) = terms
            .iter()
            .partition(|&&term| self.scales[term] % element == 0);
        let taken = taken
            .into_iter()
            .map(|term| (term, self.scales[term] / element))
            .collect();
        (taken, left)
    }

    /// What `ty` has at `rel`, where no term is left.
    fn settled(&self, ty: &Ty, rel: u64, path: &mut Vec<ScaledStep>) -> Option<Ty> {
        let size = match self.size {
            Some(size) => size,
            None if rel == 0 => return Some(ty.clone()),
            None => return self.starting(ty, rel, path, 0),
        };
        let mut wrapper = TypeDef::new(DefKind::Struct, "");
        wrapper.fields.push(Field {
            name: String::new(),
            ty: ty.clone(),
            offset: 0,
            bits: None,
        });
        let as_read = self.read.and_then(|read| {
            member_read_as(&wrapper, rel, size, Some(read), self.abi, self.r).ok()?
        });
        let (steps, ty) = match as_read {
            Some(found) => found,
            None => member_at(&wrapper, rel, size, self.abi, self.r)?,
        };
        path.extend(steps.into_iter().map(|step| match step {
            PathStep::Field(name) => ScaledStep::Field(name),
            PathStep::Index(at) => ScaledStep::Index {
                at: at as i64,
                terms: Vec::new(),
            },
        }));
        Some(ty)
    }

    /// The outermost member that starts at `rel` of `ty`; none in a union,
    /// whose members share the address.
    fn starting(&self, ty: &Ty, rel: u64, path: &mut Vec<ScaledStep>, depth: usize) -> Option<Ty> {
        if depth > MAX_RESOLVE_DEPTH {
            return None;
        }
        if rel == 0 {
            return Some(ty.clone());
        }
        if let Some((of, count)) = array_of(ty, self.r) {
            let (element, _) = size_align(&of, self.abi, self.r)?;
            let at = rel.checked_div(element)?;
            if count.is_some_and(|count| at >= count) {
                return None;
            }
            path.push(ScaledStep::Index {
                at: i64::try_from(at).ok()?,
                terms: Vec::new(),
            });
            return self.starting(&of, rel % element, path, depth + 1);
        }
        let def = aggregate_of(ty, self.r)?;
        if def.kind == DefKind::Union {
            return None;
        }
        let field = def.fields.iter().find(|field| {
            field.bits.is_none()
                && field.offset <= rel
                && size_align(&field.ty, self.abi, self.r)
                    .is_some_and(|(size, _)| rel - field.offset < size)
        })?;
        if !field.name.is_empty() {
            path.push(ScaledStep::Field(field.name.clone()));
        }
        self.starting(&field.ty, rel - field.offset, path, depth + 1)
    }

    /// Whether a member that is part of no array of the scales lies where
    /// `touched` is, with its bytes and its kind.
    fn plain(&self, pointee: &Ty, within: i64, touched: &Touched) -> bool {
        let Some(at) = within
            .checked_add(touched.delta)
            .and_then(|at| u64::try_from(at).ok())
        else {
            return false;
        };
        let mut wrapper = TypeDef::new(DefKind::Struct, "");
        wrapper.fields.push(Field {
            name: String::new(),
            ty: pointee.clone(),
            offset: 0,
            bits: None,
        });
        match member_at_checked(&wrapper, at, touched.size, self.abi, self.r) {
            Ok(Some((_, ty))) => !touched.float || is_float(&ty, self.r),
            Ok(None) => false,
            Err(_) => true,
        }
    }

    /// Finds the arrays in `ty`, which starts at `base`, that every one of
    /// `terms` indexes when the constant is `rel` from where the search
    /// started. None where the search is cut.
    fn arrays(
        &mut self,
        ty: &Ty,
        rel: i64,
        base: i64,
        terms: &[usize],
        depth: usize,
        path: &mut Vec<ScaledStep>,
    ) -> Option<()> {
        if depth > MAX_RESOLVE_DEPTH || self.steps == 0 {
            return None;
        }
        self.steps -= 1;
        if array_of(ty, self.r).is_some() {
            self.passed(ty, rel - base);
            if let Some(mut reached) = self.indexed(ty, rel - base, terms, path) {
                reached.start = base;
                self.found.push(reached);
            }
            // An array of structures that hold the array, at one element.
            let Some((of, count)) = array_of(ty, self.r) else {
                return Some(());
            };
            let Some((element, _)) = size_align(&of, self.abi, self.r) else {
                return Some(());
            };
            let element = i64::try_from(element).ok().filter(|size| *size > 0);
            let (Some(element), true) = (element, rel >= base) else {
                return Some(());
            };
            let at = (rel - base) / element;
            if terms.iter().any(|term| self.scales[*term] % element == 0)
                || count.is_some_and(|count| at.unsigned_abs() >= count)
            {
                return Some(());
            }
            path.push(ScaledStep::Index {
                at,
                terms: Vec::new(),
            });
            let done = self.arrays(&of, rel, base + at * element, terms, depth + 1, path);
            path.pop();
            return done;
        }
        let Some(def) = aggregate_of(ty, self.r) else {
            return Some(());
        };
        for field in &def.fields {
            if field.bits.is_some() {
                continue;
            }
            let Ok(offset) = i64::try_from(field.offset) else {
                return None;
            };
            let length = path.len();
            if !field.name.is_empty() {
                path.push(ScaledStep::Field(field.name.clone()));
            }
            let done = self.arrays(&field.ty, rel, base + offset, terms, depth + 1, path);
            path.truncate(length);
            done?;
        }
        Some(())
    }

    /// Counts the array `ty`, and whether one value may index two of its
    /// dimensions where the constant is `rel` bytes from its start: in it,
    /// or up to two of each before (`b[i - 2][i - 2]`).
    fn passed(&mut self, ty: &Ty, rel: i64) {
        let whole = size_align(ty, self.abi, self.r)
            .and_then(|(size, _)| i64::try_from(size).ok())
            .filter(|size| *size > 0);
        let mut rows: Vec<i64> = Vec::new();
        let mut at = ty.clone();
        while let Some((of, _)) = array_of(&at, self.r) {
            self.arrays += 1;
            if let Some((size, _)) = size_align(&of, self.abi, self.r)
                && let Ok(size) = i64::try_from(size)
            {
                self.diagonal |= rows.iter().any(|row| {
                    let both = row.saturating_add(size);
                    self.scales.contains(&both)
                        && rel >= both.saturating_mul(-2)
                        && whole.is_none_or(|whole| rel < whole)
                });
                rows.push(size);
            }
            at = of;
        }
    }

    /// The array `ty` indexed by every one of `terms`, `rel` bytes from its
    /// start on.
    fn indexed(&self, ty: &Ty, rel: i64, terms: &[usize], path: &[ScaledStep]) -> Option<Reached> {
        let (of, count) = array_of(ty, self.r)?;
        let (element, _) = size_align(&of, self.abi, self.r)?;
        let step = i64::try_from(element).ok().filter(|size| *size > 0)?;
        let count = match count {
            Some(count) => Some(i64::try_from(count).ok()?),
            None => None,
        };
        let length = match count {
            Some(count) => Some(count.checked_mul(step)?),
            None => None,
        };
        if length.is_some_and(|length| rel >= length) {
            return None;
        }
        let mut reached = Reached {
            path: path.to_vec(),
            ty: None,
            start: 0,
            length,
            element: of,
            step,
            at: rel.div_euclid(step),
            indexed: Vec::new(),
            first: true,
            natural: true,
        };
        let (mut at_type, mut rel, mut left) = (ty.clone(), rel, terms.to_vec());
        while !left.is_empty() {
            let Some((of, count)) = array_of(&at_type, self.r) else {
                // Structures of the array hold the next one.
                return self.nested(reached, &at_type, rel, &left);
            };
            let (element, _) = size_align(&of, self.abi, self.r)?;
            let element = i64::try_from(element).ok().filter(|size| *size > 0)?;
            let (taken, others) = self.taken(&left, element);
            let at = rel.div_euclid(element);
            if taken.is_empty() && (at < 0 || count.is_some_and(|count| at.unsigned_abs() >= count))
            {
                return None;
            }
            let whole =
                |times: i64| times > 1 && count.is_some_and(|count| times.unsigned_abs() >= count);
            if taken.iter().any(|(_, times)| whole(*times)) {
                return None;
            }
            reached.first &= at == 0 || reached.path.len() == path.len();
            reached.natural &= match taken.as_slice() {
                [] => true,
                [(_, times)] => *times == 1,
                _ => false,
            };
            if !taken.is_empty() {
                let count = count.and_then(|count| i64::try_from(count).ok());
                reached.indexed.push((at, taken.clone(), count));
            }
            reached.path.push(ScaledStep::Index { at, terms: taken });
            rel = rel.rem_euclid(element);
            left = others;
            at_type = of;
        }
        let within = u64::try_from(rel).ok()?;
        reached.ty = self.settled(&at_type, within, &mut reached.path);
        Some(reached)
    }

    /// The rest of `terms` in an array inside the structure `ty`, an
    /// element of the array `outer` indexes.
    fn nested(&self, mut outer: Reached, ty: &Ty, rel: i64, terms: &[usize]) -> Option<Reached> {
        let mut inner = Scaled {
            scales: self.scales,
            size: self.size,
            read: self.read,
            abi: self.abi,
            r: self.r,
            steps: self.steps,
            found: Vec::new(),
            arrays: 0,
            diagonal: false,
        };
        let mut path = outer.path.clone();
        inner.arrays(ty, rel, 0, terms, 1, &mut path)?;
        if inner.found.iter().any(|reach| reach.ty.is_some()) {
            inner.found.retain(|reach| reach.ty.is_some());
        }
        // Which of several is not said here.
        let first = inner.found.iter().position(Reached::begins);
        let one = match (first, inner.found.len()) {
            (Some(first), _) => inner.found.swap_remove(first),
            (None, 1) if inner.found[0].at >= 0 => inner.found.remove(0),
            _ => return None,
        };
        outer.path = one.path;
        outer.ty = one.ty;
        outer.indexed.extend(one.indexed);
        outer.first &= one.at == 0 && one.first;
        outer.natural &= one.natural;
        Some(outer)
    }
}

/// The struct or union `ty` names, through typedefs and qualifiers.
fn aggregate_of(ty: &Ty, r: &dyn Resolver) -> Option<TypeDef> {
    let mut t = ty.clone();
    for _ in 0..=MAX_RESOLVE_DEPTH {
        match t {
            Ty::Qualified { ty, .. } => t = *ty,
            Ty::Named {
                kind: DefKind::Typedef,
                ref name,
            } => t = r.lookup(DefKind::Typedef, name)?.target?,
            Ty::Named {
                kind: kind @ (DefKind::Struct | DefKind::Union),
                ref name,
            } => return r.lookup(kind, name).filter(|def| !def.declaration_only),
            _ => return None,
        }
    }
    None
}

/// State of one [`member_at_checked`] lookup.
///
/// Two memos keep a lookup linear in the distinct aggregates it reaches:
/// each named struct or union is resolved once, and a (struct or union,
/// offset) pair whose search found nothing is not searched again — in a union of k identical unions, the first member's
/// failure answers the other k - 1. A failure is remembered only when no
/// part of its search was cut by the depth limit or the step budget, since
/// those depend on where the pair was reached. The step budget still bounds
/// what the memos do not catch (k distinct overlapping aggregates a level).
struct Search<'a> {
    size: u64,
    /// Only a member that fits is found.
    read: Option<ReadAs>,
    abi: &'a Abi,
    r: &'a dyn Resolver,
    /// Members left to look at (`MAX_MEMBER_STEPS`).
    steps: u32,
    defs: HashMap<(DefKind, String), Option<Rc<TypeDef>>>,
    failed: HashSet<(DefKind, String, u64)>,
    /// The depth limit refused part of the current search.
    depth_cut: bool,
}

impl Search<'_> {
    fn in_def(
        &mut self,
        def: &TypeDef,
        offset: u64,
        depth: usize,
        path: &mut Vec<PathStep>,
    ) -> Option<Ty> {
        if depth > MAX_RESOLVE_DEPTH {
            self.depth_cut = true;
            return None;
        }
        if def.declaration_only || !matches!(def.kind, DefKind::Struct | DefKind::Union) {
            return None;
        }
        for f in &def.fields {
            if self.steps == 0 {
                return None;
            }
            self.steps -= 1;
            if f.bits.is_some() || offset < f.offset {
                continue;
            }
            let rel = offset - f.offset;
            let flexible = matches!(f.ty, Ty::Array { count: None, .. });
            if !flexible {
                let Some((fs, _)) = size_align(&f.ty, self.abi, self.r) else {
                    continue;
                };
                if rel >= fs {
                    continue;
                }
            }
            let pushed = !f.name.is_empty();
            if pushed {
                path.push(PathStep::Field(f.name.clone()));
            }
            if let Some(t) = self.in_ty(&f.ty, rel, depth + 1, path) {
                return Some(t);
            }
            if pushed {
                path.pop();
            }
        }
        None
    }

    /// The struct or union `ty` names (through typedefs and qualifiers),
    /// resolved once per lookup.
    fn aggregate(&mut self, ty: &Ty) -> Option<((DefKind, String), Rc<TypeDef>)> {
        let mut t = ty.clone();
        for _ in 0..=MAX_RESOLVE_DEPTH {
            match t {
                Ty::Qualified { ty, .. } => t = *ty,
                Ty::Named {
                    kind: DefKind::Typedef,
                    ref name,
                } => t = self.r.lookup(DefKind::Typedef, name)?.target?,
                Ty::Named { kind, name } if matches!(kind, DefKind::Struct | DefKind::Union) => {
                    let key = (kind, name);
                    let def = match self.defs.get(&key) {
                        Some(def) => def.clone(),
                        None => {
                            let def = self
                                .r
                                .definition(kind, &key.1)
                                .filter(|d| !d.declaration_only);
                            self.defs.insert(key.clone(), def.clone());
                            def
                        }
                    };
                    return def.map(|def| (key, def));
                }
                _ => return None,
            }
        }
        None
    }

    fn in_ty(&mut self, ty: &Ty, rel: u64, depth: usize, path: &mut Vec<PathStep>) -> Option<Ty> {
        if depth > MAX_RESOLVE_DEPTH {
            self.depth_cut = true;
            return None;
        }
        if self.steps == 0 {
            return None;
        }
        if let Some(((kind, name), def)) = self.aggregate(ty) {
            let key = (kind, name, rel);
            if !self.failed.contains(&key) {
                let outer_cut = std::mem::replace(&mut self.depth_cut, false);
                if let Some(t) = self.in_def(&def, rel, depth + 1, path) {
                    return Some(t);
                }
                if !self.depth_cut && self.steps != 0 {
                    self.failed.insert(key);
                }
                self.depth_cut |= outer_cut;
            }
        }
        if let Some((of, count)) = array_of(ty, self.r)
            && let Some((es, _)) = size_align(&of, self.abi, self.r)
            && es > 0
        {
            let idx = rel / es;
            if count.is_none_or(|c| idx < c) {
                path.push(PathStep::Index(idx));
                if let Some(t) = self.in_ty(&of, rel - idx * es, depth + 1, path) {
                    return Some(t);
                }
                path.pop();
            }
        }
        if rel == 0
            && let Some((ts, _)) = size_align(ty, self.abi, self.r)
            && ts == self.size
            && self.read.is_none_or(|read| read.fits(ty, self.r))
        {
            return Some(ty.clone());
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::c::{NoTypes, ParseOptions, parse};

    /// The place `offset` and `scales` reach from a `struct s *`, as text.
    fn scaled(text: &str, offset: i64, scales: &[i64], touched: Option<Touched>) -> Option<String> {
        let abi = Abi::SYSV_X86_64;
        let types = lay(text, abi);
        let pointee = Ty::Named {
            kind: DefKind::Struct,
            name: "s".into(),
        };
        let size = touched.map(|touched| touched.size);
        let touched: Vec<Touched> = touched.into_iter().collect();
        let (path, _) = scaled_member_at(
            &pointee,
            offset,
            scales,
            size,
            &touched,
            &[],
            &abi,
            &Defs(&types),
        )?;
        Some(
            path.iter()
                .map(|step| match step {
                    ScaledStep::Field(name) => format!(".{name}"),
                    ScaledStep::Index { at, terms } => {
                        let terms: String = terms
                            .iter()
                            .map(|(term, times)| format!("{times}*{}+", ["i", "j"][*term]))
                            .collect();
                        format!("[{terms}{at}]")
                    }
                })
                .collect(),
        )
    }

    fn read(size: u64, float: bool) -> Option<Touched> {
        Some(Touched {
            delta: 0,
            size,
            float,
            moved: false,
        })
    }

    #[test]
    fn a_computed_index_is_of_the_array_it_can_only_be_of() {
        // 0x48 bytes, then 102 rows of 3 integers, then as many of vectors.
        let text = "struct v { float x, y, z; }; struct s { float up[3]; short pad[30]; \
            int seen[102][3]; struct v at[102][3]; int tail; };";
        // `seen[i - 1][j]`: what lies before is of another size.
        assert_eq!(
            scaled(text, 60, &[12, 4], read(4, false)).as_deref(),
            Some("[0].seen[1*i+-1][1*j+0]")
        );
        // `at[i - 1][j].x`: the constant lies in `seen`, which has no float.
        assert_eq!(
            scaled(text, 72 + 102 * 12 - 36, &[36, 12], read(4, true)).as_deref(),
            Some("[0].at[1*i+-1][1*j+0].x")
        );
        // Moved in an integer register it can be either.
        assert_eq!(
            scaled(text, 72 + 102 * 12 - 36, &[36, 12], read(4, false)),
            None
        );
        assert_eq!(scaled(text, 72 + 102 * 12 - 36, &[36, 12], None), None);
        assert_eq!(
            scaled(text, 72, &[12, 4], read(4, false)).as_deref(),
            Some("[0].seen[1*i+0][1*j+0]")
        );
        assert_eq!(
            scaled(text, 72 + 12, &[12, 4], read(4, false)).as_deref(),
            Some("[0].seen[1*i+1][1*j+0]")
        );
    }

    /// `s->a[i]` and `s->b[i]` of `union { int a[8]; int b[8]; }` are one
    /// address: which member the source names is not in the code.
    #[test]
    fn an_array_two_members_of_a_union_have_is_of_neither() {
        let int = |members: &str| {
            let text = format!("struct s {{ long at; union {{ {members} }}; int n; }};");
            scaled(&text, 8, &[4], read(4, false))
        };
        assert_eq!(int("int a[8]; int b[8];"), None);
        assert_eq!(int("struct { int a[8]; } x; struct { int a[4]; } y;"), None);
        // The only one, with elements of that size, of its kind.
        let named = |name: &str| Some(format!("[0].{name}[1*i+0]"));
        assert_eq!(int("struct { int x, y, z; }; int v[3];"), named("v"));
        assert_eq!(int("short a[16]; int b[8]; char c[32];"), named("b"));
        // Rows of one array are no members of a union.
        let text = "struct s { long at; int m[4][4]; };";
        let row = scaled(text, 8, &[16], read(4, false));
        assert_eq!(row.as_deref(), Some("[0].m[1*i+0][0]"));
        let text = "struct s { union { float f[8]; int n[8]; }; };";
        assert_eq!(scaled(text, 0, &[4], read(4, false)), None);
        let float = scaled(text, 0, &[4], read(4, true));
        assert_eq!(float.as_deref(), Some("[0].f[1*i+0]"));
        // Structures of one size.
        let text = "struct a { long p; int q; }; struct b { int r, s; long t; }; \
            struct s { union { struct a a[4]; struct b b[4]; }; };";
        assert_eq!(scaled(text, 0, &[16], None), None);
        assert_eq!(
            scaled(text, 0, &[16], read(4, false)).as_deref(),
            Some("[0].b[1*i+0].r")
        );
    }

    #[test]
    fn an_index_two_arrays_may_have_is_of_neither() {
        let text = "struct s { int a[64]; int b[64]; };";
        let at = |offset| scaled(text, offset, &[4], read(4, false));
        // `a[i]` or `b[i - 64]`, and so on.
        for offset in [0, 4] {
            assert_eq!(at(offset), None, "{offset}");
        }
        // `a[i + 64]` has no index from 0 on.
        assert_eq!(at(256).as_deref(), Some("[0].b[1*i+0]"));
        let within = |offset, least, most| {
            let abi = Abi::SYSV_X86_64;
            let types = lay(text, abi);
            // A loop ends at 63, which need not be the one at hand.
            let bounds = [Bounds {
                least,
                most,
                from: least,
                to: most.or(Some(63)),
                multiple: None,
            }];
            let of = Ty::Named {
                kind: DefKind::Struct,
                name: "s".into(),
            };
            scaled_member_at(
                &of,
                offset,
                &[4],
                Some(4),
                &[],
                &bounds,
                &abi,
                &Defs(&types),
            )
            .and_then(|(path, _)| match path[1] {
                ScaledStep::Field(ref name) => Some(name.clone()),
                _ => None,
            })
        };
        assert_eq!(within(0, Some(0), Some(63)).as_deref(), Some("a"));
        assert_eq!(within(0, Some(64), Some(127)).as_deref(), Some("b"));
        assert_eq!(within(0, None, Some(63)).as_deref(), Some("a"));
        assert_eq!(within(0, Some(0), None), None);
        // Nothing else holds such a member.
        let text = "struct s { int a[64]; long b[64]; char c[8]; int n; };";
        let alone = scaled(text, 0, &[4], read(4, false));
        assert_eq!(alone.as_deref(), Some("[0].a[1*i+0]"));
        // `a[i + 63]` or `b[i - 1]`, `a[i + 62]` or `b[i - 2]`.
        assert_eq!(at(252), None);
        assert_eq!(at(248), None);
        // `(&p->x)[i]` runs over members that are no array.
        let text = "struct s { float x, y, z, a[8]; };";
        for offset in [0, 4, 8] {
            assert_eq!(scaled(text, offset, &[4], read(4, true)), None, "{offset}");
        }
        assert_eq!(
            scaled(text, 12, &[4], read(4, true)).as_deref(),
            Some("[0].a[1*i+0]")
        );
        // Two elements before is no index from 1.
        let text = "struct s { short n[8]; int a[8]; };";
        assert_eq!(scaled(text, 8, &[4], read(4, false)), None);
        assert_eq!(
            scaled(text, 12, &[4], read(4, false)).as_deref(),
            Some("[0].a[1*i+-1]")
        );
        // `e[i - 1]` starts where `head` does.
        let text = "struct e { int k; int v[9]; }; struct s { int head[10]; struct e e[8]; };";
        assert_eq!(scaled(text, 0, &[40], read(4, false)), None);
        assert_eq!(
            scaled(text, 40, &[40], read(4, false)).as_deref(),
            Some("[0].e[1*i+0].k")
        );
        assert_eq!(
            scaled(text, 44, &[40, 4], read(4, false)).as_deref(),
            Some("[0].e[1*i+0].v[1*j+0]")
        );
    }

    #[test]
    fn an_address_other_members_are_read_from_is_of_no_array() {
        // `s + i * 8`, which `b[i]` and `c[i]` have in common.
        let text = "struct s { long a[8]; long b[8]; double c[8]; };";
        let through = |delta| {
            Some(Touched {
                delta,
                size: 8,
                float: false,
                moved: false,
            })
        };
        assert_eq!(scaled(text, 0, &[8], through(64)), None);
        assert_eq!(scaled(text, 0, &[8], through(0)), None);
        let text = "struct s { long a[8]; double c[8]; };";
        assert_eq!(
            scaled(text, 0, &[8], through(0)).as_deref(),
            Some("[0].a[1*i+0]")
        );
    }

    #[test]
    fn a_multiple_as_the_index_gives_way_to_the_value_itself() {
        // `e[i - 2].k` starts where `a` does; `a[i * 8]` has one element.
        let e = "struct e { long q; int k; int v[5]; };";
        let text = format!("{e} struct s {{ long n; int a[8]; int b[8]; struct e e[8]; }};");
        let at = |offset| scaled(&text, offset, &[32], read(4, false));
        assert_eq!(at(16), None);
        assert_eq!(at(48), None);
        assert_eq!(at(80).as_deref(), Some("[0].e[1*i+0].k"));
        // Nor where the array is long enough for some of them.
        let text = format!("{e} struct s {{ long n; int a[16]; struct e e[8]; }};");
        assert_eq!(scaled(&text, 16, &[32], read(4, false)), None);
        // `b[i][i - 1]` as `a[i * 4 + 7]`, or as `v[i + 7]`.
        let text = "struct s { float a[64]; float b[8][3]; };";
        assert_eq!(scaled(text, 252, &[16], read(4, true)), None);
        let of = "struct v { float x, y, z, w; }; struct s { struct v v[8]; float b[8][3]; };";
        assert_eq!(scaled(of, 124, &[16], read(4, true)), None);
        assert_eq!(
            scaled(of, 12, &[16], read(4, true)).as_deref(),
            Some("[0].v[1*i+0].w")
        );
        // An array that far off is not the one.
        let text = "struct v { float x, y, z, w; };\
                    struct s { int n; struct v v[8]; int a[8]; float b[8][3]; };";
        assert_eq!(
            scaled(text, 20, &[16], read(4, true)).as_deref(),
            Some("[0].v[1*i+1].x")
        );
        // `(int)d[i - 1].q`, whose low bytes alone are loaded, or `c[i + 7].w`.
        let text = "struct c { long q; int k; float f; char w[4]; void *p; };\
                    struct s { struct c c[8]; double n[2]; struct c d[8]; };";
        assert_eq!(scaled(text, 240, &[32], read(4, false)), None);
        // Without the other array there is no other reading.
        let text = "struct s { long n; int a[16]; };";
        assert_eq!(
            scaled(text, 16, &[32], read(4, false)).as_deref(),
            Some("[0].a[8*i+2]")
        );
    }

    // The structs below were laid out by clang 18.1.3
    // (`-Xclang -fdump-record-layouts -fsyntax-only`) for x86_64-linux-gnu,
    // aarch64-linux-gnu, arm-linux-gnueabihf, i686-linux-gnu,
    // arm64-apple-darwin, x86_64-pc-windows-msvc and i686-pc-windows-msvc,
    // and the System V x86-64 sizes and alignments also by gcc 13
    // (sizeof/_Alignof); the expected numbers are theirs.
    const BITFIELDS: &str = r#"
struct b1 { char a; int b:3; int c:5; };
struct b2 { char a; short b:4; int c:20; char d; };
struct b3 { int a:3; int :0; int b:2; };
struct b4 { char a:3; int b:30; long long c:40; };
struct b5 { unsigned a:31; unsigned b:2; };
struct b6 { char a; long long b:3; };
struct b7 { char a; int :3; char b; };
struct b8 { char a; char :0; char b; };
struct b9 { short a:1; char b:1; short c:1; };
union u1 { int a:3; char b; };
union u2 { long long a:3; char b; };
#pragma pack(push,1)
struct p1 { char a; int b; short c; };
struct p2 { char a; int b:30; int c:4; };
#pragma pack(pop)
#pragma pack(push,2)
struct p6 { char a; int b:20; int c:20; double d; };
#pragma pack(pop)
struct p4 { char a; double d; long long e; };
struct p5 { char a; long double d; };
struct f1 { int n; char data[]; };
struct n1 { char a; struct { short s; long long q; } in; char z; };
struct bz1 { char a; int :0; char b; };
struct bz2 { char a:4; int :0; char b; };
struct bz3 { char a; long long :0; char b; };
struct bb { _Bool x:1; unsigned char y:2; unsigned long z:5; };
struct b10 { char a; int b:7; int c:26; };
struct q1 { int a; char c:8; long long b:30; };
struct q2 { int a; char c:8; long long b:60; };
struct q4 { char a; short b:9; short c:9; };
enum big { BIG = 0x100000000LL };
struct q5 { char a; enum big e; };
struct q8 { char a; unsigned char b:3; unsigned short c:9; };
#pragma pack(push,1)
struct r1 { char a:3; int b:31; };
#pragma pack(pop)
#pragma pack(push,2)
struct r3 { char a:3; int b:31; };
#pragma pack(pop)
struct r4 { char a; int b:3 __attribute__((packed)); int c:31; };
struct e0 {};
"#;

    const GCC_ONLY: &str = r#"
struct __attribute__((packed)) p3 { char a; int b:30; int c:4; };
struct a1 { char a; int b __attribute__((aligned(8))); };
struct __attribute__((aligned(16))) a2 { int x; };
struct a3 { char a; int b __attribute__((packed)); };
"#;

    type Expect<'a> = (&'a str, u64, u32, &'a [(&'a str, u64)]);

    fn lay(text: &str, abi: Abi) -> Vec<TypeDef> {
        match parse(text, &abi, &NoTypes, ParseOptions::default()) {
            Ok(p) => p.types,
            Err(e) => panic!("{}: {:?}", abi.name, e),
        }
    }

    fn field<'a>(d: &'a TypeDef, name: &str) -> &'a Field {
        d.fields
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("{}.{name}", d.name))
    }

    /// Absolute bit position of a field (byte offset * 8 + bit in unit).
    fn bit(d: &TypeDef, name: &str) -> u64 {
        let f = field(d, name);
        f.offset * 8 + f.bits.map_or(0, |b| b.0 as u64)
    }

    /// `expect`: (struct, size, align, [(field, absolute bit position)]).
    fn check(defs: &[TypeDef], abi: &str, expect: &[Expect<'_>]) {
        for (name, size, align, fields) in expect {
            let d = defs
                .iter()
                .find(|d| d.name == *name)
                .unwrap_or_else(|| panic!("{abi}: no {name}"));
            assert_eq!(
                (d.size, d.align),
                (Some(*size), Some(*align)),
                "{abi}: {name} size/align"
            );
            for (f, b) in fields.iter() {
                assert_eq!(bit(d, f), *b, "{abi}: {name}.{f} bit position");
            }
        }
    }

    fn defs_named(defs: &[TypeDef], name: &str) -> TypeDef {
        defs.iter().find(|d| d.name == name).cloned().unwrap()
    }

    // System V x86-64 (gcc and clang agree); the base for the other
    // non-Windows ABIs, which override some entries.
    const SYSV_X86_64: &[Expect<'static>] = &[
        ("b1", 4, 4, &[("a", 0), ("b", 8), ("c", 11)]),
        ("b2", 8, 4, &[("b", 8), ("c", 12), ("d", 32)]),
        ("b3", 8, 4, &[("a", 0), ("b", 32)]),
        ("b4", 16, 8, &[("a", 0), ("b", 32), ("c", 64)]),
        ("b5", 8, 4, &[("a", 0), ("b", 32)]),
        ("b6", 8, 8, &[("b", 8)]),
        ("b7", 3, 1, &[("b", 16)]),
        ("b8", 2, 1, &[("b", 8)]),
        ("b9", 2, 2, &[("a", 0), ("b", 1), ("c", 2)]),
        ("u1", 4, 4, &[]),
        ("u2", 8, 8, &[]),
        ("p1", 7, 1, &[("b", 8), ("c", 40)]),
        ("p2", 6, 1, &[("b", 8), ("c", 38)]),
        ("p6", 14, 2, &[("b", 8), ("c", 28), ("d", 48)]),
        ("p4", 24, 8, &[("d", 64), ("e", 128)]),
        ("p5", 32, 16, &[("d", 128)]),
        ("f1", 4, 4, &[("data", 32)]),
        ("n1", 32, 8, &[("in", 64), ("z", 192)]),
        ("bz1", 5, 1, &[("b", 32)]),
        ("bz2", 5, 1, &[("b", 32)]),
        ("bz3", 9, 1, &[("b", 64)]),
        ("bb", 8, 8, &[("x", 0), ("y", 1), ("z", 3)]),
        ("b10", 8, 4, &[("b", 8), ("c", 32)]),
        ("q1", 16, 8, &[("c", 32), ("b", 64)]),
        ("q2", 16, 8, &[("b", 64)]),
        ("q4", 6, 2, &[("b", 16), ("c", 32)]),
        ("q5", 16, 8, &[("e", 64)]),
        ("q8", 4, 2, &[("b", 8), ("c", 16)]),
        ("r1", 5, 1, &[("b", 3)]),
        ("r3", 6, 2, &[("b", 3)]),
        ("r4", 8, 4, &[("b", 8), ("c", 32)]),
        ("e0", 0, 1, &[]),
    ];

    #[test]
    fn sysv_x86_64_matches_gcc_and_clang() {
        let defs = lay(BITFIELDS, Abi::SYSV_X86_64);
        check(&defs, "sysv-x86_64", SYSV_X86_64);
        // The storage unit of a bitfield is aligned to its type size when
        // the field fits in it: b1.c is in the int at 0, bits 11..15.
        let b1 = defs_named(&defs, "b1");
        assert_eq!(
            (field(&b1, "c").offset, field(&b1, "c").bits),
            (0, Some((11, 5)))
        );
        // A packed field straddling its unit is placed at the byte holding
        // its first bit (clang: p2.b at 1:0-29, p2.c at 4:6-9).
        let p2 = defs_named(&defs, "p2");
        assert_eq!(
            (field(&p2, "b").offset, field(&p2, "b").bits),
            (1, Some((0, 30)))
        );
        assert_eq!(
            (field(&p2, "c").offset, field(&p2, "c").bits),
            (4, Some((6, 4)))
        );
        let defs = lay(GCC_ONLY, Abi::SYSV_X86_64);
        check(
            &defs,
            "sysv-x86_64",
            &[
                ("p3", 6, 1, &[("b", 8), ("c", 38)]),
                ("a1", 16, 8, &[("b", 64)]),
                ("a2", 16, 16, &[]),
                ("a3", 5, 1, &[("b", 8)]),
            ],
        );
    }

    #[test]
    fn gcc_bitfields_under_pragma_pack() {
        // gcc 13 x86-64 (sizeof/_Alignof and byte images of the bitfields),
        // clang 18 agreeing: under any pack value bitfields may straddle,
        // `packed` is ignored for bitfields, and `: 0` aligns to the type's
        // natural alignment.
        let text = r#"
#pragma pack(push, 8)
struct s108 { unsigned char m0; int m1 : 6; _Bool m2; short m3; long long m4 : 19; long long m5 : 50; };
#pragma pack(pop)
#pragma pack(push, 4)
struct s113 { signed char m0 : 1; unsigned int m1 : 11; _Bool m2; short m3 : 14; char z; };
union __attribute__((packed)) u4 { int a : 5; char b; };
struct __attribute__((packed)) u5 { char c; int a : 5; };
struct __attribute__((packed)) u6 { char c; int a; };
#pragma pack(pop)
#pragma pack(push, 2)
struct u7 { char c; int a : 5; };
union u8 { int a : 5; char b; };
#pragma pack(pop)
#pragma pack(push, 1)
struct s246 { char m0; short : 0; int m2[4]; float m3; unsigned int m4 : 22; };
struct s104 { unsigned short : 0; int last; };
#pragma pack(pop)
"#;
        let defs = lay(text, Abi::SYSV_X86_64);
        check(
            &defs,
            "sysv-x86_64",
            &[
                ("s108", 16, 8, &[("m3", 32), ("m4", 48), ("m5", 67)]),
                ("s113", 8, 4, &[("m3", 24), ("z", 40)]),
                ("u4", 4, 4, &[]),
                ("u5", 4, 4, &[("a", 8)]),
                ("u6", 5, 1, &[("a", 8)]),
                ("u7", 2, 2, &[("a", 8)]),
                ("u8", 2, 2, &[]),
                ("s246", 25, 1, &[("m2", 16), ("m4", 176)]),
                ("s104", 4, 1, &[]),
            ],
        );
        // clang aarch64-linux-gnu: the zero-width field also aligns the
        // struct (uncapped by the pack value).
        let defs = lay(text, Abi::AAPCS64);
        check(
            &defs,
            "aapcs64",
            &[
                ("s246", 26, 2, &[("m2", 16), ("m4", 176)]),
                ("s104", 4, 2, &[]),
            ],
        );
    }

    #[test]
    fn aapcs_unnamed_bitfields_align_the_struct() {
        // clang aarch64-linux-gnu and arm-linux-gnueabihf.
        let over: &[Expect<'_>] = &[
            ("b7", 4, 4, &[("b", 16)]),
            ("bz1", 8, 4, &[("b", 32)]),
            ("bz2", 8, 4, &[("b", 32)]),
            ("bz3", 16, 8, &[("b", 64)]),
        ];
        let defs = lay(BITFIELDS, Abi::AAPCS64);
        let base: Vec<Expect<'_>> = SYSV_X86_64
            .iter()
            .filter(|e| !over.iter().any(|o| o.0 == e.0))
            .copied()
            .collect();
        check(&defs, "aapcs64", &base);
        check(&defs, "aapcs64", over);
        // arm32: as aarch64 except bb (unsigned long is 4 bytes) and the
        // 8-byte long double.
        let defs = lay(BITFIELDS, Abi::AAPCS32);
        check(&defs, "aapcs32", over);
        check(
            &defs,
            "aapcs32",
            &[("bb", 4, 4, &[("z", 3)]), ("p5", 16, 8, &[("d", 64)])],
        );
    }

    #[test]
    fn apple_arm64_follows_sysv_bitfields() {
        // clang arm64-apple-darwin: as x86-64 except long double (8 bytes).
        let defs = lay(BITFIELDS, Abi::APPLE_ARM64);
        let base: Vec<Expect<'_>> = SYSV_X86_64
            .iter()
            .filter(|e| e.0 != "p5")
            .copied()
            .collect();
        check(&defs, "apple-arm64", &base);
        check(&defs, "apple-arm64", &[("p5", 16, 8, &[("d", 64)])]);
    }

    #[test]
    fn sysv_i386_aligns_8_byte_types_to_4() {
        // clang i686-linux-gnu.
        let defs = lay(BITFIELDS, Abi::SYSV_I386);
        check(
            &defs,
            "sysv-i386",
            &[
                ("b4", 16, 4, &[("c", 64)]),
                ("b6", 4, 4, &[("b", 8)]),
                ("u2", 4, 4, &[]),
                ("p4", 20, 4, &[("d", 32), ("e", 96)]),
                ("p5", 16, 4, &[("d", 32)]),
                ("n1", 20, 4, &[("in", 32), ("z", 128)]),
                ("bz3", 5, 1, &[("b", 32)]),
                ("bb", 4, 4, &[("z", 3)]),
                ("q1", 12, 4, &[("c", 32), ("b", 40)]),
                ("q2", 16, 4, &[("b", 64)]),
                ("q5", 12, 4, &[("e", 32)]),
                ("b1", 4, 4, &[("c", 11)]),
            ],
        );
        let q1 = defs_named(&defs, "q1");
        assert_eq!(
            (field(&q1, "b").offset, field(&q1, "b").bits),
            (5, Some((0, 30)))
        );
    }

    const MSVC: &[Expect<'static>] = &[
        ("b1", 8, 4, &[("b", 32), ("c", 35)]),
        ("b2", 12, 4, &[("b", 16), ("c", 32), ("d", 64)]),
        ("b3", 8, 4, &[("b", 32)]),
        ("b4", 16, 8, &[("a", 0), ("b", 32), ("c", 64)]),
        ("b5", 8, 4, &[("b", 32)]),
        ("b6", 16, 8, &[("b", 64)]),
        ("b7", 12, 4, &[("b", 64)]),
        ("b8", 2, 1, &[("b", 8)]),
        ("b9", 6, 2, &[("a", 0), ("b", 16), ("c", 32)]),
        ("u1", 4, 1, &[]),
        ("u2", 8, 1, &[]),
        ("p1", 7, 1, &[("b", 8), ("c", 40)]),
        ("p2", 9, 1, &[("b", 8), ("c", 40)]),
        ("p6", 18, 2, &[("b", 16), ("c", 48), ("d", 80)]),
        ("p4", 24, 8, &[("d", 64), ("e", 128)]),
        ("p5", 16, 8, &[("d", 64)]),
        ("f1", 4, 4, &[("data", 32)]),
        ("n1", 32, 8, &[("in", 64), ("z", 192)]),
        ("bz1", 2, 1, &[("b", 8)]),
        ("bz2", 8, 4, &[("b", 32)]),
        ("bz3", 2, 1, &[("b", 8)]),
        ("bb", 8, 4, &[("x", 0), ("y", 1), ("z", 32)]),
        ("b10", 12, 4, &[("b", 32), ("c", 64)]),
        ("q1", 16, 8, &[("c", 32), ("b", 64)]),
        ("q4", 6, 2, &[("b", 16), ("c", 32)]),
        ("q5", 8, 4, &[("e", 32)]),
        ("q8", 4, 2, &[("b", 8), ("c", 16)]),
        ("r1", 5, 1, &[("b", 8)]),
        ("r3", 6, 2, &[("b", 16)]),
        ("r4", 12, 4, &[("b", 8), ("c", 64)]),
        ("e0", 4, 1, &[]),
    ];

    #[test]
    fn msvc_bitfields_match_clang_ms_layout() {
        // clang x86_64-pc-windows-msvc and i686-pc-windows-msvc gave the
        // same layouts for all of these.
        for abi in [Abi::WIN64, Abi::WIN32_X86] {
            let defs = lay(BITFIELDS, abi);
            check(&defs, abi.name, MSVC);
            let p2 = defs_named(&defs, "p2");
            assert_eq!(
                (field(&p2, "c").offset, field(&p2, "c").bits),
                (5, Some((0, 4)))
            );
        }
    }

    struct Defs<'a>(&'a [TypeDef]);
    impl Resolver for Defs<'_> {
        fn lookup(&self, kind: DefKind, name: &str) -> Option<TypeDef> {
            self.0
                .iter()
                .find(|d| d.kind == kind && d.name == name)
                .cloned()
        }
    }

    #[test]
    fn lay_out_recomputes_the_parser_layout() {
        for abi in [Abi::SYSV_X86_64, Abi::WIN64, Abi::AAPCS64, Abi::SYSV_I386] {
            let defs = lay(BITFIELDS, abi);
            let local = Defs(&defs);
            for d in defs
                .iter()
                .filter(|d| matches!(d.kind, DefKind::Struct | DefKind::Union))
            {
                // r4 carries a member attribute the model cannot hold.
                if d.name == "r4" {
                    continue;
                }
                let mut again = d.clone();
                again.size = None;
                again.align = None;
                for f in &mut again.fields {
                    f.offset = 0;
                    if let Some((_, w)) = f.bits {
                        f.bits = Some((0, w));
                    }
                }
                lay_out(&mut again, &abi, &local, d.pack).unwrap();
                assert_eq!(&again, d, "{}: {}", abi.name, d.name);
            }
        }
    }

    #[test]
    fn sizes_of_types() {
        let abi = Abi::SYSV_X86_64;
        let int = Ty::Base {
            name: "int".into(),
            size: 4,
            encoding: Encoding::Signed,
        };
        assert_eq!(size_align(&int, &abi, &NoTypes), Some((4, 4)));
        let arr = Ty::Array {
            of: Box::new(int.clone()),
            count: Some(10),
        };
        assert_eq!(size_align(&arr, &abi, &NoTypes), Some((40, 4)));
        let huge = Ty::Array {
            of: Box::new(int.clone()),
            count: Some(u64::MAX),
        };
        assert_eq!(size_align(&huge, &abi, &NoTypes), None);
        assert!(
            size_align_checked(&huge, &abi, &NoTypes, 0)
                .unwrap_err()
                .contains("4 GiB")
        );
        assert_eq!(size_align(&Ty::Void, &abi, &NoTypes), None);
        let unknown = Ty::Named {
            kind: DefKind::Struct,
            name: "nope".into(),
        };
        assert_eq!(size_align(&unknown, &abi, &NoTypes), None);
        let p = Ty::Pointer {
            to: Box::new(unknown),
            size: 4,
            reference: false,
        };
        assert_eq!(size_align(&p, &Abi::SYSV_I386, &NoTypes), Some((4, 4)));
        let ld = Ty::Base {
            name: "long double".into(),
            size: 12,
            encoding: Encoding::Float,
        };
        assert_eq!(size_align(&ld, &Abi::SYSV_I386, &NoTypes), Some((12, 4)));
        // A typedef cycle is cut by the depth bound.
        struct Cycle;
        impl Resolver for Cycle {
            fn lookup(&self, kind: DefKind, name: &str) -> Option<TypeDef> {
                let mut d = TypeDef::new(kind, name);
                d.target = Some(Ty::Named {
                    kind: DefKind::Typedef,
                    name: name.into(),
                });
                Some(d)
            }
        }
        let t = Ty::Named {
            kind: DefKind::Typedef,
            name: "loop".into(),
        };
        assert_eq!(size_align(&t, &abi, &Cycle), None);
        assert_eq!(int_size_align(&t, &abi, &Cycle), None);
        let mut d = TypeDef::new(DefKind::Struct, "s");
        d.fields.push(Field {
            name: "x".into(),
            ty: t.clone(),
            offset: 0,
            bits: None,
        });
        assert!(lay_out(&mut d, &abi, &Cycle, None).is_err());
    }

    #[test]
    fn layout_errors() {
        let abi = Abi::SYSV_X86_64;
        let err = |t: &str| {
            parse(t, &abi, &NoTypes, ParseOptions::default()).unwrap_err()[0]
                .message
                .clone()
        };
        let m = err("struct s { struct conn c; };");
        assert!(m.contains("struct conn"), "{m}");
        assert!(err("struct s { int a[]; int b; };").contains("flexible array"));
        assert!(err("struct s { int a : 33; };").contains("33 bits"));
        assert!(err("struct s { double d : 3; };").contains("integer"));
        assert!(err("struct s { int x : 0; };").contains("zero width"));
        assert!(
            err("struct s { char a[0x80000000]; char b[0x80000000]; char c; };").contains("4 GiB")
        );
        assert!(err("struct s { struct s inner; };").contains("struct s"));
    }

    const NESTED: &str = r#"
struct pt { int x; int y; };
struct inner { short s; long long q; struct pt pts[3]; };
union u { int i; float f; char bytes[4]; };
struct outer {
    char tag;
    struct inner in;
    union u un;
    struct { int lo; int hi; };
    unsigned flags : 3;
    char name[16];
    struct inner *next;
};
"#;

    #[test]
    fn member_at_finds_exact_members() {
        let abi = Abi::SYSV_X86_64;
        let defs = lay(NESTED, abi);
        let r = Defs(&defs);
        let outer = defs_named(&defs, "outer");
        let path = |off: u64, size: u64| -> Option<String> {
            member_at(&outer, off, size, &abi, &r).map(|(p, _)| {
                p.iter()
                    .map(|s| match s {
                        PathStep::Field(n) => format!(".{n}"),
                        PathStep::Index(i) => format!("[{i}]"),
                    })
                    .collect::<String>()
            })
        };
        // in at 8 (s 8, q 16, pts 24..48); un at 48; the anonymous struct at
        // 52 (lo 52, hi 56); flags in the unit at 60 (bits 0..2); name at 61
        // (the byte after the bitfield); next at 80.
        assert_eq!(path(0, 1).as_deref(), Some(".tag"));
        assert_eq!(path(8, 2).as_deref(), Some(".in.s"));
        assert_eq!(path(16, 8).as_deref(), Some(".in.q"));
        assert_eq!(path(24, 4).as_deref(), Some(".in.pts[0].x"));
        assert_eq!(path(44, 4).as_deref(), Some(".in.pts[2].y"));
        assert_eq!(path(40, 8).as_deref(), Some(".in.pts[2]"));
        assert_eq!(path(48, 4).as_deref(), Some(".un.i"));
        assert_eq!(path(49, 1).as_deref(), Some(".un.bytes[1]"));
        assert_eq!(path(52, 4).as_deref(), Some(".lo"));
        assert_eq!(path(56, 4).as_deref(), Some(".hi"));
        assert_eq!(path(61, 1).as_deref(), Some(".name[0]"));
        assert_eq!(path(67, 1).as_deref(), Some(".name[6]"));
        assert_eq!(path(61, 16).as_deref(), Some(".name"));
        assert_eq!(path(80, 8).as_deref(), Some(".next"));
        // Not exact: inside q, a size that differs, the bitfield, past the end.
        assert_eq!(path(18, 4), None);
        assert_eq!(path(0, 4), None);
        assert_eq!(path(60, 4), None);
        assert_eq!(path(88, 8), None);
        let (_, ty) = member_at(&outer, 80, 8, &abi, &r).unwrap();
        assert!(matches!(ty, Ty::Pointer { .. }));
        // A union prefers its first member that matches.
        let u = defs_named(&defs, "u");
        let (p, ty) = member_at(&u, 0, 4, &abi, &r).unwrap();
        assert_eq!(p, vec![PathStep::Field("i".into())]);
        assert!(matches!(ty, Ty::Base { ref name, .. } if name == "int"));
    }

    // ---- security review 2026-12-02 ----

    /// [`Defs`] counting the definitions it hands out.
    struct Counting<'a>(Defs<'a>, std::cell::Cell<usize>);
    impl Resolver for Counting<'_> {
        fn lookup(&self, kind: DefKind, name: &str) -> Option<TypeDef> {
            self.1.set(self.1.get() + 1);
            self.0.lookup(kind, name)
        }
    }

    /// `levels` unions, each with `width` members of the union below; the
    /// bottom one has `width` ints.
    fn union_bomb(levels: usize, width: usize) -> String {
        let members = |ty: &str| {
            (0..width)
                .map(|i| format!("{ty} m{i};"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let mut source = format!("union n0 {{ {} }};\n", members("int"));
        for level in 1..levels {
            let inner = format!("union n{}", level - 1);
            source.push_str(&format!("union n{level} {{ {} }};\n", members(&inner)));
        }
        source
    }

    /// Remaining-surface review H1 (first review M6): `member_at` tried
    /// every member that covers the offset at every level, so unions of
    /// unions were k^levels paths when nothing matched (8 x 8 here: 16.7
    /// million leaves, each resolving its union again). A (union, offset)
    /// whose search found nothing is now remembered for the lookup, and
    /// each union is resolved once: the same lookup resolves a few dozen
    /// definitions.
    #[test]
    fn member_at_is_linear_in_nested_identical_unions() {
        let abi = Abi::SYSV_X86_64;
        let defs = lay(&union_bomb(8, 8), abi);
        let r = Counting(Defs(&defs), std::cell::Cell::new(0));
        let top = defs_named(&defs, "n7");
        // No member is 2 bytes: every path is tried.
        assert_eq!(member_at_checked(&top, 0, 2, &abi, &r), Ok(None));
        let lookups = r.1.get();
        assert!(lookups < 2_000, "{lookups} definitions resolved");
        // A match on the first path is still found, at any depth.
        let (path, _) = member_at(&top, 0, 4, &abi, &r).unwrap();
        assert_eq!(path.len(), 8);
        assert!(
            path.iter()
                .all(|step| *step == PathStep::Field("m0".into()))
        );
    }

    /// Where the memo cannot answer (the depth limit cut the search below,
    /// so a failure is not proof), the step budget ends the lookup, and the
    /// result says it was given up, not that there is no member. Twenty
    /// levels of two-member unions pass the depth limit: 2^16 paths before.
    #[test]
    fn member_at_gives_up_past_the_step_budget() {
        let abi = Abi::SYSV_X86_64;
        let defs = lay(&union_bomb(20, 2), abi);
        let r = Counting(Defs(&defs), std::cell::Cell::new(0));
        let top = defs_named(&defs, "n19");
        let started = std::time::Instant::now();
        assert_eq!(
            member_at_checked(&top, 0, 2, &abi, &r),
            Err(MemberLookupCut)
        );
        assert_eq!(member_at(&top, 0, 2, &abi, &r), None);
        let lookups = r.1.get();
        assert!(
            lookups < 20 * MAX_MEMBER_STEPS as usize,
            "{lookups} definitions resolved"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );
        // A shallow union of the same shape is searched to the end.
        let small = defs_named(&defs, "n3");
        assert_eq!(member_at_checked(&small, 0, 2, &abi, &r), Ok(None));
    }
}
