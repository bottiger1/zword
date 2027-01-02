//! A variable of its own for each pointer type a register holds one after
//! another (the readable view).
//!
//! The stored text has one `uint64_t` variable for all values of a register:
//!
//! ```c
//! v1 = p->next;
//! if (v1 == 0) return 0;
//! v1 = find(k);
//! return *(uint32_t*)(v1 + 8);
//! ```
//!
//! Two types for one variable cancel ([`flow`]), and it stays a number. Here
//! its values are split first into the groups that no reader sees both of
//! (`decompile::value_groups::parts`), and the types are asked for each. Each
//! pointer type that some of them have, but not all, has a variable of its own;
//! the values without a type stay together. The groups of other variables, and
//! the text of a function without such a variable, stay as they are.
//!
//! A value with a type only because nothing says another of it, in no place but
//! those that take it so ([`flow::Rests::alone`]), has a variable for itself also
//! where others are of that type.
//!
//! A function whose prototype returns nothing hands no value on: its
//! `return v1;` reads none, and is shown without it. What other calls left in
//! the register for it alone is no value of the variable.
//!
//! One type beside values without one is not enough where these may be made of
//! the pointer: `v1 = f(k); ... v1 = v1 & ~7;` stays one number.
//!
//! The other layers read the stored lines, so what comes out is a list of edits
//! of those. No line is added: a new variable is declared where it gets its one
//! value, or beside others in a line that declares `uint64_t`s; without either
//! the variable stays whole.

use std::ops::Range;

use super::*;
use crate::decompile::{
    tokens::Token,
    value_groups::{Parts, may_declare, parts},
};

/// A replaced byte range of a stored line.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    start: usize,
    end: usize,
    text: String,
}

/// The variables split otherwise than where every `return` is a reader, with
/// the lines of those that are none and where the value stands in them.
type Left = BTreeMap<String, Vec<(usize, Range<usize>)>>;

/// The new name of each group of a variable, `None` for the one it has.
type Names = BTreeMap<usize, Option<String>>;

/// The type of a group, and the group where it alone has the variable.
type Kind<'a> = (Option<&'a String>, Option<usize>);

/// The types of the variables of some lines, under the header of a text shown
/// before.
type TypesUnder<'a> = dyn Fn(&[SourceLine], &Applied) -> Option<Applied> + 'a;

/// What the types show of `lines`, a whole function, with the variables split
/// that get types so. `shown` gives what they show of the lines it is given,
/// `types` only the pointer types the variables of those are declared with,
/// under a header like that of the text it gets.
///
/// `refused` hears that the variables stay whole though some were to be split.
///
/// The last lines `shown` is given have to be those of the answer: it tells the
/// session the types of their stack objects (`flow::World::keep_stack_types`).
pub(super) fn apply(
    set: &AnnotationSet,
    entry: u64,
    lines: &[SourceLine],
    held: Option<&str>,
    types: &TypesUnder,
    refused: &dyn Fn(),
    shown: &dyn Fn(&[SourceLine]) -> Option<Applied>,
) -> Option<Applied> {
    let whole = shown(lines)?;
    let types = |lines: &[SourceLine]| types(lines, &whole);
    // A `return` shown without its value reads none. Where the text split so is
    // not as expected, that `return` counts as a reader.
    let handed: BTreeSet<String> = (parts(&without_returned(lines, &whole)).into_iter())
        .map(|part| part.name)
        .collect();
    let mut tried = false;
    let mut split = None;
    for returned in [BTreeSet::new(), handed] {
        if tried && returned.is_empty() {
            break;
        }
        let plan = planned(set, entry, lines, held, &whole, &types, &returned);
        let Some((changes, expected, left)) = plan else {
            break;
        };
        tried = true;
        let lines_split = changed(lines, &changes);
        // Each has the type it was split for, and the text rests on no more.
        let applied = shown(&lines_split).filter(|applied| {
            (expected.iter()).all(|(name, kind)| applied.declared.get(name) == kind.as_ref())
                && applied.unproven == whole.unproven
                && applied.prototype == whole.prototype
                && applied.declares == whole.declares
                && (!left
                    || without_returned(&lines_split, applied)
                        .iter()
                        .zip(&without_returned(lines, &whole))
                        .all(|(new, old)| has_result(new) == has_result(old)))
        });
        if let Some(applied) = applied {
            split = Some((applied, changes, lines_split));
            break;
        }
        if !left {
            break;
        }
    }
    let Some((applied, changes, split)) = split else {
        if !tried {
            return Some(standing_alone(whole, lines));
        }
        refused();
        return shown(lines).map(|whole| standing_alone(whole, lines));
    };
    let applied = standing_alone(applied, &split);
    let edits = (applied.edits.iter().zip(&changes).zip(&split))
        .map(|((edits, changes), line)| joined(changes, edits, &line.text))
        .collect();
    Some(Applied { edits, ..applied })
}

/// `uint64_t v3 = f();` with a `void` f, where nothing reads what the call left
/// and other lines need the declaration, says so in a remark. The readable view
/// goes on to split variables and may drop the value; what is left of these it
/// writes `uint64_t v3; f();` (`decompile::guesses`).
fn standing_alone(mut applied: Applied, lines: &[SourceLine]) -> Applied {
    for &index in &applied.void_values {
        let (Some(edits), Some(line)) = (applied.edits.get_mut(index), lines.get(index)) else {
            continue;
        };
        let end = line.text.len();
        if line.text.ends_with(';') && edits.iter().all(|edit| edit.end < end) {
            edits.push(LineEdit {
                start: end - 1,
                end: end - 1,
                text: format!(" {GIVES_NOTHING}"),
                kind: "return",
                was: String::new(),
            });
        }
    }
    applied
}

/// The changes of `lines` that split variables, and the type each of the names
/// is to be declared with. `None` where no variable is split; one
/// that `whole`, what is shown without that, declares has its type as it is.
///
/// A `return` that `whole` shows without its value, under a prototype that
/// returns nothing, reads none; of the
/// variables in `returned`, and of one that cannot be declared split so, it is
/// a reader. The last of the answer: whether any is split otherwise than with
/// it as a reader.
#[allow(clippy::type_complexity)]
fn planned(
    set: &AnnotationSet,
    entry: u64,
    lines: &[SourceLine],
    held: Option<&str>,
    whole: &Applied,
    types: &dyn Fn(&[SourceLine]) -> Option<Applied>,
    returned: &BTreeSet<String>,
) -> Option<(Vec<Vec<Change>>, Vec<(String, Option<String>)>, bool)> {
    let texts: Vec<String> = lines.iter().map(|line| line.text.clone()).collect();
    let read = parts(&texts);
    let mut found: Vec<Parts> = (parts(&without_returned(lines, whole)).into_iter())
        .filter_map(|part| match returned.contains(&part.name) {
            true => read.iter().find(|other| other.name == part.name).cloned(),
            false => Some(part),
        })
        .collect();
    // The variables that are in other groups without what such a `return` reads.
    // The value goes from these `return`s: another line may not take it for a
    // reader of what is left under the name.
    let mut left: Left = (found.iter())
        .filter(|part| !read.contains(part))
        .map(|part| (part.name.clone(), Vec::new()))
        .collect();
    for (at, name, value) in values_left_out(lines, whole) {
        if let Some(places) = left.get_mut(name) {
            places.push((at, value));
        }
    }
    // A name or a type a user gave is the whole variable's.
    found.retain(|part| {
        let key = format!("0x{entry:x}/{}", part.name);
        held != Some(part.name.as_str())
            && set.get(annotations::VARIABLE_NAME, &key).is_none()
            && set.get(store::VARIABLE, &key).is_none()
            && !whole.declared.contains_key(&part.name)
    });
    // A group may get a type where one is offered for the whole variable. The
    // types of the groups cost as much as those of the function.
    found.retain(|part| whole.offered.contains(&part.name));
    if found.is_empty() {
        return None;
    }
    let taken = crate::annotations::value_names::taken(set, entry);
    let highest = (texts.iter())
        .flat_map(|line| line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
        .filter_map(|word| word.strip_prefix('v')?.parse::<u32>().ok())
        .max()
        .unwrap_or(0);
    let fresh = || {
        (highest.saturating_add(1)..)
            .map(|n| format!("v{n}"))
            .filter(|n| !taken(n))
    };
    // Each group by itself, for the types that reach it.
    let mut names = fresh();
    let each: Vec<Names> = (found.iter())
        .map(|part| {
            let own = part.given.or_else(|| part.sets.keys().next().copied());
            (part.sets.keys())
                .map(|&group| (group, (Some(group) != own).then(|| names.next()).flatten()))
                .collect()
        })
        .collect();
    let changes = changes(&texts, &found, &each, (false, &left))?;
    let tried = changed(lines, &changes);
    let trial = types(&tried)?;
    let tried: Vec<String> = tried.into_iter().map(|line| line.text).collect();
    let mut names = fresh();
    let mut split: Vec<(Parts, Names, Vec<(String, Option<String>)>)> = Vec::new();
    let mut again: Vec<String> = Vec::new();
    for (part, each) in found.into_iter().zip(each) {
        let mut kinds: BTreeMap<usize, Option<&String>> = (each.iter())
            .map(|(&group, name)| {
                let name = name.as_ref().unwrap_or(&part.name);
                let rests = (trial.rests.get(name)).is_some_and(|on| rests(&tried, on, name));
                (group, trial.declared.get(name).filter(|_| rests))
            })
            .collect();
        // A value nothing reads has no variable of a type for itself.
        let read: BTreeSet<&String> = (kinds.iter())
            .filter(|(group, _)| part.reads.contains_key(group))
            .filter_map(|(_, kind)| *kind)
            .collect();
        for kind in kinds.values_mut() {
            *kind = kind.filter(|kind| read.contains(kind));
        }
        // What such calls take has the type by itself (`flow::Rests::alone`),
        // not beside another value: it is a variable for itself.
        let alone: BTreeSet<usize> = (each.iter())
            .filter(|(group, _)| kinds[group].is_some())
            .filter(|(_, name)| {
                (trial.rests.get(name.as_ref().unwrap_or(&part.name)))
                    .is_some_and(|on| on.alone && !on.value)
            })
            .map(|(&group, _)| group)
            .collect();
        // One type beside values without: not where one of them is made of
        // another, as `v1 & ~7` is, nor for what is left above a byte, where
        // the text shows that.
        let one = read.first().copied();
        let above = above_byte(&part.name);
        let above = || {
            (kinds.iter())
                .filter(|(_, kind)| kind.is_some())
                .filter_map(|(group, _)| part.reads.get(group))
                .flatten()
                .any(|&at| {
                    texts[at].contains(&above)
                        && edited_line(&lines[at], &whole.edits[at]).contains(&above)
                })
        };
        if one.is_none()
            || alone.is_empty() && kinds.values().all(|kind| *kind == one)
            || read.len() == 1 && (made_of_itself(&texts, &part.name) || above())
        {
            continue;
        }
        let named = |apart: bool| {
            let mut free = names.clone();
            // The value the declaration gives keeps the name, or else those
            // without a type, or else the first.
            let kinds: BTreeMap<usize, Kind> = (kinds.iter())
                .map(|(&group, &kind)| {
                    // So is a value left over, where its line can declare one.
                    let unread = || {
                        apart
                            && !part.reads.contains_key(&group)
                            && matches!(part.sets[&group][..], [at] if may_declare(&texts, at, &[at]))
                    };
                    let own = alone.contains(&group) || unread();
                    (group, (kind, own.then_some(group)))
                })
                .collect();
            let own = match part.given {
                Some(group) => kinds.get(&group).copied()?,
                None => (kinds.values().find(|(kind, _)| kind.is_none()))
                    .or_else(|| kinds.values().next())
                    .copied()?,
            };
            // What a call that returns nothing is said to give, and nothing reads,
            // keeps the name alone: the call then stands without it. Beside other
            // values it may be all that is left of the variable.
            let nothing = (part.given).filter(|group| {
                whole.void_values.contains(&part.home) && part.sets[group].len() == 1
            });
            let mut by_kind: BTreeMap<Kind, Option<String>> = match nothing {
                Some(_) => BTreeMap::new(),
                None => BTreeMap::from([(own, None)]),
            };
            for (_, &kind) in (kinds.iter()).filter(|(group, _)| Some(**group) != nothing) {
                by_kind.entry(kind).or_insert_with(|| free.next());
            }
            // Whatever the one nothing reads is declared as, it stands by itself.
            let unread =
                |kind: &Kind| (kind.1).is_some_and(|group| !part.reads.contains_key(&group));
            let expected: Vec<(String, Option<String>)> = (by_kind.iter())
                .filter(|(kind, _)| !unread(kind))
                .map(|((kind, _), name)| {
                    let name = name.as_ref().unwrap_or(&part.name).clone();
                    (name, kind.cloned())
                })
                .collect();
            let new: Names = (kinds.iter())
                .map(|(&group, kind)| match Some(group) == nothing {
                    true => (group, None),
                    false => (group, by_kind[kind].clone()),
                })
                .collect();
            // One that cannot be declared stays whole.
            self::changes(
                &texts,
                std::slice::from_ref(&part),
                std::slice::from_ref(&new),
                (true, &left),
            )?;
            Some((new, expected, free))
        };
        let over = left.contains_key(&part.name);
        match (over.then(|| named(true)).flatten()).or_else(|| named(false)) {
            Some((new, expected, free)) => {
                names = free;
                split.push((part, new, expected));
            }
            None if over => again.push(part.name.clone()),
            None => {}
        }
    }
    if !again.is_empty() {
        let returned = returned.iter().cloned().chain(again).collect();
        return planned(set, entry, lines, held, whole, types, &returned);
    }
    if split.is_empty() {
        return None;
    }
    let mut found = Vec::new();
    let mut names = Vec::new();
    let mut expected = Vec::new();
    for (part, new, kinds) in split {
        found.push(part);
        names.push(new);
        expected.extend(kinds);
    }
    let changes = self::changes(&texts, &found, &names, (true, &left))?;
    let over = found.iter().any(|part| left.contains_key(&part.name));
    Some((changes, expected, over))
}

/// The texts of `lines` with blanks for each variable a `return` has that
/// `shown` leaves out ([`Context::no_result`]).
fn without_returned(lines: &[SourceLine], shown: &Applied) -> Vec<String> {
    let mut texts: Vec<String> = lines.iter().map(|line| line.text.clone()).collect();
    for (at, _, value) in values_left_out(lines, shown) {
        texts[at].replace_range(value.clone(), &" ".repeat(value.len()));
    }
    texts
}

/// The lines that return a variable `shown` leaves out, with its name and
/// where it stands. None under a prototype that returns something: the
/// `return /*?*/;` of a function whose `float` the text does not show has no
/// value either, but says that one is missing.
fn values_left_out<'l>(
    lines: &'l [SourceLine],
    shown: &'l Applied,
) -> impl Iterator<Item = (usize, &'l str, Range<usize>)> {
    (lines.iter().zip(&shown.edits).enumerate())
        .filter(|_| shown.hands_nothing)
        .filter_map(|(at, (line, edits))| {
            value_left_out(line, edits).map(|(name, value)| (at, name, value))
        })
}

/// The variable `line` returns where its `edits` leave that out, and what
/// stands between the `return` and its `;`.
fn value_left_out<'l>(line: &'l SourceLine, edits: &[LineEdit]) -> Option<(&'l str, Range<usize>)> {
    let code = operand::code(&line.text)?;
    let from = return_keyword(&code)? + "return".len();
    let value = code[from..].trim_end().strip_suffix(';')?;
    let start = from + value.len() - value.trim_start().len();
    let name = line.text.get(start..start + value.trim().len())?;
    (is_identifier(name) && !has_result(&edited_line(line, edits)))
        .then(|| (name, from..from + value.len()))
}

/// Whether `text` returns a value.
fn has_result(text: &str) -> bool {
    operand::code(text).is_some_and(|code| {
        return_keyword(&code).is_some_and(|at| code[at + "return".len()..].trim() != ";")
    })
}

/// What is left of `name` above a byte written into it.
fn above_byte(name: &str) -> String {
    format!("({name} & 0xffffffffffffff00)")
}

/// What gives the groups of `found` their names and declares the new ones, for
/// each line of `texts`. `None` where a name finds no place for that; without
/// `strict` it is declared at its first value then, to ask for its type alone.
/// Of a variable `left` has, a value nothing reads may be declared at its own
/// line too, and the `return`s it lists lose their value.
fn changes(
    texts: &[String],
    found: &[Parts],
    names: &[Names],
    (strict, left): (bool, &Left),
) -> Option<Vec<Vec<Change>>> {
    let mut out: Vec<Vec<Change>> = vec![Vec::new(); texts.len()];
    let mut listed: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    for (part, names) in found.iter().zip(names) {
        for (line, start, group) in &part.places {
            if let Some(Some(name)) = names.get(group) {
                out[*line].push(Change {
                    start: *start,
                    end: start + part.name.len(),
                    text: name.clone(),
                });
            }
        }
        for (line, value) in left.get(&part.name).into_iter().flatten() {
            out[*line].push(Change {
                start: value.start,
                end: value.end,
                text: String::new(),
            });
        }
        let new: BTreeSet<&String> = names.values().flatten().collect();
        for name in new {
            let of = |lines: &BTreeMap<usize, Vec<usize>>| -> Vec<usize> {
                (names.iter())
                    .filter(|(_, other)| other.as_ref() == Some(name))
                    .flat_map(|(group, _)| lines.get(group).cloned().unwrap_or_default())
                    .collect()
            };
            let (sets, mut reads) = (of(&part.sets), of(&part.reads));
            let first = *sets.iter().min()?;
            if left.contains_key(&part.name) && reads.is_empty() {
                reads.push(first);
            }
            let alone = matches!(sets[..], [at] if may_declare(texts, at, &reads));
            let list = match plain_list(&texts[part.home]) {
                true => Some(part.home),
                false => leading_list(texts, part.home),
            };
            match list {
                Some(list) if !alone => listed.entry(list).or_default().push(name.clone()),
                None if !alone && strict => return None,
                _ => {
                    let start = texts[first].len() - texts[first].trim_start().len();
                    out[first].push(Change {
                        start,
                        end: start,
                        text: "uint64_t ".to_owned(),
                    });
                }
            }
        }
    }
    for (line, names) in listed {
        let end = texts[line].rfind(';')?;
        out[line].push(Change {
            start: end,
            end,
            text: format!(", {}", names.join(", ")),
        });
    }
    for changes in &mut out {
        changes.sort_by_key(|change| (change.start, change.end));
    }
    Some(out)
}

/// Whether `line` is `uint64_t v1, v2;`.
fn plain_list(line: &str) -> bool {
    (line.trim().strip_prefix("uint64_t "))
        .and_then(|rest| rest.strip_suffix(';'))
        .is_some_and(|names| {
            (names.split(", ")).all(|name| {
                name.strip_prefix('v')
                    .is_some_and(|digits| digits.parse::<u32>().is_ok())
            })
        })
}

/// The first of the declarations a body starts with, above `home`, that is a
/// [`plain_list`].
fn leading_list(texts: &[String], home: usize) -> Option<usize> {
    let header = texts[..home]
        .iter()
        .rposition(|line| line.ends_with(") {") && !line.starts_with(' '))?;
    (header + 1..home)
        .find(|&line| plain_list(&texts[line]) && texts[line].starts_with("    uint64_t"))
}

/// Whether a value of the variable `name` may be a number made of another one
/// of its values, itself or by way of other variables: neither a load nor what
/// a function of the program returned comes between.
fn made_of_itself(texts: &[String], name: &str) -> bool {
    let made: Vec<(&str, Vec<&str>)> = (texts.iter())
        .flat_map(|line| assigned(line))
        .map(|(to, value)| {
            let of = if fetched(value) {
                Vec::new()
            } else {
                named(value)
            };
            (to, of)
        })
        .collect();
    let mut from = BTreeSet::from([name]);
    loop {
        let before = from.len();
        for (to, value) in &made {
            if value.iter().any(|word| from.contains(word)) {
                if *to == name {
                    return true;
                }
                from.insert(to);
            }
        }
        if from.len() == before {
            return false;
        }
    }
}

/// The names in `text`, those of types with them.
fn named(text: &str) -> Vec<&str> {
    (text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
        .filter(|word| word.starts_with(|c: char| c.is_ascii_alphabetic()))
        .collect()
}

/// What a line gives a value, by its last name, and the rest of the line
/// behind the `=`: `v1 = 3;`, `v1 += 3;`, `if (v2) frame.slot_8 = 3;`.
fn assigned(line: &str) -> Vec<(&str, &str)> {
    (line.match_indices("= "))
        .filter_map(|(at, _)| {
            let before = &line[..at];
            let compares = before.ends_with(['=', '!', '<', '>'])
                && !before.ends_with("<<")
                && !before.ends_with(">>");
            let to = *named(before).last()?;
            let ends = before.trim_end_matches(|c: char| !c.is_ascii_alphanumeric());
            (!compares && ends.ends_with(to)).then_some((to, &line[at + 2..]))
        })
        .collect()
}

/// Whether `value` as a whole is loaded, or what a function of the program or
/// one called through a pointer returned.
fn fetched(value: &str) -> bool {
    let mut value = value.to_owned();
    while let Some(start) = value.find("/*") {
        let Some(end) = value[start..].find("*/") else {
            return false;
        };
        value.replace_range(start..start + end + 2, "");
    }
    // Past the `(` that begins it to behind its `)`.
    let past = |text: &str| -> Option<usize> {
        let mut depth = 0usize;
        for (at, c) in text.char_indices() {
            match c {
                '"' | '\'' => return None,
                '(' => depth += 1,
                ')' => {
                    depth = depth.checked_sub(1)?;
                    if depth == 0 {
                        return Some(at + 1);
                    }
                }
                _ => {}
            }
        }
        None
    };
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let mut rest = value.trim().trim_end_matches(';').trim();
    let mut loaded = false;
    loop {
        if let Some(behind) = rest.strip_prefix('*') {
            loaded = true;
            rest = behind.trim_start();
            continue;
        }
        let cast = rest
            .starts_with('(')
            .then(|| past(rest))
            .flatten()
            .filter(|&end| {
                let inside = &rest[1..end - 1];
                inside.starts_with(|c: char| c.is_ascii_alphabetic())
                    && inside.chars().all(|c| word(c) || c == ' ' || c == '*')
                    && !rest[end..].trim().is_empty()
            });
        let Some(end) = cast else { break };
        rest = rest[end..].trim_start();
    }
    let own = rest.trim_start_matches(word);
    let name = &rest[..rest.len() - own.len()];
    if name.is_empty() {
        let Some(end) = past(rest).filter(|_| rest.starts_with('(')) else {
            return false;
        };
        rest = rest[end..].trim();
        // `(*v1)(rcx)`
        return match past(rest).filter(|_| rest.starts_with('(')) {
            Some(end) => rest[end..].trim().is_empty(),
            None => rest.is_empty() && loaded,
        };
    }
    match past(own).filter(|_| own.starts_with('(')) {
        Some(end) => name.starts_with("sub_") && own[end..].trim().is_empty(),
        None => own.is_empty() && loaded,
    }
}

/// Whether the type found for the variable `name` of `texts` is that of its
/// value, by what it rests `on`: no call states another for it, and a value it
/// is given has it or a line takes it so. The function's result alone does not
/// say it, `if (v1 == 0) return v1;` returns any null as one, nor does a line
/// that a null may come to, as a null is taken for any type: where the
/// variable, what it is a copy of or a copy of it is tested, one that no test
/// of the variable says to have a value. One in no other place says it as it
/// does of a whole variable.
fn rests(texts: &[String], on: &flow::Rests, name: &str) -> bool {
    let known = || {
        let held = sources(texts, name);
        let free = !(texts.iter()).any(|line| (0..held.len()).any(|at| compared(line, &held, at)));
        (on.uses.iter()).any(|&at| free || set_at(texts, at, name))
    };
    !on.against && (on.value || on.alone || known())
}

/// `name` and what it is a copy of: other variables, and the places read for
/// it.
fn sources(texts: &[String], name: &str) -> Vec<String> {
    let mut held = vec![name.to_owned()];
    let mut next = 0;
    while let Some(name) = held.get(next).cloned() {
        next += 1;
        for line in texts {
            let text = condition(line).map_or(line.trim_start(), |(_, rest)| rest);
            let Some((to, value)) = text.split_once(" = ") else {
                continue;
            };
            let value = value.trim_end_matches(';');
            // `(struct conn *)v1`
            let bare = value.rsplit(')').next().unwrap_or(value);
            for value in [value, bare] {
                if to.rsplit([' ', '*']).next() == Some(&name)
                    && value.contains(|c: char| c.is_ascii_alphabetic())
                    && !held.iter().any(|held| held == value)
                {
                    held.push(value.to_owned());
                }
            }
        }
    }
    held
}

/// Whether `line` may test the one of `all` at `at`, a variable or what is read
/// for one, or gives it as it is to a variable besides them, which may be
/// tested instead.
fn compared(line: &str, all: &[String], at: usize) -> bool {
    let held = all[at].as_str();
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    let names = |text: &str| {
        text.match_indices(held).any(|(at, _)| {
            !text[..at].ends_with(word) && !text[at + held.len()..].starts_with(word)
        })
    };
    if !names(line) {
        return false;
    }
    let text = line.trim_start();
    let loops = ["while (", "} while (", "for (", "switch ("];
    if loops.iter().any(|start| text.starts_with(start)) {
        return true;
    }
    let (tested, rest) = condition(line).unwrap_or(("", text));
    let copied = rest.split_once(" = ").is_some_and(|(to, value)| {
        let value = value.trim_end_matches(';');
        (value == held || value.rsplit(')').next() == Some(held))
            && !(to.rsplit([' ', '*']).next()).is_some_and(|to| all.iter().any(|one| one == to))
    });
    let signs = [" ? ", " == ", " != ", "!"];
    names(tested) || copied || signs.iter().any(|sign| rest.contains(sign)) && names(rest)
}

/// Whether the tests above line `at`, or in it, say that `name` is not 0 there.
fn set_at(texts: &[String], at: usize, name: &str) -> bool {
    let depth = |line: &str| line.len() - line.trim_start().len();
    let own = condition(&texts[at]);
    if own.is_some_and(|(tested, rest)| {
        let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
        rest.split(|c| !word(c)).any(|part| part == name) && says_set(tested, name, true)
    }) {
        return true;
    }
    let sets = format!("{name} = ");
    let mut within = depth(&texts[at]);
    let mut at = at;
    while at > 0 {
        at -= 1;
        let line = texts[at].as_str();
        let here = depth(line);
        let text = line.trim_start();
        // Another value, or another way to come here.
        if text.contains(&sets) || text.ends_with(':') || !line.starts_with(' ') {
            return false;
        }
        if here > within {
            continue;
        }
        let tested = condition(line);
        if here < within {
            within = here;
            if tested.is_some_and(|(tested, rest)| rest == "{" && says_set(tested, name, true)) {
                return true;
            }
            if text == "} else {" {
                let mut above = texts[..at].iter().rev();
                let opens = above.find(|line| depth(line) == here && line.ends_with('{'));
                if opens
                    .and_then(|line| condition(line))
                    .is_some_and(|(tested, _)| says_set(tested, name, false))
                {
                    return true;
                }
            }
        } else if let Some((tested, rest)) = tested
            && leaves(rest)
            && says_set(tested, name, false)
        {
            return true;
        } else if text == "}" && at > 0 && leaves(texts[at - 1].trim_start()) {
            let mut above = texts[..at].iter().rev();
            let opens = above.find(|line| depth(line) == here);
            if opens
                .and_then(|line| condition(line))
                .is_some_and(|(tested, _)| says_set(tested, name, false))
            {
                return true;
            }
        }
    }
    false
}

/// Whether the statement `text` goes elsewhere.
fn leaves(text: &str) -> bool {
    ["return ", "return;", "goto ", "break;", "continue;"]
        .iter()
        .any(|word| text.starts_with(word))
}

/// `if (a) b;` or `if (a) {`: the condition and what follows it.
fn condition(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let line = line.strip_prefix("} else ").unwrap_or(line);
    let tested = line.strip_prefix("if (")?;
    let mut open = 1;
    let end = tested.bytes().position(|byte| {
        open += i32::from(byte == b'(') - i32::from(byte == b')');
        open == 0
    })?;
    Some((&tested[..end], tested[end + 1..].trim_start()))
}

/// Whether `name` is not 0 where `tested` came out as `held`.
fn says_set(tested: &str, name: &str, held: bool) -> bool {
    let (all, any) = if held { (" && ", "||") } else { (" || ", "&&") };
    !tested.contains(any)
        && tested.split(all).any(|one| match held {
            true => one == format!("{name} != 0") || one == name,
            false => one == format!("{name} == 0") || one.strip_prefix('!') == Some(name),
        })
}

/// `lines` with `changes` made.
fn changed(lines: &[SourceLine], changes: &[Vec<Change>]) -> Vec<SourceLine> {
    // The variable each new name was split from: its tokens are of that one
    // wherever they stand.
    let from: HashMap<&str, &Token> = (lines.iter().zip(changes))
        .flat_map(|(line, changes)| changes.iter().map(move |change| (line, change)))
        .filter_map(|(line, change)| {
            let token = (line.tokens.iter()).find(|token| {
                let start = token.start as usize;
                (start, start + usize::from(token.len)) == (change.start, change.end)
            })?;
            Some((change.text.as_str(), token))
        })
        .collect();
    (lines.iter().zip(changes))
        .map(|(line, changes)| {
            let mut out = line.clone();
            if changes.is_empty() {
                return out;
            }
            for change in changes.iter().rev() {
                out.text
                    .replace_range(change.start..change.end, &change.text);
            }
            // What is put in where a token ends is not part of it.
            let moved = |at: usize, end: bool| {
                (changes.iter())
                    .filter(|change| {
                        change.end < at || change.end == at && !(end && change.start == at)
                    })
                    .fold(at, |at, change| {
                        at + change.text.len() + change.start - change.end
                    })
            };
            for token in &mut out.tokens {
                let start = token.start as usize;
                let end = moved(start + usize::from(token.len), true);
                let start = moved(start, false);
                token.start = u32::try_from(start).unwrap_or(u32::MAX);
                token.len = u16::try_from(end.saturating_sub(start)).unwrap_or(u16::MAX);
            }
            listed_tokens(&mut out, changes, &from);
            out
        })
        .collect()
}

/// Gives the names `changes` add to the list `line` tokens like those they have
/// elsewhere (`from`).
fn listed_tokens(line: &mut SourceLine, changes: &[Change], from: &HashMap<&str, &Token>) {
    let Some(last) = changes
        .last()
        .filter(|change| change.text.starts_with(", "))
    else {
        return;
    };
    let Some(end) = line.text.rfind(';') else {
        return;
    };
    let mut at = end - last.text.len();
    for name in last.text.split(", ").skip(1) {
        at += ", ".len();
        if let Some(&token) = from.get(name) {
            let mut token = token.clone();
            token.start = u32::try_from(at).unwrap_or(u32::MAX);
            token.len = u16::try_from(name.len()).unwrap_or(u16::MAX);
            line.tokens.push(token);
        }
        at += name.len();
    }
    line.tokens.sort_by_key(|token| token.start);
}

/// `edits` of `text`, a line with `changes` made, as edits of the line before
/// them; the changes no edit covers are edits too.
fn joined(changes: &[Change], edits: &[LineEdit], text: &str) -> Vec<LineEdit> {
    if changes.is_empty() {
        return edits.to_vec();
    }
    // Where each change stands in `text`, and how far it moves what follows.
    let mut placed: Vec<(usize, usize, &Change)> = Vec::new();
    let mut gone = 0;
    let mut come = 0;
    for change in changes {
        let start = change.start + come - gone;
        placed.push((start, start + change.text.len(), change));
        come += change.text.len();
        gone += change.end - change.start;
    }
    let before = |at: usize| {
        let (mut gone, mut come) = (0, 0);
        for &(_, end, change) in placed.iter().filter(|(_, end, _)| *end <= at) {
            debug_assert!(end <= at);
            come += change.text.len();
            gone += change.end - change.start;
        }
        at + gone - come
    };
    // What touches is one edit.
    let mut spans: Vec<(usize, usize)> = (placed.iter().map(|&(start, end, _)| (start, end)))
        .chain(edits.iter().map(|edit| (edit.start, edit.end)))
        .collect();
    spans.sort_unstable();
    let mut joined: Vec<(usize, usize)> = Vec::new();
    for (start, end) in spans {
        match joined.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => joined.push((start, end)),
        }
    }
    (joined.into_iter())
        .map(|(start, end)| {
            let inside: Vec<&LineEdit> = (edits.iter())
                .filter(|edit| start <= edit.start && edit.end <= end)
                .collect();
            let of_change = placed
                .iter()
                .find(|change| start <= change.0 && change.1 <= end);
            if let ([edit], None) = (&inside[..], of_change) {
                return LineEdit {
                    start: before(start),
                    end: before(end),
                    ..(*edit).clone()
                };
            }
            let mut shown = String::new();
            let mut last = start;
            for edit in &inside {
                if edit.start < last {
                    continue;
                }
                shown.push_str(text.get(last..edit.start).unwrap_or_default());
                shown.push_str(&edit.text);
                last = edit.end;
            }
            shown.push_str(text.get(last..end).unwrap_or_default());
            // A change at the start of the span starts at its own place.
            let from = (placed.iter())
                .find(|change| change.0 == start)
                .map_or_else(|| before(start), |(.., change)| change.start);
            LineEdit {
                start: from,
                end: before(end),
                text: shown,
                kind: (inside.first()).map_or(
                    match of_change {
                        Some((.., change)) if change.text.is_empty() => "return",
                        _ => "value",
                    },
                    |edit| edit.kind,
                ),
                was: text.get(start..end).unwrap_or_default().to_owned(),
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "groups_tests.rs"]
mod tests;
