//! What the callees' prototypes say of the function's stack objects: a call
//! that passes the address `rsp - 0x28` to a parameter of type `T *` or
//! `T &` is given a `T` there (`crate::decompile::stack_types`). So does the
//! class of the table of virtual functions stored there, which a constructor
//! the compiler put in place leaves of a call, and the structure a callee
//! returns in memory of the caller.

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
    /// The callee is a constructor of the type, or the table of its virtual
    /// functions is stored there: the object is one, or one that starts with
    /// it.
    built: bool,
    /// The argument after it is no size larger than the type.
    sized: bool,
    source: Source,
}

/// What says so.
#[derive(Clone, Copy, PartialEq)]
enum Source {
    /// A parameter of a function called by its address.
    Parameter,
    /// A parameter of a virtual function.
    Virtual,
    /// The callee returns it there: before and after, the place may be another
    /// object's.
    Result,
    /// The table of virtual functions stored there.
    Table,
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

    /// The types of the stack objects whose addresses the calls of the
    /// function pass, by their offset from the entry stack pointer. The lines
    /// of `solved` have types of their own.
    pub(super) fn stack_types(
        &mut self,
        function: &[SourceLine],
        solved: &flow::Solved,
    ) -> BTreeMap<i64, ObjectType> {
        let mut given: BTreeMap<i64, Vec<Given>> = BTreeMap::new();
        // The classes whose tables are stored at a place, None for the address
        // of anything else, and whether it is all of what a constant names.
        let mut stored: BTreeMap<i64, Vec<(Option<Ty>, bool)>> = BTreeMap::new();
        // The places where the address of a function is stored: no object of a
        // known class begins with one.
        let mut functions: HashSet<i64> = HashSet::new();
        if !matches!(self.abi.name, "sysv-x86_64" | "win64") {
            return BTreeMap::new();
        }
        for (index, line) in function.iter().enumerate() {
            let text = line.text.as_str();
            if text.starts_with("//")
                || !["rsp - ", "local_"]
                    .iter()
                    .any(|place| text.contains(place))
            {
                continue;
            }
            functions.extend(function_stored(text));
            if let Some((offset, table, whole)) = table_stored(text) {
                let class = table.and_then(|table| self.class_of_table(table));
                if class.is_some() || whole {
                    stored.entry(offset).or_default().push((class, whole));
                }
            }
            for token in &line.tokens {
                let Some(callee) = called(token) else {
                    continue;
                };
                let after = token.start as usize + usize::from(token.len);
                if let Some(signature) = self.callee_signature(callee)
                    && !self.folded(callee)
                {
                    let constructor = self.function_name(callee).is_some_and(|name| {
                        name.rsplit_once("::").is_some_and(|(class, function)| {
                            class.rsplit("::").next() == Some(function)
                        })
                    });
                    let source = Source::Parameter;
                    self.objects_given(text, after, &signature, (source, constructor), &mut given);
                }
            }
            if !text.contains("(*") {
                continue;
            }
            // Asked for the types only: nothing of the line is shown yet.
            let used = self.used_types.clone();
            let before = self.place_types(solved, Some(index));
            let calls: Vec<(usize, Signature)> = (text.match_indices("(*"))
                .filter_map(|(open, _)| self.virtual_signature(text, open))
                .collect();
            self.leave_types(before);
            self.used_types = used;
            for (after, signature) in calls {
                self.objects_given(
                    text,
                    after,
                    &signature,
                    (Source::Virtual, false),
                    &mut given,
                );
            }
        }
        for offset in stored.keys() {
            given.entry(*offset).or_default();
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
            .filter_map(|(offset, mut given)| {
                let stored = stored.remove(&offset).unwrap_or_default();
                let calls = given.len();
                let uses = uses(function, offset);
                // What the function writes there itself is no result.
                if stored.is_empty()
                    && given.iter().all(|given| given.source == Source::Result)
                    && given.iter().any(|given| {
                        self.size_of(&given.ty)
                            .and_then(|size| i64::try_from(size).ok())
                            .is_none_or(|size| {
                                written(
                                    function.iter().map(|line| line.text.as_str()),
                                    offset..offset + size,
                                )
                            })
                    })
                {
                    return None;
                }
                given.extend(
                    stored
                        .iter()
                        .filter_map(|(ty, _)| ty.as_ref())
                        .map(|ty| Given {
                            ty: ty.clone(),
                            built: true,
                            sized: true,
                            source: Source::Table,
                        }),
                );
                let object = match stored.iter().all(|(class, _)| class.is_some())
                    && !functions.contains(&offset)
                {
                    true => self.agreed(&given, None, uses == calls),
                    false => None,
                };
                // Objects of several classes, or of one not known: the
                // functions called by their address decide alone.
                let object = object.or_else(|| {
                    given.retain(|given| given.source == Source::Parameter);
                    self.agreed(
                        &given,
                        Some(stored.iter().any(|(_, whole)| *whole)),
                        uses == given.len(),
                    )
                })?;
                Some((offset, object))
            })
            .chain(declared)
            .collect()
    }

    /// The one type of the object all of `given` are about. `stored`: whether
    /// a table that is of none of them is stored there; None where all that
    /// is known of the place must agree. `known`: they are all the uses
    /// of its address.
    fn agreed(&self, given: &[Given], stored: Option<bool>, known: bool) -> Option<ObjectType> {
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
                    .zip(given)
                    .all(|(other, given)| built && !given.built || starts(whole, other))
            })
        };
        let constructed = given.iter().any(|given| given.built);
        let whole = of(false).or_else(|| of(true).filter(|_| constructed && stored.is_some()))?;
        let ran = types
            .iter()
            .zip(given)
            .any(|(ty, given)| given.built && ty == whole);
        // The constructor of a class ran for a base, and the table of the class
        // went over the base's.
        if ran && stored == Some(true) {
            return None;
        }
        let settled = known
            && given.iter().all(|given| given.sized)
            && types.iter().all(|other| starts(whole, other));
        Some(ObjectType {
            settled,
            ..whole.clone()
        })
    }

    /// What the call of a function of `signature`, whose arguments follow
    /// `after` in `text`, says of the stack objects it is `given`.
    fn objects_given(
        &self,
        text: &str,
        after: usize,
        signature: &Signature,
        (source, constructor): (Source, bool),
        given: &mut BTreeMap<i64, Vec<Given>>,
    ) {
        let Some(spans) = call_arguments(text, after) else {
            return;
        };
        let hidden = self.hidden_return(signature).ok().flatten();
        let result = hidden.and_then(|position| {
            let ty = self.strip(signature.ret.as_ref()?);
            Some((position, ty, false, Source::Result))
        });
        let parameters = signature.params.iter().enumerate();
        let objects = parameters.filter_map(|(index, (_, ty))| {
            let object = match self.strip(ty) {
                Ty::Pointer { to, .. } => self.strip(&to),
                // Microsoft x64 passes its address, but not that of one a
                // register holds.
                by_value
                    if self.abi.name == "win64"
                        && !matches!(self.size_of(&by_value), Some(1 | 2 | 4 | 8)) =>
                {
                    by_value
                }
                _ => return None,
            };
            let position = self.printed_position(signature, index)?;
            Some((position, object, constructor && index == 0, source))
        });
        for (position, ty, built, source) in objects.chain(result) {
            let Some(offset) = spans
                .get(position)
                .and_then(|&(from, to)| stack_address(&text[from..to]))
            else {
                continue;
            };
            if !self.framed(&ty) {
                continue;
            }
            let beside = (spans.get(position + 1))
                .and_then(|&(from, to)| literal_value(text[from..to].trim()));
            let sized =
                beside.is_none_or(|size| self.size_of(&ty).is_some_and(|bytes| size <= bytes));
            given.entry(offset).or_default().push(Given {
                ty,
                built,
                sized,
                source,
            });
        }
    }

    /// Whether `ty` is a structure of known members and of a size the frame
    /// may show.
    fn framed(&self, ty: &Ty) -> bool {
        self.aggregate(ty).is_some_and(|def| {
            def.kind == DefKind::Struct && !def.fields.is_empty() && !def.anonymous
        }) && self
            .size_of(ty)
            .is_some_and(|size| (2..=MAX_OBJECT).contains(&size))
    }

    /// The class whose objects begin with the address `table`, by the type
    /// information before the table.
    fn class_of_table(&self, table: u64) -> Option<Ty> {
        let ty = Ty::Named {
            kind: DefKind::Struct,
            name: self.neighbours?.table_class(table)?,
        };
        (self.framed(&ty) && self.starts_with_table(&ty)).then_some(ty)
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
            object.fixed = self.qualifiers(&var.ty) != Some((false, false));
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
            fixed: false,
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
                constants: self
                    .enum_of_type(&ty)
                    .map(|values| values.enumerators.into())
                    .unwrap_or_default(),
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

/// Whether a statement of `function` stores to the bytes at `range` of the
/// stack by their own place.
fn written<'t>(mut function: impl Iterator<Item = &'t str>, range: std::ops::Range<i64>) -> bool {
    let place = |text: &str| -> Option<(i64, i64)> {
        let text = text.trim();
        if let Some((cast, rest)) = text
            .strip_prefix("*(")
            .and_then(|text| text.split_once(")("))
        {
            let bytes = fields::spelling_bytes(cast.trim_end_matches('*').trim_end());
            let at = stack_address(rest.strip_suffix(')')?)?;
            return Some((at, i64::try_from(bytes.unwrap_or(16)).ok()?));
        }
        // `local_28`, `uint32_t local_28`, `local_28.field_8`, `local_28[v1]`
        let name = text.rsplit(' ').find(|word| word.starts_with("local_"))?;
        let digits = name["local_".len()..]
            .split(|c: char| !c.is_ascii_hexdigit())
            .next()?;
        let at = -i64::from_str_radix(digits, 16).ok()?;
        let rest = &name["local_".len() + digits.len()..];
        match rest.strip_prefix(".field_") {
            Some(field) => {
                let field = field.split(|c: char| !c.is_ascii_hexdigit()).next()?;
                Some((at + i64::from_str_radix(field, 16).ok()?, 8))
            }
            None if rest.is_empty() => Some((at, 8)),
            // An element of an array of unknown length.
            None => Some((at, i64::MAX / 2)),
        }
    };
    function.any(|text| {
        if text.trim_start().starts_with("//") {
            return false;
        }
        let mut parts: Vec<&str> = text.split(" = ").collect();
        parts.pop();
        (parts.into_iter().filter_map(place))
            .any(|(at, bytes)| at < range.end && range.start < at.saturating_add(bytes))
    })
}

/// The place on the stack, by its offset, to which `text` stores the address
/// of image data, as a constructor stores its class's table of virtual
/// functions, that address where the text says it, and whether it is of what
/// has a name there and not of a part of it.
fn table_stored(text: &str) -> Option<(i64, Option<u64>, bool)> {
    let (offset, value) = stored_first(text)?;
    // `(uint64_t)&g_5000`, `((uint64_t)&g_5000 + 0x10) /* 0x5010 */`.
    let (value, noted) = match value
        .strip_suffix(" */")
        .and_then(|value| value.split_once(" /* "))
    {
        Some((value, noted)) => (value, literal_value(noted)),
        None => (value, None),
    };
    let value = value
        .strip_prefix('(')
        .filter(|_| noted.is_some())
        .unwrap_or(value);
    let value = value.strip_prefix("(uint64_t)").unwrap_or(value);
    if let Some(address) = literal_value(value) {
        return (address > 0xffff).then_some((offset, Some(address), true));
    }
    let name = value
        .strip_prefix('&')
        .filter(|_| !value.starts_with("&local_"))?;
    let address = noted.or_else(|| u64::from_str_radix(name.strip_prefix("g_")?, 16).ok());
    Some((offset, address, noted.is_none()))
}

/// The place on the stack, by its offset, to which `text` stores the address
/// of a function: `*(uint64_t*)(rsp - 0x28) = (uint64_t)sub_5000;`.
fn function_stored(text: &str) -> Option<i64> {
    let (offset, value) = stored_first(text)?;
    value.starts_with("(uint64_t)sub_").then_some(offset)
}

/// The place on the stack, by its offset, of an object whose first eight bytes
/// `text` stores, and what it stores.
fn stored_first(text: &str) -> Option<(i64, &str)> {
    let (place, value) = text.trim().strip_suffix(';')?.split_once(" = ")?;
    let place = match place.strip_prefix("*(uint64_t*)(") {
        Some(place) => place.strip_suffix(')')?.to_owned(),
        None => format!("&{}", place.strip_suffix(".field_0").unwrap_or(place)),
    };
    Some((stack_address(&place)?, value))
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
