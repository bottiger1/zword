//! One store of a constant over several members (`*(uint64_t*)&p->x = 0;`,
//! two `int`s) as what each member is given: `p->x = p->y = 0;`. A `float` or
//! an enumeration alone is given its own constant too: `p->scale = 1.0f;` for
//! `*(uint32_t*)&p->scale = 0x3f800000;`.
//!
//! Only where the bytes are whole members and nothing else: with padding, a
//! bit-field, a union or a part of a member among them, or bytes behind the
//! last one, the store stays as the code has it. Where one of the members is
//! `const` or `volatile`, or of a union, by itself or as a part of what is, an
//! enumeration is written by its bytes, and a `float` alone stays as it was.

use std::collections::HashSet;

use super::own::float_literal;
use super::{Context, LineEdit, PathStep, fields, path_text};
use crate::decompile::SourceLine;
use crate::decompile::declared_types::declared_types;
use crate::decompile::tokens::TokenKind;
use crate::types::model::{DefKind, Encoding, Ty, TypeDef};
use crate::types::operand;

/// The most members one store is shown as.
const MAX_PARTS: usize = 8;
/// The most members given numbers other than 0 by one store.
const MAX_VALUES: usize = 3;
/// The most characters of a string: more are cleared at once in C too.
const MAX_CHARACTERS: usize = 3;
/// The most types, fields and elements looked at for one store.
const MAX_STEPS: usize = 20_000;
/// The longest line written with more than one place.
const MAX_WIDTH: usize = 100;

/// A member that takes its own bytes of a store.
#[derive(Debug, Clone)]
struct Leaf {
    path: Vec<PathStep>,
    ty: Ty,
    offset: u64,
    size: u64,
    /// `const` or `volatile`, by itself or as a part of what is, or that is
    /// not known, or of a union.
    guarded: bool,
}

/// What a member is given.
#[derive(Debug, Clone)]
struct Part {
    place: String,
    value: u64,
    /// `value` as the member's type has it.
    shown: String,
    /// The type of the member.
    ty: Ty,
    size: u64,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Integer,
    Float,
    Bool,
    Pointer,
    Enum,
}

/// The `place` of `size` bytes as an unsigned number.
fn as_bits(place: &str, size: u64) -> String {
    format!("*(uint{}_t*)&{place}", size * 8)
}

impl Part {
    /// Whether one number is this member's and that of `next`, which stands
    /// before it in the statement.
    fn takes_from(&self, next: &Part) -> bool {
        self.value == next.value
            && self.size == next.size
            && self.kind == next.kind
            && self.kind != Kind::Pointer
            && (self.kind == Kind::Integer || self.ty == next.ty)
    }

    /// Writes an enumeration by its bytes.
    fn by_bytes(&mut self) {
        if self.kind == Kind::Enum {
            self.place = as_bits(&self.place, self.size);
            self.shown = plain_number(self.value);
            self.kind = Kind::Integer;
        }
    }

    /// Whether the cast the store has is on this member alone for its type.
    fn converted(&self) -> bool {
        matches!(self.kind, Kind::Float | Kind::Enum | Kind::Pointer)
    }
}

/// A place the statement stores to, in the stored line.
#[derive(Debug, Clone)]
struct Target {
    start: usize,
    end: usize,
    /// The members it is, where it is several, or one the store has as bits.
    parts: Option<Vec<Part>>,
}

/// A statement that stores one constant, some of it over several members.
#[derive(Debug, Clone)]
pub(super) struct Wide {
    start: usize,
    end: usize,
    /// Whether it follows a condition on its line.
    under: bool,
    targets: Vec<Target>,
    value: (usize, usize),
    zero: bool,
    /// A member is `const`, `volatile` or of a union.
    guarded: bool,
}

impl Context<'_> {
    /// The constant store of `line` that covers several members whole.
    pub(super) fn wide_store(&mut self, line: &SourceLine) -> Option<Wide> {
        let text = line.text.as_str();
        // Most lines store no constant.
        let last = text.trim_end().strip_suffix(';')?.rsplit(" = ").next()?;
        let value = literal(last)?;
        let code = operand::code(text)?;
        let mut start = code.len() - code.trim_start().len();
        let end = code.trim_end().len();
        let mut under = false;
        if code[start..].starts_with("if (") {
            let open = start + 3;
            let (_, close) = operand::enclosing(&code, open + 1, open + 1).ok()??;
            start = close + 1 + code[close + 1..].strip_prefix(' ').map(|_| 1)?;
            under = true;
        }
        let statement = code.get(start..end)?.strip_suffix(';')?;
        if statement.contains([';', '{', '}']) {
            return None;
        }
        let mut at = start;
        let mut places = Vec::new();
        for part in statement.split(" = ") {
            places.push((at, at + part.len()));
            at += part.len() + " = ".len();
        }
        let value_at = places.pop()?;
        if places.is_empty() {
            return None;
        }
        let chained = value != 0 && places.len() > 1;
        let mut targets = Vec::new();
        let mut objects = Vec::new();
        let mut guarded = false;
        for (start, end) in places {
            if !one_place(&code[start..end]) {
                return None;
            }
            let found = self.wide_target(line, start, end, value);
            // What is not known may take only a part of a number.
            if chained && found.is_none() {
                return None;
            }
            let parts = found.map(|(parts, ty, held)| {
                guarded |= held;
                objects.push(ty);
                parts
            });
            targets.push(Target { start, end, parts });
        }
        if chained && guarded {
            return None;
        }
        let mut objects = objects.into_iter();
        for target in &mut targets {
            let Some(mut parts) = target.parts.take() else {
                continue;
            };
            let object = objects.next()?;
            if guarded {
                parts.iter_mut().for_each(Part::by_bytes);
            }
            // One number is shown as itself already. A pointer's own
            // statement keeps the other places' number out of it.
            let kept = match (parts.as_slice(), guarded) {
                ([part], false) => chained || part.converted(),
                ([part], true) => part.kind == Kind::Pointer,
                _ => true,
            };
            if kept {
                self.note_type(&object);
                target.parts = Some(parts);
            }
        }
        let worth = |parts: &Vec<Part>| {
            parts.len() > 1
                || parts[0].kind == Kind::Float
                // No name for the number: it is shown as itself already.
                || parts[0].kind == Kind::Enum && !parts[0].shown.starts_with("(enum ")
        };
        targets
            .iter()
            .any(|target| target.parts.as_ref().is_some_and(worth))
            .then_some(Wide {
                start,
                end,
                under,
                targets,
                value: value_at,
                zero: value == 0,
                guarded,
            })
    }

    /// The members the place at `start..end` is, and what each takes of
    /// `value`, the type of the object, and whether one of them is `const`,
    /// `volatile` or of a union; None where it is not known to be whole ones.
    fn wide_target(
        &mut self,
        line: &SourceLine,
        start: usize,
        end: usize,
        value: u128,
    ) -> Option<(Vec<Part>, Ty, bool)> {
        let text = line.text.as_str();
        let token = line.tokens.iter().find(|token| {
            let at = token.start as usize;
            (start..end).contains(&at)
                && matches!(
                    token.kind,
                    TokenKind::Param | TokenKind::Local | TokenKind::Global
                )
        })?;
        let at = token.start as usize;
        let ident = text.get(at..at + usize::from(token.len))?;
        let (base, ty, offset, size, arrow) = if token.kind == TokenKind::Global {
            self.wide_global(text, (start, end), at, ident)?
        } else {
            self.wide_pointer(text, (start, end), at, ident)?
        };
        if !(1..=16).contains(&size) || size < 16 && value >> (size * 8) != 0 {
            return None;
        }
        let mut leaves = Vec::new();
        let mut steps = 0;
        self.cover(
            &ty,
            0,
            (offset, offset.checked_add(size)?),
            true,
            &mut Vec::new(),
            &mut leaves,
            &mut steps,
        )?;
        leaves.sort_by_key(|leaf| leaf.offset);
        let mut next = offset;
        for leaf in &leaves {
            if leaf.offset != next {
                return None;
            }
            next += leaf.size;
        }
        let characters = leaves
            .iter()
            .filter(|leaf| leaf.size == 1 && matches!(leaf.path.last(), Some(PathStep::Index(_))))
            .count();
        if next != offset + size
            || leaves.is_empty()
            || leaves.len() > MAX_PARTS
            || characters > MAX_CHARACTERS
            || value != 0 && leaves.len() > MAX_VALUES
        {
            return None;
        }
        let guarded =
            self.qualifiers(&ty) != Some((false, false)) || leaves.iter().any(|leaf| leaf.guarded);
        let parts = leaves
            .into_iter()
            .map(|leaf| {
                let bits = u64::try_from(
                    value >> ((leaf.offset - offset) * 8) & ((1u128 << (leaf.size * 8)) - 1),
                )
                .ok()?;
                let path = self.without_bases_from(&ty, leaf.path);
                self.part(path_text(&base, &path, arrow), &leaf.ty, leaf.size, bits)
            })
            .collect::<Option<Vec<Part>>>()?;
        Some((parts, ty, guarded))
    }

    /// The structure a wide place through the typed pointer `ident` is of.
    fn wide_pointer(
        &mut self,
        text: &str,
        (start, end): (usize, usize),
        at: usize,
        ident: &str,
    ) -> Option<(String, Ty, u64, u64, bool)> {
        let ty = self.vars.get(ident)?.ty.clone();
        let Ty::Pointer { to, .. } = self.strip(&ty) else {
            return None;
        };
        self.aggregate(&to)?;
        let field = text[start..end]
            .strip_prefix(ident)
            .and_then(|rest| rest.strip_prefix("->field_"));
        let (offset, size) = if let Some(digits) = field {
            let offset = i64::from_str_radix(digits, 16).ok()?;
            (
                offset,
                self.inferred(ident, &text[at + ident.len() + 2..end])?.0,
            )
        } else {
            let declared = match self.decls.get(ident) {
                Some(decl) => decl.declared.clone()?,
                None => fields::Declared::Integer("uint64_t".into()),
            };
            let found = fields::occurrence(text, at, ident.len(), &declared, &self.structs);
            let fields::Use::Access {
                access,
                address: false,
            } = found.shown
            else {
                return None;
            };
            if (found.start, found.end) != (start, end) {
                return None;
            }
            (access.offset, fields::spelling_bytes(&access.spelling)?)
        };
        let offset = u64::try_from(offset).ok()?;
        let whole = self.size_of(&to)?;
        // Behind the object is another one, or none.
        if offset.checked_add(size)? > whole {
            return None;
        }
        // One member of that width is shown as itself.
        let shown = self.typed_base(ident, Some(&ty));
        // Another layer may still give a parameter shown as itself a type,
        // and counts the places it stands at.
        if shown == ident && !ident.starts_with('v') {
            return None;
        }
        let base = if shown.contains(' ') && !shown.starts_with("((") {
            format!("({shown})")
        } else {
            shown
        };
        Some((base, *to, offset, size, true))
    }

    /// The global a wide place is of: `g_5000`, `*(uint128_t*)&g_5000`.
    fn wide_global(
        &mut self,
        text: &str,
        (start, end): (usize, usize),
        at: usize,
        ident: &str,
    ) -> Option<(String, Ty, u64, u64, bool)> {
        let name = ident.strip_prefix('&').unwrap_or(ident);
        if at + ident.len() != end || self.retyped.contains_key(name) {
            return None;
        }
        let size = match text[start..end - name.len()].strip_prefix("*(") {
            Some(cast) => fields::spelling_bytes(cast.strip_suffix("*)&")?.trim_end())?,
            None if end - name.len() == start => self.named_widths.get(name)?.0,
            None => return None,
        };
        let address = u64::from_str_radix(name.strip_prefix("g_")?, 16).ok()?;
        let (&first, global) = self.globals.range(..=address).next_back()?;
        let offset = address - first;
        if offset.checked_add(size)? > global.size {
            return None;
        }
        let ty = global.ty.clone();
        Some((self.global_label(first)?, ty, offset, size, false))
    }

    /// The members of `ty`, which starts at `at`, with bytes in `range`:
    /// None where one of them cannot be named, or, for `whole` ones, is
    /// there only in part.
    #[allow(clippy::too_many_arguments)]
    fn cover(
        &self,
        ty: &Ty,
        at: u64,
        range: (u64, u64),
        whole: bool,
        path: &mut Vec<PathStep>,
        out: &mut Vec<Leaf>,
        steps: &mut usize,
    ) -> Option<()> {
        *steps += 1;
        if *steps > MAX_STEPS || path.len() > 24 {
            return None;
        }
        let ty = self.strip(ty);
        match &ty {
            Ty::Named {
                kind: DefKind::Struct | DefKind::Union,
                ..
            } => {
                let def = self.aggregate(&ty)?;
                for (index, field) in def.fields.iter().enumerate() {
                    *steps += 1;
                    if *steps > MAX_STEPS {
                        return None;
                    }
                    let start = at.checked_add(field.offset)?;
                    if start >= range.1 {
                        continue;
                    }
                    let size = self.size_of(&field.ty)?;
                    if size == 0 || start.checked_add(size)? <= range.0 {
                        continue;
                    }
                    if field.bits.is_some() {
                        return None;
                    }
                    let named = !field.name.is_empty();
                    if named {
                        path.push(PathStep::Field(field.name.clone()));
                    }
                    let from = out.len();
                    self.cover(&field.ty, start, range, whole, path, out, steps)?;
                    if def.kind == DefKind::Union
                        || self.qualifiers(&field.ty) != Some((false, false))
                        || whole && self.shares(&def, index, (start - at, size))
                    {
                        out[from..].iter_mut().for_each(|leaf| leaf.guarded = true);
                    }
                    if named {
                        path.pop();
                    }
                }
                Some(())
            }
            Ty::Array {
                of,
                count: Some(count),
            } => {
                let step = self.size_of(of).filter(|step| *step > 0)?;
                let first = range.0.saturating_sub(at) / step;
                for index in first..*count {
                    let start = at.checked_add(index.checked_mul(step)?)?;
                    if start >= range.1 {
                        break;
                    }
                    path.push(PathStep::Index(index));
                    self.cover(of, start, range, whole, path, out, steps)?;
                    path.pop();
                }
                Some(())
            }
            _ => {
                let size = self.size_of(&ty)?;
                if whole && (at < range.0 || at.checked_add(size)? > range.1) {
                    return None;
                }
                out.push(Leaf {
                    path: path.clone(),
                    ty,
                    offset: at,
                    size,
                    guarded: false,
                });
                Some(())
            }
        }
    }

    /// Whether a member of `def` other than the one at `index` has some of the
    /// `size` bytes from `offset`: a PDB lists the alternatives of a union
    /// without a name as members of the structure it is in.
    fn shares(&self, def: &TypeDef, index: usize, (offset, size): (u64, u64)) -> bool {
        def.fields.iter().enumerate().any(|(other, field)| {
            other != index
                && field.offset < offset + size
                && (self.size_of(&field.ty))
                    .is_none_or(|size| offset < field.offset.saturating_add(size))
                // A base without members has a size but no bytes.
                && !(self.aggregate(&field.ty)).is_some_and(|def| def.fields.is_empty())
        })
    }

    /// The access of `size` bytes at `offset` of the structure `pointee`
    /// the pointer `base` points to, which stands at `start..end` of `text`
    /// and is no whole member: by the member its first byte is of, with the
    /// width the code reads. A test of flags in one byte of an integer is
    /// one of the integer: `(p->flags & 0x100) != 0`. What takes the place
    /// of which part of the line.
    pub(super) fn part_place(
        &mut self,
        text: &str,
        (start, end): (usize, usize),
        base: &str,
        pointee: &Ty,
        (offset, size): (i64, u64),
        spelled: &str,
    ) -> Option<(usize, usize, String)> {
        if !(self.neighbours).is_some_and(|neighbours| neighbours.readable())
            || !matches!(size, 1 | 2 | 4 | 8 | 16)
            || spelled.ends_with('*')
            || text[..start].ends_with('&')
            || text[end..].starts_with(['[', '(', '.', '-'])
        {
            return None;
        }
        self.aggregate(pointee)?;
        let offset = u64::try_from(offset).ok()?;
        let last = offset.checked_add(size)?;
        if last > self.size_of(pointee)? {
            return None;
        }
        let mut leaves = Vec::new();
        self.cover(
            pointee,
            0,
            (offset, offset + 1),
            false,
            &mut Vec::new(),
            &mut leaves,
            &mut 0,
        )?;
        let [leaf] = <[Leaf; 1]>::try_from(leaves).ok()?;
        let within = offset - leaf.offset;
        let inside = last <= leaf.offset + leaf.size;
        let integer = matches!(
            leaf.ty,
            Ty::Base {
                encoding: Encoding::Signed | Encoding::Unsigned,
                ..
            }
        );
        let place = path_text(
            base,
            &self.without_bases_from(pointee, leaf.path.clone()),
            true,
        );
        self.note_type(pointee);
        if inside && integer && leaf.size <= 8 && size < leaf.size {
            let mask = text[end..].strip_prefix(" & ").and_then(|rest| {
                let (mask, rest) = rest.split_once(')')?;
                let value = operand::number(mask)?;
                (text[..start].ends_with('(')
                    && !text[..start - 1].ends_with(|c: char| c.is_alphanumeric() || c == '_')
                    && (rest.starts_with(" != 0") || rest.starts_with(" == 0"))
                    && !rest[5..].starts_with(|c: char| c.is_alphanumeric())
                    && value >> (size * 8) == 0)
                    .then_some((end + 3 + mask.len(), value << (within * 8)))
            });
            if let Some((end, mask)) = mask {
                return Some((start, end, format!("{place} & {}", plain_number(mask))));
            }
        }
        let shown = if within == 0 {
            format!("*({spelled}*)&{place}")
        } else if inside && size == 1 {
            format!("(({spelled}*)&{place})[{within}]")
        } else if inside {
            format!("*({spelled}*)((uint8_t*)&{place} + {within})")
        } else {
            return None;
        };
        Some((start, end, shown))
    }

    /// `place`, a member of type `ty`, given the bits `value`.
    fn part(&self, place: String, ty: &Ty, size: u64, value: u64) -> Option<Part> {
        if !matches!(size, 1 | 2 | 4 | 8) {
            return None;
        }
        let number = plain_number(value);
        let mut place = place;
        let (kind, shown) = match ty {
            Ty::Base { encoding, .. } => match encoding {
                Encoding::Signed | Encoding::SignedChar => {
                    let unused = 64 - size * 8;
                    let signed = (value << unused) as i64 >> unused;
                    let shown = match signed {
                        -0xffff..0 => signed.to_string(),
                        _ => number,
                    };
                    (Kind::Integer, shown)
                }
                Encoding::Unsigned | Encoding::UnsignedChar => (Kind::Integer, number),
                Encoding::Bool if size == 1 && value < 2 => (Kind::Bool, number),
                Encoding::Float if matches!(size, 4 | 8) => {
                    (Kind::Float, float_literal(value, size)?)
                }
                _ => return None,
            },
            Ty::Pointer {
                reference: false, ..
            } if value == 0 => (Kind::Pointer, number),
            Ty::Named {
                kind: DefKind::Enum,
                ..
            } => match (self.enum_of_type(ty)).and_then(|values| values.name(value, Some(size))) {
                Some(name) => (Kind::Enum, name),
                None => {
                    place = as_bits(&place, size);
                    (Kind::Integer, number)
                }
            },
            _ => return None,
        };
        Some(Part {
            place,
            value,
            shown,
            ty: ty.clone(),
            size,
            kind,
        })
    }
}

/// Shows `wide` in the line its other `edits` have changed the rest of. The
/// names in `taken` mean something else in the function.
pub(super) fn show(wide: &Wide, text: &str, taken: &HashSet<String>, edits: &mut Vec<LineEdit>) {
    let touched = |edit: &LineEdit| edit.start < wide.end && wide.start < edit.end;
    let whole = |edit: &&LineEdit| {
        wide.targets
            .iter()
            .any(|target| target.start <= edit.start && edit.end <= target.end)
    };
    // The value has a name of its own, or a part was read as something else.
    if edits
        .iter()
        .any(|edit| touched(edit) && !whole(&edit) || edit.start == wide.value.0)
    {
        return;
    }
    let Some(places) = wide
        .targets
        .iter()
        .map(|target| match &target.parts {
            Some(parts) => Some(Err(parts)),
            None => shown(text, target, edits).map(Ok),
        })
        .collect::<Option<Vec<_>>>()
    else {
        return;
    };
    // The number alone says no less than such a name.
    let enumerators = places.iter().any(|place| match place {
        Err(parts) => parts
            .iter()
            .any(|part| part.kind == Kind::Enum && taken.contains(&part.shown)),
        Ok(_) => false,
    });
    let others = places.iter().any(|place| match place {
        Err(parts) => parts.len() > 1 || parts[0].kind == Kind::Float,
        Ok(_) => false,
    });
    if enumerators && !others {
        return;
    }
    let indent = text.len() - text.trim_start().len();
    let mut statements: Vec<String> = Vec::new();
    let mut chain: Vec<String> = Vec::new();
    // What the places of the chain are given: `0.0f` only `float`s.
    let mut zero = None;
    let zeros = |zero: &mut Option<String>, shown: &str| match zero {
        Some(known) if known != shown => *known = "0".to_owned(),
        _ => *zero = Some(shown.to_owned()),
    };
    let ended = |chain: &mut Vec<String>, zero: &mut Option<String>| {
        let places = std::mem::take(chain).join(" = ");
        format!("{places} = {};", zero.take().unwrap_or("0".to_owned()))
    };
    let mut width = indent;
    let alone = matches!(places.as_slice(), [Err(parts)] if parts.len() == 1);
    let mut last: Option<Part> = None;
    for place in places {
        let parts = match place {
            Ok(place) => {
                width += place.len() + 3;
                chain.push(place);
                zeros(&mut zero, "0");
                continue;
            }
            Err(parts) => parts,
        };
        // Of guarded members only integers, and only where all take the same.
        let joined = !wide.guarded
            || parts
                .windows(2)
                .all(|two| two[0].kind == Kind::Integer && two[1].takes_from(&two[0]));
        for part in parts {
            let mut part = part.clone();
            // Under a condition there is one statement, and its number is
            // every place's.
            if part.kind == Kind::Enum && (taken.contains(&part.shown) || wide.under && !alone) {
                part.by_bytes();
            }
            if !wide.zero || matches!(part.kind, Kind::Pointer | Kind::Enum) {
                if let (Some(before), Some(statement)) = (&last, statements.last_mut())
                    && joined
                    && before.takes_from(&part)
                    && (wide.under || indent + statement.len() + part.place.len() + 3 <= MAX_WIDTH)
                {
                    let shown = match part.shown.starts_with('-') {
                        true => part.shown.clone(),
                        false => before.shown.clone(),
                    };
                    let places = statement.len() - before.shown.len() - 1;
                    statement.truncate(places);
                    statement.push_str(&format!("{} = {shown};", part.place));
                    part.shown = shown;
                } else {
                    statements.push(format!("{} = {};", part.place, part.shown));
                }
                last = Some(part);
                continue;
            }
            if !chain.is_empty() && width + part.place.len() + 3 > MAX_WIDTH && !wide.under {
                statements.push(ended(&mut chain, &mut zero));
                last = None;
                width = indent;
            }
            width += part.place.len() + 3;
            chain.push(part.place.clone());
            zeros(&mut zero, &part.shown);
        }
    }
    if !chain.is_empty() {
        statements.push(ended(&mut chain, &mut zero));
    }
    // Under a condition on the same line only one statement fits.
    if wide.under && statements.len() != 1 {
        return;
    }
    edits.retain(|edit| !touched(edit));
    edits.push(LineEdit {
        start: wide.start,
        end: wide.end,
        text: statements.join(" "),
        kind: "field",
        was: text[wide.start..wide.end].to_owned(),
    });
    edits.sort_by_key(|edit| (edit.start, edit.end));
}

/// The place `target` as `edits` show it.
fn shown(text: &str, target: &Target, edits: &[LineEdit]) -> Option<String> {
    let mut out = String::new();
    let mut last = target.start;
    let mut inside: Vec<&LineEdit> = edits
        .iter()
        .filter(|edit| target.start <= edit.start && edit.end <= target.end)
        .collect();
    inside.sort_by_key(|edit| (edit.start, edit.end));
    for edit in inside {
        out.push_str(text.get(last..edit.start)?);
        out.push_str(&edit.text);
        last = edit.end;
    }
    out.push_str(text.get(last..target.end)?);
    Some(out)
}

/// Puts each statement of a line [`show`] wrote on its own one.
pub(crate) fn own_lines(lines: &mut Vec<String>) {
    if !lines.iter().any(|line| several(line, &|_| true).is_some()) {
        return;
    }
    // The name of a variable is no constant's.
    let variables = declared_types(lines);
    let free = |name: &str| !variables.contains_key(name);
    let mut out = Vec::with_capacity(lines.len());
    for line in lines.drain(..) {
        match several(&line, &free) {
            Some(statements) => out.extend(statements),
            None => out.push(line),
        }
    }
    *lines = out;
}

/// The statements of a line of nothing but constant stores.
/// `free` says of a name that it is no variable's.
fn several(line: &str, free: &impl Fn(&str) -> bool) -> Option<Vec<String>> {
    let indent = line.len() - line.trim_start().len();
    let (indent, statements) = line.split_at(indent);
    let statements = statements.strip_suffix(';')?;
    if !statements.contains("; ") {
        return None;
    }
    statements
        .split("; ")
        .map(|statement| {
            let (places, value) = statement.rsplit_once(" = ")?;
            (constant(value) && free(value) && places.split(" = ").all(one_place))
                .then(|| format!("{indent}{statement};"))
        })
        .collect()
}

/// Whether `value` is a constant as [`show`] writes one: a number, an
/// enumerator, flags or a number cast to the enumeration.
fn constant(value: &str) -> bool {
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | ':');
    if value.starts_with('(') {
        let depth = value.chars().try_fold(0i32, |depth, c| match c {
            '(' => Some(depth + 1),
            ')' => (depth > 0).then_some(depth - 1),
            _ => (word(c) || matches!(c, ' ' | '|' | '<' | '>' | ',' | '`' | '\'' | '-' | '*'))
                .then_some(depth),
        });
        return depth == Some(0);
    }
    let value = value.strip_prefix('-').unwrap_or(value);
    if value.starts_with(|c: char| c.is_ascii_digit()) {
        return value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
    }
    !value.is_empty() && value.chars().all(word)
}

fn plain_number(value: u64) -> String {
    if value < 10 {
        value.to_string()
    } else {
        format!("{value:#x}")
    }
}

fn literal(text: &str) -> Option<u128> {
    match text.strip_prefix("0x") {
        Some(digits) => u128::from_str_radix(digits, 16).ok(),
        None if text.bytes().all(|byte| byte.is_ascii_digit()) => text.parse().ok(),
        None => None,
    }
}

/// Whether `text` is one place, `*(uint32_t*)(rcx + 8)` or `p->field_18`:
/// no declaration, and nothing that ends before an operator.
fn one_place(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let word = |c: char| c.is_alphanumeric() || matches!(c, '_' | '$' | '`' | '\'' | '~' | '?');
    !text.is_empty()
        && text.char_indices().all(|(at, c)| match c {
            '(' | '[' => {
                depth += 1;
                true
            }
            ')' | ']' => {
                depth -= 1;
                depth >= 0
            }
            '*' | '&' => depth > 0 || at == 0 || matches!(bytes[at - 1], b')' | b'*'),
            _ => depth > 0 || word(c) || matches!(c, '.' | '-' | '>' | ':'),
        })
        && depth == 0
}
