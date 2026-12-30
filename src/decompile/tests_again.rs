//! An arm that jumps into the other arm of its `if` (the `--readable` view,
//! [`super::equal_ends`]).
//!
//! ```c
//! if (a) { A; if (b) goto L; W } else { C; L: T }
//! ```
//!
//! is what a compiler makes of
//!
//! ```c
//! if (a) { A } else { C }
//! if (!a || b) { T } else { W }
//! ```
//!
//! which tests `a` a second time: it knows how that comes out and jumps past
//! the test. The text goes back to the second form only where the second test
//! of `a` reads what the first one read and does nothing else: `a` has no
//! call, no load and no assignment, its names are numbers or pointers of this
//! function whose address is not taken, and neither `A` nor `C` writes one.
//! `b` runs where it ran before, behind `A`. No jump leads into `A` or `C`,
//! and none but those of `A` to `L`.
//!
//! `a` is one short test of one name. Two forms need no second test:
//!
//! ```c
//! if (a) { A; if (b) T else W } else { C; T }  // T: one short statement
//! if (a) { A; if (!b) W } else { C } T         // W: leaves
//! ```
//!
//! A variable `A` or `C` declares and the second `if` reads is declared above
//! all statements.
//!
//! The layout prints a short `T` at both places, where no jump needs it:
//!
//! ```c
//! if (a) { A; if (b) { T } else { W } } else { C; T }
//! ```
//!
//! That is `if (a) { A } else { C } if (b) { T } else { W }` where what `C`
//! ends with decides `b` ([`super::outcomes`]), as in `else { v = 0; T }` and
//! `b` is `v == 0`. The compiler knew it and left the test out there; `b`
//! reads numbers of this function alone then, and nothing else runs on that
//! way that did not. Else it is the second form above, for a `T` of
//! [`LONG`] lines or more.

use super::equal_ends::{copies, notes, settle, tested};
use super::guesses::{code_ranges, identifier_places, in_code};
use super::jump_tests::{any_of, assigned, is_type, kind_of, listed, lone_jump, reads_only};
use super::outcomes::decided;
use super::tail_copies::{
    Item, Path, declares, jumps_to, leaves, list_at, list_at_mut, lists, mentions, one_statement,
    printed, remark, seen, word,
};
use super::truth::Bools;

/// Bytes of the second condition, and more for each line it leads to.
const CONDITION: usize = 160;
const PER_LINE: usize = 20;
const LINES: usize = 10;
/// Bytes of a first condition that may stand twice, and of a statement that may.
const SHORT: usize = 40;
const STATEMENT: usize = 48;
/// Variables declared above for one `if`.
const MOST_DECLARED: usize = 6;
/// Lines of a `T` that stands twice for which `a` is tested twice.
const LONG: usize = 3;
/// Lines that may go one level in for each line of a `T` that stood twice.
const MOVED_PER_LINE: usize = 6;

/// The parts of `if (a) { A; if (b) goto L; W } else { C; L: T }`.
struct Parts<'t> {
    /// `A`, `C` and `T`.
    before: &'t [Item],
    other: &'t [Item],
    home: &'t [Item],
    /// `W`.
    rest: Vec<Item>,
    /// `b` as the tests of the jumps, whether `T` runs where each holds, and
    /// the remarks of each.
    jumps: Vec<(&'t str, bool, &'t str)>,
    /// Where the first jump stands in its arm.
    at: usize,
    /// For a `T` that stands twice, whether `C` decides `b`.
    twice: Option<bool>,
}

/// The tree with the `if` at `index` of the list at `path` in the second form,
/// and how many items came to its front.
/// `own` are the names of the function's parameters.
pub(super) fn split(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    own: &[String],
    bools: &Bools,
) -> Option<(Vec<Item>, usize)> {
    let Item::If {
        head,
        then_,
        else_: Some(else_),
        ..
    } = &list_at(tree, path)[index]
    else {
        return None;
    };
    let (first, "") = tested(head)? else {
        return None;
    };
    let mut found = Vec::new();
    for (home, arm, holds) in [(then_, else_, true), (else_, then_, false)] {
        found.extend(parts(tree, home, arm).map(|parts| (parts, holds)));
        let places = (
            within(path, index, usize::from(!holds)),
            within(path, index, usize::from(holds)),
        );
        for runs in [true, false] {
            let parts = copied(tree, (home, &places.0), (arm, &places.1), runs, bools);
            found.extend(parts.map(|parts| (parts, holds)));
        }
    }
    for (parts, holds) in found {
        let inside = within(path, index, usize::from(holds));
        let kinds = |name: &str| kind_of(tree, &inside, parts.at, name, Some(bools));
        let jumps: Vec<(&str, bool)> = (parts.jumps.iter())
            .map(|(test, runs, _)| (*test, *runs))
            .collect();
        if parts.twice.is_none()
            && let Some(next) = once(tree, path, index, holds, &parts, &jumps, &kinds)
        {
            return Some((next, 0));
        }
        let known = parts.twice == Some(true);
        if parts.twice.is_some() && goes_in(tree, path, &parts)
            || !known && !stays(tree, path, index, first, own, &parts)
        {
            continue;
        }
        let again = if known { vec![] } else { vec![(first, holds)] };
        let Some(second) = any_of(&[again, jumps].concat(), &kinds) else {
            continue;
        };
        let lines = printed(parts.home).len().min(LINES);
        if !known && second.len() > CONDITION + PER_LINE * lines {
            continue;
        }
        let remarks: Vec<&str> = parts.jumps.iter().map(|(.., note)| *note).collect();
        let (mut before, mut other) = (parts.before.to_vec(), parts.other.to_vec());
        let mut above = Vec::new();
        let mut read = Vec::new();
        mentions(
            &[Item::Line(format!("{second};"))],
            &mut read,
            &mut Vec::new(),
        );
        mentions(&parts.rest, &mut read, &mut Vec::new());
        mentions(parts.home, &mut read, &mut Vec::new());
        if !without_types(&mut before, &read, &mut above)
            || !without_types(&mut other, &read, &mut above)
        {
            continue;
        }
        if parts.twice.is_some() {
            // (Declared in both arms, it is one; with two types it is refused.)
            above.sort();
            above.dedup();
        }
        if above.len() > MOST_DECLARED {
            continue;
        }
        let (then_, else_) = if holds {
            (other, before)
        } else {
            (before, other)
        };
        // (A test that stands once keeps its arms in their order.)
        let kept = known && parts.jumps.iter().all(|(_, runs, _)| !runs);
        let mut one = Item::If {
            head: head.clone(),
            then_,
            else_: Some(else_),
            short: false,
            chained: false,
        };
        let (second, yes, no) = if kept {
            let (test, ..) = parts.jumps[0];
            (format!("if ({test})"), parts.rest, parts.home.to_vec())
        } else {
            (second, parts.home.to_vec(), parts.rest)
        };
        let mut two = Item::If {
            head: second + &notes(&remarks),
            then_: yes,
            else_: Some(no),
            short: false,
            chained: false,
        };
        settle(&mut one, &kinds)?;
        settle(&mut two, &kinds)?;
        let mut next = tree.clone();
        list_at_mut(&mut next, path)?.splice(index..=index, [one, two]);
        let count = next.len();
        return above
            .iter()
            .all(|(kind, name)| declare(&mut next, kind, name, own))
            .then(|| {
                let more = next.len() - count;
                (next, more)
            });
    }
    None
}

/// The two forms of the module that make no test twice.
fn once(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    holds: bool,
    parts: &Parts<'_>,
    jumps: &[(&str, bool)],
    kinds: &dyn Fn(&str) -> Option<String>,
) -> Option<Vec<Item>> {
    let list = list_at(tree, path);
    let names = |list: &[Item]| {
        let mut names = Vec::new();
        mentions(list, &mut names, &mut Vec::new());
        names
    };
    let declared = |list: &[Item]| -> Vec<String> { list.iter().flat_map(declares).collect() };
    let (inner, behind) = match parts.home {
        [line @ Item::Line(text)]
            if text.len() <= STATEMENT
                && !text.contains("/*")
                && !text.contains("//")
                && one_statement(text)
                && declares(line).is_empty()
                && !(declared(parts.before).iter())
                    .chain(&declared(parts.other))
                    .any(|name| names(parts.home).contains(name)) =>
        {
            (parts.home.to_vec(), Vec::new())
        }
        // What `T` declares comes into the list around the `if`.
        home if leaves(&parts.rest)
            && !(list.iter()).any(|item| matches!(item, Item::Label(_) | Item::Case(_)))
            && !(declared(home).iter()).any(|name| {
                names(&list[index + 1..]).contains(name)
                    || declared(&list[..index]).contains(name)
                    || declared(&list[index + 1..]).contains(name)
            })
            && !(declared(parts.other).iter()).any(|name| names(home).contains(name)) =>
        {
            (Vec::new(), home.to_vec())
        }
        _ => return None,
    };
    let (rest, after) = if leaves(&inner) {
        (Vec::new(), parts.rest.clone())
    } else {
        (parts.rest.clone(), Vec::new())
    };
    let remarks: Vec<&str> = parts.jumps.iter().map(|(.., note)| *note).collect();
    let mut test = Item::If {
        head: any_of(jumps, kinds)? + &notes(&remarks),
        then_: inner.clone(),
        else_: Some(rest),
        short: false,
        chained: false,
    };
    settle(&mut test, kinds)?;
    let arm = [parts.before, &[test], &after].concat();
    let other = [parts.other, &inner].concat();
    let Item::If { head, .. } = &list[index] else {
        return None;
    };
    let (then_, else_) = if holds { (other, arm) } else { (arm, other) };
    let mut one = Item::If {
        head: head.clone(),
        then_,
        else_: Some(else_),
        short: false,
        chained: false,
    };
    settle(&mut one, kinds)?;
    let mut next = tree.clone();
    list_at_mut(&mut next, path)?.splice(index..=index, [vec![one], behind].concat());
    Some(next)
}

/// Reads the arms. None where they are not of the form of the module, or a
/// jump leads elsewhere into them.
fn parts<'t>(tree: &[Item], home: &'t [Item], arm: &'t [Item]) -> Option<Parts<'t>> {
    let place = home
        .iter()
        .position(|item| matches!(item, Item::Label(_)))?;
    let Item::Label(label) = &home[place] else {
        return None;
    };
    fn jump<'t>(item: &'t Item, label: &str) -> Option<(&'t str, &'t str, &'t [Item])> {
        match item {
            Item::If {
                head, then_, else_, ..
            } if lone_jump(then_) == Some(label) => {
                let (test, note) = tested(head)?;
                Some((test, note, else_.as_deref().unwrap_or_default()))
            }
            _ => None,
        }
    }
    let at = arm.iter().position(|item| jump(item, label).is_some())?;
    let mut jumps = Vec::new();
    let mut rest = Vec::new();
    let mut end = at;
    while let Some((test, note, other)) = arm.get(end).and_then(|item| jump(item, label)) {
        jumps.push((test, true, note));
        end += 1;
        if !other.is_empty() {
            rest = other.to_vec();
            break;
        }
    }
    // One list of two: no name of the one is another in the other.
    let made: Vec<String> = rest.iter().flat_map(declares).collect();
    let (mut read, mut again) = (Vec::new(), Vec::new());
    mentions(&arm[end..], &mut read, &mut again);
    if (made.iter()).any(|name| read.contains(name) || again.contains(name)) {
        return None;
    }
    rest.extend_from_slice(&arm[end..]);
    let parts = Parts {
        before: &arm[..at],
        other: &home[..place],
        home: &home[place + 1..],
        rest,
        jumps,
        at,
        twice: None,
    };
    (fits(&parts) && !jumps_to(tree, label, parts.jumps.len() + 1)).then_some(parts)
}

/// Whether the two `if`s can stand in a row.
fn fits(parts: &Parts<'_>) -> bool {
    let none = |list: &[Item]| list.iter().all(remark);
    !(none(parts.before) && none(parts.other))
        && !none(parts.home)
        && !leaves(parts.other)
        && !entered(parts.before)
        && !entered(parts.other)
        && ![parts.home, &parts.rest]
            .iter()
            .any(|list| list.iter().any(|item| matches!(item, Item::Case(_))))
}

fn within(path: &Path, index: usize, slot: usize) -> Path {
    let mut path = path.clone();
    path.push((index, slot));
    path
}

/// Reads `{ A; if (b) { T } else { W } }`, `arm`, and `{ C; T }`, `home`, each
/// with its path. `T` is the arm that runs where `b` comes out as `runs`.
fn copied<'t>(
    tree: &'t Vec<Item>,
    (home, there): (&'t [Item], &Path),
    (arm, here): (&'t [Item], &Path),
    runs: bool,
    bools: &Bools,
) -> Option<Parts<'t>> {
    let at = arm.len().checked_sub(1)?;
    let Item::If {
        head, then_, else_, ..
    } = &arm[at]
    else {
        return None;
    };
    let (test, note) = tested(head)?;
    let none: &'t [Item] = &[];
    let other = else_.as_deref().unwrap_or(none);
    let (tail, rest) = if runs {
        (&then_[..], other)
    } else {
        (other, &then_[..])
    };
    let start = home.len().checked_sub(tail.len())?;
    let inner = within(here, at, usize::from(!runs));
    let mut apart = Vec::new();
    if !copies(
        tree,
        (tail, (&inner, 0)),
        (&home[start..], (there, start)),
        &mut apart,
    ) {
        return None;
    }
    // Each arm may have a variable of that name, which is one above both.
    let of = |path: &Path, index: usize, list: &Path, name: &str| {
        seen(tree, path, index, name).is_some_and(|(at, _)| at == *list)
    };
    if !(apart.iter()).all(|name| of(&inner, 0, here, name) && of(there, start, there, name)) {
        return None;
    }
    let mut parts = Parts {
        before: &arm[..at],
        other: &home[..start],
        home: tail,
        rest: rest.to_vec(),
        jumps: vec![(test, runs, note)],
        at,
        twice: Some(false),
    };
    let known = decided(test, &|name| {
        let kind = kind_of(tree, here, at, name, Some(bools))?;
        let same = kind_of(tree, there, start, name, Some(bools))? == kind;
        (same && value_type(&kind) && !addressed(tree, name))
            .then(|| last_value(parts.other, name))?
            .map(|value| (kind, value))
    });
    parts.twice = Some(known == Some(runs));
    let long = known == Some(runs) || printed(tail).len() >= LONG;
    (long && fits(&parts)).then_some(parts)
}

/// Whether the two `if`s in a row read no better: where the `if` is all of an
/// `else` it stands behind that now, so its arms go one level in.
fn goes_in(tree: &Vec<Item>, path: &Path, parts: &Parts<'_>) -> bool {
    fn depth(list: &[Item]) -> usize {
        (list.iter().flat_map(lists))
            .map(|inner| 1 + depth(inner))
            .max()
            .unwrap_or(0)
    }
    let one = path.split_last().is_some_and(|((parent, slot), above)| {
        list_at(tree, path).len() == 1
            && *slot == 1
            && matches!(list_at(tree, above)[*parent], Item::If { .. })
    });
    let front = depth(parts.before).max(depth(parts.other));
    if parts.twice == Some(false) {
        // (One test alone becomes a part of the one around it, which then
        // stands in three conditions.)
        return one || matches!(parts.before, [Item::If { else_: None, .. }]);
    }
    one && (front > depth(parts.home).max(depth(&parts.rest))
        || printed(parts.before).len() + printed(parts.other).len()
            > MOVED_PER_LINE * printed(parts.home).len())
}

/// What `name` was given last in `list`, where that is one of its statements.
fn last_value<'t>(list: &'t [Item], name: &str) -> Option<&'t str> {
    for item in list.iter().rev() {
        if let Item::Line(text) = item
            && let Some((_, given, value)) = assigned(text)
            && given == name
        {
            return Some(value);
        }
        if (printed(std::slice::from_ref(item)).iter()).any(|line| writes(line, name)) {
            return None;
        }
    }
    None
}

/// Whether the text takes the address of `name`.
pub(super) fn addressed(tree: &[Item], name: &str) -> bool {
    printed(tree).iter().any(|line| {
        places(line, name).any(|(before, _)| {
            before.ends_with('&') && !before.ends_with("&&") || before.ends_with("&(")
        })
    })
}

/// Whether control may come into `list` from outside it.
fn entered(list: &[Item]) -> bool {
    (list.iter()).any(|item| match item {
        Item::Label(_) | Item::Case(_) => true,
        // (The `case`s of a `switch` in the list are its own.)
        Item::Block { body, .. } => body.iter().any(|item| match item {
            Item::Case(_) => false,
            item => entered(std::slice::from_ref(item)),
        }),
        _ => lists(item).into_iter().any(|inner| entered(inner)),
    })
}

/// Whether the condition `first` gives behind both arms what it gave before
/// them, and does nothing.
fn stays(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    first: &str,
    own: &[String],
    parts: &Parts<'_>,
) -> bool {
    let changed = [printed(parts.before), printed(parts.other)].concat();
    lone_variable(tree, path, index, first, own)
        .is_some_and(|name| !changed.iter().any(|line| writes(line, &name)))
}

/// Whether the condition `text`, tested at `index` of the list at `path`, is a
/// short one of a variable of the function that nothing but its own
/// assignments changes, with no load and no call.
pub(super) fn plain_variable(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    text: &str,
    own: &[String],
) -> bool {
    lone_variable(tree, path, index, text, own).is_some()
}

/// The one variable of such a condition.
fn lone_variable(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    first: &str,
    own: &[String],
) -> Option<String> {
    const WORDS: [&str; 3] = ["true", "false", "nullptr"];
    // (`2.0f` and no member.)
    let points = (first.match_indices('.'))
        .all(|(at, _)| first[..at].ends_with(|before: char| before.is_ascii_digit()));
    if !reads_only(first)
        || !points
        || first.contains("->")
        || first.contains(['*', '[', '"', '\'', '?', '/', ':'])
    {
        return None;
    }
    if first.len() > SHORT || first.contains("&&") || first.contains("||") {
        return None;
    }
    let mut names = Vec::new();
    mentions(
        &[Item::Line(format!("({first});"))],
        &mut names,
        &mut Vec::new(),
    );
    names.sort_unstable();
    names.dedup();
    names.retain(|name| !WORDS.contains(&name.as_str()) && !is_type(name));
    let [name] = names.as_slice() else {
        return None;
    };
    let known = match &kind_of(tree, path, index, name, None) {
        Some(kind) => value_type(kind),
        None => own.contains(name) && super::tail_copies::seen(tree, path, index, name).is_none(),
    };
    (known && !addressed(tree, name)).then(|| name.clone())
}

/// Whether `kind` is the type of a number, an enumeration or a pointer.
fn value_type(kind: &str) -> bool {
    !["extern", "static", "volatile"]
        .iter()
        .any(|other| kind.split(' ').any(|word| word == *other))
        && (is_type(kind) || kind.ends_with('*') || kind.starts_with("enum "))
}

/// What stands before and behind each `name` in the code of `line`.
pub(super) fn places<'l>(line: &'l str, name: &str) -> impl Iterator<Item = (&'l str, &'l str)> {
    let length = name.len();
    identifier_places(line, name, &code_ranges(line))
        .into_iter()
        .map(move |at| (&line[..at], &line[at + length..]))
}

/// Whether `line` gives `name` a value, or may.
pub(super) fn writes(line: &str, name: &str) -> bool {
    places(line, name).any(|(before, behind)| {
        let (before, behind) = (before.trim_end(), behind.trim_start());
        if before.ends_with("->") || before.ends_with('.') {
            return false;
        }
        let sign = behind.trim_start_matches(['+', '-', '*', '/', '%', '&', '|', '^', '<', '>']);
        before.ends_with("++")
            || before.ends_with("--")
            || behind.starts_with("++")
            || behind.starts_with("--")
            || sign.starts_with('=')
                && !behind.starts_with("==")
                && !behind.starts_with("<= ")
                && !behind.starts_with(">= ")
    })
}

/// Take the types out of the declarations of `list` whose names are in
/// `read`: `T v = e;` is `v = e;`, and `T v;` goes. The types and names come
/// to `above`. Whether that is possible for each.
fn without_types(list: &mut Vec<Item>, read: &[String], above: &mut Vec<(String, String)>) -> bool {
    let mut at = 0;
    while at < list.len() {
        let names = declares(&list[at]);
        if !names.iter().any(|name| read.contains(name)) {
            at += 1;
            continue;
        }
        let Item::Line(text) = &mut list[at] else {
            return false;
        };
        if let Some((kind, name, _)) = assigned(text)
            && value_type(kind.trim_end())
        {
            above.push((kind.to_owned(), name.to_owned()));
            *text = text[kind.len()..].to_owned();
            at += 1;
            continue;
        }
        let Some((kind, names)) = listed(text) else {
            return false;
        };
        if !value_type(kind) || *text != format!("{kind} {};", names.join(", ")) {
            return false;
        }
        above.extend(names.into_iter().map(|name| (format!("{kind} "), name)));
        list.remove(at);
    }
    true
}

/// Declare `name` above all statements of `tree`. Not where another variable
/// has that name.
fn declare(tree: &mut Vec<Item>, kind: &str, name: &str, own: &[String]) -> bool {
    fn made(list: &[Item], name: &str) -> bool {
        list.iter().any(|item| {
            declares(item).iter().any(|other| other == name)
                || matches!(item, Item::Block { head, .. } if head.starts_with("for (")
                    && super::tail_copies::declared(head).iter().any(|other| other == name))
                || lists(item).into_iter().any(|inner| made(inner, name))
        })
    }
    if made(tree, name) || own.iter().any(|other| other == name) {
        return false;
    }
    let bare = |item: &Item| match item {
        Item::Line(text) => {
            word(text, "extern")
                || !declares(item).is_empty()
                    && !(text.match_indices('=')).any(|(at, _)| in_code(&code_ranges(text), at))
        }
        Item::Block { .. } => !declares(item).is_empty(),
        _ => false,
    };
    let end = (tree.iter().position(|item| !bare(item))).unwrap_or(tree.len());
    let kind = kind.trim_end();
    let same = tree[..end].iter_mut().find_map(|item| match item {
        Item::Line(text)
            if !kind.ends_with('*')
                && listed(text).is_some_and(|(other, names)| {
                    other == kind && *text == format!("{kind} {};", names.join(", "))
                }) =>
        {
            Some(text)
        }
        _ => None,
    });
    match same {
        Some(text) => {
            text.pop();
            text.push_str(&format!(", {name};"));
        }
        None => {
            let space = if kind.ends_with('*') { "" } else { " " };
            tree.insert(end, Item::Line(format!("{kind}{space}{name};")));
        }
    }
    true
}

#[cfg(test)]
#[path = "tests_again_tests.rs"]
mod tests;
