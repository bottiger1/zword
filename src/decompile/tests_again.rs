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

use super::equal_ends::{notes, settle, tested};
use super::guesses::{code_ranges, identifier_places, in_code};
use super::jump_tests::{any_of, assigned, is_type, kind_of, listed, lone_jump, reads_only};
use super::tail_copies::{
    Item, Path, declares, jumps_to, leaves, list_at_mut, lists, mentions, one_statement, printed,
    remark, word,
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

/// The parts of `if (a) { A; if (b) goto L; W } else { C; L: T }`.
struct Parts<'t> {
    /// `A`, `C` and `T`.
    before: &'t [Item],
    other: &'t [Item],
    home: &'t [Item],
    /// `W`.
    rest: Vec<Item>,
    /// `b` as the tests of the jumps, with the remarks of each.
    jumps: Vec<(&'t str, &'t str)>,
    /// Where the first jump stands in its arm.
    at: usize,
}

/// The tree with the `if` at `index` of the list at `path` in the second form,
/// and how many items came to its front.
/// `own` are the words of the function's parameters.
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
    } = &super::tail_copies::list_at(tree, path)[index]
    else {
        return None;
    };
    let (first, "") = tested(head)? else {
        return None;
    };
    for (home, arm, holds) in [(then_, else_, true), (else_, then_, false)] {
        let Some(parts) = parts(tree, home, arm) else {
            continue;
        };
        let mut inside = path.clone();
        inside.push((index, usize::from(holds)));
        let kinds = |name: &str| kind_of(tree, &inside, parts.at, name, Some(bools));
        let jumps: Vec<(&str, bool)> = (parts.jumps.iter())
            .map(|(test, _)| (*test, true))
            .collect();
        if let Some(next) = once(tree, path, index, holds, &parts, &jumps, &kinds) {
            return Some((next, 0));
        }
        if !stays(tree, path, index, first, own, &parts) {
            continue;
        }
        let tests = [vec![(first, holds)], jumps].concat();
        let Some(second) = any_of(&tests, &kinds) else {
            continue;
        };
        let lines = printed(parts.home).len().min(LINES);
        if second.len() > CONDITION + PER_LINE * lines {
            continue;
        }
        let remarks: Vec<&str> = parts.jumps.iter().map(|(_, note)| *note).collect();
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
            || above.len() > MOST_DECLARED
        {
            continue;
        }
        let (then_, else_) = if holds {
            (other, before)
        } else {
            (before, other)
        };
        let mut one = Item::If {
            head: head.clone(),
            then_,
            else_: Some(else_),
            short: false,
            chained: false,
        };
        let mut two = Item::If {
            head: second + &notes(&remarks),
            then_: parts.home.to_vec(),
            else_: Some(parts.rest),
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
    let list = super::tail_copies::list_at(tree, path);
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
    let remarks: Vec<&str> = parts.jumps.iter().map(|(_, note)| *note).collect();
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
        jumps.push((test, note));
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
    };
    let none = |list: &[Item]| list.iter().all(remark);
    let fits = !(none(parts.before) && none(parts.other))
        && !none(parts.home)
        && !leaves(parts.other)
        && !entered(parts.before)
        && !entered(parts.other)
        && ![parts.home, &parts.rest]
            .iter()
            .any(|list| list.iter().any(|item| matches!(item, Item::Case(_))))
        && !jumps_to(tree, label, parts.jumps.len() + 1);
    fits.then_some(parts)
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
    const WORDS: [&str; 3] = ["true", "false", "nullptr"];
    // (`2.0f` and no member.)
    let points = (first.match_indices('.'))
        .all(|(at, _)| first[..at].ends_with(|before: char| before.is_ascii_digit()));
    if !reads_only(first)
        || !points
        || first.contains("->")
        || first.contains(['*', '[', '"', '\'', '?', '/', ':'])
    {
        return false;
    }
    if first.len() > SHORT || first.contains("&&") || first.contains("||") {
        return false;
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
    if names.len() != 1 {
        return false;
    }
    let lines = printed(tree);
    let changed = [printed(parts.before), printed(parts.other)].concat();
    names.iter().all(|name| {
        let kind = kind_of(tree, path, index, name, None);
        let known = match &kind {
            Some(kind) => value_type(kind),
            None => {
                own.contains(name) && super::tail_copies::seen(tree, path, index, name).is_none()
            }
        };
        known
            && !lines.iter().any(|line| {
                places(line, name).any(|(before, _)| {
                    before.ends_with('&') && !before.ends_with("&&") || before.ends_with("&(")
                })
            })
            && !changed.iter().any(|line| writes(line, name))
    })
}

/// Whether `kind` is the type of a number, an enumeration or a pointer.
fn value_type(kind: &str) -> bool {
    !["extern", "static", "volatile"]
        .iter()
        .any(|other| kind.split(' ').any(|word| word == *other))
        && (is_type(kind) || kind.ends_with('*') || kind.starts_with("enum "))
}

/// What stands before and behind each `name` in the code of `line`.
fn places<'l>(line: &'l str, name: &str) -> impl Iterator<Item = (&'l str, &'l str)> {
    let length = name.len();
    identifier_places(line, name, &code_ranges(line))
        .into_iter()
        .map(move |at| (&line[..at], &line[at + length..]))
}

/// Whether `line` gives `name` a value, or may.
fn writes(line: &str, name: &str) -> bool {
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
