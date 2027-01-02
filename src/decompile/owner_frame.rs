//! The frame of a function in the text of a part of it (`--readable`).
//!
//! MSVC moves code of a function away from it and describes it by a row of
//! the unwind table of its own that continues the function's (a chained
//! record). The part runs in the function's frame, and its text names the
//! bytes from the stack pointer it is entered with:
//! `*(uint32_t*)(rsp + 0x38) = 1;`, where the function's text has
//! `frame.obj_58.f_8`. The records the part's row continues tell how far that
//! stack pointer lies below the one the function is entered with, so the
//! bytes are known to be the same, and the part can name them as the
//! function's text does:
//!
//! ```c
//! struct frame_f &frame = *(struct frame_f *)rsp; /*~ the frame of f, whose text has the structure */
//! frame.obj_58.f_8 = 1;
//! ```
//!
//! [`OwnerFrame::read`] takes the structure from the function's text as it is
//! printed, so the names are the ones a reader finds there; this adds no
//! member and no guess. Every address stays the one the part's text had. What
//! the function's text has no name for stays `rsp + 0x38`: padding, the
//! return address and what is above it.

use std::collections::{BTreeMap, HashMap};
use std::ops::Range;

use super::guesses::{MARKER, declaration};
use super::owner_lines::Place;
use super::stack_floor::StackFacts;
use super::stack_locals;
use super::stack_objects::{
    Kind, Occurrence, constant_terms, converted_argument, converts, given_as, hex, names, number,
    occurrences, register_written, routine, without_comments,
};
use super::stack_types::{ObjectType, Pointee, Scalar};

/// The frame structure a function's text declares.
#[derive(Debug, Clone)]
pub(crate) struct OwnerFrame {
    /// `frame_f`.
    structure: String,
    /// The structure as a type: its members, and those of the structures in
    /// it, by their offset.
    layout: ObjectType,
    /// The members that are no padding: from, up to, name.
    members: Vec<(i64, i64, String)>,
    /// The type of an element, for the members that are arrays and are
    /// written as the address of their first element.
    arrays: BTreeMap<i64, String>,
    /// The lowest stack pointer the function's own code sets, from the one
    /// it is entered with.
    lowest: i64,
}

impl OwnerFrame {
    /// The frame structure in the text `lines` of a function with the stack
    /// `facts`. None where it declares none, where the size of a member is
    /// not known, or where the members do not add up to the frame.
    pub(crate) fn read(lines: &[String], facts: &StackFacts) -> Option<Self> {
        if !facts.microsoft || !facts.variable.is_empty() {
            return None;
        }
        let at = declaration(lines)?;
        let (structure, size) = lines[routine(lines, at)].iter().find_map(|line| {
            let (structure, rest) = line
                .strip_prefix("    struct ")?
                .split_once(" frame __attribute__((aligned(16))) ")?;
            let rest = rest.strip_prefix(MARKER)?;
            let (bytes, rest) = number(rest.strip_prefix("; /*~ ")?)
                .map(|(bytes, length)| (bytes, &rest["; /*~ ".len() + length..]))?;
            let (low, _) = number(rest.strip_prefix(" bytes from rsp - ")?)?;
            (low == bytes).then(|| (structure.to_owned(), bytes))
        })?;
        let mut made = Self::empty(&structure, size, facts);
        let definitions = definitions(&lines[..at]);
        let end = made.place(&definitions, &made.structure.clone(), 0, "", facts, 0)?;
        (end == size).then_some(made)
    }

    /// Notes the members of the structure `name`, which starts at `start` and
    /// is `path` in the frame. The offset behind it.
    fn place(
        &mut self,
        definitions: &HashMap<&str, &[String]>,
        name: &str,
        start: i64,
        path: &str,
        facts: &StackFacts,
        depth: usize,
    ) -> Option<i64> {
        if depth > 8 {
            return None;
        }
        let mut at = start;
        for line in *definitions.get(name)? {
            let field = without_comments(line);
            let field = field.trim().strip_suffix(';')?;
            let (spelled, own, count) = member(field)?;
            let path = match path {
                "" => own.to_owned(),
                _ => format!("{path}.{own}"),
            };
            let given = (depth == 0)
                .then(|| facts.typed.get(&(at - self.layout.bytes)))
                .flatten()
                .filter(|object| {
                    let offset = format!("{:x}", self.layout.bytes - at);
                    object.declaration(&offset) == field
                });
            let end = if let Some(object) = given {
                let inner = |name: &str| match name.starts_with('[') {
                    true => format!("{path}{name}"),
                    false => format!("{path}.{name}"),
                };
                for (offset, scalar) in &object.scalars {
                    let mut scalar = scalar.clone();
                    scalar.path = inner(&scalar.path);
                    self.layout.scalars.insert(at + offset, scalar);
                }
                let spelled = object.spelled.clone();
                if let Some((element, count)) = spelled.split_once('[')
                    && let Some((_, rest)) = count.split_once(']')
                {
                    let element = format!("{}{rest}", element.trim_end());
                    self.arrays.insert(at, element);
                }
                self.layout.parts.push((at, spelled, path.clone()));
                for (offset, spelled, name) in &object.parts {
                    (self.layout.parts).push((at + offset, spelled.clone(), inner(name)));
                }
                at.checked_add(object.bytes)?
            } else if let Some(inner) = (spelled.strip_prefix("struct "))
                .filter(|name| count.is_none() && definitions.contains_key(name))
            {
                (self.layout.parts).push((at, spelled.to_owned(), path.clone()));
                self.place(definitions, inner, at, &path, facts, depth + 1)?
            } else {
                let bytes = match spelled.ends_with('*') {
                    true => 8,
                    false => {
                        i64::try_from(crate::classes::fields::spelling_bytes(spelled)?).ok()?
                    }
                };
                let end = at.checked_add(bytes.checked_mul(count.unwrap_or(1))?)?;
                if end > self.layout.bytes {
                    return None;
                }
                if own.starts_with("pad_") && spelled == "uint8_t" {
                    at = end;
                    continue;
                }
                if own.starts_with("obj_") && count.is_some() {
                    let spelled = format!("{spelled} [{}]", hex(count?));
                    self.layout.parts.push((at, spelled, path.clone()));
                } else {
                    if depth == 0 && count.is_some() {
                        self.arrays.insert(at, spelled.to_owned());
                    }
                    for index in 0..count.unwrap_or(1) {
                        let scalar = Scalar {
                            path: match count {
                                Some(_) => format!("{path}[{}]", hex(index)),
                                None => path.clone(),
                            },
                            spelled: spelled.to_owned(),
                            declared: None,
                            bytes,
                            enumeration: false,
                            qualified: false,
                            constants: std::sync::Arc::from([]),
                        };
                        self.layout.scalars.insert(at + index * bytes, scalar);
                    }
                }
                end
            };
            if depth == 0 {
                self.members.push((at, end, format!("frame.{path}")));
            }
            at = end;
        }
        Some(at)
    }

    /// Names the bytes of this frame in the text `lines` of a part of the
    /// function, which is entered `depth` bytes below the stack pointer the
    /// function is entered with and has the stack `facts`; `owner` is the
    /// function's name. The place of the line this puts in, or None where the
    /// text stays: where it names no byte the structure has, writes the stack
    /// pointer, has another `frame`, or where the function's own code does not
    /// say `depth` too. An address stays where `own` does not say of the
    /// line and the place there (`super::owner_lines`) that it is the
    /// function's.
    pub(crate) fn name_in(
        &self,
        lines: &mut Vec<String>,
        depth: i64,
        facts: &StackFacts,
        owner: &str,
        own: &dyn Fn(usize, Place) -> bool,
    ) -> Option<usize> {
        let at = declaration(lines)?;
        let body = routine(lines, at);
        if self.lowest != -depth
            || body.end + 1 != lines.len()
            || names(lines, "frame")
            || names(lines, &self.structure)
        {
            return None;
        }
        let mut code = lines.clone();
        let mut found = Vec::new();
        for index in body {
            let line = &mut code[index];
            if line.contains("rsp") {
                if line.contains("/*") {
                    *line = without_comments(line);
                }
                occurrences(index, line, &mut found);
            }
        }
        let registers: Vec<&Occurrence> = (found.iter())
            .filter(|occurrence| matches!(occurrence.kind, Kind::Register { .. }))
            // `*(uint32_t*)rsp = 1;` writes the slot.
            .filter(|occurrence| !code[occurrence.line][..occurrence.span.start].ends_with("*)"))
            .collect();
        if register_written(&code, &registers) {
            return None;
        }
        // From the stack pointer of the part to the start of the structure.
        let start = self.layout.bytes - depth;
        let mut edits: Vec<(usize, Range<usize>, String)> = (found.iter())
            .filter(|occurrence| {
                let reach = match occurrence.kind {
                    Kind::Access { .. } => occurrence.offset,
                    Kind::Address { reach, .. } | Kind::Register { reach } => reach,
                };
                own(occurrence.line, (occurrence.offset, reach))
            })
            .filter_map(|occurrence| {
                let line = &code[occurrence.line];
                let edits = (self.spelled(occurrence, start, line, facts))
                    .map(|edit| vec![edit])
                    .or_else(|| {
                        let member = |reach: i64| {
                            let at = reach.checked_add(start)?;
                            let (.., member) =
                                self.members.iter().find(|(from, ..)| *from == at)?;
                            Some(format!("(uint64_t)&{member}"))
                        };
                        Some(indexed(occurrence, line, member)?.1)
                    })?;
                let edit = |(span, text)| (occurrence.line, span, text);
                Some(edits.into_iter().map(edit))
            })
            .flatten()
            .collect();
        if edits.is_empty() {
            return None;
        }
        edits.sort_by_key(|(line, span, _)| (*line, span.start));
        for (line, span, text) in edits.into_iter().rev() {
            lines[line].replace_range(span, &text);
        }
        let structure = &self.structure;
        let place = match start {
            0 => "rsp".to_owned(),
            _ => format!("(rsp - {})", hex(start)),
        };
        lines.insert(
            at + 1,
            format!(
                "    struct {structure} &frame = *(struct {structure} *){place}; /*~ the frame of {owner}, whose text has the structure */"
            ),
        );
        Some(at + 1)
    }

    /// The structure `name` of `definitions` as a type: None where the size
    /// of a member is not known.
    pub(super) fn layout(
        definitions: &HashMap<&str, &[String]>,
        name: &str,
        facts: &StackFacts,
    ) -> Option<ObjectType> {
        let mut made = Self::empty(name, i64::MAX, facts);
        made.layout.bytes = made.place(definitions, name, 0, "", facts, 1)?;
        Some(made.layout)
    }

    /// The structure `name` of `bytes`, without its members.
    fn empty(name: &str, bytes: i64, facts: &StackFacts) -> Self {
        Self {
            layout: ObjectType {
                spelled: format!("struct {name}"),
                bytes,
                scalars: BTreeMap::new(),
                shared: Vec::new(),
                parts: Vec::new(),
                settled: false,
                variable: None,
                sole: false,
                bounded: false,
                counted: false,
                fixed: false,
            },
            structure: name.to_owned(),
            members: Vec::new(),
            arrays: BTreeMap::new(),
            lowest: facts.lowest,
        }
    }

    /// What stands in the place of `occurrence` in `line`; None where that
    /// stays.
    fn spelled(
        &self,
        occurrence: &Occurrence,
        start: i64,
        line: &str,
        facts: &StackFacts,
    ) -> Option<(Range<usize>, String)> {
        let at = occurrence.offset.checked_add(start)?;
        let (from, end, member) = self
            .members
            .iter()
            .find(|(from, end, _)| (*from..*end).contains(&at))?;
        let (layout, span) = (&self.layout, &occurrence.span);
        let part = |spelled: Option<&str>| {
            (layout.parts.iter())
                .any(|part| part.0 == at && spelled.is_none_or(|spelled| part.1 == spelled))
        };
        match &occurrence.kind {
            Kind::Access { spelling, bytes } => {
                if at.checked_add(bytes.unwrap_or(1))? > layout.bytes {
                    return None;
                }
                let text = if layout.scalars.contains_key(&at) || part(Some(spelling)) {
                    layout.access(
                        "frame",
                        at,
                        (spelling, *bytes),
                        (&line[..span.start], &line[span.end..]),
                        stack_locals::needs_place(line, span),
                    )
                } else if at == *from {
                    format!("*({spelling}*)&{member}")
                } else {
                    format!("*({spelling}*)((uint8_t*)&{member} + {})", hex(at - from))
                };
                Some((span.clone(), text))
            }
            // A constant added further on belongs to the address, which is
            // another place then.
            Kind::Address {
                argument, reach, ..
            } if *reach == occurrence.offset => {
                let named = at != 0 && (layout.scalars.contains_key(&at) || part(None));
                let array = self.arrays.get(&at);
                let fits = |pointee: &Pointee| match (named, array) {
                    (_, Some(element)) => pointee.takes(element),
                    (true, None) => layout.taken_by(at, pointee),
                    (false, None) => pointee.takes("uint8_t"),
                };
                let handed = *argument && converts(line, span, facts, &fits);
                let text = match (named, handed) {
                    (_, true) if array.is_some() => member.clone(),
                    (_, false) if array.is_some() => format!("(uint64_t)&{member}"),
                    (true, _) => layout.address("frame", at, handed),
                    (false, true) => format!("(uint8_t*)&{member} + {}", hex(at - from)),
                    (false, false) => format!("((uint64_t)&{member} + {})", hex(at - from)),
                };
                let text = match argument {
                    true => given_as(text, line, span, facts, &fits, end - at),
                    false => text,
                };
                // `(struct Tag *)&frame.obj_28`: one name needs no brackets.
                let mut span = span.clone();
                if *argument
                    && !text.contains(' ')
                    && converted_argument(line, span.start, span.end)
                {
                    span = span.start - 1..span.end + 1;
                }
                Some((span, text))
            }
            _ => None,
        }
    }
}

/// What to put in the place of which parts of a line.
pub(super) type Edits = Vec<(Range<usize>, String)>;

/// The edits that count the address `rsp + v1 * 4 + 0x20` in `line` from the
/// variable at `rsp + 0x20`, whose address `variable` spells: the constants
/// go, as they are in its name. With them that place, 0x20. None where no
/// variable starts there.
pub(super) fn indexed(
    occurrence: &Occurrence,
    line: &str,
    variable: impl Fn(i64) -> Option<String>,
) -> Option<(i64, Edits)> {
    let (offset, reach) = match occurrence.kind {
        Kind::Address {
            argument: false,
            reach,
            ..
        } => (occurrence.offset, reach),
        Kind::Register { reach } => (0, reach),
        _ => return None,
    };
    let end = occurrence.span.end;
    let terms = constant_terms(&line[end..]);
    let sum: i64 = terms.iter().map(|(_, value)| value).sum();
    if terms.is_empty() || offset + sum != reach {
        return None;
    }
    let mut edits = vec![(occurrence.span.clone(), variable(reach)?)];
    let gone = |(span, _): (Range<usize>, i64)| (end + span.start..end + span.end, String::new());
    edits.extend(terms.into_iter().map(gone));
    Some((reach, edits))
}

/// The lines between the braces of each packed structure in `lines`.
pub(super) fn definitions(lines: &[String]) -> HashMap<&str, &[String]> {
    let mut found = HashMap::new();
    for (at, line) in lines.iter().enumerate() {
        if let Some(name) = (line.strip_prefix("struct ")).and_then(|rest| rest.strip_suffix(" {"))
            && let Some(count) = lines[at + 1..]
                .iter()
                .position(|line| line.starts_with('}'))
            && lines[at + 1 + count] == "} __attribute__((packed));"
        {
            found.insert(name, &lines[at + 1..at + 1 + count]);
        }
    }
    found
}

/// The type, the name and the number of elements `uint8_t pad_0[0x20]`
/// declares.
fn member(field: &str) -> Option<(&str, &str, Option<i64>)> {
    let (field, count) = match field.split_once('[') {
        Some((field, rest)) => {
            let (count, length) = number(rest)?;
            (count > 0 && &rest[length..] == "]").then_some((field, Some(count)))?
        }
        None => (field, None),
    };
    let name = field.rsplit([' ', '*']).next()?;
    let spelled = field[..field.len() - name.len()].trim_end();
    let word = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    (!name.is_empty() && name.bytes().all(word) && !spelled.is_empty())
        .then_some((spelled, name, count))
}
