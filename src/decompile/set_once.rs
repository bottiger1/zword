//! Variables that hold one constant and nothing else (the readable view).
//!
//! `float v11 = 25.0f; ... f(v11);` is `f(25.0f);`: a compiler loads a
//! constant into a register to use it later or more than once, and the
//! program has the number at each place. The variable goes, with all its uses
//! or with none, where the text gives it a value once, a literal of its own
//! type, and every use stands behind that in the same block: no way leads to
//! one past the assignment.
//!
//! What an exception runs is printed behind the body (`landing_pad_1281`) and
//! may read a variable the throw came before. A name that is there stays.

use std::collections::{BTreeMap, BTreeSet};

use super::copies::{named_in, numbered};
use super::plain_numbers::is_float;
use super::scan::Scan;
use super::stack_arrays::{Body, word, words};

/// Variables looked at in one function.
const MOST: usize = 512;

/// A variable's one assignment.
struct Set {
    name: String,
    value: String,
    /// `v11 = 25.0f;` of a variable declared above.
    apart: bool,
}

/// Puts the constants where the variables that hold them are read.
pub(super) fn apply(lines: &mut Vec<String>) {
    let Some(header) = super::guesses::declaration(lines) else {
        return;
    };
    if !lines[header..].iter().any(|line| set(line).is_some()) {
        return;
    }
    let mut new = lines.clone();
    let mut gone = BTreeSet::new();
    {
        let Some(body) = Body::of(lines, header) else {
            return;
        };
        let range = super::stack_objects::routine(lines, header);
        let mut named: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
        for at in range.clone() {
            for (_, name) in words(&lines[at]).filter(|(_, name)| numbered(name)) {
                let known = named.entry(name).or_default();
                if known.last() != Some(&at) {
                    known.push(at);
                }
            }
        }
        // What a constant is put into (`float v12 = v11;`) may be the next.
        let mut left = MOST;
        for at in range.clone() {
            let Some(set) = set(&new[at]) else {
                continue;
            };
            if left == 0 {
                break;
            }
            left -= 1;
            let outside =
                named_in(&lines[..=header], &set.name) || named_in(&lines[range.end..], &set.name);
            let places = named.get(set.name.as_str()).map_or(&[][..], Vec::as_slice);
            if !outside && let Some(change) = without(&body, &new, &set, at, places) {
                for (line, text) in change {
                    match text {
                        Some(text) => new[line] = text,
                        None => {
                            gone.insert(line);
                        }
                    }
                }
            }
        }
    }
    if !gone.is_empty() {
        let mut line = 0;
        new.retain(|_| {
            line += 1;
            !gone.contains(&(line - 1))
        });
        *lines = new;
    }
}

/// `float v11 = 25.0f;` or `v11 = 25.0f;`, whatever `v11` is.
fn set(line: &str) -> Option<Set> {
    let (target, value) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    let (at, name) = words(target).last()?;
    let ty = &target[..at];
    let one = numbered(name) && target.ends_with(name) && matches!(ty, "" | "float " | "double ");
    let number = value.strip_prefix('-').unwrap_or(value);
    (one && is_float(number) && !number.ends_with('L')).then(|| Set {
        name: name.to_owned(),
        value: value.to_owned(),
        apart: ty.is_empty(),
    })
}

/// The lines that change where the variable the line `at` sets goes, and what
/// they become: nothing where they go too. `places` are the lines that name
/// it.
fn without(
    body: &Body,
    lines: &[String],
    set: &Set,
    at: usize,
    places: &[usize],
) -> Option<Vec<(usize, Option<String>)>> {
    let Set { name, value, apart } = set;
    let ty = match value.ends_with('f') {
        true => "float",
        false => "double",
    };
    if !body.locals.contains(name)
        || body.addressed.contains(name)
        || body.types.get(name).is_none_or(|known| known != ty)
        || places
            .iter()
            .filter(|&&line| body.writes(line, name))
            .count()
            != 1
    {
        return None;
    }
    let mut change = vec![(at, None)];
    let mut declared = !apart;
    let mut last = at;
    for &line in places.iter().filter(|&&line| line != at) {
        if !declared && line < at {
            change.push((line, undeclared(&lines[line], ty, name)?));
            declared = true;
            continue;
        }
        if line < at || !within(body, at, line) {
            return None;
        }
        change.push((line, Some(read(&lines[line], name, value)?)));
        last = line;
    }
    (declared && last > at && only_way(body, at, last)).then_some(change)
}

/// The declaration `line` without `name`: `None` inside where it has no
/// other.
fn undeclared(line: &str, ty: &str, name: &str) -> Option<Option<String>> {
    let indent = line.len() - line.trim_start().len();
    let list = line[indent..]
        .strip_suffix(';')?
        .strip_prefix(ty)?
        .strip_prefix(' ')?;
    let names: Vec<&str> = list.split(", ").collect();
    let plain = |name: &&str| name.trim_start_matches('*').bytes().all(word);
    // `float v11, *v12;` declares by its first word alone.
    if !names.iter().all(plain) || names.iter().filter(|other| **other == name).count() != 1 {
        return None;
    }
    let rest: Vec<&str> = names.into_iter().filter(|other| *other != name).collect();
    Some((!rest.is_empty()).then(|| format!("{}{ty} {};", &line[..indent], rest.join(", "))))
}

/// Whether `line` is in the block of `at`, or in one inside it.
fn within(body: &Body, at: usize, line: usize) -> bool {
    let block = body.inside[at];
    let mut around = body.inside[line];
    while around != block {
        let Some(outer) = around else {
            return false;
        };
        around = body.inside[outer];
    }
    true
}

/// Whether control comes to the lines behind `at`, up to `last`, by `at`
/// alone: no `case` of the block's own `switch` and no label something
/// before `at`, or behind the block, jumps to.
fn only_way(body: &Body, at: usize, last: usize) -> bool {
    (at + 1..=last).all(|line| {
        let text = body.code[line].trim();
        if body.inside[line] == body.inside[at]
            && (text.starts_with("case ") || text.starts_with("default:"))
        {
            return false;
        }
        let Some(label) = text
            .strip_suffix(':')
            .filter(|label| !label.is_empty() && label.bytes().all(word))
        else {
            return true;
        };
        label == "default"
            || (0..body.code.len()).all(|from| {
                let jumps = words(&body.code[from]).any(|(place, found)| {
                    found == label && body.code[from][..place].ends_with("goto ")
                });
                !jumps || from > at && within(body, at, from)
            })
    })
}

/// `line` with `value` at every place that reads `name`; `None` where one is
/// in a comment or is more than a read.
fn read(line: &str, name: &str, value: &str) -> Option<String> {
    let scan = Scan::of(line);
    let mut new = line.to_owned();
    let all = words(line).filter(|(_, word)| *word == name).count();
    let places: Vec<usize> = (scan.words())
        .filter(|(_, word)| *word == name)
        .map(|(at, _)| at)
        .collect();
    if places.len() != all || line.trim_start().starts_with("//") {
        return None;
    }
    for at in places.into_iter().rev() {
        let (before, after) = (&line[..at], &line[at + name.len()..]);
        if before.ends_with(['.', '&', '"', '\'', '~', '*'])
            || before.ends_with("->")
            || after.starts_with(['.', '[', '(', '"', '\'', '-', '+'])
            || after.starts_with("::")
        {
            return None;
        }
        // Not `--1.0f`.
        let shown = match value.starts_with('-') && before.ends_with('-') {
            true => format!("({value})"),
            false => value.to_owned(),
        };
        new.replace_range(at..at + name.len(), &shown);
    }
    Some(new)
}

#[cfg(test)]
#[path = "set_once_tests.rs"]
mod tests;
