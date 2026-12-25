//! Bit-fields by name: `(*(uint32_t*)((uint64_t)p + 0x4) & 2) != 0` is
//! `p->visible != 0`.
//!
//! A compiler reads and writes the bytes a bit-field is in, with a mask. The
//! member stands for the whole expression that takes its bits out of these
//! bytes or puts them back, where the mask is all of the field's bits and
//! none of another's:
//!
//! * a test of the masked bytes against a constant whose other bits are 0;
//! * a shift that leaves the field alone at bit 0;
//! * a store of the bytes read with the field's bits alone changed, to
//!   a constant. The other bits are written as they were by both.

use super::*;

/// A bit-field that lies in the bytes of an access.
struct BitField {
    path: Vec<PathStep>,
    signed: bool,
    /// Its lowest bit in these bytes, and how many it has.
    low: u32,
    width: u32,
}

impl BitField {
    fn mask(&self) -> u64 {
        ones(self.width) << self.low
    }

    /// The bits `value` puts in the field, `None` where it has others.
    fn value(&self, value: u64) -> Option<u64> {
        (value & !self.mask() == 0).then(|| value >> self.low)
    }
}

fn ones(width: u32) -> u64 {
    u64::MAX.checked_shr(64 - width).unwrap_or(0)
}

/// The number `text` starts with, `5`, `0x10u`, and what follows it.
fn number(text: &str) -> Option<(u64, &str)> {
    let end = text
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(text.len());
    let (word, rest) = text.split_at(end);
    let word = word.trim_end_matches(['u', 'l']);
    let value = match word.strip_prefix("0x") {
        Some(digits) => u64::from_str_radix(digits, 16).ok()?,
        None => word.parse().ok()?,
    };
    Some((value, rest))
}

fn literal(value: u64) -> String {
    if value < 10 {
        value.to_string()
    } else {
        format!("{value:#x}")
    }
}

/// The text of a use, from the spellings of its members.
type Spell = Box<dyn Fn(&[String]) -> String>;

/// What the text does with a field: from where to where, and how it is
/// spelled with the member's name in place of `{}`.
struct Used {
    start: usize,
    end: usize,
    shown: Spell,
}

/// `(R & 0x21) == 0x21`, where each bit of the mask is a field, is
/// `(a != 0 && b != 0)`.
fn flags<'f>(
    text: &str,
    outer: &str,
    mask: u64,
    rest: &str,
    fields: &'f [BitField],
) -> Option<(Vec<&'f BitField>, Used)> {
    let found: Vec<&BitField> = (fields.iter())
        .filter(|field| field.width == 1 && field.mask() & mask != 0)
        .collect();
    let bits: u64 = found.iter().map(|field| field.mask()).sum();
    if bits != mask || !(2..=4).contains(&found.len()) || outer.ends_with('!') {
        return None;
    }
    let (equal, value) = match rest.strip_prefix(" == ") {
        Some(value) => (true, value),
        None => (false, rest.strip_prefix(" != ")?),
    };
    let (value, rest) = number(value)?;
    if !ends(rest) || value != 0 && value != mask {
        return None;
    }
    let alone = outer.ends_with("if (") && rest.starts_with(')');
    // Each is 1 or each is 0, or one of them is not.
    let (join, each) = (
        if equal { " && " } else { " || " },
        if equal == (value == 0) {
            "== 0"
        } else {
            "!= 0"
        },
    );
    Some((
        found,
        Used {
            start: outer.len(),
            end: text.len() - rest.len(),
            shown: Box::new(move |names| {
                let tests: Vec<String> =
                    names.iter().map(|name| format!("{name} {each}")).collect();
                let tests = tests.join(join);
                if alone { tests } else { format!("({tests})") }
            }),
        },
    ))
}

/// Whether an expression may end before `rest` with no operator of its own
/// that binds the constant before it.
fn ends(rest: &str) -> bool {
    rest.is_empty()
        || [")", ";", ",", " &&", " ||", " ?", " :"]
            .iter()
            .any(|end| rest.starts_with(end))
}

/// What the text does with the bytes at `start..end`, `bytes` of them, that
/// is the whole of one of `fields`.
fn used<'f>(
    text: &str,
    (start, end): (usize, usize),
    bytes: u64,
    fields: &'f [BitField],
) -> Option<(Vec<&'f BitField>, Used)> {
    let (before, after) = (&text[..start], &text[end..]);
    let place = &text[start..end];
    let all = ones(bytes as u32 * 8);
    let of = |mask: u64| fields.iter().find(|field| field.mask() == mask);
    // A name, a closing bracket or a cast before `(` makes it a call's, or
    // converts what is in it.
    let open = |before: &str| {
        !before.ends_with(|c: char| c.is_ascii_alphanumeric() || "_)]>".contains(c))
            || ["if ", "while ", "return "]
                .iter()
                .any(|word| before.ends_with(word))
    };
    if let Some(rest) = after.strip_prefix(" & ")
        && let Some(outer) = before.strip_suffix('(')
        && open(outer)
    {
        let (mask, rest) = number(rest)?;
        let rest = rest.strip_prefix(')')?;
        // `v1 + (R & 2) == 2` compares the sum.
        let first = ["(", ", ", "&& ", "|| ", " = ", "return ", "? ", " : "];
        if !outer.ends_with('!') && !first.iter().any(|before| outer.ends_with(before)) {
            return None;
        }
        let Some(field) = of(mask) else {
            return flags(text, outer, mask, rest, fields);
        };
        // `!(R & 2)`.
        if let Some(before) = outer.strip_suffix('!') {
            return Some((
                vec![field],
                Used {
                    start: before.len(),
                    end: text.len() - rest.len(),
                    shown: Box::new(|names| format!("!{}", names[0])),
                },
            ));
        }
        let operator = ["==", "!=", "<=", ">=", "<", ">"]
            .into_iter()
            .find(|operator| {
                rest.strip_prefix(' ')
                    .and_then(|rest| rest.strip_prefix(operator))
                    .is_some_and(|rest| rest.starts_with(' '))
            })?;
        let (value, rest) = number(&rest[operator.len() + 2..])?;
        if !ends(rest) {
            return None;
        }
        let value = field.value(value)?;
        // The value of a signed field is less than 0 where its highest bit
        // is set; the masked bytes are not.
        if field.signed && (!matches!(operator, "==" | "!=") || value >> (field.width - 1) != 0) {
            return None;
        }
        return Some((
            vec![field],
            Used {
                start: outer.len(),
                end: text.len() - rest.len(),
                shown: Box::new(move |names| format!("{} {operator} {}", names[0], literal(value))),
            },
        ));
    }
    if let Some(rest) = after.strip_prefix(" >> ") {
        let (low, mut rest) = number(rest)?;
        let mut outer = before;
        let mut width = (bytes as u32 * 8).checked_sub(u32::try_from(low).ok()?)?;
        // `R >> 2 & 0x3f`, `(R >> 2) & 0x3f`.
        let inner = rest
            .strip_prefix(')')
            .filter(|_| outer.strip_suffix('(').is_some_and(open));
        if let Some(masked) = inner.unwrap_or(rest).strip_prefix(" & ") {
            let (mask, after) = number(masked)?;
            if mask == 0 || mask & mask.wrapping_add(1) != 0 {
                return None;
            }
            if inner.is_some() {
                outer = &outer[..outer.len() - 1];
            }
            width = width.min(mask.count_ones());
            rest = after;
        }
        let field = (fields.iter())
            .find(|field| !field.signed && (u64::from(field.low), field.width) == (low, width))?;
        // Nothing else binds the shift: `v1 + R >> 2` is another. The shift
        // of fewer than 32 bits is an `int`, as the member is.
        let cast = outer.strip_suffix("(uint32_t)");
        let outer = cast.unwrap_or(outer);
        let alone = (outer.ends_with('(') || outer.ends_with(", "))
            || [" = ", "return "].iter().any(|end| outer.ends_with(end));
        if !alone || !(rest.starts_with([')', ';', ','])) || bytes > 4 {
            return None;
        }
        let convert = bytes == 4 || cast.is_some();
        return Some((
            vec![field],
            Used {
                start: outer.len(),
                end: text.len() - rest.len(),
                shown: Box::new(move |names| {
                    let cast = if convert { "(uint32_t)" } else { "" };
                    format!("{cast}{}", names[0])
                }),
            },
        ));
    }
    // `R = R | 2;`, `R = R & 0xfffffffd;`, `R = (R & 0xffffff03) | 0x14;`.
    if !(before.trim().is_empty()
        || before.trim_start().starts_with("if (") && before.ends_with(") "))
    {
        return None;
    }
    let value = after.strip_prefix(" = ")?;
    let (mask, set, rest) = if let Some(rest) = value
        .strip_prefix('(')
        .and_then(|rest| rest.strip_prefix(place))
    {
        let (kept, rest) = number(rest.strip_prefix(" & ")?)?;
        let (set, rest) = number(rest.strip_prefix(") | ")?)?;
        // The compiler keeps the bits it sets anyway.
        ((all & !kept) | set, set, rest)
    } else {
        let rest = value.strip_prefix(place)?;
        if let Some(rest) = rest.strip_prefix(" | ") {
            let (set, rest) = number(rest)?;
            (set, set, rest)
        } else {
            let (kept, rest) = number(rest.strip_prefix(" & ")?)?;
            (all & !kept, 0, rest)
        }
    };
    if !rest.starts_with(';') {
        return None;
    }
    let field = of(mask)?;
    let value = field.value(set)?;
    Some((
        vec![field],
        Used {
            start,
            end: text.len() - rest.len(),
            shown: Box::new(move |names| format!("{} = {}", names[0], literal(value))),
        },
    ))
}

impl Context<'_> {
    /// The edit that shows a bit-field of the `pointee` that `base` points to
    /// for what the text does with the `size` bytes at `offset` of it, which
    /// stand at `place` of `text`.
    pub(super) fn bit_field(
        &mut self,
        text: &str,
        place: (usize, usize),
        base: &str,
        pointee: &Ty,
        (offset, size): (i64, u64),
    ) -> Option<LineEdit> {
        let offset = u64::try_from(offset).ok()?;
        if !matches!(size, 1 | 2 | 4 | 8) || offset.checked_add(size)? > self.size_of(pointee)? {
            return None;
        }
        let def = self.aggregate(pointee)?;
        let mut fields = Vec::new();
        self.bit_fields(
            &def,
            (offset, size),
            0,
            &mut Vec::new(),
            &mut fields,
            &mut 0,
        );
        let (shown, used) = used(text, place, size, &fields)?;
        self.note_type(pointee);
        let members: Vec<String> = shown
            .iter()
            .map(|field| path_text(base, &self.without_bases(&def, field.path.clone()), true))
            .collect();
        Some(LineEdit {
            start: used.start,
            end: used.end,
            text: (used.shown)(&members),
            kind: "field",
            was: text.get(used.start..used.end)?.to_owned(),
        })
    }

    /// The bit-fields of `def`, which starts at byte `at`, that lie in the
    /// bytes of the access. A union's are left out: its members share theirs.
    fn bit_fields(
        &self,
        def: &TypeDef,
        (offset, size): (u64, u64),
        at: u64,
        path: &mut Vec<PathStep>,
        found: &mut Vec<BitField>,
        steps: &mut u32,
    ) {
        if def.kind != DefKind::Struct || path.len() > 16 {
            return;
        }
        for field in &def.fields {
            *steps += 1;
            if *steps > layout::MAX_MEMBER_STEPS {
                found.clear();
                return;
            }
            let start = at + field.offset;
            path.push(PathStep::Field(field.name.clone()));
            if let Some((low, width)) = field.bits {
                let bit = start * 8 + u64::from(low);
                let inside =
                    offset * 8 <= bit && bit + u64::from(width) <= (offset + size) * 8 && width > 0;
                if inside && !field.name.is_empty() {
                    found.push(BitField {
                        path: path.clone(),
                        signed: self.signed_bits(&field.ty),
                        low: (bit - offset * 8) as u32,
                        width,
                    });
                }
            } else if start < offset + size
                && let Some(inner) = self.aggregate(&field.ty)
                && self
                    .size_of(&field.ty)
                    .is_some_and(|size| offset < start + size)
            {
                if field.name.is_empty() {
                    path.pop();
                    self.bit_fields(&inner, (offset, size), start, path, found, steps);
                    path.push(PathStep::Field(String::new()));
                } else {
                    self.bit_fields(&inner, (offset, size), start, path, found, steps);
                }
            }
            path.pop();
        }
    }

    /// Whether a bit-field declared `ty` may hold a value below 0.
    fn signed_bits(&self, ty: &Ty) -> bool {
        !matches!(
            self.strip(ty),
            Ty::Base {
                encoding: Encoding::Unsigned | Encoding::UnsignedChar | Encoding::Bool,
                ..
            }
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `item->active : 1`, `level : 6` at bit 2, `side : 3` signed at bit 21,
    /// `top : 8` at bit 24, in the four bytes `R`.
    fn shown(text: &str) -> Option<String> {
        let field = |name: &str, low, width, signed| BitField {
            path: vec![PathStep::Field(name.to_owned())],
            signed,
            low,
            width,
        };
        let fields = [
            field("active", 0, 1, false),
            field("other", 1, 1, false),
            field("level", 2, 6, false),
            field("side", 21, 3, true),
            field("top", 24, 8, false),
        ];
        let start = text.find("R").unwrap();
        let (found, used) = used(text, (start, start + 1), 4, &fields)?;
        let names: Vec<String> = found
            .iter()
            .map(|field| path_text("", &field.path, false)[1..].to_owned())
            .collect();
        Some(format!(
            "{}{}{}",
            &text[..used.start],
            (used.shown)(&names),
            &text[used.end..]
        ))
    }

    #[test]
    fn the_bits_of_one_field_are_the_member() {
        for (text, wanted) in [
            ("if ((R & 1) != 0) f();", "if (active != 0) f();"),
            ("if ((R & 3) == 3) {", "if (active != 0 && other != 0) {"),
            ("if ((R & 3) != 3) {", "if (active == 0 || other == 0) {"),
            ("if ((R & 3) == 0) {", "if (active == 0 && other == 0) {"),
            ("if ((R & 3) != 0) {", "if (active != 0 || other != 0) {"),
            (
                "if (a || (R & 3) == 3) {",
                "if (a || (active != 0 && other != 0)) {",
            ),
            ("if (a && !(R & 1)) {", "if (a && !active) {"),
            ("if ((R & 0xfc) == 0x14) f();", "if (level == 5) f();"),
            ("if ((R & 0xfc) > 0x28u) f();", "if (level > 0xa) f();"),
            (
                "if ((R & 0xe00000) == 0x600000) f();",
                "if (side == 3) f();",
            ),
            ("v1 = R >> 0x18;", "v1 = (uint32_t)top;"),
            ("f((R >> 2) & 0x3f);", "f((uint32_t)level);"),
            ("return (uint32_t)R >> 2 & 0x3f;", "return (uint32_t)level;"),
            ("    R = R | 1;", "    active = 1;"),
            ("    if (v1) R = R & 0xffffff03;", "    if (v1) level = 0;"),
            ("    R = (R & 0xffffff03) | 0x14;", "    level = 5;"),
            ("    R = (R & 0xffffff17) | 0x14;", "    level = 5;"),
            ("    R = (R & 0xff1fffff) | 0xe00000;", "    side = 7;"),
        ] {
            assert_eq!(shown(text).as_deref(), Some(wanted), "{text}");
        }
    }

    #[test]
    fn other_bits_and_other_uses_keep_the_bytes() {
        for text in [
            // Two fields, a part of one, bits of none.
            "if ((R & 5) != 0) f();",
            "if ((R & 4) != 0) f();",
            "if ((R & 0x100) != 0) f();",
            "if ((R & 3) == 1) f();",
            "if ((R & 3) > 0) f();",
            // Not the field's bits, or a sum.
            "if ((R & 0xfc) == 3) f();",
            "if ((R & 1) == 1 + v1) f();",
            "if (v1 + (R & 2) == 2) f();",
            "if (3 - (R & 0xfc) != 0x14) f();",
            // 5 is -3 in a signed field of three bits.
            "if ((R & 0xe00000) == 0xa00000) f();",
            "if ((R & 0xe00000) > 0x200000) f();",
            // A call with the bits, and a conversion of them.
            "if (g(R & 1) != 0) f();",
            "if ((uint8_t)(R & 1) != 0) f();",
            "v1 = v2 + R >> 0x18;",
            "v1 = R >> 0x15;",
            "v1 = R >> 2;",
            // A bit of the field stays as it was.
            "    R = (R & 0xffffff0b) | 0x10;",
            // The bytes of something else, or the value stored too.
            "    R = S | 1;",
            "    v1 = R = R | 1;",
            "    R = R | 5;",
            "    R = (R & 0xffffff03) | 0x15;",
            "    R = R | 1 | v1;",
        ] {
            assert_eq!(shown(text), None, "{text}");
        }
    }
}
