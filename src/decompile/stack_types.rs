//! The loaded types of a function's stack objects, for the frame the
//! `--readable` view declares (`super::stack_objects`).
//!
//! An object whose address a call passes to a parameter of type `T *` or
//! `T &` (the `this` of a constructor with them) is a `T`: the frame has a
//! member of that type there, and its bytes are named by its own members. The
//! types come from the callees' prototypes (`crate::types::present`), and
//! like the rest of the frame they are a guess about how the bytes are
//! grouped: a callee may be given one of a larger object, or a slot used
//! again. Every expression keeps its value whatever the object is, since an
//! access that is not one whole member of its own type stays a cast.

use std::collections::{BTreeMap, HashMap};

use super::stack_locals::Storage;

/// A type with a known layout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectType {
    /// As C spells it, `struct Point`.
    pub spelled: String,
    pub bytes: i64,
    /// The scalars it is made of, by offset. Bit-fields and the members of
    /// unions are left out.
    pub scalars: BTreeMap<i64, Scalar>,
    /// The structures inside it: offset, spelling and name.
    pub parts: Vec<(i64, String, String)>,
    /// Every use the text makes of the object's address gives it to a
    /// parameter of this type or of one it starts with, or beside a size it
    /// has: nothing is known to take more bytes than the type's.
    pub settled: bool,
    /// The variable the debug information says it is: its name and its
    /// declaration.
    pub variable: Option<(String, String)>,
}

/// The bytes of an object's place that the alignment of the frame can leave
/// free after it.
const PADDING: i64 = 16;

/// One scalar member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scalar {
    /// From the object: `m_from.x`, `rows[2]`.
    pub path: String,
    pub spelled: String,
    pub bytes: i64,
    /// An enumeration, which C++ does not convert an integer to.
    pub enumeration: bool,
}

/// The objects of `given` (offset from the entry stack pointer, type) that a
/// frame reaching from `low` up to `top` can declare: inside it, with no slot
/// of `private` in one, and none in another. Of two that overlap the one
/// that has the other as its part stays, else neither.
pub(super) fn placed(
    given: &BTreeMap<i64, ObjectType>,
    low: i64,
    top: i64,
    private: &[i64],
) -> BTreeMap<i64, ObjectType> {
    let fits = |at: i64, object: &ObjectType| {
        at >= low
            && object.bytes > 0
            && at + object.bytes <= top
            && !private.iter().any(|slot| {
                // How wide the slot is is not known; a variable of the
                // debug information starts where the slot below it ends.
                let reach = if object.variable.is_some() { 1 } else { 8 };
                slot + reach > at && *slot < at + object.bytes
            })
    };
    let inside = |(at, object): (i64, &ObjectType), (outer, whole): (i64, &ObjectType)| {
        whole
            .parts
            .iter()
            .any(|(offset, spelled, _)| outer + offset == at && *spelled == object.spelled)
    };
    given
        .iter()
        .filter(|&(&at, object)| fits(at, object))
        .filter(|&(&at, object)| {
            given
                .iter()
                .filter(|&(&other, _)| other != at)
                .filter(|&(&other, whole)| fits(other, whole))
                .filter(|&(&other, whole)| other < at + object.bytes && at < other + whole.bytes)
                .all(|(&other, whole)| inside((other, whole), (at, object)))
        })
        .map(|(&at, object)| (at, object.clone()))
        .collect()
}

/// Gives the variables `struct s_1000_1 local_28;` the text declares for
/// the bytes of a stack object the type `given` has for that object, where
/// the text names it only whole and by members inside the type; and leaves
/// out the inferred structure nothing names any more. The inferred structure
/// has all the bytes up to what the code shows to be something else, and a
/// callee may use any of them: where the type has fewer, and more than
/// padding can explain or a use of the address says nothing of the type
/// ([`ObjectType::settled`]), the structure stays, as the type and the bytes
/// after it. Returns the objects of `given` left for the frame, and how many
/// variables changed.
pub(super) fn retype_locals(
    lines: &mut Vec<String>,
    given: &BTreeMap<i64, ObjectType>,
) -> (BTreeMap<i64, ObjectType>, usize) {
    let mut left = given.clone();
    let mut changed = 0;
    for (&at, object) in given {
        let name = format!("local_{:x}", at.unsigned_abs());
        let named = |line: &String| {
            !line.starts_with("//") && !super::unread_text::places(line, &name).is_empty()
        };
        if at >= 0 || !lines.iter().any(named) {
            continue;
        }
        left.remove(&at);
        let Some((declared, tag)) = lines.iter().enumerate().find_map(|(index, line)| {
            let tag = line
                .strip_prefix("    struct ")?
                .strip_suffix(&format!(" {name};"))?;
            (tag.starts_with("s_") && !tag.contains(' ')).then(|| (index, tag.to_owned()))
        }) else {
            continue;
        };
        let Some((fields, room)) = inferred_fields(lines, &tag) else {
            continue;
        };
        let after = room - object.bytes;
        // The debug information says where the variable ends.
        let own = object.variable.as_ref().filter(|(own, _)| {
            !lines
                .iter()
                .any(|line| !super::unread_text::places(line, own).is_empty())
        });
        let whole = after == 0
            || object.variable.is_some()
            || object.settled && (1..PADDING).contains(&after);
        let used = lines
            .iter()
            .filter(|line| !line.starts_with("//"))
            .map(|line| super::unread_text::places(line, &tag).len())
            .sum::<usize>();
        // The definition and this variable.
        // An array has no spelling before the name.
        if after < 0 || !whole && used != 2 || own.is_none() && object.spelled.contains('[') {
            continue;
        }
        let path = if let Some((own, _)) = own {
            own.clone()
        } else if whole {
            name.clone()
        } else {
            format!("{name}.obj")
        };
        let mut edited = Vec::new();
        let fits = lines.iter().enumerate().all(|(index, line)| {
            if index == declared || line.starts_with("//") {
                return true;
            }
            let mut text = line.clone();
            for place in super::unread_text::places(line, &name).into_iter().rev() {
                let (before, rest) = (&line[..place], &line[place + name.len()..]);
                let Some(member) = rest.strip_prefix('.') else {
                    // The whole object: its address, or a copy of it.
                    if before.ends_with('&') && !rest.starts_with(['[', '-']) {
                        let array =
                            object.spelled.contains('[') && rest.starts_with([',', ')', ';']);
                        text.replace_range(place - usize::from(array)..place + name.len(), &path);
                        continue;
                    }
                    return false;
                };
                let length = member
                    .bytes()
                    .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
                    .count();
                let Some((offset, spelling, bytes)) = fields.get(&member[..length]) else {
                    return false;
                };
                let end = place + name.len() + 1 + length;
                if before.ends_with('&')
                    || line[end..].starts_with(['[', '.', '-'])
                    || offset + bytes > object.bytes
                {
                    return false;
                }
                let stored = super::stack_locals::stored(before, &line[end..]);
                let access = object.access(
                    &path,
                    *offset,
                    (spelling, Some(*bytes)),
                    (before, &line[end..]),
                    stored,
                );
                text.replace_range(place..end, &access);
            }
            if text != *line {
                edited.push((index, text));
            }
            true
        });
        if !fits {
            continue;
        }
        for (index, text) in edited {
            lines[index] = text;
        }
        let shown = if whole {
            object.spelled.clone()
        } else {
            format!("struct {tag}")
        };
        lines[declared] = match own {
            Some((_, declaration)) => format!("    {declaration};"),
            None => format!("    {shown} {name} /*~*/;"),
        };
        changed += 1;
        if used == 2
            && let Some(first) = lines
                .iter()
                .position(|line| *line == format!("struct {tag} {{"))
            && let Some(length) = lines[first..].iter().position(|line| line.starts_with('}'))
        {
            let kept = (!whole).then(|| {
                let (at, after) = (super::stack_objects::hex(object.bytes), after);
                [
                    format!("struct {tag} {{"),
                    format!("    {} obj;", object.spelled),
                    format!(
                        "    uint8_t pad_{}[{}];",
                        at.trim_start_matches("0x"),
                        super::stack_objects::hex(after)
                    ),
                    "};".to_owned(),
                ]
            });
            lines.splice(first..=first + length, kept.into_iter().flatten());
        }
    }
    (left, changed)
}

/// The integer and floating-point members of an inferred structure by their
/// names, with their offsets, spelling and bytes.
type Fields = HashMap<String, (i64, String, i64)>;

/// The members of the inferred structure `tag` the text defines, and its
/// size.
fn inferred_fields(lines: &[String], tag: &str) -> Option<(Fields, i64)> {
    let first = lines
        .iter()
        .position(|line| *line == format!("struct {tag} {{"))?;
    let mut fields = HashMap::new();
    let mut size = 0;
    for line in lines[first + 1..]
        .iter()
        .take_while(|line| !line.starts_with('}'))
    {
        let (spelling, name) = line.trim().strip_suffix(';')?.rsplit_once(' ')?;
        let digits = |text: &str| i64::from_str_radix(text, 16).ok();
        if let Some(padding) = name.strip_prefix("pad_") {
            let (offset, count) = padding.strip_suffix(']')?.split_once('[')?;
            let count = match count.strip_prefix("0x") {
                Some(count) => digits(count)?,
                None => count.parse().ok()?,
            };
            size = size.max(digits(offset)?.checked_add(count)?);
            continue;
        }
        // `struct s_1000_2 *field_8`.
        let pointer = name.strip_prefix('*');
        let offset = digits(pointer.unwrap_or(name).strip_prefix("field_")?)?;
        if pointer.is_some() {
            size = size.max(offset.checked_add(8)?);
            continue;
        }
        let bytes = i64::try_from(crate::classes::fields::spelling_bytes(spelling)?).ok()?;
        size = size.max(offset.checked_add(bytes)?);
        fields.insert(name.to_owned(), (offset, spelling.to_owned(), bytes));
    }
    Some((fields, size))
}

/// `struct T` of `const struct T`.
fn plain(spelling: &str) -> &str {
    let spelling = spelling.trim();
    let spelling = spelling.strip_prefix("const ").unwrap_or(spelling);
    ["struct ", "union ", "class "]
        .iter()
        .find_map(|tag| spelling.strip_prefix(tag))
        .unwrap_or(spelling)
}

/// The member `name` of the object `path`, or the element `[2]` of an array.
fn member(path: &str, name: &str) -> String {
    if name.starts_with('[') {
        format!("{path}{name}")
    } else {
        format!("{path}.{name}")
    }
}

impl ObjectType {
    /// Its name in the frame at `offset` (as a name spells it).
    pub(super) fn name(&self, offset: &str) -> String {
        match &self.variable {
            Some((name, _)) => name.clone(),
            None => format!("obj_{offset}"),
        }
    }

    /// Its declaration there.
    pub(super) fn declaration(&self, offset: &str) -> String {
        match &self.variable {
            Some((_, declaration)) => declaration.clone(),
            None => format!("{} obj_{offset}", self.spelled),
        }
    }

    /// The spelling of `*(spelling*)` at `at` in the object `path` names,
    /// of `bytes` (unknown for a structure). `before` and `after` are the
    /// line around it.
    pub(super) fn access(
        &self,
        path: &str,
        at: i64,
        (spelling, bytes): (&str, Option<i64>),
        (before, after): (&str, &str),
        stored: bool,
    ) -> String {
        if at == 0 && plain(spelling) == plain(&self.spelled) {
            return path.to_owned();
        }
        if let Some((_, _, name)) = self
            .parts
            .iter()
            .find(|(offset, spelled, _)| *offset == at && plain(spelled) == plain(spelling))
        {
            return member(path, name);
        }
        let Some(scalar) = self.scalars.get(&at) else {
            return format!("*({spelling}*)({})", self.address(path, at, true));
        };
        let name = member(path, &scalar.path);
        if bytes != Some(scalar.bytes) {
            return format!("*({spelling}*)&{name}");
        }
        if scalar.enumeration {
            return if stored {
                format!("*({spelling}*)&{name}")
            } else {
                format!("({spelling}){name}")
            };
        }
        let storage = Storage {
            offset: at,
            bytes: scalar.bytes,
            spelling: scalar.spelled.clone(),
            elements: None,
        };
        // The bits of an integer kept in one of the other sign.
        let after = after.trim_start();
        if after.starts_with("= ")
            && !super::stack_locals::address_taken(before)
            && super::stack_locals::integral(spelling)
            && super::stack_locals::integral(&scalar.spelled)
        {
            return name;
        }
        storage.access(&name, at, spelling, stored)
    }

    /// The spelling of the address `at` in the object `path` names, as a
    /// call argument or as an integer.
    pub(super) fn address(&self, path: &str, at: i64, argument: bool) -> String {
        let named = if at == 0 {
            Some(path.to_owned())
        } else {
            self.parts
                .iter()
                .find(|(offset, _, _)| *offset == at)
                .map(|(_, _, name)| member(path, name))
                .or_else(|| {
                    self.scalars
                        .get(&at)
                        .map(|scalar| member(path, &scalar.path))
                })
        };
        match (named, argument) {
            // An array is the address of its first element.
            (Some(name), true) if at == 0 && self.spelled.contains('[') => name,
            (Some(name), true) => format!("&{name}"),
            (Some(name), false) => format!("(uint64_t)&{name}"),
            (None, true) => format!("(uint8_t*)&{path} + {}", super::stack_objects::hex(at)),
            (None, false) => format!("((uint64_t)&{path} + {})", super::stack_objects::hex(at)),
        }
    }
}

#[cfg(test)]
#[path = "stack_types_tests.rs"]
mod tests;
