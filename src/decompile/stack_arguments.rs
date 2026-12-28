//! Stack arguments under the names the declaration gives them, for
//! `stack_locals`.
//!
//! A function reads the argument its caller left in a slot, and may store
//! something else there later: compilers use the slot of a parameter that is
//! not read again as memory of their own. A load is then the parameter where
//! no store can come before it, and the variable `stack_<hex>` where one of
//! them always does ([`phases`]). Where a load is neither, the variable
//! starts as a copy of the parameter, which is what the slot is in every
//! case.
//!
//! The order is that of the lines: control goes down the text except over
//! the end of a loop and a `goto` up, so a store below a load comes after it
//! unless a loop holds both.

use std::ops::Range;

use super::guesses::{code_ranges, in_code};
use super::stack_locals::integral;
use crate::classes::fields::spelling_bytes;

/// A parameter of the prototype in a stack slot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub name: String,
    /// Its type, without the qualifiers at the top.
    pub spelling: String,
    pub bytes: i64,
    pub kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Integer {
        signed: bool,
    },
    Bool,
    Enumeration,
    Float,
    Pointer,
    /// The slot holds the address of what the name stands for.
    Reference,
}

impl Received {
    /// The parameter `spelling name` of a header that no prototype gives.
    pub(super) fn shown(spelling: &str, name: &str) -> Option<Self> {
        let pointer = spelling.ends_with('*');
        let kind = match spelling {
            "float" | "double" => Kind::Float,
            _ if pointer => Kind::Pointer,
            _ if integral(spelling) => Kind::Integer {
                signed: spelling.starts_with("int"),
            },
            _ => return None,
        };
        let bytes = match pointer {
            true => 8,
            false => i64::try_from(spelling_bytes(spelling)?).ok()?,
        };
        (bytes <= 8).then(|| Self {
            name: name.to_owned(),
            spelling: spelling.to_owned(),
            bytes,
            kind,
        })
    }

    /// The value of the load `*(spelling*)` of `bytes` bytes at the start of
    /// the slot: None where it is not the parameter's alone.
    pub(super) fn read(&self, spelling: &str, bytes: i64) -> Option<String> {
        let name = &self.name;
        if bytes > self.bytes {
            return None;
        }
        let pointer = spelling.ends_with('*');
        let whole = bytes == self.bytes;
        let whole_number = integral(spelling);
        Some(match self.kind {
            Kind::Reference if whole && (pointer || whole_number) => {
                format!("({spelling})&{name}")
            }
            Kind::Pointer if whole && pointer && spelling == self.spelling => name.clone(),
            Kind::Pointer if whole && (pointer || whole_number) => format!("({spelling}){name}"),
            Kind::Float if whole && spelling == self.spelling => name.clone(),
            Kind::Float if whole && whole_number => format!("*({spelling}*)&{name}"),
            Kind::Bool if whole && spelling == "uint8_t" => name.clone(),
            Kind::Integer { signed } if whole && whole_number => {
                match signed == spelling.starts_with("int") {
                    true => name.clone(),
                    false => format!("({spelling}){name}"),
                }
            }
            Kind::Integer { .. } if whole && pointer => format!("({spelling}){name}"),
            Kind::Integer { .. } if whole => format!("*({spelling}*)&{name}"),
            Kind::Integer { .. } | Kind::Enumeration if whole_number => {
                format!("({spelling}){name}")
            }
            _ => return None,
        })
    }
}

/// The parameters of the header `line`, as they are spelled: None where one
/// may have a comma of its own.
pub(super) fn parameters(line: &str) -> Option<Vec<&str>> {
    let list = line.strip_suffix(" {")?.strip_suffix(')')?;
    let ranges = code_ranges(line);
    let mut depth = 0usize;
    let open = (0..list.len())
        .rev()
        .filter(|&at| in_code(&ranges, at))
        .find(|&at| match line.as_bytes()[at] {
            b')' => {
                depth += 1;
                false
            }
            b'(' if depth == 0 => true,
            b'(' => {
                depth -= 1;
                false
            }
            _ => false,
        })?;
    let list = &list[open + 1..];
    (!list.contains(['(', '<', '"', '/'])).then(|| list.split(", ").collect())
}

/// Whether the header `line` declares a parameter `name`, once.
pub(super) fn declares(line: &str, name: &str) -> bool {
    parameters(line).is_some_and(|list| {
        let named = |parameter: &&str| {
            parameter
                .strip_suffix(name)
                .is_some_and(|before| before.ends_with([' ', '*', '&']))
        };
        list.iter().copied().filter(|one| named(one)).count() == 1
    })
}

/// Whether the code of `lines` names the variable `name`: a member of that
/// name is another thing.
pub(super) fn mentions(lines: &[String], name: &str) -> bool {
    lines.iter().map(|line| code(line)).any(|line| {
        line.match_indices(name).any(|(at, _)| {
            let before = &line[..at];
            !before.bytes().next_back().is_some_and(word)
                && !line
                    .as_bytes()
                    .get(at + name.len())
                    .copied()
                    .is_some_and(word)
                && !before.ends_with('.')
                && !before.ends_with("->")
        })
    })
}

/// An access of a slot in the text.
#[derive(Debug, Clone)]
pub(super) struct Use {
    pub line: usize,
    pub span: Range<usize>,
    pub offset: i64,
    pub bytes: i64,
    pub stored: bool,
}

/// What a load of the slot finds there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    /// What the caller left.
    Entry,
    /// What the function stored.
    Own,
}

/// The lines of a function by its control flow.
struct Flow {
    /// The lines control may pass more than once, none next to or over
    /// another.
    loops: Vec<Range<usize>>,
    /// Per line, the lines of the innermost block that holds it, without the
    /// braces.
    blocks: Vec<Range<usize>>,
    /// The `goto`s: where they stand and where they go.
    jumps: Vec<(usize, usize)>,
    /// The lines with a `case` label.
    cases: Vec<usize>,
}

/// The code of a line, with everything else as blanks.
fn code(line: &str) -> String {
    let ranges = code_ranges(line);
    line.char_indices()
        .map(|(at, character)| match in_code(&ranges, at) {
            true => character,
            false => ' ',
        })
        .collect()
}

fn word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// Whether `text` starts with the keyword.
fn keyword(text: &str, wanted: &str) -> bool {
    text.strip_prefix(wanted)
        .is_some_and(|rest| !rest.bytes().next().is_some_and(word))
}

impl Flow {
    /// The body in the lines `body` of the text, from the first one inside
    /// its braces to the one that closes them. None where the control flow
    /// cannot be read.
    fn of(lines: &[String], body: Range<usize>) -> Option<Self> {
        let codes: Vec<String> = lines[body.clone()].iter().map(|line| code(line)).collect();
        let mut loops = Vec::new();
        let mut blocks = vec![body.clone(); codes.len()];
        let mut cases = Vec::new();
        let mut labels = Vec::new();
        let mut gotos = Vec::new();
        // The open blocks: the line with the brace, and whether it is a loop.
        let mut open: Vec<(usize, bool)> = Vec::new();
        for (index, text) in codes.iter().enumerate() {
            let at = body.start + index;
            let text = text.trim();
            let closes = text.starts_with('}');
            if closes && !open.is_empty() {
                let (start, looped) = open.pop()?;
                for inside in start + 1..at {
                    let block = &mut blocks[inside - body.start];
                    if *block == body {
                        *block = start + 1..at;
                    }
                }
                if looped {
                    loops.push(start..at + 1);
                }
            }
            let rest = text.strip_prefix('}').unwrap_or(text).trim_start();
            let looped = ["for", "while", "do"].iter().any(|word| keyword(rest, word))
                // `if (x) while (y) z;`
                || [" for (", " while (", " do "].iter().any(|word| rest.contains(word));
            if rest.ends_with('{') {
                open.push((at, looped));
            } else if looped && !closes {
                loops.push(at..at + 1);
            }
            // More than one brace in a line is not how the text is written.
            let braces = text.bytes().filter(|&b| matches!(b, b'{' | b'}')).count();
            if braces > usize::from(closes) + usize::from(rest.ends_with('{')) {
                return None;
            }
            if keyword(text, "case") || keyword(text, "default") {
                cases.push(at);
            }
            if let Some(label) = text.split(':').next()
                && text[label.len()..].starts_with(':')
                && !text[label.len()..].starts_with("::")
                && !label.is_empty()
                && label.bytes().all(word)
                && label != "default"
            {
                labels.push((label.to_owned(), at));
            }
            let mut from = 0;
            while let Some(found) = text[from..].find("goto") {
                let start = from + found;
                from = start + 4;
                if start > 0 && word(text.as_bytes()[start - 1]) || !keyword(&text[start..], "goto")
                {
                    continue;
                }
                let target: String = text[from..]
                    .trim_start()
                    .chars()
                    .take_while(|&one| one.is_ascii_alphanumeric() || one == '_')
                    .collect();
                gotos.push((at, target));
            }
        }
        if !open.is_empty() {
            return None;
        }
        let mut jumps = Vec::new();
        for (at, target) in gotos {
            let mut to = labels.iter().filter(|(label, _)| *label == target);
            let (Some(&(_, to)), None) = (to.next(), to.next()) else {
                return None;
            };
            if to <= at {
                loops.push(to..at + 1);
            }
            jumps.push((at, to));
        }
        // Loops that share a line are one to a store and a load.
        loops.sort_by_key(|lines| lines.start);
        let mut apart: Vec<Range<usize>> = Vec::new();
        for lines in loops {
            match apart.last_mut() {
                Some(last) if lines.start < last.end => last.end = last.end.max(lines.end),
                _ => apart.push(lines),
            }
        }
        Some(Self {
            loops: apart,
            blocks,
            jumps,
            cases,
        })
    }

    /// Whether what the store does may be there when control is at the load.
    /// `plain`: the store is a statement, `*x = *x + 1;`, which loads first.
    fn reaches(&self, store: &Use, load: &Use, plain: bool) -> bool {
        store.line < load.line
            || store.line == load.line && !plain
            || self
                .loops
                .iter()
                .any(|lines| lines.contains(&store.line) && lines.contains(&load.line))
    }

    /// The lines control comes to only over the store: the ones below it in
    /// its block, up to a label another way leads to.
    fn after(&self, store: &Use, first: usize) -> Range<usize> {
        let block = &self.blocks[store.line - first];
        let mut end = block.end;
        for &case in &self.cases {
            if case > store.line && self.blocks[case - first] == *block {
                end = end.min(case);
            }
        }
        loop {
            let inside = store.line + 1..end;
            let entered = self
                .jumps
                .iter()
                .filter(|(from, to)| inside.contains(to) && !inside.contains(from))
                .map(|&(_, to)| to)
                .min();
            match entered {
                Some(to) => end = to,
                None => return inside,
            }
        }
    }
}

/// Whether the store is a statement of its own, which nothing in its line or
/// the one before decides on.
fn statement(lines: &[String], first: usize, store: &Use) -> bool {
    let line = &lines[store.line];
    let above = lines[first..store.line]
        .iter()
        .rev()
        .map(|line| code(line).trim().to_owned())
        .find(|line| !line.is_empty());
    line[..store.span.start].trim().is_empty()
        && line[store.span.end..].starts_with(" = ")
        && above.is_none_or(|above| above.ends_with([';', '{', '}', ':']))
}

/// What each of `uses`, all of one slot, finds or leaves there: None where
/// a load may find either. `body` is the lines inside the braces of the
/// function.
pub(super) fn phases(lines: &[String], body: Range<usize>, uses: &[Use]) -> Option<Vec<Phase>> {
    if uses.iter().all(|one| !one.stored) {
        return Some(vec![Phase::Entry; uses.len()]);
    }
    let flow = Flow::of(lines, body.clone())?;
    if !uses.iter().all(|one| body.contains(&one.line)) {
        return None;
    }
    // A store that is a statement: nothing decides whether it is done.
    let stores: Vec<(&Use, Option<Range<usize>>)> = uses
        .iter()
        .filter(|one| one.stored)
        .map(|store| {
            let plain = statement(lines, body.start, store);
            (store, plain.then(|| flow.after(store, body.start)))
        })
        .collect();
    uses.iter()
        .map(|one| {
            if one.stored {
                return Some(Phase::Own);
            }
            if !stores
                .iter()
                .any(|(store, after)| flow.reaches(store, one, after.is_some()))
            {
                return Some(Phase::Entry);
            }
            stores
                .iter()
                .any(|(store, after)| {
                    after
                        .as_ref()
                        .is_some_and(|after| after.contains(&one.line))
                        && store.offset <= one.offset
                        && one.offset + one.bytes <= store.offset + store.bytes
                })
                .then_some(Phase::Own)
        })
        .collect()
}

#[cfg(test)]
#[path = "stack_arguments_tests.rs"]
mod tests;
