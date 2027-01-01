//! An arm or an end that stands at several places of the text stands there
//! once (the `--readable` view, [`super::guesses`]).
//!
//! The layout copies a short tail to the places that run it, so that the text
//! needs no `goto`. Where the copies are the arms of tests that follow each
//! other, one condition leads to the one copy ([`equal_arms`]); where every
//! way through an `if` ends in the copy, it goes behind the `if`
//! ([`shared_end`], [`exit_behind`]):
//!
//! ```c
//! if (a) { X } else { if (b) { X } else { Y } }     if (a || b) { X } else { Y }
//! if (a) { if (b) { Y } else { X } } else { X }     if (a && b) { Y } else { X }
//! if (a) { A; T } else { B; T }                     if (a) { A } else { B } T
//! if (a) { A; T return; } B; T return;              if (a) { A } else { B } T return;
//! ```
//!
//! Every path makes the tests it made and then runs the statements it ran, in
//! the same order. Copies are equal line by line, remarks included, and each
//! name in them is the same variable at both places. One with a label is left
//! alone: a jump may come to it.
//!
//! What stands between two tests may be one assignment, which then is a part
//! of the second: `if (a || (v = e) != 0)`. More than one may where all but
//! one are read by the next statement alone ([`one_value`]).
//! `if (a) { if (b) { X } }` is `if (a && b) { X }` ([`nested`]).
//!
//! A loop whose test stands twice ([`super::loop_guards`]), or in it as its
//! first statement, has it in its head ([`early_tests`]).

use std::collections::{BTreeMap, BTreeSet};

use crate::types::register_locals::all_writes;

use super::call_pads::{self, Calls};
use super::guesses::{code_ranges, declaration, identifier_places};
use super::jump_tests::{
    COMPARES, Given, Join, assigned, beside, both, compared, condition, converted, find_ifs,
    inside, is_type, kind_of, made, one as operand, opposed,
};
use super::loop_guards;
use super::region_marks;
use super::tail_copies::{
    Item, Kind, MAX_LINES, Path, declared, declares, leaves, list_at, list_at_mut, lists, mentions,
    numbered, one_statement, printed, remark, seen, tree_of,
};
use super::tests_again;
use super::truth::Bools;
use super::unread_text::parameter_names;

/// Copies taken out of one function.
const MAX_ROUNDS: usize = 256;
/// Bytes a joined condition may have, and more for each line of the copy that
/// goes with it, up to so many lines.
const CONDITION: usize = 160;
const CONDITION_PER_LINE: usize = 20;
const CONDITION_LINES: usize = 10;
/// Lines of a tail for which the code before it goes one level in, and how
/// many of those for each line of the tail.
const LONG_TAIL: usize = 3;
/// Lines a shorter tail needs, and how many lines may move then.
const SHORT_TAIL: usize = 2;
const SHORT_TAIL_MOVES: usize = 3;
const MOVED_PER_LINE: usize = 6;
/// Assignments looked at in front of one test.
const MOST_VALUES: usize = 4;
/// What a remark behind the brace of a head starts with while the text is a
/// tree.
const HELD: &str = " /*\u{1}";

/// [`apply`] of a text whose calls are all alike for an exception.
#[cfg(test)]
pub(super) fn apply_alike(lines: &mut Vec<String>, bools: &Bools) -> BTreeMap<String, usize> {
    apply(lines, bools, &Calls::Alike)
}

/// Print equal arms and ends of the function `lines` once. How often each
/// variable was given a value in the copies that went.
/// `calls` says which calls of the text are alike for an exception.
pub(super) fn apply(
    lines: &mut Vec<String>,
    bools: &Bools,
    calls: &Calls,
) -> BTreeMap<String, usize> {
    let none = BTreeMap::new();
    if lines.len() > MAX_LINES
        || !lines.iter().any(|line| line.contains("if ("))
        || (lines.iter()).any(|line| line.contains('\u{1}') || call_pads::marked(line))
    {
        return none;
    }
    let Some(at) = declaration(lines) else {
        return none;
    };
    let Some(end) = lines[at..].iter().position(|line| line == "}") else {
        return none;
    };
    let behind = lines.split_off(at + end + 1);
    let writes = body(lines, at, &behind, bools, calls);
    lines.extend(behind);
    writes
}

/// [`apply`] for the function that starts at `at` and ends the text `lines`;
/// `behind` is the text of its landing pads.
fn body(
    lines: &mut Vec<String>,
    at: usize,
    behind: &[String],
    bools: &Bools,
    calls: &Calls,
) -> BTreeMap<String, usize> {
    let none = BTreeMap::new();
    let mut held: Vec<String> = lines[at..].to_vec();
    for line in &mut held[1..] {
        hold(line);
    }
    if !calls.mark(&mut held[1..], !behind.is_empty()) || !region_marks::mark(&mut held[1..]) {
        return none;
    }
    let Some(mut tree) = tree_of(&held[0], &held[1..]) else {
        return none;
    };
    let own = parameter_names(&held[0]);
    if names_an_object(&tree, &own) {
        return none;
    }
    let Some(shared) = Shared::of(&tree, &own, behind) else {
        return none;
    };
    let first = super::jump_tests::joined_late(&mut tree, &own, bools);
    let function = Function {
        header: &held[0],
        own: &own,
        shared: &shared,
    };
    let before = tree.clone();
    let blocks = super::once_blocks::apply(&mut tree, &own, bools);
    let mut changed = joined(&mut tree, &function, bools);
    if blocks {
        // What follows may print an end of the new text again.
        let mut kept = before;
        let ends = joined(&mut kept, &function, bools);
        if super::once_blocks::grown(&kept, &tree) {
            (tree, changed) = (kept, ends);
        } else {
            changed = true;
        }
    }
    let mut last = super::jump_tests::joined_late(&mut tree, &own, bools);
    last |= super::loop_heads::apply(&mut tree, &own, bools);
    if last {
        chain(&mut tree);
    }
    changed |= first || last;
    if !changed || !region_marks::held(&tree) {
        return none;
    }
    let mut body = printed(&tree);
    body.push("}".to_owned());
    for line in &mut body {
        release(line);
        call_pads::unmark(line);
        region_marks::unmark(line);
    }
    if !shared.kept(&lines[at + 1..], &body) {
        return none;
    }
    let mut writes = all_writes(&lines[at..]);
    lines.truncate(at + 1);
    lines.extend(body);
    for (name, left) in all_writes(&lines[at..]) {
        if let Some(count) = writes.get_mut(&name) {
            *count = count.saturating_sub(left);
        }
    }
    writes
}

/// Whether `tree` names an object of the program as the printer names a
/// variable, `v3`: it declares none of that name, but for an `extern` line,
/// and it is no parameter of `own`. A call may change such an object, where
/// the rules here take a `v3` for a variable of the function.
fn names_an_object(tree: &[Item], own: &[String]) -> bool {
    let (mut read, mut made) = (Vec::new(), Vec::new());
    mentions(tree, &mut read, &mut made);
    read.retain(|name| numbered(name) && !own.contains(name));
    if read.is_empty() {
        return false;
    }
    let mut objects = Vec::new();
    for line in printed(tree) {
        match line.trim_start().strip_prefix("extern ") {
            Some(object) => objects.extend(declared(object)),
            // (`for (int32_t v1 = 0; ...`)
            None => {
                made.extend(declared(&line));
                made.extend(numbered_last(line.trim_start()).map(str::to_owned));
            }
        }
    }
    let made: BTreeSet<String> = made.into_iter().collect();
    (read.iter()).any(|name| !made.contains(name) || objects.contains(name))
}

/// What the texts behind a function, its landing pads, name of it. They run in
/// its frame when an exception leaves it, and read what the call that threw
/// left in a variable.
#[derive(Default)]
pub(super) struct Shared {
    names: BTreeSet<String>,
}

fn words(line: &str) -> impl Iterator<Item = &str> {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
}

impl Shared {
    /// The variables of `tree`, and the parameters of `own` that it writes,
    /// that the texts `behind` it name; none where they name a label of it.
    /// A `v1` that such a text declares itself is another variable; a
    /// `local_40` of both is one place of the frame.
    pub(super) fn of(tree: &[Item], own: &[String], behind: &[String]) -> Option<Self> {
        let mut shared = Self::default();
        if behind.is_empty() {
            return Some(shared);
        }
        let mut names = BTreeSet::new();
        let mut places = Vec::new();
        super::tail_copies::names(tree, &mut places);
        // (`__continue_in_body(0x1240);` goes to `L_1240:`.)
        let addresses: Vec<String> = (places.iter())
            .filter_map(|label| Some(format!("0x{}", label.strip_prefix("L_")?)))
            .collect();
        places.extend(addresses);
        for line in printed(tree) {
            names.extend(
                (own.iter())
                    .filter(|name| tests_again::writes(&line, name))
                    .cloned(),
            );
            if !line.trim_start().starts_with("extern ") {
                names.extend(declared_in(&line));
            }
        }
        // What the routine at hand declares, and how far in.
        let mut made: Vec<(String, usize)> = Vec::new();
        for line in behind {
            let depth = line.len() - line.trim_start().len();
            if !line.is_empty() {
                made.retain(|(_, declared)| *declared <= depth);
            }
            if depth > 0 {
                made.extend(declared_in(line).map(|name| (name, depth)));
            }
            // (In a remark too.)
            for word in words(line) {
                if places.iter().any(|place| place == word) {
                    return None;
                }
                if names.contains(word)
                    && (!numbered(word) || !made.iter().any(|(name, _)| name == word))
                {
                    shared.names.insert(word.to_owned());
                }
            }
        }
        Some(shared)
    }

    /// Whether the head of the loop that ends `list`, or what stands in front
    /// of it, names such a variable.
    fn named_in_front(&self, list: &[Item]) -> bool {
        let Some((Item::Block { head, .. }, starts)) = list.split_last() else {
            return false;
        };
        let starts = printed(starts);
        (starts.iter().map(String::as_str).chain([head.as_str()]))
            .any(|line| words(line).any(|word| self.names.contains(word)))
    }

    /// Whether each line that names such a variable stands in the text `new`
    /// as often as in `old`. Statements keep their order on every path, so
    /// the variables then hold at each call what they held.
    pub(super) fn kept(&self, old: &[String], new: &[String]) -> bool {
        let naming = |lines: &[String]| {
            let mut found: Vec<String> = (lines.iter())
                .map(|line| line.trim())
                .filter(|line| words(line).any(|word| self.names.contains(word)))
                .map(str::to_owned)
                .collect();
            found.sort_unstable();
            found
        };
        self.names.is_empty() || naming(old) == naming(new)
    }
}

/// The variables that a line declares, whatever their types are.
fn declared_in(line: &str) -> impl Iterator<Item = String> {
    let numbered = numbered_last(line.trim_start()).map(str::to_owned);
    declared(line).into_iter().chain(numbered)
}

/// The `v1` and `v2` of `T *v1, *v2;` or `T v1 = e;` whatever the type `T`
/// is: `struct node<map<int, bool (__cdecl*)(int const &)> > *v1`. Also the
/// `v1` of a pointer to a function.
fn numbered_last(line: &str) -> impl Iterator<Item = &str> {
    const STATEMENTS: [&str; 6] = ["return", "goto", "delete", "throw", "else", "case"];
    let end = line.find(" = ").or_else(|| line.find(';')).unwrap_or(0);
    let head = &line[..end];
    let first = head.split(' ').next().unwrap_or_default();
    let mut names = Vec::new();
    let mut typed = false;
    // `char *(__cdecl *v1)(long)`
    let pointer = head.split_once(")(").and_then(|(before, _)| {
        let (before, name) = before.rsplit_once('*')?;
        let (kind, convention) = before.rsplit_once('(')?;
        let plain = convention
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b' '));
        (numbered(name) && plain && kind.ends_with([' ', '*']) && !kind.contains('='))
            .then_some(name)
    });
    if let Some(name) = pointer {
        names.push(name);
        typed = true;
    }
    for part in head.rsplit(", ").filter(|_| pointer.is_none()) {
        let at = part.rfind(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        let (before, name) = part.split_at(at.map_or(0, |at| at + 1));
        if !numbered(name) {
            break;
        }
        names.push(name);
        let before = before.trim_end_matches(['*', ' ', '&']);
        if !before.is_empty() {
            // (`v1 += v2;` has no type there.)
            typed = before.ends_with(|c: char| c == '>' || c == '_' || c.is_ascii_alphanumeric());
            break;
        }
    }
    if !typed || STATEMENTS.contains(&first) || first.starts_with(['(', '*']) {
        names.clear();
    }
    names.into_iter()
}

/// What is known of the function beside its statements.
struct Function<'a> {
    header: &'a str,
    /// The names of its parameters.
    own: &'a [String],
    shared: &'a Shared,
}

/// Join equal arms and ends of `tree`. False: there are none.
fn joined(tree: &mut Vec<Item>, function: &Function<'_>, bools: &Bools) -> bool {
    let mut changed = false;
    for _ in 0..MAX_ROUNDS {
        let mut ifs = Vec::new();
        find_ifs(tree, &mut Vec::new(), &mut ifs);
        // The inmost first.
        let next = ifs.iter().rev().find_map(|(path, index)| {
            let rules = [equal_arms, shared_end, exit_behind, nested];
            rules.iter().find_map(|rule| {
                rule(tree, path, *index, bools).filter(|next| region_marks::held(next))
            })
        });
        if let Some(next) = next {
            *tree = next;
            changed = true;
            continue;
        }
        // Where no copy is left to join: all at once, as each leaves the
        // places of the ones in front of it, but for what it declares above.
        let (mut split, mut above) = (false, 0);
        for (path, index) in ifs.iter().rev() {
            let (mut path, mut index) = (path.clone(), *index);
            match path.first_mut() {
                Some((first, _)) => *first += above,
                None => index += above,
            }
            if let Some((next, more)) = tests_again::split(tree, &path, index, function.own, bools)
            {
                *tree = next;
                above += more;
                split = true;
            }
        }
        if !split {
            break;
        }
        changed = true;
    }
    changed |= early_tests(tree, &mut Vec::new(), function, bools);
    if changed {
        chain(tree);
    }
    changed
}

/// `if (c) {  // r` as `if (c) /* r */ {`: a head the tree knows.
fn hold(line: &mut String) {
    let ranges = code_ranges(line);
    let Some(code) = ranges.last() else {
        return;
    };
    let (code, rest) = line.split_at(code.end);
    if let Some(head) = code.strip_suffix(" {  ")
        && let Some(text) = rest.strip_prefix("//")
        && !text.contains("*/")
    {
        *line = format!("{head}{HELD}{text}*/ {{");
    }
}

fn release(line: &mut String) {
    if let Some((head, rest)) = line.split_once(HELD)
        && let Some(text) = rest.strip_suffix("*/ {")
    {
        *line = format!("{head} {{  //{text}");
    }
}

/// The condition of a head and its remark.
pub(super) fn tested(head: &str) -> Option<(&str, &str)> {
    let (head, note) = match head.split_once(HELD) {
        Some((head, note)) => (head, note.strip_suffix("*/")?),
        None => (head, ""),
    };
    Some((condition(head)?, note))
}

/// What stands behind a head for the remarks `notes` of what it tests.
pub(super) fn notes(notes: &[&str]) -> String {
    let mut text = String::new();
    for (at, note) in notes.iter().enumerate() {
        if !note.is_empty() && !notes[..at].contains(note) {
            if !text.is_empty() {
                text.push(';');
            }
            text.push_str(note);
        }
    }
    match text.as_str() {
        "" => text,
        _ => format!("{HELD}{text}*/"),
    }
}

/// `if (c) { do { S } while (c); }`, also with the start of a counter in front
/// of the loop ([`loop_guards`]), and `while (true) { if (!c) break; S }` as
/// `while (c) { S }`. Whether any was in `list`, which stands at `path`.
///
/// Each way runs `c` once before each `S` and once before control leaves, a
/// call or an assignment in it too, and `continue` goes to it.
fn early_tests(
    tree: &mut Vec<Item>,
    path: &mut Path,
    function: &Function<'_>,
    bools: &Bools,
) -> bool {
    let mut changed = false;
    let mut index = 0;
    while index < list_at(tree, path).len() {
        let guarded = loop_guards::apart(&loop_guards::Place {
            tree,
            path,
            index,
            header: function.header,
        })
        .filter(|next| !function.shared.named_in_front(next));
        let next = guarded.or_else(|| Some(vec![tested_first(tree, path, index, bools)?]));
        if let Some(next) = next
            && let Some(list) = list_at_mut(tree, path)
        {
            // (`else if` that is no `if` any more is one in the `else`.)
            let loop_ = index + next.len() - 1;
            list.splice(index..=index, next);
            index = loop_;
            changed = true;
        }
        for slot in 0..lists(&list_at(tree, path)[index]).len() {
            path.push((index, slot));
            changed |= early_tests(tree, path, function, bools);
            path.pop();
        }
        index += 1;
    }
    changed
}

fn tested_first(tree: &Vec<Item>, path: &Path, index: usize, bools: &Bools) -> Option<Item> {
    let Item::Block {
        kind: Kind::Loop,
        head,
        body,
        close,
    } = &list_at(tree, path)[index]
    else {
        return None;
    };
    let [
        Item::If {
            head: test,
            then_,
            else_: None,
            ..
        },
        rest @ ..,
    ] = body.as_slice()
    else {
        return None;
    };
    if head != "while (true)" || rest.is_empty() || *then_ != [Item::Line("break;".to_owned())] {
        return None;
    }
    let test = opposed(condition(test)?, &|name| {
        kind_of(tree, path, index, name, Some(bools))
    })?;
    Some(Item::Block {
        kind: Kind::Loop,
        head: format!("while ({})", condition(&test)?),
        body: rest.to_vec(),
        close: close.clone(),
    })
}

/// `else { if (a) .. }` as `else if (a) ..`.
pub(super) fn chain(list: &mut [Item]) {
    for item in list {
        match item {
            Item::If { then_, else_, .. } => {
                chain(then_);
                let Some(else_) = else_ else {
                    continue;
                };
                chain(else_);
                if let [Item::If { chained, short, .. }] = else_.as_mut_slice() {
                    (*chained, *short) = (true, false);
                }
            }
            Item::Block { body, .. } => chain(body),
            _ => {}
        }
    }
}

/// Whether two lists print the same lines.
fn equal(one: &[Item], other: &[Item]) -> bool {
    one.len() == other.len()
        && one.iter().zip(other).all(|pair| match pair {
            (
                Item::If {
                    head, then_, else_, ..
                },
                Item::If {
                    head: other_head,
                    then_: other_then,
                    else_: other_else,
                    ..
                },
            ) => {
                head == other_head
                    && equal(then_, other_then)
                    && match (else_, other_else) {
                        (None, None) => true,
                        (Some(one), Some(other)) => equal(one, other),
                        _ => false,
                    }
            }
            (
                Item::Block {
                    head, body, close, ..
                },
                Item::Block {
                    head: other_head,
                    body: other_body,
                    close: other_close,
                    ..
                },
            ) => head == other_head && close == other_close && equal(body, other_body),
            (one, other) => one == other,
        })
}

fn labelled(list: &[Item]) -> bool {
    list.iter().any(|item| {
        matches!(item, Item::Label(_)) || lists(item).into_iter().any(|inner| labelled(inner))
    })
}

/// A list of the tree, and the index of an item in it.
pub(super) type Place<'a> = (&'a [(usize, usize)], usize);

/// Whether the lists `one` and `other` at two places are copies of each other:
/// the same lines, and so none with a label, which stands once. `apart` are the
/// names that are not the same variable at both.
pub(super) fn copies(
    tree: &Vec<Item>,
    (one, here): (&[Item], Place<'_>),
    (other, there): (&[Item], Place<'_>),
    apart: &mut Vec<String>,
) -> bool {
    if !equal(one, other)
        || one.iter().all(remark)
        || one.iter().any(|item| matches!(item, Item::Case(_)))
    {
        return false;
    }
    let (mut read, mut made) = (Vec::new(), Vec::new());
    mentions(one, &mut read, &mut made);
    read.sort_unstable();
    read.dedup();
    read.retain(|name| !made.contains(name));
    for name in read {
        let (at, to) = (
            seen(tree, here.0, here.1, &name),
            seen(tree, there.0, there.1, &name),
        );
        if at != to {
            apart.push(name);
        }
    }
    true
}

fn inner(path: &[(usize, usize)], index: usize, slot: usize) -> Path {
    let mut path = path.to_vec();
    path.push((index, slot));
    path
}

const NONE: &Vec<Item> = &Vec::new();

/// What a list starts with: an assignment or nothing, its remark, and the
/// index of the `if` behind it.
fn second(list: &[Item]) -> Option<(Option<Given<'_>>, &str, usize)> {
    match list {
        [Item::If { .. }, ..] => Some((None, "", 0)),
        [Item::Line(text), Item::If { .. }, ..] => {
            let end = code_ranges(text).last()?.end;
            let (text, note) = match text[end..].strip_prefix("//") {
                Some(note) => (text[..end].trim_end(), note),
                None => (text.as_str(), ""),
            };
            Some((Some(assigned(text)?), note, 1))
        }
        _ => None,
    }
}

/// The copy, its slot and whether it runs where the first test holds; the list
/// with the second test, its path and the index it starts at.
type Way<'a> = (&'a [Item], usize, bool, &'a [Item], Path, usize);

/// `if (a) { X } else { v = e; if (b) { X } else { Y } }` and the forms with
/// the arms the other way round, and `if (a) { X } if (b) { X } else { Y }`
/// where control never runs off the end of `X`.
fn equal_arms(tree: &Vec<Item>, path: &Path, index: usize, bools: &Bools) -> Option<Vec<Item>> {
    let list = list_at(tree, path);
    let Item::If {
        head,
        then_,
        else_,
        chained,
        ..
    } = &list[index]
    else {
        return None;
    };
    let (first, first_note) = tested(head)?;
    let mut ways: Vec<Way<'_>> = Vec::new();
    match else_ {
        Some(else_) => {
            ways.push((then_, 0, true, else_, inner(path, index, 1), 0));
            ways.push((else_, 1, false, then_, inner(path, index, 0), 0));
        }
        // (Two guards of a line each read as well as one.)
        None if leaves(then_) && printed(then_).len() > 1 => {
            let behind = &list[index + 1..];
            ways.push((then_, 0, true, behind, path.clone(), index + 1));
        }
        None => {}
    }
    for (copy, slot, holds, arm, place, start) in ways {
        let behind = (arm.iter())
            .position(|item| matches!(item, Item::If { .. }))
            .filter(|at| (1..=MOST_VALUES).contains(at));
        // (The values cost a look at the whole text.)
        if behind.is_some_and(|at| lists(&arm[at]).iter().any(|other| equal(copy, other))) {
            let narrow = one_name(tree, (&place, start), bools);
            // (Each has a line less, so this ends.)
            let less = one_value(narrow.as_ref().unwrap_or(tree), (&place, start), bools);
            if let Some(next) = less.or(narrow)
                && let Some(joined) = equal_arms(&next, path, index, bools)
            {
                return Some(joined);
            }
        }
        let Some((before, note, at)) = second(arm) else {
            continue;
        };
        let Item::If {
            head: test,
            then_: one,
            else_: other,
            ..
        } = &arm[at]
        else {
            continue;
        };
        let Some((test, test_note)) = tested(test) else {
            continue;
        };
        // What stands behind the second `if` of an arm runs where control does
        // not leave by the copy.
        let behind = if else_.is_some() { &arm[at + 1..] } else { &[] };
        let other = other.as_ref().unwrap_or(NONE);
        for (again, rest, own, runs) in [(one, other, 0, true), (other, one, 1, false)] {
            let mut apart = Vec::new();
            if !copies(
                tree,
                (copy, (&inner(path, index, slot), 0)),
                (again, (&inner(&place, start + at, own), 0)),
                &mut apart,
            ) || !apart.is_empty()
            {
                continue;
            }
            if !behind.is_empty() {
                let made: Vec<String> = rest.iter().flat_map(declares).collect();
                let (mut read, mut again) = (Vec::new(), Vec::new());
                mentions(behind, &mut read, &mut again);
                if !leaves(copy)
                    // (C++ has no jump over a declaration with a value.)
                    || !made.is_empty() && labelled(behind)
                    || (made.iter()).any(|name| read.contains(name) || again.contains(name))
                {
                    continue;
                }
            }
            let next = made(
                tree,
                path,
                index,
                &Join {
                    items: if else_.is_some() { 1 } else { at + 2 },
                    label: None,
                    first: (first, holds),
                    second: (test, runs),
                    before,
                    home: copy,
                    rest: rest.iter().chain(behind).cloned().collect(),
                    chained: *chained,
                    note: notes(&[first_note, note, test_note]),
                    room: CONDITION + CONDITION_PER_LINE * printed(copy).len().min(CONDITION_LINES),
                    bools: Some(bools),
                    late: None,
                },
            );
            if next.is_some() {
                return next;
            }
        }
    }
    None
}

/// `T v = e; U w = f(v); if (t(w))`, which stands at `start` of the list at
/// `path`, with one assignment in front of the `if` or none: a value the next
/// statement alone reads, and reads before all else, is written there.
fn one_value(tree: &Vec<Item>, (path, start): (&Path, usize), bools: &Bools) -> Option<Vec<Item>> {
    let arm = &list_at(tree, path)[start..];
    let count = (arm.iter())
        .position(|item| !matches!(item, Item::Line(text) if assigned(text).is_some()))
        .filter(|count| (1..=MOST_VALUES).contains(count))?;
    let Item::If { head, .. } = &arm[count] else {
        return None;
    };
    let (test, note) = tested(head)?;
    let text = printed(tree);
    let mentioned = |name: &str| -> usize {
        (text.iter())
            .map(|line| identifier_places(line, name, std::slice::from_ref(&(0..line.len()))).len())
            .sum()
    };
    let mut test = test.to_owned();
    // The assignments that stay, the last first.
    let mut kept: Vec<(&str, &str, String)> = Vec::new();
    for item in arm[..count].iter().rev() {
        let Item::Line(text) = item else {
            return None;
        };
        let (kind, name, value) = assigned(text)?;
        let next = kept.last_mut().map_or(&mut test, |(.., value)| value);
        if !kind.is_empty()
            && mentioned(name) == 2
            && let Some(read) = read_there(next, (kind.trim_end(), name, value), &|name| {
                kind_of(tree, path, start, name, Some(bools))
            })
        {
            *next = read;
        } else {
            kept.push((kind, name, value.to_owned()));
        }
        if kept.len() > 1 {
            return None;
        }
    }
    if kept.len() == count {
        return None;
    }
    let lines = (kept.iter()).map(|(kind, name, value)| format!("{kind}{name} = {value};"));
    let lines: Vec<Item> = lines.map(Item::Line).collect();
    let mut next = tree.clone();
    let list = list_at_mut(&mut next, path)?;
    let Item::If { head, .. } = &mut list[start + count] else {
        return None;
    };
    *head = format!("if ({test}){}", notes(&[note]));
    list.splice(start..start + count, lines);
    Some(next)
}

/// `v = *p; uint8_t w = v;`, which stands at `start` of the list at `path`,
/// with `v` for `w`: the byte `p` points to is the same number in both. Only
/// where each place that reads `w` runs before `v` changes and takes the
/// number whatever its type is.
fn one_name(tree: &Vec<Item>, (path, start): (&Path, usize), bools: &Bools) -> Option<Vec<Item>> {
    const WIDE: [&str; 4] = ["int32_t", "uint32_t", "int64_t", "uint64_t"];
    let [Item::Line(first), Item::Line(second), ..] = &list_at(tree, path)[start..] else {
        return None;
    };
    let ((kind, name, value), (small, copy, of)) = (assigned(first)?, assigned(second)?);
    let small = small.trim_end();
    let kinds = |name: &str| kind_of(tree, path, start, name, Some(bools));
    let kind = match kind.trim_end() {
        "" => kinds(name)?,
        kind => kind.to_owned(),
    };
    if of != name
        || !numbered(copy)
        || !numbered(name)
        || !WIDE.contains(&kind.as_str())
        || !["uint8_t", "uint16_t"].contains(&small)
        || width_read(value, &kinds)? != small
        || tests_again::addressed(tree, name)
        || tests_again::addressed(tree, copy)
    {
        return None;
    }
    let mut next = tree.clone();
    let list = list_at_mut(&mut next, path)?;
    let mut changed = false;
    renamed(&mut list[start + 2..], (copy, name), &mut changed)?;
    list.remove(start + 1);
    Some(next)
}

/// The type of what `*p` reads.
fn width_read(value: &str, kinds: &dyn Fn(&str) -> Option<String>) -> Option<&'static str> {
    let read = value.strip_prefix('*')?;
    let kind = match read.strip_prefix('(') {
        Some(cast) => {
            let (kind, pointer) = cast.split_once(')')?;
            operand(pointer).then(|| kind.to_owned())?
        }
        None if numbered(read) => kinds(read)?,
        None => return None,
    };
    let kind = kind.strip_suffix('*')?.trim_end();
    match kind.strip_prefix("const ").unwrap_or(kind) {
        "uint8_t" | "unsigned char" => Some("uint8_t"),
        "uint16_t" | "unsigned short" => Some("uint16_t"),
        _ => None,
    }
}

/// Write `name` for `copy` in `list`. None where a place reads it that may run
/// when `name` has another value (`changed`), or that needs its type.
fn renamed(list: &mut [Item], (copy, name): (&str, &str), changed: &mut bool) -> Option<()> {
    let one = |text: &mut String, changed: bool| -> Option<()> {
        let ranges = code_ranges(text);
        let places = identifier_places(text, copy, &ranges);
        if places.is_empty() {
            return Some(());
        }
        let fits = (places.iter()).all(|&at| {
            let (before, behind) = (&text[..at], &text[at + copy.len()..]);
            let cast = (before.strip_suffix(')'))
                .and_then(|before| before.rsplit_once('('))
                .is_some_and(|(_, kind)| is_type(kind) && !kind.ends_with('*'));
            let whole = before.ends_with(" = ") && behind == ";" && declared(text).is_empty();
            let compares = ["if (", "&& ", "|| "]
                .iter()
                .any(|left| before.ends_with(left))
                && COMPARES.iter().any(|sign| {
                    (behind.strip_prefix(sign)).is_some_and(|rest| {
                        let end = rest.trim_start_matches(|c: char| c.is_ascii_alphanumeric());
                        rest.starts_with(|c: char| c.is_ascii_digit())
                            && (end.is_empty()
                                || [")", " && ", " || "]
                                    .iter()
                                    .any(|sign| end.starts_with(sign)))
                    })
                });
            cast || whole || compares
        });
        if changed || !fits || tests_again::writes(text, copy) {
            return None;
        }
        for &at in places.iter().rev() {
            text.replace_range(at..at + copy.len(), name);
        }
        Some(())
    };
    let writes = |text: &str| tests_again::writes(text, name);
    for item in list {
        match item {
            Item::Line(text) => {
                one(text, *changed)?;
                *changed |= writes(text);
            }
            Item::If {
                head, then_, else_, ..
            } => {
                one(head, *changed)?;
                *changed |= writes(head);
                let mut other = *changed;
                renamed(then_, (copy, name), changed)?;
                if let Some(else_) = else_ {
                    renamed(else_, (copy, name), &mut other)?;
                }
                *changed |= other;
            }
            // (A body runs again after what stands behind it.)
            Item::Block { .. } => {
                let lines = printed(std::slice::from_ref(item));
                if lines.iter().any(|line| mentions_name(line, copy)) {
                    return None;
                }
                *changed |= lines.iter().any(|line| writes(line));
            }
            Item::Label(_) | Item::Case(_) => return None,
        }
    }
    Some(())
}

fn mentions_name(line: &str, name: &str) -> bool {
    !identifier_places(line, name, &code_ranges(line)).is_empty()
}

/// `text` with the value of `T v = e;` for the one `v` in it.
fn read_there(
    text: &str,
    (kind, name, value): Given<'_>,
    kinds: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    if !is_type(kind) {
        return None;
    }
    let end = [" && ", " || "]
        .iter()
        .filter_map(|sign| text.find(sign))
        .min()
        .unwrap_or(text.len());
    let (first, rest) = text.split_at(end);
    if kind == "bool" && compared(value).is_some() {
        if first == name {
            return Some(format!("{value}{rest}"));
        }
        if first.strip_prefix('!') == Some(name) {
            let test = opposed(value, kinds)?;
            return Some(format!("{}{rest}", condition(&test)?));
        }
    }
    // (An integer of up to 64 bits is zero as a `uint64_t` where it is one.)
    let zero = [" == 0", " != 0"].map(|sign| format!("{name}{sign}"));
    let plain = kind == "uint64_t"
        && value.starts_with("_Interlocked")
        && value.ends_with(')')
        && operand(value)
        && zero.iter().any(|test| test == first);
    let value = match plain {
        true => value.to_owned(),
        false => converted(kind, value),
    };
    inside(text, name, &value).or_else(|| beside(text, name, &value))
}

/// `if (a) { if (b) { X } }`.
fn nested(tree: &Vec<Item>, path: &Path, index: usize, bools: &Bools) -> Option<Vec<Item>> {
    let Item::If {
        head,
        then_,
        else_: None,
        chained,
        ..
    } = &list_at(tree, path)[index]
    else {
        return None;
    };
    let [
        Item::If {
            head: second,
            then_: arm,
            else_: None,
            ..
        },
    ] = then_.as_slice()
    else {
        return None;
    };
    let ((first, first_note), (second, second_note)) = (tested(head)?, tested(second)?);
    let head = both(first, second, &|name| {
        kind_of(tree, path, index, name, Some(bools))
    })?;
    if head.len() > CONDITION {
        return None;
    }
    let mut next = tree.clone();
    let mut item = Item::If {
        head: head + &notes(&[first_note, second_note]),
        then_: arm.clone(),
        else_: None,
        short: false,
        chained: *chained,
    };
    settle(&mut item, &|_| None)?;
    list_at_mut(&mut next, path)?[index] = item;
    Some(next)
}

/// The ends of `list`, which control runs off of where `leaving` is false: the
/// path of each list that is one.
fn ends(list: &[Item], leaving: bool, path: &mut Path, found: &mut Vec<Path>) {
    if let Some(Item::If {
        then_,
        else_: Some(else_),
        ..
    }) = list.last()
    {
        for (slot, arm) in [then_, else_].into_iter().enumerate() {
            path.push((list.len() - 1, slot));
            ends(arm, leaving, path, found);
            path.pop();
        }
    } else if leaving || !leaves(list) {
        found.push(path.clone());
    }
}

/// Make `item`, an `if` whose arms lost their ends, one the text has: with no
/// empty arm, and one statement on the line of the `if`.
pub(super) fn settle(item: &mut Item, kinds: &dyn Fn(&str) -> Option<String>) -> Option<()> {
    let Item::If {
        head,
        then_,
        else_,
        short,
        chained,
    } = item
    else {
        return None;
    };
    if else_.as_ref().is_some_and(Vec::is_empty) {
        *else_ = None;
    }
    if then_.is_empty() {
        let (test, note) = tested(head)?;
        let turned = opposed(test, kinds)? + &notes(&[note]);
        (*head, *then_) = (turned, else_.take()?);
    }
    *short = else_.is_none() && !*chained && !head.contains(HELD) && one_line(head, then_);
    Some(())
}

/// Whether `arm` prints on the line of its `if`, `head`: one statement that
/// declares nothing, on no very long line.
pub(super) fn one_line(head: &str, arm: &[Item]) -> bool {
    matches!(arm, [line @ Item::Line(text)]
        if head.len() + text.len() < CONDITION && one_statement(text) && declares(line).is_empty())
}

/// Whether nothing stands behind the last label or `case` of `list`.
fn ends_in_label(list: &[Item]) -> bool {
    (list.iter().rfind(|item| !remark(item)))
        .is_some_and(|item| matches!(item, Item::Label(_) | Item::Case(_)))
}

/// `tree` without the last `count` items of each of the lists `ends`, which
/// stand in the `if` at `index` of the list at `path`.
fn cut(
    tree: &Vec<Item>,
    ends: &[Path],
    count: usize,
    (path, index): (&Path, usize),
    bools: &Bools,
) -> Option<Vec<Item>> {
    let mut next = tree.clone();
    let mut ways: Vec<(Path, usize)> = Vec::new();
    for end in ends {
        let list = list_at_mut(&mut next, end)?;
        list.truncate(list.len() - count);
        // (C has no label at the end of a block.)
        if ends_in_label(list) {
            return None;
        }
        for length in path.len()..end.len() {
            let way = (end[..length].to_vec(), end[length].0);
            if !ways.contains(&way) {
                ways.push(way);
            }
        }
    }
    ways.sort_by_key(|(way, _)| std::cmp::Reverse(way.len()));
    for (way, at) in ways {
        settle(&mut list_at_mut(&mut next, &way)?[at], &|name| {
            kind_of(tree, path, index, name, Some(bools))
        })?;
    }
    Some(next)
}

/// The type of the variable `name` where the line at `at` of the list at `home`
/// is `T name = e;`.
fn declared_apart<'a>(
    tree: &'a Vec<Item>,
    name: &str,
    (home, at): &(Path, usize),
) -> Option<&'a str> {
    let Item::Line(text) = &list_at(tree, home)[*at] else {
        return None;
    };
    let (kind, given, _) = assigned(text)?;
    (given == name && is_type(kind.trim_end())).then_some(kind)
}

/// `if (a) { A; T } else { B; T }`: `T` goes behind. It stands at each end
/// control runs off of, or at each at all.
fn shared_end(tree: &Vec<Item>, path: &Path, index: usize, bools: &Bools) -> Option<Vec<Item>> {
    let list = list_at(tree, path);
    let Item::If {
        else_: Some(_),
        chained,
        ..
    } = &list[index]
    else {
        return None;
    };
    let leaving = leaves(&list[..=index]);
    let mut found = Vec::new();
    ends(&list[..=index], leaving, &mut path.clone(), &mut found);
    let (home, others) = found.split_first()?;
    if others.is_empty() {
        return None;
    }
    let whole = list_at(tree, home);
    let behind = &list[index + 1..];
    let (mut later, mut again) = (Vec::new(), Vec::new());
    mentions(behind, &mut later, &mut again);
    // Whether a variable can be declared in this list. (C++ has no jump over a
    // declaration with a value.)
    let free = |name: &String| {
        !later.contains(name)
            && !again.contains(name)
            && seen(tree, path, index, name).is_none()
            && !labelled(behind)
            && !behind.iter().any(|item| matches!(item, Item::Case(_)))
    };
    let mut best = None;
    for count in 1..=whole.len() {
        let start = whole.len() - count;
        let tail = &whole[start..];
        let mut apart = Vec::new();
        if !others.iter().all(|other| {
            let list = list_at(tree, other);
            list.len() >= count
                && copies(
                    tree,
                    (tail, (home, start)),
                    (&list[list.len() - count..], (other, list.len() - count)),
                    &mut apart,
                )
        }) {
            break;
        }
        // Variables the arms declare in front of the tail.
        let (mut read, mut made) = (Vec::new(), Vec::new());
        mentions(tail, &mut read, &mut made);
        read.retain(|name| {
            !made.contains(name)
                && seen(tree, home, start, name).is_some_and(|(at, _)| at.len() > path.len())
        });
        read.sort_unstable();
        read.dedup();
        if !(tail.iter().flat_map(declares)).all(|name| free(&name))
            || !apart.iter().all(|name| read.contains(name))
        {
            continue;
        }
        let given: Option<Vec<_>> = (read.iter())
            .map(|name| {
                let places: Vec<(Path, usize)> = (found.iter())
                    .map(|end| {
                        let list = list_at(tree, end);
                        seen(tree, end, list.len() - count, name)
                            .filter(|(at, _)| at.len() > path.len())
                    })
                    .collect::<Option<_>>()?;
                let kind = declared_apart(tree, name, places.first()?)?;
                (free(name)
                    && numbered(name)
                    && (places.iter()).all(|place| declared_apart(tree, name, place) == Some(kind)))
                .then(|| (format!("{kind}{name};"), places))
            })
            .collect();
        let Some(given) = given else {
            continue;
        };
        let lines = printed(tail).len();
        if given.len() < lines && !(*chained && lines < LONG_TAIL) {
            best = Some((count, given));
        }
    }
    let (count, given) = best?;
    let tail = whole[whole.len() - count..].to_vec();
    let mut next = tree.clone();
    for (_, places) in &given {
        for (home, at) in places {
            if let Item::Line(text) = &mut list_at_mut(&mut next, home)?[*at]
                && let Some((kind, _, _)) = assigned(text)
            {
                *text = text[kind.len()..].to_owned();
            }
        }
    }
    let mut next = cut(&next, &found, count, (path, index), bools)?;
    // The declarations stand in front of the `if`, of labels before it too.
    let labels = (list[..index].iter().rev())
        .take_while(|item| matches!(item, Item::Label(_)))
        .count();
    if !given.is_empty() && index > labels && matches!(list[index - labels - 1], Item::Case(_)) {
        return None;
    }
    let into = list_at_mut(&mut next, path)?;
    into.splice(index + 1..index + 1, tail);
    into.splice(
        index - labels..index - labels,
        given.into_iter().map(|(line, _)| Item::Line(line)),
    );
    Some(next)
}

/// `if (a) { A; T } B; T` where control leaves by `T`: it stays where it stands
/// last, and `B` is the other arm.
fn exit_behind(tree: &Vec<Item>, path: &Path, index: usize, bools: &Bools) -> Option<Vec<Item>> {
    let list = list_at(tree, path);
    let Item::If {
        then_, else_: None, ..
    } = &list[index]
    else {
        return None;
    };
    if !leaves(then_) {
        return None;
    }
    let end = (index + 2..=list.len()).find(|&end| leaves(&list[index + 1..end]))?;
    let home = inner(path, index, 0);
    let count = (1..=then_.len().min(end - index - 1))
        .take_while(|&count| {
            let mut apart = Vec::new();
            copies(
                tree,
                (&then_[then_.len() - count..], (&home, then_.len() - count)),
                (&list[end - count..end], (path, end - count)),
                &mut apart,
            ) && apart.is_empty()
        })
        .last()?;
    let moved = &list[index + 1..end - count];
    let long = printed(&list[end - count..end]).len();
    let (mut read, mut again) = (Vec::new(), Vec::new());
    mentions(&list[end - count..], &mut read, &mut again);
    if !moved.is_empty()
        && (long < SHORT_TAIL
            // `if (c) { T } M T` loses a block, and `if (c) { A T } M T` of a
            // short one is as easy to read only where little moves.
            || long < LONG_TAIL && count < then_.len() && printed(moved).len() > SHORT_TAIL_MOVES
            || printed(moved).len() > long * MOVED_PER_LINE
            // A jump back to it would find its variables gone.
            || labelled(moved)
            || moved.iter().any(|item| matches!(item, Item::Case(_)))
            || (moved.iter().flat_map(declares))
                .any(|name| read.contains(&name) || again.contains(&name)))
    {
        return None;
    }
    let mut next = tree.clone();
    let into = list_at_mut(&mut next, path)?;
    let moved: Vec<Item> = into.drain(index + 1..end - count).collect();
    let Item::If { then_, else_, .. } = &mut into[index] else {
        return None;
    };
    then_.truncate(then_.len() - count);
    if ends_in_label(then_) {
        return None;
    }
    *else_ = Some(moved);
    settle(&mut into[index], &|name| {
        kind_of(tree, path, index, name, Some(bools))
    })?;
    Some(next)
}

#[cfg(test)]
#[path = "equal_ends_tests.rs"]
mod tests;
