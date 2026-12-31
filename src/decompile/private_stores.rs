//! Stores the `--readable` view leaves out because only the compiler's own
//! code reads them back: saves of preserved registers an access through a
//! computed stack address may reach as far as the code shows, and the
//! exception state of `__CxxFrameHandler3` (`emit::PrivateStore`).
//!
//! The code alone does not tell a save from a store of the program's: a
//! global register variable or an argument kept in an array it indexes looks
//! the same, restore and all. The image's unwind data does
//! (`crate::register_saves`): a save it does not name stays printed.
//!
//! The stored text prints them, each on a line that says what it is
//! ([`FrameStore`]). The view drops the line and names the store in the
//! `// assumes:` header, with what leaving it out rests on. A line stays
//! when it holds anything but that one store, or when another line names
//! the slot.

use serde::{Deserialize, Serialize};

use super::SourceLine;

const ASSUMES: &str = "// assumes: ";
/// Around the registers of the clause that says which entry values the text
/// reads (`emit_text`).
const LEFT: [&str; 2] = [
    " read as the caller left them; no parameter carries them",
    " read as the caller left it; no parameter carries it",
];

/// What follows the registers whose saves are left out.
const SAVES: &str = " not shown, as the unwind data names these stores and assuming each \
     call reaches only the objects it is handed and an access through a computed \
     stack address stays in the object it starts from";

/// What the one store of a line is, when only the compiler's own code reads
/// the slot back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FrameStore {
    /// A store of a preserved register's entry value that looks like its
    /// save. The unwind data says whether it is one.
    SavedRegister {
        register: String,
        /// The slot, from the entry stack pointer.
        offset: i64,
        /// The address of the store.
        #[serde(default)]
        store: u64,
    },
    /// The state `__CxxFrameHandler3` keeps, set to -2 at entry.
    ExceptionState { offset: i64 },
    /// A value kept in the frame for want of a register, which the text
    /// names itself wherever the function loads it back.
    Parked { offset: i64 },
    /// No store of the text: the value the line gives its variable is one
    /// the code keeps in these slots (offset from the entry stack pointer
    /// and size), whose loads and stores the text does without. Debug
    /// information may name the slot, and so the variable.
    Held { slots: Vec<(i64, i64)> },
}

impl FrameStore {
    /// Whether the line is a store the readable view may leave out.
    fn is_store(&self) -> bool {
        !matches!(self, FrameStore::Held { .. })
    }
}

/// A text of which stores were left out.
pub struct Shown {
    pub lines: Vec<String>,
    /// For each of `lines`, the place of the stored line it shows; `None` for
    /// one added here.
    pub places: Vec<Option<usize>>,
    /// The entry stack offsets of the slots of the first routine's.
    pub slots: Vec<i64>,
    /// The places of the stored lines whose store was left out here.
    pub left_out: Vec<usize>,
}

/// The lines of a whole text without its private stores: `shown` is what the
/// view prints for each line of `stored`, `None` for one it already leaves
/// out. `saved` is whether the unwind data names the store at an address as
/// the save of a register in a slot.
pub fn leave_out(
    stored: &[SourceLine],
    mut shown: Vec<Option<String>>,
    saved: &dyn Fn(u64, &str, i64) -> bool,
) -> Shown {
    let mut added: Vec<(usize, String)> = Vec::new();
    let mut slots = Vec::new();
    let was: Vec<bool> = shown.iter().map(Option::is_some).collect();
    let mut start = 0;
    while start < stored.len() && stored.len() == shown.len() {
        // One routine: up to the brace that closes it.
        let end = stored[start..]
            .iter()
            .position(|line| line.text == "}")
            .map_or(stored.len(), |at| start + at + 1);
        let found = routine(
            &stored[start..end],
            &mut shown[start..end],
            start,
            &mut added,
            saved,
        );
        if slots.is_empty() {
            slots = found;
        }
        start = end;
    }
    let left_out = (stored.iter().zip(&shown).zip(was).enumerate())
        .filter(|(_, ((line, shown), was))| {
            *was && shown.is_none() && line.frame_store.as_ref().is_some_and(FrameStore::is_store)
        })
        .map(|(at, _)| at)
        .collect();
    let mut lines = Vec::with_capacity(shown.len() + added.len());
    let mut places = Vec::with_capacity(shown.len() + added.len());
    let mut added = added.into_iter().peekable();
    for (at, line) in shown.into_iter().enumerate() {
        while let Some((_, header)) = added.next_if(|(before, _)| *before == at) {
            lines.push(header);
            places.push(None);
        }
        if let Some(line) = line {
            lines.push(line);
            places.push(Some(at));
        }
    }
    Shown {
        lines,
        places,
        slots,
        left_out,
    }
}

fn routine(
    stored: &[SourceLine],
    shown: &mut [Option<String>],
    first: usize,
    added: &mut Vec<(usize, String)>,
    saved: &dyn Fn(u64, &str, i64) -> bool,
) -> Vec<i64> {
    if !stored
        .iter()
        .any(|line| line.frame_store.as_ref().is_some_and(FrameStore::is_store))
    {
        return Vec::new();
    }
    // Where the header goes when the text has none.
    let Some(declaration) = stored.iter().position(|line| {
        line.text.ends_with('{') && line.text.contains('(') && !line.text.starts_with([' ', '/'])
            || line.text.starts_with("/*?*/") && line.text.ends_with('{')
    }) else {
        return Vec::new();
    };
    let (mut registers, mut slots, mut states) = (Vec::<&str>::new(), Vec::new(), Vec::new());
    let mut parked = false;
    // The members of a local the lines left out write.
    let mut members: Vec<(String, String)> = Vec::new();
    for (at, line) in stored.iter().enumerate() {
        let Some(private) = line.frame_store.as_ref().filter(|store| store.is_store()) else {
            continue;
        };
        if let FrameStore::SavedRegister {
            register,
            offset,
            store,
        } = private
            && !saved(*store, register, *offset)
        {
            continue;
        }
        let Some(slot) = shown[at].as_deref().and_then(assigned) else {
            continue;
        };
        let is_parked = matches!(private, FrameStore::Parked { .. });
        match slot {
            Slot::Local(name) => {
                let name = name.to_owned();
                // A slot several values were parked in, one after the other.
                let written: Vec<usize> = if is_parked {
                    (0..stored.len())
                        .filter(|&other| {
                            matches!(stored[other].frame_store, Some(FrameStore::Parked { .. }))
                                && matches!(shown[other].as_deref().and_then(assigned),
                                    Some(Slot::Local(local)) if local == name)
                        })
                        .collect()
                } else {
                    vec![at]
                };
                if !forget_local(shown, declaration, &written, &name) {
                    continue;
                }
                for other in written {
                    shown[other] = None;
                }
            }
            Slot::Memory(member) => {
                members.extend(member.map(|(local, field)| (local.to_owned(), field.to_owned())))
            }
        }
        shown[at] = None;
        match private {
            FrameStore::SavedRegister {
                register, offset, ..
            } => {
                slots.push(*offset);
                if !registers.contains(&register.as_str()) {
                    registers.push(register);
                }
            }
            FrameStore::ExceptionState { offset } => {
                slots.push(*offset);
                states.push(*offset);
            }
            FrameStore::Parked { offset } => {
                slots.push(*offset);
                parked = true;
            }
            FrameStore::Held { .. } => {}
        }
    }
    forget_members(shown, declaration, &members);
    let mut clauses = Vec::new();
    if parked {
        clauses.push(
            "stores of values the function keeps in stack slots, which the text names where it \
             loads them back, not shown, assuming each call reaches only the objects it is handed"
                .to_owned(),
        );
    }
    if !registers.is_empty() {
        clauses.push(saves_clause(&registers.join(", ")));
    }
    clauses.extend(states.iter().map(|offset| {
        format!(
            "the store of -2 at rsp - {:#x} not shown: the exception state, which only \
             __CxxFrameHandler3 reads",
            offset.unsigned_abs()
        )
    }));
    if clauses.is_empty() {
        return slots;
    }
    let header = stored
        .iter()
        .position(|line| line.text.starts_with(ASSUMES))
        .filter(|&at| at < declaration);
    let text = header.and_then(|at| shown[at].take());
    let mut parts: Vec<String> = text
        .as_deref()
        .and_then(|text| text.strip_prefix(ASSUMES))
        .map(|text| still_read(text, stored, shown, declaration))
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect();
    // The clause of the saves says as much.
    if !registers.is_empty() {
        for part in &mut parts {
            *part = without(part, super::indexed_frame::WITHIN_OBJECT);
        }
        parts.retain(|part| !part.is_empty());
    }
    parts.append(&mut clauses);
    let line = format!("{ASSUMES}{}", parts.join("; "));
    match header {
        Some(at) => shown[at] = Some(line),
        None => added.push((first + declaration, line)),
    }
    slots
}

enum Slot<'a> {
    Local(&'a str),
    /// With the local and its member, written `local.member`.
    Memory(Option<(&'a str, &'a str)>),
}

/// What a line that is one plain assignment and nothing else writes.
fn assigned(line: &str) -> Option<Slot<'_>> {
    let (left, right) = line.trim_start().strip_suffix(';')?.split_once(" = ")?;
    if right.contains([' ', '(', '{']) || left.contains(['{', '}', ',']) {
        return None;
    }
    // `uint64_t local_18`, declared where it is written, names it too.
    let name = left.rsplit(' ').next()?;
    if is_name(name) && left.split(' ').all(is_name) {
        return Some(Slot::Local(name));
    }
    let member = left
        .split_once('.')
        .filter(|(local, field)| is_name(local) && is_name(field));
    (left.starts_with("*(") || member.is_some()).then_some(Slot::Memory(member))
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|c: char| c.is_ascii_digit())
        && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Whether `text` has the word `word`.
fn names(text: &str, word: &str) -> bool {
    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|part| part == word)
}

/// Take the local `name`, which the lines `written` write, out of its
/// declaration. False, with nothing changed, when another line names it.
fn forget_local(
    shown: &mut [Option<String>],
    declaration: usize,
    written: &[usize],
    name: &str,
) -> bool {
    let mut declared = None;
    for (index, line) in shown.iter().enumerate().skip(declaration + 1) {
        let Some(line) = line.as_deref().filter(|_| !written.contains(&index)) else {
            continue;
        };
        if !names(line, name) {
            continue;
        }
        let Some(rest) = without_declared(line, name).filter(|_| declared.is_none()) else {
            return false;
        };
        declared = Some((index, rest));
    }
    if let Some((index, rest)) = declared {
        shown[index] = rest;
    }
    true
}

/// Take `members`, written only by lines left out, off the end of the
/// structure each local is declared with: the object ends below the saves.
/// A structure any other line names, or one with a member still used at its
/// end, stays as it is.
fn forget_members(shown: &mut [Option<String>], declaration: usize, members: &[(String, String)]) {
    let mut locals: Vec<&str> = members.iter().map(|(local, _)| local.as_str()).collect();
    locals.dedup();
    for local in locals {
        let Some(ty) = shown[declaration + 1..].iter().flatten().find_map(|line| {
            let (ty, name) = line.trim().strip_suffix(';')?.rsplit_once(' ')?;
            (name == local && ty.starts_with("struct ")).then(|| ty.to_owned())
        }) else {
            continue;
        };
        let head = format!("{ty} {{");
        let word = &ty["struct ".len()..];
        let named = shown
            .iter()
            .flatten()
            .filter(|line| names(line, word))
            .count();
        let Some(start) = shown[..declaration]
            .iter()
            .position(|line| line.as_deref() == Some(head.as_str()))
            .filter(|_| named == 2)
        else {
            continue;
        };
        let Some(end) = shown[start..declaration]
            .iter()
            .position(|line| line.as_deref() == Some("};"))
            .map(|at| start + at)
        else {
            continue;
        };
        for at in (start + 1..end).rev() {
            let Some(line) = shown[at].as_deref() else {
                continue;
            };
            let Some(field) = line
                .trim()
                .strip_suffix(';')
                .and_then(|line| line.split(' ').next_back())
            else {
                break;
            };
            let left_out = members
                .iter()
                .any(|(of, member)| of == local && member == field);
            // The last member stays: a structure has one.
            if !left_out
                || shown[start + 1..at].iter().flatten().next().is_none()
                || shown[declaration..]
                    .iter()
                    .flatten()
                    .any(|line| names(line, field))
            {
                break;
            }
            shown[at] = None;
        }
    }
}

/// The declaration `    T a, b;` without `name`, `None` within when it
/// declares nothing else; `None` when the line is no such declaration.
fn without_declared(line: &str, name: &str) -> Option<Option<String>> {
    let body = line.trim_start().strip_suffix(';')?;
    let indent = &line[..line.len() - line.trim_start().len()];
    let (ty, rest) = body.split_once(' ')?;
    let declared: Vec<&str> = rest.split(", ").collect();
    if !is_name(ty)
        || matches!(ty, "return" | "goto")
        || !declared.iter().all(|item| is_name(item))
        || declared.iter().filter(|item| **item == name).count() != 1
    {
        return None;
    }
    let left: Vec<&str> = declared.into_iter().filter(|item| *item != name).collect();
    Some((!left.is_empty()).then(|| format!("{indent}{ty} {};", left.join(", "))))
}

/// The clauses of a header without the registers that only lines left out
/// read.
fn still_read(
    clauses: &str,
    stored: &[SourceLine],
    shown: &[Option<String>],
    declaration: usize,
) -> String {
    reading(clauses, |register| {
        stored
            .iter()
            .zip(shown)
            .skip(declaration + 1)
            .any(|(line, shown)| shown.is_some() && names(&line.text, register))
    })
}

/// `clauses` but `clause`.
fn without(clauses: &str, clause: &str) -> String {
    let kept: Vec<&str> = clauses.split("; ").filter(|part| *part != clause).collect();
    kept.join("; ")
}

/// `clauses` whose list of the registers the text reads has only those that
/// are `read`.
fn reading(clauses: &str, read: impl Fn(&str) -> bool) -> String {
    let Some((end, left)) = LEFT
        .iter()
        .find_map(|left| Some((clauses.find(left)?, left)))
    else {
        return clauses.to_owned();
    };
    let start = clauses[..end].rfind("; ").map_or(0, |at| at + 2);
    let read: Vec<&str> = clauses[start..end]
        .split(", ")
        .filter(|register| read(register))
        .collect();
    let (before, after) = (&clauses[..start], &clauses[end + left.len()..]);
    if read.is_empty() {
        let after = after.strip_prefix("; ").unwrap_or(after);
        return format!("{before}{after}").trim_end_matches("; ").to_owned();
    }
    let left = LEFT[usize::from(read.len() == 1)];
    format!("{before}{}{left}{after}", read.join(", "))
}

/// The clause that says why the saves of `registers` are not in the text.
fn saves_clause(registers: &str) -> String {
    format!("saves of {registers}{SAVES}")
}

/// Says in the header of the function declared at `declaration` that the
/// saves of `registers` were left out of `lines`.
pub(super) fn say_saved(lines: &mut Vec<String>, declaration: usize, registers: &[String]) {
    let body = &lines[declaration + 1..];
    let read = |register: &str| body.iter().any(|line| names(line, register));
    let header = lines[..declaration]
        .iter()
        .position(|line| line.starts_with(ASSUMES));
    let text = header.map_or("", |at| &lines[at][ASSUMES.len()..]);
    let text = reading(text, read);
    let added = registers.join(", ");
    let text = if let Some(end) = text.find(SAVES) {
        format!("{}, {added}{}", &text[..end], &text[end..])
    } else if text.is_empty() {
        saves_clause(&added)
    } else {
        format!("{text}; {}", saves_clause(&added))
    };
    let line = format!("{ASSUMES}{text}");
    match header {
        Some(at) => lines[at] = line,
        None => lines.insert(declaration, line),
    }
}
