//! Whether the result of a call decides which way a run goes on
//! ([`super::flow::Call::decides`]).
//!
//! `if (is_dog((Dog *)a)) ... else ...`: the call takes `a` as a `Dog` to ask
//! whether it is one, so its argument says nothing of the ways after it. A
//! result decides where it, or what is computed from it in any number of
//! steps, is part of a condition or is stored where another line may read it.
//! The same goes for a variable whose address the call is given.
//!
//! The lines are read by their words, whatever their order: a word that stands
//! for two things makes a result decide, never the other way round.

use std::collections::{BTreeSet, HashMap};

/// What the lines of a text do with the values of its variables.
#[derive(Debug, Clone, Default)]
pub(crate) struct Flows {
    lines: Vec<Line>,
    /// The words whose value decides.
    deciding: BTreeSet<String>,
    /// Those declared as arrays: their name is their address.
    arrays: BTreeSet<String>,
    /// The places of the stack, from `rsp`, whose value decides.
    slots: BTreeSet<i64>,
    /// Those whose address the text has.
    objects: BTreeSet<i64>,
}

#[derive(Debug, Clone, Default)]
struct Line {
    /// A condition, or a store to memory.
    decides: bool,
    /// The variables it assigns.
    targets: Vec<String>,
}

impl Flows {
    /// The flows of `lines`, each without its notes.
    pub(crate) fn read<'t>(lines: impl Iterator<Item = &'t str>) -> Flows {
        let mut flows = Flows::default();
        // The words of the lines that assign each word.
        let mut sources: HashMap<String, BTreeSet<String>> = HashMap::new();
        let mut work: Vec<String> = Vec::new();
        for code in lines {
            let (targets, stores) = assigned(code);
            let line = Line {
                decides: stores || conditional(code),
                targets,
            };
            flows.arrays.extend(array(code));
            flows.objects.extend(
                stack(code)
                    .into_iter()
                    .filter(|&(_, read)| !read)
                    .map(|(offset, _)| offset),
            );
            let words = words(code);
            if line.decides {
                work.extend(words);
            } else {
                for target in line.targets.iter().cloned().chain(addressed(code)) {
                    sources
                        .entry(target)
                        .or_default()
                        .extend(words.iter().cloned());
                }
            }
            flows.lines.push(line);
        }
        while let Some(word) = work.pop() {
            if let Some(from) = sources.remove(&word) {
                work.extend(from);
            }
            flows.slots.extend(
                word.strip_prefix(SLOT)
                    .and_then(|at| at.parse::<i64>().ok()),
            );
            flows.deciding.insert(word);
        }
        flows
    }

    /// Whether the call with the arguments `args` on the line `at` decides,
    /// by its result where that is not `discarded`, or by what it is given to
    /// write to.
    pub(crate) fn decides(&self, at: usize, args: &str, discarded: bool) -> bool {
        let Some(line) = self.lines.get(at) else {
            return true;
        };
        let result = !discarded
            && (line.decides
                || line
                    .targets
                    .iter()
                    .any(|target| self.deciding.contains(target)));
        result
            || addressed(args)
                .iter()
                .any(|name| self.deciding.contains(name))
            || words(args)
                .iter()
                .any(|name| self.arrays.contains(name) && self.deciding.contains(name))
            || stack(args)
                .iter()
                .any(|&(offset, read)| !read && self.object_decides(offset))
    }
}

impl Flows {
    /// Whether a value of the object at `offset` of the stack decides: it
    /// goes up to the next one whose address the text has.
    fn object_decides(&self, offset: i64) -> bool {
        let end = self.objects.range(offset + 1..).next();
        self.slots
            .range(offset..end.copied().unwrap_or(i64::MAX))
            .next()
            .is_some()
    }
}

/// What the word for a place of the stack starts with: no name does.
const SLOT: &str = "rsp:";

/// The places of the stack `code` names (`rsp - 0x1c`), and whether it reads
/// or writes what is there (`*(uint32_t*)(rsp - 0x1c)`).
fn stack(code: &str) -> Vec<(i64, bool)> {
    code.match_indices("rsp")
        .filter(|&(at, _)| {
            !code[..at].ends_with(word_char) && !code[at + 3..].starts_with(word_char)
        })
        .map(|(at, _)| {
            let rest = &code[at + 3..];
            let signed = rest
                .strip_prefix(" + ")
                .map(|rest| (1, rest))
                .or_else(|| rest.strip_prefix(" - ").map(|rest| (-1, rest)));
            let offset = signed.and_then(|(sign, rest)| {
                let digits = rest.split(|c: char| !word_char(c)).next()?;
                let value = match digits.strip_prefix("0x") {
                    Some(hex) => i64::from_str_radix(hex, 16).ok()?,
                    None => digits.parse().ok()?,
                };
                Some(sign * value)
            });
            (offset.unwrap_or(0), code[..at].ends_with("*)("))
        })
        .collect()
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '$')
}

/// The names in `code`, a member of a variable also with it (`frame.obj_18`).
fn words(code: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    for path in code.split(|c: char| !word_char(c) && c != '.') {
        for word in path.split('.').chain([path]) {
            if word.starts_with(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '$')) {
                found.insert(word.to_owned());
            }
        }
    }
    found.extend(
        stack(code)
            .iter()
            .map(|(offset, _)| format!("{SLOT}{offset}")),
    );
    found
}

/// Whether a run of `code` goes on by a value it reads.
fn conditional(code: &str) -> bool {
    code.contains(" ? ")
        || code.contains("&&")
        || code.contains("||")
        || code
            .split(|c: char| !word_char(c))
            .any(|word| matches!(word, "if" | "while" | "for" | "switch" | "goto"))
}

/// The variables `code` assigns, and whether it assigns anything else.
fn assigned(code: &str) -> (Vec<String>, bool) {
    let bytes = code.as_bytes();
    let mut targets = Vec::new();
    let mut stores = false;
    for at in 0..bytes.len() {
        if bytes[at] != b'=' || bytes.get(at + 1) == Some(&b'=') {
            continue;
        }
        let mut end = at;
        match at.checked_sub(1).map(|before| bytes[before]) {
            Some(b'=' | b'!') => continue,
            // `<=` compares, `<<=` assigns.
            Some(sign @ (b'<' | b'>')) => {
                if at < 2 || bytes[at - 2] != sign {
                    continue;
                }
                end = at - 2;
            }
            Some(b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^') => end = at - 1,
            _ => {}
        }
        let before = code[..end].trim_end();
        let start = before
            .rfind(|c: char| !word_char(c))
            .map_or(0, |last| last + 1);
        let name = &before[start..];
        let head = before[..start].trim_end();
        // `v = `, `T v = `, `T *v = `, `(v = `; not `*v = ` or `p->x = `.
        let after_word =
            |word: &str| head.trim_end_matches(['*', ' ']).ends_with(word) && head.ends_with('*');
        let lone = !name.is_empty()
            && !after_word("else")
            && !after_word("return")
            && (head.is_empty()
                || head.ends_with([';', '{', '}', '(', '='])
                || head.ends_with(word_char)
                || head.ends_with('>') && !head.ends_with("->")
                || head.ends_with('*')
                    && head
                        .trim_end_matches(['*', ' '])
                        .ends_with(|c: char| word_char(c) || c == '>'));
        if lone {
            targets.push(name.to_owned());
        } else {
            stores = true;
        }
    }
    (targets, stores)
}

/// The variables of which `code` takes the address (`&v`, `&frame.obj_18`).
fn addressed(code: &str) -> Vec<String> {
    code.match_indices('&')
        .filter(|&(at, _)| {
            code[..at].trim_end().is_empty()
                || code[..at].trim_end().ends_with(['(', ',', ')', '='])
        })
        .filter_map(|(at, _)| {
            let path = code[at + 1..]
                .split(|c: char| !word_char(c) && c != '.')
                .next()?;
            (!path.is_empty()).then(|| path.to_owned())
        })
        .collect()
}

/// The arrays `code` declares (`uint32_t home_8[2], home_10[2];`).
fn array(code: &str) -> Vec<String> {
    let code = code.trim();
    let Some(list) = code.strip_suffix("];") else {
        return Vec::new();
    };
    if code.contains(['=', '(']) || !list.contains(' ') {
        return Vec::new();
    }
    list.split(',')
        .filter_map(|one| {
            let name = one.split('[').next()?.trim_end();
            name.rsplit(|c: char| !word_char(c)).next()
        })
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
#[path = "decides_tests.rs"]
mod tests;
