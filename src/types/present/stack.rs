//! What the callees' prototypes say of the function's stack objects: a call
//! that passes the address `rsp - 0x28` to a parameter of type `T *` or
//! `T &` is given a `T` there (`crate::decompile::stack_types`).

use super::*;
use crate::decompile::stack_types::{ObjectType, Scalar};
use std::collections::BTreeMap;

/// The largest object typed, in bytes, and the most members of one.
const MAX_OBJECT: u64 = 0x1000;
const MAX_MEMBERS: usize = 1024;
/// The most elements of an array named one by one.
const MAX_ELEMENTS: u64 = 64;

/// One call's word on the object at an address.
struct Given {
    ty: Ty,
    /// The callee is a constructor of the type: the object is one, or one
    /// that starts with it.
    built: bool,
    /// The argument after it is no size larger than the type.
    sized: bool,
}

impl Context<'_> {
    /// Where the text of a call prints the argument of parameter `index` of
    /// `signature`: Microsoft x64 by position; System V the integer ones in
    /// the order of their registers, the floating-point ones after them.
    pub(super) fn printed_position(&self, signature: &Signature, index: usize) -> Option<usize> {
        let hidden = self.hidden_return(signature).ok()?;
        if self.abi.name == "win64" {
            return Some(index + usize::from(hidden.is_some_and(|at| index >= at)));
        }
        if self.abi.name != "sysv-x86_64" {
            return (hidden.is_none()
                && signature
                    .params
                    .get(..=index)?
                    .iter()
                    .all(|(_, ty)| integer_class(ty, &self.abi, &self.resolvers, 0)))
            .then_some(index);
        }
        let mut position = usize::from(hidden.is_some());
        let mut floats = 0;
        for (_, ty) in signature.params.get(..index)? {
            if integer_class(ty, &self.abi, &self.resolvers, 0) {
                position += 1;
            } else if self.scalar(ty).is_some() {
                floats += 1;
            } else {
                return None;
            }
        }
        // Past the registers the text lists the stack slots, of either kind:
        // a float has one where the eight registers for them are taken.
        (position < 6 || floats <= 8).then_some(position)
    }

    pub(super) fn in_integers(&self, ty: &Ty) -> bool {
        integer_class(ty, &self.abi, &self.resolvers, 0)
    }

    /// Where a parameter stands in a text that lists the arguments as they
    /// are declared.
    pub(super) fn declared_place(&self, signature: &Signature, index: usize) -> Option<usize> {
        let before = match self.hidden_return(signature).ok()? {
            Some(at) if self.abi.name == "win64" => index >= at,
            hidden => hidden.is_some(),
        };
        Some(index + usize::from(before))
    }

    /// [`Self::printed_position`], also of a floating-point argument: behind
    /// all others for System V, where registers hold all of them.
    pub(super) fn listed_position(&self, signature: &Signature, index: usize) -> Option<usize> {
        let integer = |ty: &Ty| integer_class(ty, &self.abi, &self.resolvers, 0);
        if self.abi.name != "sysv-x86_64" || integer(&signature.params.get(index)?.1) {
            return self.printed_position(signature, index);
        }
        let mut floats = 0;
        let mut integers = usize::from(self.hidden_return(signature).ok()?.is_some());
        let mut position = None;
        for (at, (_, ty)) in signature.params.iter().enumerate() {
            if at == index {
                position = Some(floats);
            }
            if integer(ty) {
                integers += 1;
            } else {
                self.scalar(ty)?;
                floats += 1;
            }
        }
        // The integers past the registers stand before them.
        (floats <= 8 && !signature.variadic).then_some(integers + position?)
    }

    /// The types of the stack objects whose addresses the calls of the
    /// function pass, by their offset from the entry stack pointer.
    pub(super) fn stack_types(&self, function: &[SourceLine]) -> BTreeMap<i64, ObjectType> {
        let mut given: BTreeMap<i64, Vec<Given>> = BTreeMap::new();
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return BTreeMap::new();
        }
        for line in function {
            if line.text.starts_with("//")
                || !["rsp - ", "&local_"]
                    .iter()
                    .any(|text| line.text.contains(text))
            {
                continue;
            }
            for token in &line.tokens {
                let Some(callee) = called(token) else {
                    continue;
                };
                let after = token.start as usize + usize::from(token.len);
                let Some(signature) = self.callee_signature(callee) else {
                    continue;
                };
                let Some(spans) = call_arguments(&line.text, after) else {
                    continue;
                };
                if self.folded(callee) {
                    continue;
                }
                for (index, (_, ty)) in signature.params.iter().enumerate() {
                    let Some(offset) = self
                        .printed_position(&signature, index)
                        .and_then(|position| spans.get(position))
                        .and_then(|&(from, to)| stack_address(&line.text[from..to]))
                    else {
                        continue;
                    };
                    let object = match self.strip(ty) {
                        Ty::Pointer { to, .. } => self.strip(&to),
                        // Microsoft x64 passes its address.
                        by_value if self.abi.name == "win64" => by_value,
                        _ => continue,
                    };
                    let known = self.aggregate(&object).is_some_and(|def| {
                        def.kind == DefKind::Struct && !def.fields.is_empty() && !def.anonymous
                    }) && self
                        .size_of(&object)
                        .is_some_and(|size| (2..=MAX_OBJECT).contains(&size));
                    if !known {
                        continue;
                    }
                    let built = index == 0
                        && self.function_name(callee).is_some_and(|name| {
                            name.rsplit_once("::").is_some_and(|(class, function)| {
                                class.rsplit("::").next() == Some(function)
                            })
                        });
                    let beside = self
                        .printed_position(&signature, index)
                        .and_then(|position| spans.get(position + 1))
                        .and_then(|&(from, to)| literal_value(line.text[from..to].trim()));
                    let sized = beside.is_none_or(|size| {
                        self.size_of(&object).is_some_and(|bytes| size <= bytes)
                    });
                    given.entry(offset).or_default().push(Given {
                        ty: object,
                        built,
                        sized,
                    });
                }
            }
        }
        let declared = self.declared_objects();
        given.retain(|offset, _| {
            declared
                .range(..=offset)
                .next_back()
                .is_none_or(|(at, object)| offset - at >= object.bytes)
        });
        given
            .into_iter()
            .filter_map(|(offset, given)| {
                let types = given
                    .iter()
                    .map(|given| self.stack_object(&given.ty))
                    .collect::<Option<Vec<ObjectType>>>()?;
                let starts = |whole: &ObjectType, other: &ObjectType| {
                    whole == other
                        || whole
                            .parts
                            .iter()
                            .any(|(at, spelled, _)| *at == 0 && *spelled == other.spelled)
                };
                // The one that starts with each of the others, or with each
                // whose constructor ran where the place is used again.
                let of = |built: bool| {
                    types.iter().find(|whole| {
                        types
                            .iter()
                            .zip(&given)
                            .all(|(other, given)| built && !given.built || starts(whole, other))
                    })
                };
                let constructed = given.iter().any(|given| given.built);
                let whole = of(false).or_else(|| of(true).filter(|_| constructed))?;
                let ran = types
                    .iter()
                    .zip(&given)
                    .any(|(ty, given)| given.built && ty == whole);
                // The constructor of a class ran for a base, and the table of
                // the class went over the base's.
                if ran && table_stored(function, offset) {
                    return None;
                }
                let settled = given.iter().all(|given| given.sized)
                    && types.iter().all(|other| starts(whole, other))
                    && uses(function, offset) == given.len();
                Some((
                    offset,
                    ObjectType {
                        settled,
                        ..whole.clone()
                    },
                ))
            })
            .chain(declared)
            .collect()
    }

    /// The structures and arrays the debug information places in the frame.
    fn declared_objects(&self) -> BTreeMap<i64, ObjectType> {
        let mut objects: BTreeMap<i64, ObjectType> = BTreeMap::new();
        let mut names: HashSet<String> = HashSet::new();
        for (&offset, var) in &self.slots {
            let ty = self.strip(&var.ty);
            let aggregate = match &ty {
                Ty::Array { count, .. } => count.is_some(),
                ty => self
                    .aggregate(ty)
                    .is_some_and(|def| def.kind == DefKind::Struct && !def.fields.is_empty()),
            };
            let Some(name) = var.name.as_deref().filter(|name| {
                !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit())
                    && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    // The frame's own names.
                    && !["obj_", "slot_", "arr_"].iter().any(|own| name.starts_with(own))
            }) else {
                continue;
            };
            if !aggregate || offset >= 0 || self.names_a_parameter(var) {
                continue;
            }
            let Some(mut object) = self.stack_object(&ty) else {
                continue;
            };
            let mut own = name.to_owned();
            for number in 2.. {
                if names.insert(own.clone()) {
                    break;
                }
                own = format!("{name}_{number}");
            }
            object.settled = true;
            object.variable = Some((own.clone(), c::render(&ty, &own)));
            objects.insert(offset, object);
        }
        objects
    }

    /// The members of the structure `ty` for the readable view's frame.
    fn stack_object(&self, ty: &Ty) -> Option<ObjectType> {
        let mut out = ObjectType {
            spelled: c::render(ty, "").trim().to_owned(),
            bytes: i64::try_from(self.size_of(ty)?).ok()?,
            scalars: BTreeMap::new(),
            parts: Vec::new(),
            shared: Vec::new(),
            settled: false,
            variable: None,
            counted: false,
        };
        match ty {
            Ty::Array { .. } => self.object_member(ty, 0, ("", false), 0, &mut out),
            _ => self.object_members(ty, 0, ("", false), 0, &mut out),
        }
        out.shared = overlaps(std::mem::take(&mut out.shared));
        Some(out)
    }

    /// `held`: they are of a `const` or `volatile` object.
    fn object_members(
        &self,
        ty: &Ty,
        at: i64,
        (path, held): (&str, bool),
        depth: usize,
        out: &mut ObjectType,
    ) {
        let Some(def) = self.aggregate(ty).filter(|_| depth < 16) else {
            self.unread(ty, at, out);
            return;
        };
        for field in &def.fields {
            let Some(offset) = i64::try_from(field.offset)
                .ok()
                .and_then(|offset| at.checked_add(offset))
            else {
                continue;
            };
            if field.bits.is_some() || out.scalars.len() + out.parts.len() > MAX_MEMBERS {
                self.unread(&field.ty, offset, out);
                continue;
            }
            let name = match (path, field.name.as_str()) {
                (path, "") => path.to_owned(),
                ("", name) => name.to_owned(),
                (path, name) => format!("{path}.{name}"),
            };
            self.object_member(&field.ty, offset, (&name, held), depth, out);
        }
    }

    /// Bytes of `out` with a bit-field, a union or a type the members are not
    /// read of: listed twice, as no one member's.
    fn unread(&self, ty: &Ty, at: i64, out: &mut ObjectType) {
        let bytes = self.size_of(ty).and_then(|size| i64::try_from(size).ok());
        let end = bytes.map_or(out.bytes, |bytes| at.saturating_add(bytes));
        out.shared.extend([(at, end), (at, end)]);
    }

    fn object_member(
        &self,
        ty: &Ty,
        at: i64,
        (name, held): (&str, bool),
        depth: usize,
        out: &mut ObjectType,
    ) {
        let held = held || self.qualifiers(ty) != Some((false, false));
        let ty = self.strip(ty);
        let scalar = |spelled: String, enumeration: bool| {
            Some(Scalar {
                path: name.to_owned(),
                spelled,
                bytes: i64::try_from(self.size_of(&ty)?).ok()?,
                enumeration,
                qualified: held,
            })
        };
        let found = match &ty {
            Ty::Base { encoding, size, .. } => {
                let bits = u64::from(*size) * 8;
                let spelled = match encoding {
                    Encoding::Signed | Encoding::SignedChar if bits <= 64 => format!("int{bits}_t"),
                    Encoding::Unsigned | Encoding::UnsignedChar if bits <= 64 => {
                        format!("uint{bits}_t")
                    }
                    Encoding::Float if *size == 4 => "float".to_owned(),
                    Encoding::Float if *size == 8 => "double".to_owned(),
                    Encoding::Bool if *size == 1 => "bool".to_owned(),
                    _ => {
                        self.unread(&ty, at, out);
                        return;
                    }
                };
                scalar(spelled, false)
            }
            Ty::Pointer { reference, .. } if !reference => {
                scalar(c::render(&ty, "").trim().to_owned(), false)
            }
            Ty::Named {
                kind: DefKind::Enum,
                ..
            } => scalar(c::render(&ty, "").trim().to_owned(), true),
            Ty::Named {
                kind: DefKind::Struct,
                ..
            } => {
                if !name.is_empty() && self.aggregate(&ty).is_some_and(|def| !def.anonymous) {
                    out.parts
                        .push((at, c::render(&ty, "").trim().to_owned(), name.to_owned()));
                }
                self.object_members(&ty, at, (name, held), depth + 1, out);
                return;
            }
            Ty::Array {
                of,
                count: Some(count),
            } if *count <= MAX_ELEMENTS && depth < 16 => {
                let Some(step) = self.size_of(of).and_then(|size| i64::try_from(size).ok()) else {
                    return;
                };
                for index in 0..*count as i64 {
                    if out.scalars.len() + out.parts.len() > MAX_MEMBERS {
                        self.unread(&ty, at, out);
                        return;
                    }
                    let Some(place) = index.checked_mul(step).and_then(|by| at.checked_add(by))
                    else {
                        return;
                    };
                    self.object_member(
                        of,
                        place,
                        (&format!("{name}[{index}]"), held),
                        depth + 1,
                        out,
                    );
                }
                return;
            }
            _ => {
                self.unread(&ty, at, out);
                return;
            }
        };
        if let Some(found) = found {
            out.shared.push((at, at.saturating_add(found.bytes)));
            out.scalars.entry(at).or_insert(found);
        }
    }
}

/// The bytes that more than one of `ranges` has, with all of the ranges that
/// share them: the alternatives of a union, which a PDB lists as members of
/// the structure where the union has no name.
fn overlaps(mut ranges: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
    ranges.retain(|(start, end)| start < end);
    ranges.sort_unstable();
    let mut shared = Vec::new();
    let mut open: Option<(i64, i64, bool)> = None;
    for (start, end) in ranges {
        match &mut open {
            Some((_, last, twice)) if start < *last => {
                *last = end.max(*last);
                *twice = true;
            }
            _ => {
                shared.extend(open.filter(|open| open.2));
                open = Some((start, end, false));
            }
        }
    }
    shared.extend(open.filter(|open| open.2));
    shared
        .into_iter()
        .map(|(start, end, _)| (start, end))
        .collect()
}

/// The places of `text` that give the address `at` as `rsp - 0x28` or
/// `&local_28`, where each ends, but for the ones that only access the bytes
/// (`*(uint32_t*)(rsp - 0x28)`): those say themselves what they use.
fn addresses(text: &str, at: i64) -> Vec<usize> {
    let digits = format!("{:x}", at.unsigned_abs());
    let mut ends = Vec::new();
    for lead in ["rsp - 0x", "rsp - ", "&local_"] {
        for (start, _) in text.match_indices(&format!("{lead}{digits}")) {
            let end = start + lead.len() + digits.len();
            let accessed = text[..start].ends_with("*)(") && text[end..].starts_with(')')
                || lead == "&local_" && text[end..].starts_with('.');
            let decimal = lead == "rsp - " && at.unsigned_abs() > 9;
            if !decimal
                && !accessed
                && !text[end..].starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
            {
                ends.push(end);
            }
        }
    }
    ends
}

/// How many times the text of `function` uses the address `at`.
fn uses(function: &[SourceLine], at: i64) -> usize {
    let code = |line: &&SourceLine| !line.text.starts_with("//");
    function
        .iter()
        .filter(code)
        .map(|line| addresses(&line.text, at).len())
        .sum()
}

/// Whether `function` stores the address of image data at `at`, as a
/// constructor stores its class's table of virtual functions.
fn table_stored(function: &[SourceLine], at: i64) -> bool {
    let digits = at.unsigned_abs();
    let places = [
        format!("*(uint64_t*)(rsp - {digits:#x}) = "),
        format!("*(uint64_t*)(rsp - {digits}) = "),
        format!("local_{digits:x}.field_0 = "),
        format!("local_{digits:x} = "),
    ];
    function.iter().any(|line| {
        let text = line.text.trim_start();
        places.iter().any(|place| {
            text.strip_prefix(place.as_str()).is_some_and(|value| {
                let value = value.strip_prefix("(uint64_t)").unwrap_or(value);
                value.starts_with('&') && !value.starts_with("&local_")
                    || literal_value(value.trim_end_matches(';'))
                        .is_some_and(|value| value > 0xffff)
            })
        })
    })
}

/// The offset of `rsp - 0x28` or of the variable `&local_28`, where that is
/// all of the argument.
pub(super) fn stack_address(argument: &str) -> Option<i64> {
    let argument = argument.trim();
    let value = match argument.strip_prefix("&local_") {
        Some(digits) => u64::from_str_radix(digits, 16).ok()?,
        None => literal_value(argument.strip_prefix("rsp - ")?)?,
    };
    i64::try_from(value).ok().map(|value| -value)
}

#[cfg(test)]
#[path = "stack_tests.rs"]
mod tests;
