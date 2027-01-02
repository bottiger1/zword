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
use std::sync::Arc;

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
    /// The bytes, from and up to, that are no one member's: those of a union,
    /// with a name or without, and of bit-fields.
    pub shared: Vec<(i64, i64)>,
    /// The structures inside it: offset, spelling and name.
    pub parts: Vec<(i64, String, String)>,
    /// Every use the text makes of the object's address gives it to a
    /// parameter of this type or of one it starts with, or beside a size it
    /// has: nothing is known to take more bytes than the type's.
    pub settled: bool,
    /// The variable the debug information says it is: its name and its
    /// declaration.
    pub variable: Option<(String, String)>,
    /// No other variable of the debug information has any of its bytes.
    pub sole: bool,
    /// As far as the types tell, no callee that is given an address in the
    /// variable reaches a byte beside it.
    pub bounded: bool,
    /// An array whose elements are the ones the function's own indices take
    /// (`super::stack_arrays`); a callee it is given to may know more.
    pub counted: bool,
    /// The variable is `const` or `volatile` itself, or that is not known. A
    /// PDB gives the type of a variable without either: false there.
    pub fixed: bool,
}

/// What a callee's parameter that is a pointer is to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointee {
    /// As C spells it, `struct Point`.
    pub spelled: String,
    /// The type of `<stdint.h>` that this is another name of: `uint64_t` for
    /// an `unsigned long` under System V.
    pub exact: Option<&'static str>,
    pub constant: bool,
    /// Its size, where that is known.
    pub bytes: Option<i64>,
}

/// The parameters of the functions the function calls, by the callee's
/// printed name and the place in its argument list. None for one that is no
/// pointer.
pub type Taken = BTreeMap<String, Vec<Option<Pointee>>>;

impl Pointee {
    /// Whether C++ makes a pointer to `own` one to this by itself.
    pub(super) fn takes(&self, own: &str) -> bool {
        // The `const` of `const char *` is not the pointer's.
        let held = own.starts_with("const ") && !own.ends_with('*');
        let own = if held { &own["const ".len()..] } else { own };
        (!held || self.constant) && (self.spelled == "void" || self.is(own))
    }

    /// The conversion to a pointer to this of the address of an object of
    /// `room` bytes: `(int *)`. None where the object has less than this
    /// takes, which no conversion makes right, and for a type whose pointer
    /// is not spelled with a `*` behind it.
    pub(super) fn cast(&self, room: i64) -> Option<String> {
        let plain = !self.spelled.is_empty()
            && (self.spelled.bytes())
                .all(|byte| byte.is_ascii_alphanumeric() || b"_: <>,*&".contains(&byte));
        if !plain || self.spelled == "void" || self.bytes.is_some_and(|bytes| bytes > room) {
            return None;
        }
        let star = if self.spelled.ends_with('*') {
            "*"
        } else {
            " *"
        };
        Some(format!("({}{star})", self.spelled))
    }

    fn is(&self, own: &str) -> bool {
        let name = |spelling: &str| {
            let tags = ["struct ", "union ", "class "];
            let name = tags.iter().find_map(|tag| spelling.strip_prefix(tag));
            name.unwrap_or(spelling).replace(" *", "*")
        };
        self.exact == Some(own) || name(&self.spelled) == name(own)
    }
}

/// The bytes of an object's place that the alignment of the frame can leave
/// free after it.
pub(super) const PADDING: i64 = 16;

/// One scalar member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scalar {
    /// From the object: `m_from.x`, `rows[2]`.
    pub path: String,
    pub spelled: String,
    /// The type it is declared with where `spelled` has only its width and
    /// sign: `char`.
    pub declared: Option<String>,
    pub bytes: i64,
    /// An enumeration, which C++ does not convert an integer to.
    pub enumeration: bool,
    /// `const` or `volatile`, by itself or as a part of what is, or that is
    /// not known.
    pub qualified: bool,
    /// The constants of the enumeration.
    pub constants: Arc<[(String, i64)]>,
}

impl Scalar {
    /// The constant C gives this member to leave `bits` in it. None where
    /// none does: another pointer than null, a NaN or a subnormal, whose
    /// digits are no literal here, and a byte that is no `bool`. `free` says
    /// whether a name means nothing else in the text.
    fn constant(&self, bits: u64, free: impl Fn(&str) -> bool) -> Option<String> {
        if self.enumeration {
            let size = 8 * u32::try_from(self.bytes).ok()?;
            let mask = u64::MAX.checked_shr(64 - size)?;
            let named = (self.constants.iter()).find(|(_, value)| *value as u64 & mask == bits);
            if let Some((name, _)) = named {
                let name = crate::ident::display(name);
                if free(&name) {
                    return Some(name.into_owned());
                }
            }
            // More may be no value of its type.
            return (bits < 1 << (size - 1).min(31))
                .then(|| format!("({}){}", self.spelled, spelled(bits.into())));
        }
        match self.spelled.as_str() {
            "float" | "double" => {
                crate::types::present::float_literal(bits, u64::try_from(self.bytes).ok()?)
            }
            "bool" if bits > 1 => None,
            ty if bits != 0 && ty != "bool" && !super::stack_locals::integral(ty) => None,
            _ => Some(spelled(bits.into())),
        }
    }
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
        let shown_as = [(path, object.clone())];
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
        split_constants(lines, &shown_as);
        bare_stores(lines, &shown_as);
        bare_loads(lines, &shown_as);
    }
    (left, changed)
}

/// The longest line members are put in together.
const LINE: usize = 100;

/// One member a constant is stored to: the place as an assignment names it,
/// the constant it takes, and whether that is a zero every number can take
/// from the next: a pointer takes no value but a zero written there.
struct Part {
    place: String,
    constant: String,
    zero: bool,
    /// The type of the member, where members of one type may share a
    /// statement.
    ty: String,
    /// What is `const`, `volatile` or of a union, or may be.
    fixed: bool,
}

/// How a constant is written.
#[derive(Clone, Copy, PartialEq)]
enum Form {
    /// As each member's type has it, also where the member is the only one.
    Typed,
    /// As a number, and an enumeration as its bytes: where a place of the
    /// statement is `const` or `volatile`, or may be.
    Number,
}

/// Shows a constant stored to several members of one of `objects` at once
/// (`*(uint64_t*)&frame.obj_38.x = 0;`, two `float`s) as what each one is
/// given, `frame.obj_38.x = frame.obj_38.y = 0;`. Only where the bytes are
/// whole members and nothing else: with padding, a bit-field or a union among
/// them the store stays as the code has it. So does one that would take many
/// statements, or clears a part of a string. One member alone takes the
/// constant as its own type has it: `frame.obj_38.x = 1.0f;` for
/// `*(uint32_t*)&frame.obj_38.x = 0x3f800000;`. Where a place of the statement
/// is not known to be free of `const`, `volatile` and unions, [`Form::Number`]
/// is used.
pub(super) fn split_constants(lines: &mut Vec<String>, objects: &[(String, ObjectType)]) {
    if objects.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(lines.len());
    let types = super::declared_types::declared_types(lines);
    let free = |name: &str| !types.contains_key(name);
    let open = |target: &str| open_place(target, objects, &types);
    for line in lines.drain(..) {
        let split = split_constant(&line, objects, (&free, &open), Form::Typed)
            .or_else(|| split_constant(&line, objects, (&free, &open), Form::Number));
        match split {
            Some(statements) => out.extend(statements),
            None => out.push(line),
        }
    }
    *lines = out;
}

/// The statements that take the place of `line`. None too where `form` is not
/// the one for its members.
fn split_constant(
    line: &str,
    objects: &[(String, ObjectType)],
    (free, open): (&impl Fn(&str) -> bool, &impl Fn(&str) -> bool),
    form: Form,
) -> Option<Vec<String>> {
    if !line.contains("*)&") || line.trim_start().starts_with("//") {
        return None;
    }
    // Under a condition on the same line only one statement fits.
    let start = if line.trim_start().starts_with("if (") {
        let ranges = super::guesses::code_ranges(line);
        super::guesses::closing(line, line.find('(')?, &ranges)? + 2
    } else {
        line.len() - line.trim_start().len()
    };
    let (head, statement) = (line.get(..start)?, line.get(start..)?);
    let mut targets: Vec<&str> = statement.strip_suffix(';')?.split(" = ").collect();
    let value = literal(targets.pop()?)?;
    if targets.is_empty() || form == Form::Number && value != 0 && targets.len() > 1 {
        return None;
    }
    // What is no member may take only a part of a number.
    let alone = targets.len() == 1;
    let mut changed = false;
    let mut parts = Vec::new();
    for target in targets {
        if let Some(members) = members_stored(target, value, objects, free, form) {
            changed = true;
            parts.extend(members);
        } else if place(target) && (value == 0 || alone) {
            parts.push(Part {
                place: target.to_owned(),
                constant: spelled(value),
                zero: value == 0,
                ty: String::new(),
                fixed: value == 0 && !open(target),
            });
        } else {
            return None;
        }
    }
    if !changed {
        return None;
    }
    if form == Form::Typed && parts.iter().any(|part| part.fixed) {
        return None;
    }
    let mut statements: Vec<String> = Vec::new();
    let mut open = String::new();
    let mut last: Option<&Part> = None;
    for part in &parts {
        if !part.zero || value != 0 {
            // Members of one type that take the same.
            if value != 0
                && let (Some(before), Some(statement)) = (last, statements.last_mut())
                && before.ty == part.ty
                && before.constant == part.constant
                && !part.ty.is_empty()
                && head.len() + statement.len() + part.place.len() + 3 <= LINE
            {
                let value = statement.len() - part.constant.len() - 1;
                statement.insert_str(value, &format!("{} = ", part.place));
                continue;
            }
            last = Some(part);
            statements.push(format!("{} = {};", part.place, part.constant));
            continue;
        }
        if !open.is_empty() && head.len() + open.len() + part.place.len() + 7 > LINE {
            statements.push(format!("{open} = 0;"));
            open.clear();
            last = None;
        }
        if !open.is_empty() {
            open.push_str(" = ");
        }
        open.push_str(&part.place);
    }
    if !open.is_empty() {
        statements.push(format!("{open} = 0;"));
    }
    if !head.trim().is_empty() && statements.len() != 1 {
        return None;
    }
    Some(
        statements
            .into_iter()
            .map(|statement| format!("{head}{statement}"))
            .collect(),
    )
}

/// Shows an address stored whole to a pointer member of one of `objects`,
/// `*(uint64_t*)&frame.obj_38.what = v3;`, as `frame.obj_38.what = v3;` where
/// C++ would change nothing on the way: the value is a constant, a whole
/// converted to an integer (`(uint64_t)&x`) or a variable the text declares as
/// an integer, or as exactly the member's type. To a
/// pointer of another type it adds the offset of a base. Only a statement of
/// its own: something that takes the value of the store, a chain too, would
/// have it with the member's type.
///
/// An enumeration too, `*(uint32_t*)&frame.obj_38.kind = v3;`, where the value
/// is a variable the text declares as that enumeration or such a member of
/// `objects`, converted to an integer or not: C++ converts no integer to it.
pub(super) fn bare_stores(lines: &mut [String], objects: &[(String, ObjectType)]) {
    let enumeration = |target: &str| {
        objects.iter().find_map(|(path, object)| {
            let rest = target.strip_prefix(path.as_str())?;
            let shared =
                |at: i64| (object.shared.iter()).any(|&(from, to)| from < at + 4 && at < to);
            let mut scalars = object.scalars.iter();
            let found = scalars.find(|&(&at, scalar)| {
                scalar.enumeration
                    && scalar.bytes == 4
                    && !scalar.qualified
                    && !object.fixed
                    && !shared(at)
                    // One without a name has none to compare.
                    && !scalar.spelled.contains(['<', '('])
                    && member("", &scalar.path) == rest
            });
            found.map(|(_, scalar)| scalar.spelled.as_str())
        })
    };
    let member = |target: &str| {
        objects.iter().find_map(|(path, object)| {
            let rest = target.strip_prefix(path.as_str())?;
            let mut scalars = object.scalars.values();
            scalars.find(|scalar| {
                scalar.bytes == 8
                    && !scalar.qualified
                    && scalar.spelled.ends_with('*')
                    && member("", &scalar.path) == rest
            })
        })
    };
    let mut types = None;
    for index in 0..lines.len() {
        let line = &lines[index];
        let indent = line.len() - line.trim_start().len();
        if let Some((target, value)) = (line[indent..].strip_prefix("*(uint32_t*)&"))
            .and_then(|store| store.strip_suffix(';')?.split_once(" = "))
            && let Some(own) = enumeration(target)
        {
            let types = types.get_or_insert_with(|| super::declared_types::declared_types(lines));
            let value = value.strip_prefix("(uint32_t)").unwrap_or(value);
            let given = types.get(value).and_then(Option::as_ref);
            let same = given.is_some_and(|ty| *ty == super::declared_types::plain(own));
            if same || enumeration(value) == Some(own) {
                lines[index] = format!("{}{target} = {value};", &line[..indent]);
            }
            continue;
        }
        let Some((target, value)) = ["*(uint64_t*)&", "*(int64_t*)&"]
            .iter()
            .find_map(|cast| line[indent..].strip_prefix(cast))
            .and_then(|store| store.strip_suffix(';')?.split_once(" = "))
        else {
            continue;
        };
        let Some(scalar) = member(target) else {
            continue;
        };
        let types = types.get_or_insert_with(|| super::declared_types::declared_types(lines));
        let same = literal(value).is_some()
            || super::declared_types::is_converted_whole(value)
            || types.get(value).and_then(Option::as_ref).is_some_and(|ty| {
                super::declared_types::is_integer(ty)
                    || *ty == super::declared_types::plain(&scalar.spelled)
            });
        if same {
            lines[index] = format!("{}{target} = {value};", &line[..indent]);
        }
    }
}

/// Shows an integer member of one of `objects` read whole into a variable of
/// its width, `v1 = (uint32_t)frame.buf.used;`, without the conversion: the
/// variable takes the same bits from the `int`. Only a statement of its own
/// that gives a variable the text declares as an integer the member of an
/// integer type, by itself: an enumeration, a `bool`, a type by another name
/// and a `volatile` member keep it.
///
/// A pointer member converted to an address and back to its own type,
/// `v1 = (struct item *)(uint64_t)frame.buf.last;`, is that member.
pub(super) fn bare_loads(lines: &mut [String], objects: &[(String, ObjectType)]) {
    let bits = |ty: &str| {
        crate::types::signs::int(ty)
            .filter(|_| super::declared_types::is_integer(ty))
            .map(|int| int.bits)
    };
    let member = |place: &str| {
        objects.iter().find_map(|(path, object)| {
            let rest = place.strip_prefix(path.as_str())?;
            let mut scalars = object.scalars.values();
            scalars.find(|scalar| {
                !scalar.enumeration && !scalar.qualified && member("", &scalar.path) == rest
            })
        })
    };
    let mut types = None;
    for index in 0..lines.len() {
        let Some((target, value)) = lines[index]
            .strip_suffix(';')
            .and_then(|line| line.split_once(" = ("))
        else {
            continue;
        };
        if let Some((casts, place)) = value.rsplit_once(')')
            && let Some((to, by)) = casts.rsplit_once(")(")
            && (matches!(by, "uint64_t" | "int64_t") || by.ends_with('*'))
            && let Some(scalar) = member(place)
            && scalar.bytes == 8
            && scalar.spelled.ends_with('*')
            && super::declared_types::plain(&scalar.spelled) == super::declared_types::plain(to)
        {
            lines[index] = format!("{target} = {place};");
            continue;
        }
        let Some((cast, place)) = value.split_once(')') else {
            continue;
        };
        if !super::stack_locals::integral(cast) {
            continue;
        }
        let (Some(width), Some(scalar)) = (bits(cast), member(place)) else {
            continue;
        };
        if bits(&scalar.spelled) != Some(width) {
            continue;
        }
        // `v1` or `uint32_t v1`, and nothing in front of it.
        let name = target.trim_start();
        let name = name.rsplit_once(' ').map_or(name, |(_, name)| name);
        let types = types.get_or_insert_with(|| super::declared_types::declared_types(lines));
        let given = types.get(name).and_then(Option::as_ref);
        let statement = target.trim_start() == name
            || given.is_some_and(|ty| target.trim_start() == format!("{ty} {name}"));
        if statement && given.and_then(|ty| bits(ty)) == Some(width) {
            lines[index] = format!("{target} = {place};");
        }
    }
}

fn literal(text: &str) -> Option<u128> {
    match text.strip_prefix("0x") {
        Some(digits) if digits.bytes().all(|byte| byte.is_ascii_hexdigit()) => {
            u128::from_str_radix(digits, 16).ok()
        }
        _ if text.bytes().all(|byte| byte.is_ascii_digit()) => text.parse().ok(),
        _ => None,
    }
}

fn spelled(value: u128) -> String {
    if value < 10 {
        value.to_string()
    } else {
        format!("{value:#x}")
    }
}

/// Whether `text` is one place, `*(uint32_t*)(rcx + 8)` or `frame.slot_18`:
/// nothing that ends before an operator.
fn place(text: &str) -> bool {
    let mut depth = 0i32;
    text.bytes().enumerate().all(|(at, byte)| match byte {
        b'(' | b'[' => {
            depth += 1;
            true
        }
        b')' | b']' => {
            depth -= 1;
            depth >= 0
        }
        b'*' | b'&' => depth > 0 || at == 0 || text.as_bytes()[at - 1] == b')',
        _ => depth > 0 || byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-' | b'>'),
    }) && depth == 0
        && !text.is_empty()
}

/// Whether `target`, shown by its name, is known to be neither `const` nor
/// `volatile` nor a member of a union: a member of one of `objects`, a slot of
/// the frame or a variable `types` has as a number, a `bool` or a pointer.
fn open_place(
    target: &str,
    objects: &[(String, ObjectType)],
    types: &HashMap<String, Option<String>>,
) -> bool {
    if let Some(Some(ty)) = types.get(target) {
        return super::declared_types::is_integer(ty)
            || matches!(ty.as_str(), "float" | "double" | "bool")
            || ty.ends_with('*');
    }
    let slot = target.strip_prefix("frame.slot_");
    slot.is_some_and(|slot| slot.bytes().all(|b| b.is_ascii_hexdigit()))
        || objects.iter().any(|(path, object)| {
            !object.fixed
                && target.strip_prefix(path.as_str()).is_some_and(|rest| {
                    object.scalars.iter().any(|(&at, scalar)| {
                        let shared = |&(from, to): &(i64, i64)| from < at + scalar.bytes && at < to;
                        !scalar.qualified
                            && member("", &scalar.path) == rest
                            && !object.shared.iter().any(shared)
                    })
                })
        })
}

/// What each member gets where `target`, `*(uint64_t*)&frame.obj_38.x`,
/// takes `value`.
fn members_stored(
    target: &str,
    value: u128,
    objects: &[(String, ObjectType)],
    free: &impl Fn(&str) -> bool,
    form: Form,
) -> Option<Vec<Part>> {
    let (spelling, name) = target.strip_prefix("*(")?.split_once("*)&")?;
    if !super::stack_locals::integral(spelling) {
        return None;
    }
    let bytes = i64::try_from(crate::classes::fields::spelling_bytes(spelling)?).ok()?;
    if bytes < 16 && value >> (bytes * 8) != 0 {
        return None;
    }
    let (path, object, start) = objects.iter().find_map(|(path, object)| {
        let rest = name.strip_prefix(path.as_str())?;
        let rest = match rest.strip_prefix('.') {
            Some(rest) => rest,
            None if rest.starts_with('[') => rest,
            None => return None,
        };
        let (&at, _) = object
            .scalars
            .iter()
            .find(|(_, scalar)| scalar.path == rest)?;
        Some((path, object, at))
    })?;
    let end = start + bytes;
    if object
        .shared
        .iter()
        .any(|&(from, to)| from < end && start < to)
    {
        return None;
    }
    let mut parts = Vec::new();
    let mut characters = 0;
    let mut at = start;
    while at < end {
        let scalar = object.scalars.get(&at)?;
        if scalar.bytes <= 0 || at + scalar.bytes > end || scalar.bytes > 8 {
            return None;
        }
        characters += usize::from(scalar.bytes == 1 && scalar.path.ends_with(']'));
        let bits = value >> ((at - start) * 8) & ((1u128 << (scalar.bytes * 8)) - 1);
        if form == Form::Number && scalar.enumeration {
            parts.push(Part {
                place: format!(
                    "*(uint{}_t*)&{}",
                    scalar.bytes * 8,
                    member(path, &scalar.path)
                ),
                constant: spelled(bits),
                zero: bits == 0,
                ty: String::new(),
                fixed: true,
            });
            at += scalar.bytes;
            continue;
        }
        let float = matches!(scalar.spelled.as_str(), "float" | "double");
        if form == Form::Number && float && bits != 0 {
            return None;
        }
        let constant = scalar.constant(u64::try_from(bits).ok()?, free)?;
        let number =
            super::stack_locals::integral(&scalar.spelled) || float || scalar.spelled == "bool";
        parts.push(Part {
            place: member(path, &scalar.path),
            constant: match value {
                0 if number => "0".to_owned(),
                _ => constant,
            },
            zero: number && bits == 0,
            ty: match form {
                Form::Typed => scalar.spelled.clone(),
                Form::Number => String::new(),
            },
            fixed: scalar.qualified || object.fixed,
        });
        at += scalar.bytes;
    }
    let most = match form {
        Form::Typed => 4 - characters.min(2),
        Form::Number => 2,
    };
    if characters > 3 || value != 0 && parts.len() > most {
        return None;
    }
    Some(parts)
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

    /// Whether it, or a structure inside it, is a `spelling` at `at`.
    pub(super) fn has(&self, at: i64, spelling: &str) -> bool {
        at == 0 && plain(spelling) == plain(&self.spelled)
            || (self.parts.iter())
                .any(|(offset, spelled, _)| *offset == at && plain(spelled) == plain(spelling))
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
        if scalar.enumeration && spelling == scalar.spelled {
            return name;
        }
        if bytes != Some(scalar.bytes) {
            return format!("*({spelling}*)&{name}");
        }
        if scalar.enumeration {
            // Read as a number of another kind, its bits: a conversion to
            // `float` would convert the value.
            return if stored || !super::stack_locals::integral(spelling) {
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

    /// Whether C++ converts the address `at` in the object, as
    /// [`Self::address`] spells it for a call, to a pointer to `pointee` by
    /// itself. A class is also each class it begins with. Whether the base is
    /// `private` is not known.
    pub(super) fn taken_by(&self, at: i64, pointee: &Pointee) -> bool {
        if self.fixed && !pointee.constant {
            return false;
        }
        // The classes that begin the member `name`, which is the object.
        let begins = |name: &str| {
            let mut bases = self.parts.iter().filter(|(_, spelled, path)| {
                path.strip_prefix(name).is_some_and(|rest| {
                    rest.split('.').filter(|step| !step.is_empty()).all(|step| {
                        step.strip_prefix("__base_")
                            .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_digit()))
                    })
                }) && pointee.is(spelled)
            });
            matches!((bases.next(), bases.next()), (Some((offset, ..)), None) if *offset == at)
        };
        let array = self.spelled.split_once('[');
        if at == 0 && (pointee.spelled == "void" || array.is_none()) {
            return pointee.takes(&self.spelled) || begins("");
        }
        // An array is the address of its first element: `int [2][3]` of an
        // `int [3]`.
        if let Some((own, count)) = array
            && at == 0
            && let Some((_, inner)) = count.split_once(']')
            && !inner.is_empty()
        {
            return pointee.takes(&format!("{own}{inner}"));
        }
        if let Some((_, spelled, name)) = self.parts.iter().find(|(offset, ..)| *offset == at) {
            return pointee.takes(spelled) || begins(name);
        }
        match self.scalars.get(&at) {
            Some(scalar) => {
                let own = scalar.declared.as_ref().unwrap_or(&scalar.spelled);
                (pointee.constant || !scalar.qualified) && pointee.takes(own)
            }
            None if at == 0 => array.is_some_and(|(own, _)| pointee.takes(own.trim())),
            None => pointee.takes("uint8_t"),
        }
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
