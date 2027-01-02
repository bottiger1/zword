//! A variable for each group of values that go to the same readers, and the
//! size the readers take of them (the `--readable` view).
//!
//! A register holds one value after another, and the text has one `uint64_t`
//! variable for all of them:
//!
//! ```c
//! v2 = same(a, b);
//! if ((uint32_t)v2 == 0) return 0;
//! v2 = is_open(p);
//! if ((uint8_t)v2 != 0) use(p->next);
//! ```
//!
//! [`split`] finds the assignments whose values meet at a reader, over the
//! text's own flow. Where all readers of such a group take the value at one
//! size and another group of the variable is read otherwise, the group gets
//! a variable of its own. Later passes see what is alike about it: a
//! `bool` result ([`super::truth`]), or [`settle`], which declares a
//! `uint64_t` variable every reader of which takes 32, 16 or 8 bits at that
//! size and leaves the conversions out.
//!
//! No statement moves and none goes. A variable keeps its name whole where a
//! line gives it a value in a way that is not a plain statement, where its
//! address is taken, where a reader may come to it without a value, and in
//! functions with code behind the body, which reads registers by name.

use std::collections::{BTreeMap, BTreeSet};

use super::guesses::{declaration, identifier_places};
use super::tail_copies::{declared, numbered};
use super::text_flow::{Flow, Step};
use super::truth::{Bools, gives_bool};
use super::unread_text::{address_taken, code_behind, mentions, places, sort_of};

/// Variables looked at in one function, and assignments of one.
const MOST: usize = 512;
const MOST_VALUES: usize = 200;

/// How a line names a variable, as [`sort_of`] reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Sort {
    /// `T v;`
    Declares,
    /// `v = x;`, `T v = x;`, `if (a) v = x;`: a new value, always or only
    /// where a condition holds.
    Sets {
        always: bool,
    },
    /// `v = v + 1;`
    Steps,
    Reads,
}

/// What the readers of a group take of the value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Taken {
    /// The low 32, 16 or 8 bits, as signed where every one does.
    Low { bits: u8, signed: bool },
    /// The low byte of the results of functions that return `bool`.
    Bool,
}

impl Taken {
    fn name(self) -> &'static str {
        match self {
            Self::Low { bits: 32, signed } => ["uint32_t", "int32_t"][usize::from(signed)],
            Self::Low { bits: 16, signed } => ["uint16_t", "int16_t"][usize::from(signed)],
            Self::Low { signed, .. } => ["uint8_t", "int8_t"][usize::from(signed)],
            Self::Bool => "uint8_t",
        }
    }
}

/// The conversion in front of `at`: bits and sign.
fn converted(line: &str, at: usize, length: usize) -> Option<(u8, bool)> {
    let after = &line[at + length..];
    if after.starts_with(['[', '.', '(']) || after.starts_with("->") || after.starts_with("++") {
        return None;
    }
    [
        ("(uint32_t)", (32, false)),
        ("(int32_t)", (32, true)),
        ("(uint16_t)", (16, false)),
        ("(int16_t)", (16, true)),
        ("(uint8_t)", (8, false)),
        ("(int8_t)", (8, true)),
    ]
    .into_iter()
    .find_map(|(cast, taken)| line[..at].ends_with(cast).then_some(taken))
}

/// All places of `name` in `line`, in comments too.
fn all_places(line: &str, name: &str) -> Vec<usize> {
    let whole = 0..line.len();
    identifier_places(line, name, std::slice::from_ref(&whole))
}

/// One line that names the variable.
struct Named {
    sort: Sort,
    /// Where it reads the variable, and where it gives it a value.
    reads: Vec<usize>,
    set: Option<usize>,
    /// A comment names it.
    noted: bool,
}

fn named(line: &str, name: &str) -> Option<Named> {
    let sort = sort_of(line, name)?;
    let every = all_places(line, name);
    let mut reads = places(line, name);
    let noted = every.len() != reads.len();
    let set = match sort {
        Sort::Declares => {
            reads.clear();
            None
        }
        Sort::Sets { .. } if reads.len() != 1 => return None,
        Sort::Sets { .. } | Sort::Steps => Some(reads.remove(0)),
        Sort::Reads => None,
    };
    Some(Named {
        sort,
        reads,
        set,
        noted,
    })
}

/// The groups of the values of one variable.
struct Groups {
    lines: BTreeMap<usize, Named>,
    /// The lines that set it, each with its group.
    sets: BTreeMap<usize, usize>,
    /// The group each reading line reads, where one gives it a value.
    read: BTreeMap<usize, usize>,
    /// The groups a reader of which may come to without a value.
    open: BTreeSet<usize>,
}

impl Groups {
    fn of(body: &[String], flow: &Flow, name: &str) -> Option<Self> {
        if address_taken(body, name) {
            return None;
        }
        let mut lines = BTreeMap::new();
        for (at, line) in body.iter().enumerate() {
            if mentions(line, name) {
                lines.insert(at, named(line, name)?);
            }
        }
        let sets: Vec<usize> = (lines.iter())
            .filter_map(|(&at, line)| line.set.map(|_| at))
            .collect();
        if sets.is_empty() || sets.len() > MOST_VALUES {
            return None;
        }
        // Each set is a group, joined with others where a reader sees both.
        let mut group: Vec<usize> = (0..sets.len()).collect();
        fn root(group: &[usize], mut at: usize) -> usize {
            while group[at] != at {
                at = group[at];
            }
            at
        }
        let mut read: BTreeMap<usize, usize> = BTreeMap::new();
        let reaches = |from: usize, first: bool| {
            let mut seen = Vec::new();
            let mut step = |at: usize| {
                let Some(line) = lines.get(&at) else {
                    return Step::On;
                };
                if !line.reads.is_empty() || line.noted {
                    seen.push(at);
                }
                match line.sort {
                    Sort::Sets { always: true } | Sort::Steps => Step::Stop,
                    _ => Step::On,
                }
            };
            // (The first line may be one of them.)
            if !first || matches!(step(from), Step::On) {
                flow.walk(from, step);
            }
            seen
        };
        for (index, &at) in sets.iter().enumerate() {
            for reader in reaches(at, false) {
                let own = root(&group, index);
                match read.get(&reader) {
                    Some(&other) => {
                        let other = root(&group, other);
                        group[own.max(other)] = own.min(other);
                    }
                    None => {
                        read.insert(reader, own);
                    }
                }
            }
        }
        // A reader nothing comes to says nothing of its group.
        let readers = lines
            .iter()
            .filter(|(_, line)| !line.reads.is_empty() || line.noted);
        for (at, _) in readers {
            read.get(at)?;
        }
        let read: BTreeMap<usize, usize> = (read.into_iter())
            .map(|(at, own)| (at, root(&group, own)))
            .collect();
        let open = reaches(0, true)
            .iter()
            .filter_map(|at| read.get(at).copied())
            .collect();
        let sets = (sets.iter().enumerate())
            .map(|(index, &at)| (at, root(&group, index)))
            .collect();
        Some(Self {
            lines,
            sets,
            read,
            open,
        })
    }

    /// What the readers of `group` take of its values: `None` for all of one,
    /// or not known.
    fn taken(&self, body: &[String], name: &str, group: usize, bools: &Bools) -> Option<Taken> {
        if self.open.contains(&group) {
            return None;
        }
        let mut taken: Option<(u8, bool)> = None;
        for (&at, _) in self.read.iter().filter(|&(_, &own)| own == group) {
            let line = &self.lines[&at];
            if line.noted {
                return None;
            }
            for &place in &line.reads {
                let (bits, signed) = converted(&body[at], place, name.len())?;
                taken = Some(match taken {
                    None => (bits, signed),
                    Some((known, also)) if known == bits => (bits, signed && also),
                    Some(_) => return None,
                });
            }
        }
        let (bits, signed) = taken?;
        let all_bool = bits == 8
            && self
                .sets
                .iter()
                .filter(|&(_, &own)| own == group)
                .all(|(&at, _)| {
                    let set = self.lines[&at].set.unwrap_or(0);
                    gives_bool(&body[at], set + name.len() + " = ".len(), bools)
                });
        Some(match all_bool {
            true => Taken::Bool,
            false => Taken::Low { bits, signed },
        })
    }
}

/// The body of the function `lines` where nothing behind it reads its
/// variables.
fn body(lines: &[String]) -> Option<std::ops::Range<usize>> {
    let at = declaration(lines)?;
    let end = at + 1 + lines[at + 1..].iter().position(|line| line == "}")?;
    (!code_behind(&lines[end + 1..])).then_some(at + 1..end)
}

/// The variables of `body` that one line declares `uint64_t`, with that line.
fn wide(body: &[String], header: &str) -> Vec<(String, usize)> {
    let mut found: BTreeMap<String, Vec<(usize, bool)>> = BTreeMap::new();
    for (at, line) in body.iter().enumerate() {
        for name in declared(line) {
            let plain = line.trim_start().strip_prefix("uint64_t ");
            let plain = plain.is_some_and(|rest| {
                rest.starts_with(|c: char| c.is_ascii_alphabetic())
                    && (rest.contains(" = ") || !rest.contains(['*', '[', '(']))
            });
            found.entry(name).or_default().push((at, plain));
        }
    }
    found
        .into_iter()
        .filter(|(name, _)| numbered(name) && !mentions(header, name))
        .filter_map(|(name, lines)| match lines[..] {
            [(at, true)] => Some((name, at)),
            _ => None,
        })
        .take(MOST)
        .collect()
}

/// Whether the declaration `line` gives no value.
fn given_none(line: &str) -> bool {
    !line.contains('=')
}

/// Take `name` out of the line `at` of `body`, which declares it without a
/// value. Whether the line is gone.
fn undeclare(body: &mut Vec<String>, at: usize, name: &str) -> bool {
    let mut names = declared(&body[at]);
    names.retain(|other| other != name);
    if names.is_empty() {
        body.remove(at);
        return true;
    }
    let indent = body[at].len() - body[at].trim_start().len();
    body[at] = format!("{}uint64_t {};", " ".repeat(indent), names.join(", "));
    false
}

/// Whether the one statement `at` of `body` that sets a variable may declare
/// it: every line of `used`, all that name it, stands behind it in its block.
fn declares_for(body: &[String], at: usize, used: &[usize]) -> bool {
    let depth = |line: &str| line.len() - line.trim_start().len();
    let own = depth(&body[at]);
    let Some(&last) = used.iter().max() else {
        return false;
    };
    // Behind a label a declaration is no statement in C.
    let labelled = at > 0 && body[at - 1].trim_end().ends_with(':');
    !labelled
        && used.iter().all(|&line| line >= at)
        && body[at + 1..=last].iter().all(|line| {
            line.trim().is_empty()
                || depth(line) >= own
                    && !(depth(line) == own && line.trim_start().starts_with("} else"))
                    && !line.trim_end().ends_with(':')
        })
}

/// The groups of values of one variable that one line declares `uint64_t`, in
/// the lines of a whole function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Parts {
    pub name: String,
    /// The line that declares it, and the group of the value it gives there.
    pub home: usize,
    pub given: Option<usize>,
    /// Where each line names it but for `home` without a value, with the
    /// group: line, first byte, group.
    pub places: Vec<(usize, usize, usize)>,
    /// The lines that give a value of each group, and those that read one.
    pub sets: BTreeMap<usize, Vec<usize>>,
    pub reads: BTreeMap<usize, Vec<usize>>,
}

/// The `uint64_t` variables of the function `lines` whose values fall into two
/// groups or more that no reader sees both of. One a reader of which may come
/// to without a value is none of them.
pub(crate) fn parts(lines: &[String]) -> Vec<Parts> {
    let Some(range) = body(lines) else {
        return Vec::new();
    };
    let start = range.start;
    let header = &lines[start - 1];
    let text = &lines[range];
    let candidates: Vec<(String, usize)> = (wide(text, header).into_iter())
        .filter(|(name, _)| {
            let sets = format!("{name} = ");
            text.iter().filter(|line| line.contains(&sets)).count() > 1
                && !lines[..start].iter().any(|line| mentions(line, name))
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let Some(flow) = Flow::of(text) else {
        return Vec::new();
    };
    (candidates.into_iter())
        .filter_map(|(name, home)| {
            let groups = Groups::of(text, &flow, &name)?;
            let kinds: BTreeSet<usize> = groups.sets.values().copied().collect();
            if kinds.len() < 2 || !groups.open.is_empty() {
                return None;
            }
            let mut parts = Parts {
                name,
                home: start + home,
                given: groups.sets.get(&home).copied(),
                places: Vec::new(),
                sets: BTreeMap::new(),
                reads: BTreeMap::new(),
            };
            for (&at, line) in &groups.lines {
                // A note beside a new value: of which it speaks is not said.
                if line.noted && line.set.is_some() {
                    return None;
                }
                if let Some(place) = line.set {
                    let group = groups.sets[&at];
                    parts.places.push((start + at, place, group));
                    parts.sets.entry(group).or_default().push(start + at);
                }
                let Some(&group) = groups.read.get(&at) else {
                    continue;
                };
                let read = match line.noted {
                    true => all_places(&text[at], &parts.name),
                    false => line.reads.clone(),
                };
                let read = read.into_iter().map(|place| (start + at, place, group));
                parts.places.extend(read);
                parts.reads.entry(group).or_default().push(start + at);
            }
            parts.places.sort_unstable();
            Some(parts)
        })
        .collect()
}

/// Whether the one statement `at` of the function `lines` that sets a variable
/// may declare it ([`declares_for`]), where no jump goes past it to a line
/// behind it in its block, which C++ refuses.
pub(crate) fn may_declare(lines: &[String], at: usize, used: &[usize]) -> bool {
    let depth = |line: &str| line.len() - line.trim_start().len();
    let own = depth(&lines[at]);
    let rest = (lines[at + 1..].iter()).take_while(|line| {
        line.trim().is_empty()
            || depth(line) >= own
            || line.trim_end().ends_with(':') && !line.starts_with('}')
    });
    lines[at].trim_end().ends_with(';')
        && !lines[at].trim_start().starts_with("if ")
        && declares_for(lines, at, used)
        && !rest.into_iter().any(|line| {
            let line = super::text_flow::code(line);
            line.ends_with(':')
        })
}

/// Give each group of values of a variable that its readers take at a size of
/// their own a variable, where others are read otherwise.
pub(super) fn split(lines: &mut Vec<String>, bools: &Bools) {
    let Some(range) = body(lines) else {
        return;
    };
    let header = lines[range.start - 1].clone();
    let mut text: Vec<String> = lines[range.clone()].to_vec();
    let candidates: Vec<String> = (wide(&text, &header).into_iter())
        .map(|(name, _)| name)
        .filter(|name| {
            let sets = format!("{name} = ");
            (text.iter()).filter(|line| line.contains(&sets)).count() > 1
        })
        .collect();
    if candidates.is_empty() {
        return;
    }
    let mut next = 1
        + (lines.iter())
            .flat_map(|line| line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')))
            .filter_map(|word| word.strip_prefix('v')?.parse::<u32>().ok())
            .max()
            .unwrap_or(0);
    let mut any = false;
    for name in candidates {
        let Some(flow) = Flow::of(&text) else {
            break;
        };
        any |= split_one(&mut text, &flow, (&name, &header), bools, &mut next);
    }
    if any {
        lines.splice(range, text);
    }
}

fn split_one(
    text: &mut Vec<String>,
    flow: &Flow,
    (name, header): (&str, &str),
    bools: &Bools,
    next: &mut u32,
) -> bool {
    let Some(groups) = Groups::of(text, flow, name) else {
        return false;
    };
    let Some((_, home)) = (wide(text, header).into_iter()).find(|(other, _)| other == name) else {
        return false;
    };
    // The groups by what their readers take; those without a reader go with
    // the ones that take all.
    let mut kinds: BTreeMap<Option<Taken>, BTreeSet<usize>> = BTreeMap::new();
    for &group in groups.sets.values() {
        kinds
            .entry(groups.taken(text, name, group, bools))
            .or_default()
            .insert(group);
    }
    if kinds.len() < 2 {
        // `bool`s alone: a declaration of its own, as `truth` reads them.
        let alone = kinds.contains_key(&Some(Taken::Bool)) && declared(&text[home]).len() > 1;
        if alone && given_none(&text[home]) {
            undeclare(text, home, name);
            text.insert(home, format!("    uint64_t {name};"));
        }
        return alone;
    }
    let first = kinds.keys().next().copied();
    kinds.retain(|kind, _| Some(*kind) != first);
    let given_home = groups.sets.get(&home).copied();
    let mut home_free = false;
    // The declarations to add at the start of the body.
    let mut above: Vec<String> = Vec::new();
    let mut own_lines: BTreeSet<usize> = BTreeSet::new();
    let rename = |line: &mut String, places: &[usize], new: &str| {
        for &place in places.iter().rev() {
            line.replace_range(place..place + name.len(), new);
        }
    };
    let mut edits: BTreeMap<usize, Vec<(Vec<usize>, String)>> = BTreeMap::new();
    let mut declare: Vec<(usize, String)> = Vec::new();
    for members in kinds.values() {
        let new = format!("v{next}");
        *next += 1;
        let sets: Vec<usize> = (groups.sets.iter())
            .filter(|(_, group)| members.contains(group))
            .map(|(&at, _)| at)
            .collect();
        let reads: Vec<usize> = (groups.read.iter())
            .filter(|(_, group)| members.contains(group))
            .map(|(&at, _)| at)
            .collect();
        for &at in &sets {
            if let Some(place) = groups.lines[&at].set {
                edits
                    .entry(at)
                    .or_default()
                    .push((vec![place], new.clone()));
            }
        }
        for &at in &reads {
            let places = groups.lines[&at].reads.clone();
            edits.entry(at).or_default().push((places, new.clone()));
        }
        own_lines.extend(&sets);
        if given_home.is_some_and(|group| members.contains(&group)) {
            // `uint64_t v2 = f();` declares the new one.
            home_free = true;
        } else if let [at] = sets[..]
            && matches!(groups.lines[&at].sort, Sort::Sets { always: true })
            && declares_for(text, at, &reads)
        {
            declare.push((at, new));
        } else {
            above.push(new);
        }
    }
    for (at, mut changes) in edits {
        // From the last place on.
        changes.sort_by_key(|(places, _)| std::cmp::Reverse(places.first().copied()));
        for (places, new) in changes {
            rename(&mut text[at], &places, &new);
        }
    }
    for (at, _) in declare {
        let depth = text[at].len() - text[at].trim_start().len();
        text[at].insert_str(depth, "uint64_t ");
    }
    if home_free {
        // What is left of the old name is declared by itself.
        let left: Vec<usize> = (groups.sets.keys())
            .filter(|at| !own_lines.contains(at))
            .copied()
            .collect();
        let reads: Vec<usize> = (groups.read.iter())
            .filter(|(_, group)| !kinds.values().any(|members| members.contains(group)))
            .map(|(&at, _)| at)
            .collect();
        if let [at] = left[..]
            && matches!(groups.lines[&at].sort, Sort::Sets { always: true })
            && declares_for(text, at, &reads)
        {
            let depth = text[at].len() - text[at].trim_start().len();
            text[at].insert_str(depth, "uint64_t ");
        } else {
            above.push(name.to_owned());
        }
    } else if given_home.is_none()
        && let Some(names) = above.is_empty().then(|| declared(&text[home]))
        && names.contains(&name.to_owned())
    {
        // `uint64_t v2;` above: what is left may be one statement.
        let left: Vec<usize> = (groups.sets.keys())
            .filter(|at| !own_lines.contains(at))
            .copied()
            .collect();
        let reads: Vec<usize> = (groups.read.iter())
            .filter(|(_, group)| !kinds.values().any(|members| members.contains(group)))
            .map(|(&at, _)| at)
            .collect();
        if let [at] = left[..]
            && matches!(groups.lines[&at].sort, Sort::Sets { always: true })
            && declares_for(text, at, &reads)
        {
            let depth = text[at].len() - text[at].trim_start().len();
            text[at].insert_str(depth, "uint64_t ");
            undeclare(text, home, name);
        }
    }
    // Each by itself, as `truth` reads declarations.
    let above = above.iter().map(|name| format!("    uint64_t {name};"));
    text.splice(0..0, above);
    true
}

/// Declare the `uint64_t` variables whose readers all take the low 32, 16 or 8
/// bits at that size, without the conversions.
pub(super) fn settle(lines: &mut Vec<String>) {
    let Some(range) = body(lines) else {
        return;
    };
    let header = lines[range.start - 1].clone();
    let mut text: Vec<String> = lines[range.clone()].to_vec();
    let Some(flow) = Flow::of(&text) else {
        return;
    };
    let none = Bools::default();
    let mut own: Vec<(String, Taken)> = Vec::new();
    for (name, _) in wide(&text, &header) {
        let Some(groups) = Groups::of(&text, &flow, &name) else {
            continue;
        };
        let kinds: BTreeSet<Option<Taken>> = (groups.sets.values())
            .map(|&group| groups.taken(&text, &name, group, &none))
            .collect();
        let Some(Some(taken)) = kinds.first().copied().filter(|_| kinds.len() == 1) else {
            continue;
        };
        own.push((name, taken));
    }
    if own.is_empty() {
        return;
    }
    for (name, taken) in own {
        let cast = format!("({})", taken.name());
        for line in &mut text {
            for place in places(line, &name).into_iter().rev() {
                if line[..place].ends_with(&cast) {
                    line.replace_range(place - cast.len()..place, "");
                }
            }
        }
        let Some(at) = (text.iter()).position(|line| declared(line).contains(&name)) else {
            continue;
        };
        let ty = taken.name();
        let depth = text[at].len() - text[at].trim_start().len();
        if text[at].contains(" = ") {
            text[at].replace_range(depth..depth + "uint64_t".len(), ty);
            continue;
        }
        let gone = undeclare(&mut text, at, &name);
        let same = format!("{}{ty} ", " ".repeat(depth));
        let beside = text.iter_mut().find(|line| {
            line.starts_with(&same) && line.ends_with(';') && !line.contains(['=', '*', '[', '('])
        });
        match beside {
            Some(line) => {
                let end = line.len() - 1;
                line.insert_str(end, &format!(", {name}"));
            }
            None => text.insert(at + usize::from(!gone), format!("{same}{name};")),
        }
    }
    lines.splice(range, text);
}

#[cfg(test)]
#[path = "value_groups_tests.rs"]
mod tests;
