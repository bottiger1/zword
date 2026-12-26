//! Variables that hold one constant and nothing else (the readable view).
//!
//! `float v11 = 25.0f; ... f(v11);` is `f(25.0f);`: a compiler loads a
//! constant into a register to use it later or more than once, and the
//! program has the number at each place. The variable goes, with all its uses
//! or with none, where the text gives it a value once, a literal of its own
//! type, and every use stands behind that in the same block: no way leads to
//! one past the assignment.
//!
//! `const struct Vector *v1 = &maxs; ... v1->x` is `maxs.x`, and `f(v1)` is
//! `f(&maxs)`: the address of a parameter or a variable is one constant too.
//! That holds where `v1` points to the type `maxs` is declared with, and is
//! read through, passed on, copied or returned; a comparison and an offset
//! keep it.
//!
//! What an exception runs is printed behind the body (`landing_pad_1281`,
//! `exception_continuation_180001024`). It may read a variable the throw came
//! before, so a name that is there stays. It may also give the body another
//! value of the variable and say so by the register alone (`xmm6 =
//! (uint128_t)stack_50`), which the text ties to no variable: where something
//! behind the body goes back into it, no number is put in if a line there
//! sets a vector register, and no address if one sets any register.

use std::collections::{BTreeMap, BTreeSet};

use super::copies::{named_in, numbered};
use super::fold_loads::addressed;
use super::plain_numbers::is_float;
use super::scan::Scan;
use super::stack_arrays::{Body, is_type, word, words};
use crate::annotations::inferred_names::register_name;

/// Variables looked at in one function.
const MOST: usize = 512;

/// What a variable holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Holds {
    /// A `float` or `double` literal.
    Number,
    /// The address of what `value` names.
    Address,
}

/// A variable's one assignment.
struct Set {
    name: String,
    holds: Holds,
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
        let set_behind = registers_set(&lines[range.end..]);
        // What a constant is put into (`float v12 = v11;`) may be the next.
        let mut left = MOST;
        for at in range.clone() {
            let Some(set) = set(&new[at]) else {
                continue;
            };
            if set_behind.may_hold(set.holds) {
                continue;
            }
            if left == 0 {
                break;
            }
            left -= 1;
            let outside =
                named_in(&lines[..=header], &set.name) || named_in(&lines[range.end..], &set.name);
            let places = named.get(set.name.as_str()).map_or(&[][..], Vec::as_slice);
            if !outside
                && let Some(change) = without(&body, (&new, &lines[header]), &set, at, places)
            {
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

/// The kinds of registers that what stands behind the body gives a value.
#[derive(Default)]
struct Registers {
    vector: bool,
    general: bool,
}

impl Registers {
    /// Whether one of them can be the register of a variable with `holds`.
    fn may_hold(&self, holds: Holds) -> bool {
        self.vector || holds == Holds::Address && self.general
    }
}

/// The registers `lines`, which stand behind the body, set in code or in a
/// comment (`xmm6 = ..`) if one of them goes back into the body.
fn registers_set(lines: &[String]) -> Registers {
    let mut set = Registers::default();
    let returns = |line: &String| {
        line.contains("__continue_in_body(") || line.contains("__continue_in_parent(")
    };
    if !lines.iter().any(returns) {
        return set;
    }
    for line in lines {
        for (at, name) in words(line) {
            let after = &line[at + name.len()..];
            // `v1 = ..` sets a variable of the text, and `apply` looks at names.
            if !after.starts_with(" = ") || !register_name(name) || numbered(name) {
                continue;
            }
            // `xmm6`, and `q8`, `d8` or `s8` of AArch64.
            let rest = &name[1..];
            let vector = name.starts_with(['x', 'y', 'z']) && rest.starts_with("mm")
                || name.starts_with(['q', 'd', 's', 'h', 'b'])
                    && rest.bytes().all(|byte| byte.is_ascii_digit());
            match vector {
                true => set.vector = true,
                false => set.general = true,
            }
        }
    }
    set
}

/// `float v11 = 25.0f;`, `v11 = 25.0f;`, `struct Vector *v1 = &maxs;` or
/// `v1 = &maxs;`, whatever `v11` is.
fn set(line: &str) -> Option<Set> {
    let (target, value) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    let (at, name) = words(target).last()?;
    let ty = &target[..at];
    if !numbered(name) || !target.ends_with(name) {
        return None;
    }
    let of = |holds, value: &str| {
        Some(Set {
            name: name.to_owned(),
            holds,
            value: value.to_owned(),
            apart: ty.is_empty(),
        })
    };
    if let Some(object) = value.strip_prefix('&') {
        let plain = !object.is_empty() && object.bytes().all(word);
        return (plain && (ty.is_empty() || ty.ends_with('*')))
            .then(|| of(Holds::Address, object))?;
    }
    let number = value.strip_prefix('-').unwrap_or(value);
    (matches!(ty, "" | "float " | "double ") && is_float(number) && !number.ends_with('L'))
        .then(|| of(Holds::Number, value))?
}

/// Whether `ty` spells the type of a variable: `struct Vector`, `float`.
fn spells(ty: &str) -> bool {
    let object = unqualified(ty)
        .strip_prefix("struct ")
        .or_else(|| unqualified(ty).strip_prefix("union "));
    let name = |name: &str| {
        !name.is_empty()
            && !name.contains('*')
            && (name.bytes()).all(|byte| word(byte) || b":<>, ".contains(&byte))
    };
    object.is_some_and(name) || is_type(ty)
}

/// The type the parameter `name` of the declaration `header` refers to or
/// has: `const struct Vector` of `const struct Vector &maxs`.
fn parameter(header: &str, name: &str) -> Option<String> {
    let code = Scan::of(header).code();
    let list = code.split_once('(')?.1.rsplit_once(')')?.0;
    let mut found = (list.split(',')).filter_map(|one| {
        let ty = one.trim().strip_suffix(name)?;
        ty.ends_with([' ', '&', '*']).then_some(ty)
    });
    let ty = found.next()?.trim_end();
    let ty = ty.strip_suffix('&').unwrap_or(ty).trim_end();
    (found.next().is_none() && spells(ty)).then(|| ty.to_owned())
}

/// The type `name` is declared with, where the text declares it once, as a
/// parameter or as a variable: not one of the program (`extern`).
fn declared_type(body: &Body, header: &str, name: &str) -> Option<String> {
    let declares = |code: &String| {
        let code = code.trim();
        let code = code.strip_prefix("for (").unwrap_or(code);
        let code = code.split([';', '=']).next().unwrap_or_default();
        // `struct s v1, *v2, v3[4]`
        let mut names = code.split(", ").map(|one| words(one).last());
        let first = code.split(", ").next()?;
        let (at, _) = words(first).last()?;
        let ty = first[..at].trim_end();
        let named = names.any(|one| one.is_some_and(|(_, word)| word == name));
        if !named || code.starts_with("return ") || code.starts_with("goto ") || ty.is_empty() {
            return None;
        }
        // Anything else that has the name last is no declaration known here.
        let alone = code.trim_end().strip_suffix(name).map(str::trim_end) == Some(ty);
        let declaration = code.starts_with("extern ") || spells(ty.trim_end_matches(['*', ' ']));
        declaration.then(|| (alone && spells(ty)).then(|| ty.to_owned()))
    };
    let mut own = body.code.iter().filter_map(declares);
    match (parameter(header, name), own.next(), own.next()) {
        (Some(ty), None, _) => Some(ty),
        (None, Some(ty), None) => ty,
        _ => None,
    }
}

/// `struct Vector` of `const struct Vector`.
fn unqualified(ty: &str) -> &str {
    ty.trim().strip_prefix("const ").unwrap_or(ty.trim())
}

/// The lines that change where the variable the line `at` sets goes, and what
/// they become: nothing where they go too. `places` are the lines that name
/// it.
fn without(
    body: &Body,
    (lines, header): (&[String], &str),
    set: &Set,
    at: usize,
    places: &[usize],
) -> Option<Vec<(usize, Option<String>)>> {
    let Set {
        name,
        holds,
        value,
        apart,
    } = set;
    let ty = body.types.get(name)?.as_str();
    let fits = match holds {
        Holds::Number if value.ends_with('f') => ty == "float",
        Holds::Number => ty == "double",
        Holds::Address => {
            let to = ty.strip_suffix('*')?.trim_end();
            let of = declared_type(body, header, value)?;
            !to.contains('*')
                && !to.contains("volatile")
                && !of.contains("volatile")
                && unqualified(to) == unqualified(&of)
        }
    };
    if !fits
        || !body.locals.contains(name)
        || (places.iter()).any(|&line| addressed(&body.code[line], name))
        || places
            .iter()
            .filter(|&&line| body.writes(line, name))
            .count()
            != 1
    {
        return None;
    }
    let base = ty.trim_end_matches(['*', ' ']);
    let mut change = vec![(at, None)];
    let mut declared = !apart;
    let mut last = at;
    for &line in places.iter().filter(|&&line| line != at) {
        if !declared && line < at {
            change.push((line, undeclared(&lines[line], base, name)?));
            declared = true;
            continue;
        }
        if line < at || !within(body, at, line) {
            return None;
        }
        change.push((line, Some(read(&lines[line], set)?)));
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
    let own = |other: &&str| other.trim_start_matches('*') == name;
    if !names.iter().all(plain) || names.iter().filter(|other| own(other)).count() != 1 {
        return None;
    }
    let rest: Vec<&str> = names.into_iter().filter(|other| !own(other)).collect();
    // `struct s *v11, v12;` reads the same without the first.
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

/// `line` with what `set` holds at every place that reads its variable;
/// `None` where one is in a comment or is more than a read.
fn read(line: &str, set: &Set) -> Option<String> {
    let name = set.name.as_str();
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
        let around = (&line[..at], &line[at + name.len()..]);
        let (span, shown) = match set.holds {
            Holds::Number => ((0, 0), number(around, &set.value)?),
            Holds::Address => object(around, &set.value)?,
        };
        new.replace_range(at - span.0..at + name.len() + span.1, &shown);
    }
    Some(new)
}

/// How the number `value` reads between `before` and `after`.
fn number((before, after): (&str, &str), value: &str) -> Option<String> {
    if before.ends_with(['.', '&', '"', '\'', '~', '*'])
        || before.ends_with("->")
        || after.starts_with(['.', '[', '(', '"', '\'', '-', '+'])
        || after.starts_with("::")
    {
        return None;
    }
    // Not `--1.0f`.
    Some(match value.starts_with('-') && before.ends_with('-') {
        true => format!("({value})"),
        false => value.to_owned(),
    })
}

/// How a pointer to `object` reads between `before` and `after`, and how many
/// bytes of the two go with it: `v1->x` is `maxs.x`, `*v1` is `maxs`.
fn object((before, after): (&str, &str), object: &str) -> Option<((usize, usize), String)> {
    let start = |before: &str| {
        let opened =
            before.ends_with(['(', '[', ' ', '-', '!', '~', '&']) || before.trim_start().is_empty();
        opened && !before.ends_with("->") && !before.ends_with("sizeof(")
            // `a ->v1` is not written; `x *v1` declares.
            || before.ends_with(')')
    };
    if let Some(member) = after.strip_prefix("->") {
        return (start(before)
            && member.starts_with(|first: char| first == '_' || first.is_alphabetic()))
        .then(|| ((0, 2), format!("{object}.")));
    }
    let ends = |after: &str| after.is_empty() || after.starts_with([')', ']', ',', ';', ' ']);
    if let Some(before) = before.strip_suffix('*') {
        // Not `**v1`, and not the end of a cast's type.
        let sign =
            before.trim_start().is_empty() || before.ends_with(['(', '[', ' ', '-', '!', '~', ')']);
        return (sign && !before.ends_with("->") && ends(after))
            .then(|| ((1, 0), object.to_owned()));
    }
    // Passed, copied or returned, whole.
    let condition = ["if (", "while (", "switch (", "for ("]
        .iter()
        .any(|word| before.ends_with(word));
    let whole = after.starts_with([',', ';', ')']);
    let place = before.ends_with('(') && !condition
        || before.ends_with(", ")
        || before.ends_with(" = ")
        || before.ends_with("return ")
        || before.ends_with("*/ ")
        || before.ends_with("(uint64_t)");
    (whole && place).then(|| ((0, 0), format!("&{object}")))
}

#[cfg(test)]
#[path = "set_once_tests.rs"]
mod tests;
