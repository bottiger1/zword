//! The variables of a function's frame, and its home slots, in the text of a
//! part of it (`--readable`).
//!
//! A part that runs in its function's frame (`super::owner_frame`) has bytes
//! in it that the frame structure of the function's text has no member for,
//! or the function's text has no structure: `*(uint64_t*)(rsp + 0x58) = v3;`.
//! How far the part's stack pointer lies below the one the function is
//! entered with is known, so the bytes get the name the readable view gives
//! such bytes in the function itself, as references:
//!
//! ```c
//! uint64_t &local_8 = *(uint64_t *)(rsp + 0x40), &home_10 = *(uint64_t *)(rsp + 0x58); /*~ .. */
//! home_10 = v3;
//! ```
//!
//! A variable the function's text declares has its type there. Other bytes
//! have that of the part's own accesses. Each name stands for the address the
//! part's text had, so the text says nothing about who else uses the bytes.
//!
//! [`leave_out_saves`] takes out the stores the image's unwind data calls
//! saves of preserved registers.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use iced_x86::{Code, Decoder, DecoderOptions, OpKind, Register};

use super::guesses::{code_ranges, declaration, in_code};
use super::owner_frame::{OwnerFrame, definitions, indexed};
use super::stack_floor::StackFacts;
use super::stack_locals::{self, Storage, storages, stored_as};
use super::stack_objects::{
    Kind, Occurrence, converted_argument, converts, dereference_before, given_as, hex, names,
    occurrences, register_written, routine, without_comments,
};
use super::stack_types::{ObjectType, Pointee};

/// What the lines of references say.
const NOTE: &str = "named by their distance from the stack pointer";
/// The references declared on one line at most.
const ON_A_LINE: usize = 3;
const ALIGNED: &str = " __attribute__((aligned(16)))";

#[derive(Debug, Clone)]
enum Shape {
    Plain(Storage),
    Object(ObjectType),
}

/// One variable: its first byte from the stack pointer the function is
/// entered with, and its size.
#[derive(Debug, Clone)]
struct Slot {
    offset: i64,
    bytes: i64,
    name: String,
    /// As its declaration has it, without the `;`.
    declared: String,
    shape: Shape,
}

/// The variables of its frame and home space that a function's text declares.
#[derive(Debug, Clone)]
pub(crate) struct OwnerSlots {
    slots: Vec<Slot>,
    /// The structures the text defines.
    structures: Vec<Structure>,
    /// The lowest stack pointer the function's own code sets, from the one
    /// it is entered with.
    lowest: i64,
}

/// A declarator of a line of references, and the variable's name where that
/// tells its distance.
type Reference<'a> = (String, Option<&'a str>);

/// The definition of a structure, as the text has it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Structure {
    name: String,
    lines: Vec<String>,
}

impl Structure {
    /// Those that stand in `lines`, in their order.
    fn all_in(lines: &[String]) -> Vec<Self> {
        let mut found = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            if let Some(rest) = line.strip_prefix("struct ")
                && let Some(name) = rest.strip_suffix(" {")
                && let Some(count) = lines[at..].iter().position(|line| line.starts_with('}'))
            {
                found.push(Self {
                    name: name.to_owned(),
                    lines: lines[at..=at + count].to_vec(),
                });
            }
        }
        found
    }
}

/// The offset a name of the view tells: `local_28`, `home_10`, `stack_30`.
fn told(name: &str) -> Option<i64> {
    let (prefix, digits) = name.split_once('_')?;
    if digits.is_empty()
        || !digits
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    {
        return None;
    }
    let value = i64::from_str_radix(digits, 16).ok()?;
    match prefix {
        "local" => Some(-value),
        "home" | "stack" => Some(value),
        _ => None,
    }
}

/// What the view calls the bytes from `offset` to `end`: None for the return
/// address, and across the ends of the frame and the home space.
fn called(offset: i64, end: i64) -> Option<String> {
    match offset {
        ..0 if end <= 0 => Some(format!("local_{:x}", -offset)),
        8..0x28 if end <= 0x28 => Some(format!("home_{offset:x}")),
        0x28.. => Some(format!("stack_{offset:x}")),
        _ => None,
    }
}

impl OwnerSlots {
    /// The variables in the text `lines` of a function with the stack
    /// `facts`. None where it allocates a number of bytes it computes, and
    /// for another system than Windows.
    pub(crate) fn read(lines: &[String], facts: &StackFacts) -> Option<Self> {
        if !facts.microsoft || !facts.variable.is_empty() {
            return None;
        }
        let at = declaration(lines)?;
        let structures = definitions(&lines[..at]);
        let mut slots: Vec<Slot> = Vec::new();
        for line in &lines[routine(lines, at)] {
            if !line.starts_with("    ") || line[4..].starts_with(' ') {
                continue;
            }
            let text = without_comments(line).replace(ALIGNED, "");
            let Some(text) = text.trim().strip_suffix(';').map(str::trim_end) else {
                continue;
            };
            let given = facts.typed.iter().find_map(|(&offset, object)| {
                let place = format!("{:x}", -offset);
                let own = object.declaration(&place);
                let (local, obj) = (format!("local_{place}"), format!("obj_{place}"));
                let name = object
                    .variable
                    .as_ref()
                    .map_or(local.as_str(), |own| &own.0);
                let declared = match object.variable {
                    Some(_) => own,
                    None => own.replace(&obj, &local),
                };
                (offset < 0 && declared == text && !text.contains('(')).then(|| Slot {
                    offset,
                    bytes: object.bytes,
                    name: name.to_owned(),
                    declared,
                    shape: Shape::Object(object.clone()),
                })
            });
            if let Some(slot) = given {
                slots.push(slot);
                continue;
            }
            let Some((base, list)) = declared_list(text) else {
                continue;
            };
            for item in list.split(", ") {
                slots.extend(plain(base, item).or_else(|| {
                    let (structure, offset) = (base.strip_prefix("struct ")?, told(item)?);
                    let layout = OwnerFrame::layout(&structures, structure, facts)?;
                    Some(Slot {
                        offset,
                        bytes: layout.bytes,
                        name: item.to_owned(),
                        declared: format!("{base} {item}"),
                        shape: Shape::Object(layout),
                    })
                }));
            }
        }
        Some(Self {
            slots,
            structures: Structure::all_in(&lines[..at]),
            lowest: facts.lowest,
        })
    }

    /// These without the variables: then bytes get names and types by their
    /// place and the part's own accesses alone.
    pub(crate) fn without_variables(&self) -> Self {
        Self {
            slots: Vec::new(),
            structures: Vec::new(),
            lowest: self.lowest,
        }
    }

    /// Names the bytes of the function's frame, and of the slots above its
    /// return address, in the text `lines` of a part of it that still have an
    /// address there. The part is entered `depth` bytes below the stack
    /// pointer the function is entered with and has the stack `facts`;
    /// `owner` is the function's name. False where the text stays: where
    /// nothing gets a name, where the one name would stand once and not in
    /// the function's text, where the part writes the stack pointer, or where
    /// the function's own code does not say `depth` too.
    pub(crate) fn name_in(
        &self,
        lines: &mut Vec<String>,
        depth: i64,
        facts: &StackFacts,
        owner: &str,
    ) -> bool {
        let Some(at) = declaration(lines) else {
            return false;
        };
        let body = routine(lines, at);
        if self.lowest != -depth || body.end + 1 != lines.len() {
            return false;
        }
        let framed = (lines.get(at + 1))
            .is_some_and(|line| line.starts_with("    struct ") && line.contains(" &frame = *("));
        let first = body.start + usize::from(framed);
        let (code, found) = uses(lines, first..body.end);
        let registers: Vec<&Occurrence> = (found.iter())
            .filter(|occurrence| matches!(occurrence.kind, Kind::Register { .. }))
            .collect();
        if register_written(&code, &registers) {
            return false;
        }
        // A loaded type is a name to these texts. In one that needs no such
        // type as it stands, only the address of an object of one gets a name.
        let present = Structure::all_in(&lines[..at]);
        let alone = !needs_other_types(&code[body.start..], &present);
        let mut untold = BTreeSet::new();
        let (slots, mut edits, used) = loop {
            let slots = self.slots_for(&code, &found, depth, &untold);
            let (edits, used) = spelled(&slots, &code, &found, depth, facts);
            let known = untold.len();
            if alone {
                let whole = |slot: &&Slot| {
                    slot.is_loaded(&[&self.structures, &present])
                        && (edits.iter()).any(|(.., text)| needs_type(text, &slot.name))
                };
                untold.extend(slots.iter().filter(whole).map(|slot| slot.offset));
            }
            if untold.len() == known {
                break (slots, edits, used);
            }
        };
        let own = |offset: &i64| self.slots.iter().any(|slot| slot.offset == *offset);
        if used.is_empty() || used.values().sum::<usize>() == 1 && !used.keys().any(own) {
            return false;
        }
        edits.sort_by_key(|(line, span, _)| (*line, span.start));
        for (line, span, text) in edits.into_iter().rev() {
            lines[line].replace_range(span, &text);
        }
        // The references of one type, each with its name where that tells a
        // distance; one from the debug information tells none.
        let mut by_type: Vec<(String, Vec<Reference>)> = Vec::new();
        for slot in slots.iter().filter(|slot| used.contains_key(&slot.offset)) {
            let (base, reference) = slot.reference(depth);
            let distance = told(&slot.name) == Some(slot.offset);
            let reference = (reference, distance.then_some(slot.name.as_str()));
            match by_type.iter_mut().find(|(known, _)| *known == base) {
                Some((_, list)) => list.push(reference),
                None => by_type.push((base, vec![reference])),
            }
        }
        let groups: Vec<(&str, &[Reference])> = (by_type.iter())
            .flat_map(|(base, list)| {
                list.chunks(ON_A_LINE)
                    .map(move |some| (base.as_str(), some))
            })
            .collect();
        let mut declared: Vec<String> = (groups.iter())
            .map(|(base, some)| {
                let list: Vec<&str> = some.iter().map(|(text, _)| text.as_str()).collect();
                format!("    {base} {};", list.join(", "))
            })
            .collect();
        // Said once, where all names of a line tell a distance; else of those
        // of a line that do.
        let telling = |some: &[Reference]| -> Vec<String> {
            let names = some.iter().filter_map(|(_, name)| *name);
            names.map(str::to_owned).collect()
        };
        let line = (groups
            .iter()
            .position(|(_, some)| telling(some).len() == some.len()))
        .or_else(|| (groups.iter()).position(|(_, some)| !telling(some).is_empty()));
        if let Some(line) = line {
            let some = groups[line].1;
            let which = match telling(some) {
                names if names.len() == some.len() => String::new(),
                names => format!(": {}", names.join(", ")),
            };
            declared[line] += &format!(" /*~ {NOTE} {owner} is entered with{which} */");
        }
        // Each in the function's order, so that one a member has comes first.
        let present = Structure::all_in(&lines[..at]);
        let needed: BTreeSet<usize> = (slots.iter())
            .filter(|slot| used.contains_key(&slot.offset))
            .filter_map(|slot| self.needed(slot, &present))
            .flatten()
            .collect();
        let needed = (needed.into_iter()).flat_map(|index| self.structures[index].lines.clone());
        lines.splice(first..first, declared);
        lines.splice(at..at, needed.collect::<Vec<_>>());
        true
    }

    /// Which structures the declaration of `slot` needs beside those `present`
    /// in the part's text. None where the part has another one of a name. A
    /// loaded type stands in no text, so it needs none.
    fn needed(&self, slot: &Slot, present: &[Structure]) -> Option<BTreeSet<usize>> {
        let mut needed = BTreeSet::new();
        let mut open = vec![slot.declared.as_str()];
        while let Some(text) = open.pop() {
            for word in identifiers(text) {
                let own = present.iter().find(|structure| structure.name == word);
                let index = (self.structures.iter()).position(|structure| structure.name == word);
                match (own, index) {
                    (Some(own), Some(index)) if *own != self.structures[index] => return None,
                    (None, Some(index)) if needed.insert(index) => {
                        open.extend(self.structures[index].lines.iter().map(String::as_str));
                    }
                    _ => {}
                }
            }
        }
        Some(needed)
    }

    /// The variables the accesses `found` in the part's `code` are in: the
    /// function's, and for bytes of none of those the ones the accesses make
    /// up. Those whose name the part's text has already are left out, and so
    /// are the bytes of the function's at the offsets `without`.
    fn slots_for(
        &self,
        code: &[String],
        found: &[Occurrence],
        depth: i64,
        without: &BTreeSet<i64>,
    ) -> Vec<Slot> {
        let taken: BTreeSet<&str> = ["local_", "home_", "stack_"]
            .into_iter()
            .filter(|prefix| code.iter().any(|line| has_name_like(line, prefix)))
            .collect();
        let free = |name: &str| {
            !taken
                .iter()
                .any(|prefix| told(name).is_some() && name.starts_with(prefix))
                && !names(code, name)
        };
        let apart = |one: &Slot, offset: i64, bytes: i64| {
            offset + bytes <= one.offset || offset >= one.offset + one.bytes
        };
        // What the part's `stack_50` names are bytes of the frame too: an
        // address there shows that they are the same.
        let own: Vec<i64> = (code.iter())
            .filter(|line| line.starts_with(' '))
            .flat_map(|line| identifiers(line))
            .filter(|word| word.starts_with("stack_"))
            .filter_map(|word| told(word)?.checked_sub(depth))
            .collect();
        let apart_from_own = |offset: i64, bytes: i64| {
            own.iter()
                .all(|&at| at + 8 <= offset || at >= offset + bytes)
        };
        let present = declaration(code).map_or_else(Vec::new, |at| Structure::all_in(&code[..at]));
        let mut slots: Vec<Slot> = Vec::new();
        // The bytes of variables whose type the part's text cannot have.
        let mut untold: Vec<&Slot> = Vec::new();
        for slot in (self.slots.iter()).filter(|slot| apart_from_own(slot.offset, slot.bytes)) {
            if without.contains(&slot.offset) || self.needed(slot, &present).is_none() {
                untold.push(slot);
            } else if free(&slot.name)
                && slots.iter().all(|one| apart(one, slot.offset, slot.bytes))
            {
                slots.push(slot.clone());
            }
        }
        let accesses: Vec<(i64, String, i64)> = (found.iter())
            .filter_map(|occurrence| match &occurrence.kind {
                Kind::Access {
                    spelling,
                    bytes: Some(bytes),
                } => Some((
                    occurrence.offset.checked_sub(depth)?,
                    spelling.clone(),
                    *bytes,
                )),
                _ => None,
            })
            .filter(|(offset, _, bytes)| {
                (slots.iter().chain(untold.iter().copied())).all(|one| apart(one, *offset, *bytes))
            })
            .collect();
        for storage in storages(&accesses) {
            let Some(name) = called(storage.offset, storage.offset + storage.bytes) else {
                continue;
            };
            if free(&name) && apart_from_own(storage.offset, storage.bytes) {
                slots.push(Slot {
                    offset: storage.offset,
                    bytes: storage.bytes,
                    declared: storage.declaration(&name),
                    name,
                    shape: Shape::Plain(storage),
                });
            }
        }
        slots.sort_by_key(|slot| slot.offset);
        slots
    }
}

/// The line, the bytes of it, and what goes there.
type Edit = (usize, Range<usize>, String);

/// The edits of `code` that name the bytes of `slots` in what it does with
/// them, `found`, and how often each is named, by its offset.
fn spelled(
    slots: &[Slot],
    code: &[String],
    found: &[Occurrence],
    depth: i64,
    facts: &StackFacts,
) -> (Vec<Edit>, BTreeMap<i64, usize>) {
    let holding = |offset: i64, bytes: i64| {
        let offset = offset.checked_sub(depth)?;
        (slots.iter())
            .find(|slot| offset >= slot.offset && offset + bytes <= slot.offset + slot.bytes)
    };
    let mut edits: Vec<Edit> = Vec::new();
    let mut used: BTreeMap<i64, usize> = BTreeMap::new();
    for occurrence in found {
        let (line, span) = (&code[occurrence.line], occurrence.span.clone());
        let (slot, made) = match &occurrence.kind {
            Kind::Access { bytes, .. } => {
                let Some(slot) = holding(occurrence.offset, bytes.unwrap_or(1)) else {
                    continue;
                };
                let Some(text) = slot.access(occurrence, depth, line) else {
                    continue;
                };
                (slot, vec![(span, text)])
            }
            Kind::Address {
                argument, reach, ..
            } if *reach == occurrence.offset => {
                let Some(slot) = holding(occurrence.offset, 1) else {
                    continue;
                };
                let offset = occurrence.offset - depth;
                (slot, vec![slot.given(offset, *argument, line, span, facts)])
            }
            // `rsp + v1 * 4 + 0x20`, from the variable at `rsp + 0x20`.
            _ => {
                let from =
                    |reach: i64| holding(reach, 1).filter(|slot| slot.offset == reach - depth);
                let Some((reach, edits)) = indexed(occurrence, line, |reach| {
                    Some(match &from(reach)?.shape {
                        Shape::Plain(Storage {
                            elements: Some(_), ..
                        }) => format!("(uint64_t){}", from(reach)?.name),
                        _ => format!("(uint64_t)&{}", from(reach)?.name),
                    })
                }) else {
                    continue;
                };
                let Some(slot) = from(reach) else { continue };
                (slot, edits)
            }
        };
        *used.entry(slot.offset).or_default() += 1;
        edits.extend(
            made.into_iter()
                .map(|(span, text)| (occurrence.line, span, text)),
        );
    }
    (edits, used)
}

/// Whether `text` has more of the variable `name` than its address, so that
/// its type has to be known: `local_28.x`, `local_28`, not `&local_28`.
fn needs_type(text: &str, name: &str) -> bool {
    identifiers(text).filter(|word| *word == name).any(|word| {
        let at = word.as_ptr() as usize - text.as_ptr() as usize;
        !text[..at].ends_with('&') || text[at + name.len()..].starts_with(['.', '['])
    })
}

impl Slot {
    /// Whether it is an object of a type that none of `known` defines.
    fn is_loaded(&self, known: &[&[Structure]]) -> bool {
        let Shape::Object(object) = &self.shape else {
            return false;
        };
        let tag = ["struct ", "class ", "union "].iter();
        let name = tag
            .filter_map(|tag| object.spelled.strip_prefix(tag))
            .next();
        name.is_some_and(|name| (known.iter().copied().flatten()).all(|one| one.name != name))
    }

    /// The reference at the address the part has for it: the type and
    /// `&name = *(type *)(rsp + 0x40)`.
    fn reference(&self, depth: i64) -> (String, String) {
        let place = match self.offset + depth {
            0 => "rsp".to_owned(),
            at @ 1.. => format!("(rsp + {})", hex(at)),
            at => format!("(rsp - {})", hex(-at)),
        };
        let name = &self.name;
        let (head, after) = match self.declared.find('[') {
            Some(at) => self.declared.split_at(at),
            None => (self.declared.as_str(), ""),
        };
        let before = head.strip_suffix(name.as_str()).unwrap_or(head);
        if !after.is_empty() {
            // An array: `float (&local_20)[4] = *(float (*)[4])(rsp + 0x40)`.
            let base = before.trim_end();
            return (
                base.to_owned(),
                format!("(&{name}){after} = *({base} (*){after}){place}"),
            );
        }
        let whole = before.trim_end();
        let base = whole.trim_end_matches(['*', ' ']);
        let stars = whole[base.len()..].replace(' ', "");
        (
            base.to_owned(),
            format!("{stars}&{name} = *({base} {stars}*){place}"),
        )
    }

    /// The access `occurrence` in `line`, inside the variable.
    fn access(&self, occurrence: &Occurrence, depth: i64, line: &str) -> Option<String> {
        let Kind::Access { spelling, bytes } = &occurrence.kind else {
            return None;
        };
        let (span, offset) = (&occurrence.span, occurrence.offset - depth);
        let place = stack_locals::needs_place(line, span);
        match &self.shape {
            Shape::Plain(storage) => {
                (*bytes)?;
                let spelling = stored_as(storage, spelling, line, span);
                Some(storage.access(&self.name, offset, spelling, place))
            }
            Shape::Object(object) => {
                let at = offset - self.offset;
                (bytes.is_some() || object.has(at, spelling)).then(|| {
                    object.access(
                        &self.name,
                        at,
                        (spelling, *bytes),
                        (&line[..span.start], &line[span.end..]),
                        place,
                    )
                })
            }
        }
    }

    /// What stands for the address `offset`, at `span` of `line`, and where.
    fn given(
        &self,
        offset: i64,
        argument: bool,
        line: &str,
        span: Range<usize>,
        facts: &StackFacts,
    ) -> (Range<usize>, String) {
        let at = offset - self.offset;
        let fits = |pointee: &Pointee| match &self.shape {
            Shape::Plain(storage) => storage.taken_by(offset, pointee),
            Shape::Object(object) => object.taken_by(at, pointee),
        };
        let handed = argument && converts(line, &span, facts, &fits);
        let text = match &self.shape {
            Shape::Plain(storage) => storage.address(&self.name, offset, handed),
            Shape::Object(object) => object.address(&self.name, at, handed),
        };
        let text = match argument {
            true => given_as(text, line, &span, facts, &fits, self.bytes - at),
            false => text,
        };
        // `(struct Tag *)&local_28`: one name needs no brackets.
        let bare =
            argument && !text.contains(' ') && converted_argument(line, span.start, span.end);
        let span = match bare {
            true => span.start - 1..span.end + 1,
            false => span,
        };
        (span, text)
    }
}

/// `lines` without the comments of those that have `rsp`, and what the lines
/// `range` do with it.
fn uses(lines: &[String], range: Range<usize>) -> (Vec<String>, Vec<Occurrence>) {
    let mut code = lines.to_vec();
    let mut found = Vec::new();
    for index in range {
        let line = &mut code[index];
        if line.contains("rsp") {
            if line.contains("/*") {
                *line = without_comments(line);
            }
            let from = found.len();
            occurrences(index, line, &mut found);
            // `*(uint64_t*)rsp` is an access too.
            for occurrence in &mut found[from..] {
                let (start, end) = (occurrence.span.start, occurrence.span.end);
                if matches!(occurrence.kind, Kind::Register { .. })
                    && line[..start].ends_with("*)")
                    && let Some((star, spelling)) =
                        dereference_before(&format!("{}(", &line[..start]))
                {
                    let bytes = match spelling.ends_with('*') {
                        true => Some(8),
                        false => crate::classes::fields::spelling_bytes(&spelling)
                            .and_then(|bytes| i64::try_from(bytes).ok()),
                    };
                    occurrence.span = star..end;
                    occurrence.kind = Kind::Access { spelling, bytes };
                }
            }
        }
    }
    (code, found)
}

/// The type and the declarators of `uint64_t *home_8, home_10`.
fn declared_list(text: &str) -> Option<(&str, &str)> {
    if text.contains(['=', '(', '{', '}']) || text.starts_with("extern ") {
        return None;
    }
    let words = if text.starts_with("struct ") { 2 } else { 1 };
    let (end, _) = text.match_indices(' ').nth(words - 1)?;
    Some((&text[..end], &text[end + 1..]))
}

/// The variable `item` declares with the type `base`, a number, a pointer or
/// an array of them.
fn plain(base: &str, item: &str) -> Option<Slot> {
    let name = item.trim_start_matches('*');
    let stars = &item[..item.len() - name.len()];
    let (name, count) = match name.split_once('[') {
        Some((name, rest)) => {
            let (count, length) = super::stack_objects::number(rest)?;
            (count > 0 && &rest[length..] == "]").then_some((name, Some(count)))?
        }
        None => (name, None),
    };
    let offset = told(name)?;
    let (spelling, bytes) = match stars {
        "" => {
            let bytes = crate::classes::fields::spelling_bytes(base)?;
            (base.to_owned(), i64::try_from(bytes).ok()?)
        }
        _ => (format!("{base} {stars}"), 8),
    };
    let storage = Storage {
        offset,
        bytes: bytes.checked_mul(count.unwrap_or(1))?,
        spelling,
        elements: count,
    };
    Some(Slot {
        offset,
        bytes: storage.bytes,
        name: name.to_owned(),
        declared: storage.declaration(name),
        shape: Shape::Plain(storage),
    })
}

/// Whether `code` reads a member (`v1->m_x`, `frame.slot_8`) that no
/// structure defined in it has: then it is no C++ without the type of another
/// text or a header.
fn needs_other_types(code: &[String], present: &[Structure]) -> bool {
    let known: BTreeSet<&str> = (present.iter())
        .flat_map(|structure| &structure.lines[1..])
        .flat_map(|line| identifiers(line))
        .collect();
    code.iter()
        .filter(|line| line.starts_with(' '))
        .any(|line| {
            identifiers(line).any(|word| {
                let before = &line[..word.as_ptr() as usize - line.as_ptr() as usize];
                let member = before.ends_with("->")
                    || (before.strip_suffix('.')).is_some_and(|object| {
                        object.ends_with(|c: char| c.is_ascii_alphanumeric() || "_])".contains(c))
                    });
                member && !word.starts_with(|c: char| c.is_ascii_digit()) && !known.contains(word)
            })
        })
}

/// The identifiers of the code of `line`.
fn identifiers(line: &str) -> impl Iterator<Item = &str> {
    let ranges = code_ranges(line);
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .filter(move |word| {
            let start = word.as_ptr() as usize - line.as_ptr() as usize;
            !word.is_empty() && in_code(&ranges, start)
        })
}

/// Whether the code of `line` has a name as the view makes them from `prefix`.
fn has_name_like(line: &str, prefix: &str) -> bool {
    identifiers(line).any(|word| word.starts_with(prefix) && told(word).is_some())
}

/// The registers a Microsoft x64 function leaves to its caller as they were.
const PRESERVED: [&str; 18] = [
    "rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15", "xmm6", "xmm7", "xmm8", "xmm9",
    "xmm10", "xmm11", "xmm12", "xmm13", "xmm14", "xmm15",
];

/// What `line` of a part stores where it is one store of what a preserved
/// register holds when the part is entered: the register, and the
/// bytes of the slot, from the part's stack pointer.
pub(crate) fn register_store(line: &str) -> Option<(&str, Range<i64>)> {
    let (left, register) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    if !PRESERVED.contains(&register) {
        return None;
    }
    let bytes = if register.starts_with("xmm") { 16 } else { 8 };
    // A slot above the part's return address, were it entered by a call.
    if left.starts_with("stack_") {
        return told(left).map(|at| (register, at..at + bytes));
    }
    if left == format!("*(uint{}_t*)rsp", bytes * 8) {
        return Some((register, 0..bytes));
    }
    let mut found = Vec::new();
    occurrences(0, left, &mut found);
    match &found[..] {
        [
            Occurrence {
                span,
                offset,
                kind: Kind::Access {
                    bytes: Some(wide), ..
                },
                ..
            },
        ] if *wide == bytes && *span == (0..left.len()) => {
            Some((register, *offset..*offset + bytes))
        }
        _ => None,
    }
}

/// Whether the instruction with the `bytes`, as hexadecimal digits, is a
/// `mov` of the whole `register` to `[rsp + at]`.
pub(crate) fn stores(bytes: &str, register: &str, at: i64) -> bool {
    let code: Option<Vec<u8>> = (0..bytes.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(bytes.get(index..index + 2)?, 16).ok())
        .collect();
    let code = code.unwrap_or_default();
    let found = Decoder::new(64, &code, DecoderOptions::NONE).decode();
    found.len() == code.len()
        && matches!(
            found.code(),
            Code::Mov_rm64_r64
                | Code::Movaps_xmmm128_xmm
                | Code::Movups_xmmm128_xmm
                | Code::Movapd_xmmm128_xmm
                | Code::Movupd_xmmm128_xmm
                | Code::Movdqa_xmmm128_xmm
                | Code::Movdqu_xmmm128_xmm
        )
        && found.op0_kind() == OpKind::Memory
        && found.memory_base() == Register::RSP
        && found.memory_index() == Register::None
        && found.memory_displacement64() as i64 == at
        && format!("{:?}", found.op1_register()).eq_ignore_ascii_case(register)
}

/// Takes the lines `saved` says are saves of preserved registers out of the
/// text `lines` of a part, and says so in its header. A save stays where
/// another line names one of the slot's bytes or an address in it, and all do
/// beside an instruction that is not lifted and touches memory. Whether the
/// text changed.
pub(crate) fn leave_out_saves(
    lines: &mut Vec<String>,
    saved: &dyn Fn(&str, &str, i64) -> bool,
) -> bool {
    let Some(at) = declaration(lines) else {
        return false;
    };
    let body = routine(lines, at);
    let mut saves: BTreeMap<usize, (String, Range<i64>)> = (body.clone())
        .filter_map(|index| {
            let (register, slot) = register_store(&lines[index])?;
            saved(lines[index].trim(), register, slot.start)
                .then(|| (index, (register.to_owned(), slot)))
        })
        .collect();
    if saves.is_empty() || body.end + 1 != lines.len() || stack_locals::has_opaque(lines) {
        return false;
    }
    let (code, found) = uses(lines, body.clone());
    // From and up to where each line names bytes: one without an end may
    // have any above.
    let mut named: Vec<(usize, i64, i64)> = (found.iter())
        .flat_map(|occurrence| {
            let (line, at) = (occurrence.line, occurrence.offset);
            match occurrence.kind {
                Kind::Access { bytes, .. } => {
                    vec![(line, at, bytes.map_or(i64::MAX, |bytes| at + bytes))]
                }
                Kind::Address { reach, .. } => {
                    vec![(line, at, at + 1), (line, reach, reach + 1)]
                }
                Kind::Register { reach } => vec![(line, 0, 1), (line, reach, reach + 1)],
            }
        })
        .collect();
    for index in body {
        let slots = identifiers(&code[index]).filter(|word| word.starts_with("stack_"));
        named.extend(slots.filter_map(told).map(|at| (index, at, at + 8)));
    }
    loop {
        let kept: Vec<usize> = (saves.iter())
            .filter(|(_, (_, slot))| {
                named.iter().any(|&(line, from, to)| {
                    !saves.contains_key(&line) && from < slot.end && slot.start < to
                })
            })
            .map(|(&index, _)| index)
            .collect();
        if kept.is_empty() {
            break;
        }
        saves.retain(|index, _| !kept.contains(index));
    }
    if saves.is_empty() {
        return false;
    }
    let mut registers: Vec<String> = Vec::new();
    for (register, _) in saves.values() {
        if !registers.contains(register) {
            registers.push(register.clone());
        }
    }
    for &index in saves.keys().rev() {
        lines.remove(index);
    }
    super::private_stores::say_saved(lines, at, &registers);
    true
}

#[cfg(test)]
#[path = "owner_slots_tests.rs"]
mod tests;
