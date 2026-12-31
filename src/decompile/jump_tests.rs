//! A test that jumps into an arm of the `if` around it or behind it is a part
//! of that `if`'s condition (the `--readable` view, [`super::tail_copies`]).
//!
//! ```c
//! if (a) { v = f(); if (v != 3) goto L; R } else { L: T }
//! if (a) goto L; v = g(); if (v != 0) { L: T } else { R }
//! ```
//!
//! run `T` exactly where these do, after the same tests in the same order:
//!
//! ```c
//! if (a && f() == 3) { R } else { T }
//! if (a || g() != 0) { T } else { R }
//! ```
//!
//! The statement before the second test stays an assignment, `(v = f()) == 3`,
//! where something else reads `v`. It goes into the test only where that
//! compares `v` with a literal before all else, so nothing changes its place.
//! [`joined_late`] also takes a test that compares `v` with variables, and
//! writes `(v = f(), v->a == g(v))` for any other: the comma runs the
//! assignment first, whatever the test reads.
//!
//! Nothing is copied, so `T` may have labels; it keeps its own for other
//! jumps. A test is negated only where the text of the opposite is certain
//! without its types: not `<`, whose opposite is no `>=` for floats. And a
//! test that may be of a class, whose `||` or `!` may be its own, joins none.

use super::equal_ends::{notes, tested as noted};
use super::guesses::{closing, code_ranges, ident_byte, identifier_places, in_code};
use super::tail_copies::{
    Item, Path, declared, declares, find_label, jumps_to, list_at, list_at_mut, lists, mentions,
    numbered, printed, remark, seen,
};
use super::tests_again::{addressed, writes};
use super::truth::Bools;

/// Bytes a condition of two equal arms may have with an assignment in it.
const ASSIGNED: usize = 120;
/// Tests of one condition made here.
const MAX_TESTS: usize = 12;
/// Bytes a condition of [`joined_late`] may have that got an assignment, and
/// one that did not.
const LATE_ASSIGNED: usize = 200;
const LATE: usize = 320;
/// Conditions made in one function.
const MAX_JOINED: usize = 64;

/// Join the tests of `tree` that jump into the arm of another; whether any
/// was.
pub(super) fn joined(tree: &mut Vec<Item>) -> bool {
    joined_by(tree, None)
}

/// [`joined`] for the tree the other rules leave, in a function of any size,
/// where the types say more: a call of `bools` is a test that `!` turns, `!(a
/// < b)` is the opposite of `a < b`, and a value goes into any test. `own` are
/// the names of the function's parameters; a `v1` is a variable of the
/// function in every text that comes here ([`super::equal_ends`]).
pub(super) fn joined_late(tree: &mut Vec<Item>, own: &[String], bools: &Bools) -> bool {
    joined_by(tree, Some((bools, own)))
}

fn joined_by(tree: &mut Vec<Item>, late: Late<'_>) -> bool {
    let mut changed = false;
    for _ in 0..MAX_JOINED {
        let mut ifs = Vec::new();
        find_ifs(tree, &mut Vec::new(), &mut ifs);
        let next = (ifs.iter()).find_map(|(path, index)| {
            let list = list_at(tree, path);
            let mut join = around(list, *index).or_else(|| behind(list, *index))?;
            if let Some((bools, _)) = late {
                join.bools = Some(bools);
                join.late = late;
                join.room = LATE;
            }
            made(tree, path, *index, &join).filter(|next| super::region_marks::held(next))
        });
        let Some(next) = next else {
            break;
        };
        *tree = next;
        changed = true;
    }
    changed
}

pub(super) fn find_ifs(list: &[Item], path: &mut Path, found: &mut Vec<(Path, usize)>) {
    for (index, item) in list.iter().enumerate() {
        if matches!(item, Item::If { .. }) {
            found.push((path.clone(), index));
        }
        for (slot, inner) in lists(item).into_iter().enumerate() {
            path.push((index, slot));
            find_ifs(inner, path, found);
            path.pop();
        }
    }
}

const NONE: &Vec<Item> = &Vec::new();

/// An assignment: its type where it declares, else empty; the name; the value.
pub(super) type Given<'a> = (&'a str, &'a str, &'a str);

/// What the types say, and the names of the function's parameters.
type Late<'a> = Option<(&'a Bools, &'a [String])>;

/// Two tests that lead to one arm.
pub(super) struct Join<'a> {
    /// The items of the list that this takes the place of.
    pub(super) items: usize,
    /// None for an arm that stood at both places ([`super::equal_ends`]).
    pub(super) label: Option<&'a str>,
    /// The conditions, and whether the arm runs where each holds.
    pub(super) first: (&'a str, bool),
    pub(super) second: (&'a str, bool),
    /// What stands before the second.
    pub(super) before: Option<Given<'a>>,
    /// The arm, its label first.
    pub(super) home: &'a [Item],
    /// What runs otherwise.
    pub(super) rest: Vec<Item>,
    pub(super) chained: bool,
    /// What stands behind the head, and the bytes it may have without that.
    pub(super) note: String,
    pub(super) room: usize,
    pub(super) bools: Option<&'a Bools>,
    pub(super) late: Late<'a>,
}

pub(super) fn condition(head: &str) -> Option<&str> {
    head.strip_prefix("if (")?.strip_suffix(')')
}

/// The label of the one jump that is all of `list`.
pub(super) fn lone_jump(list: &[Item]) -> Option<&str> {
    let [Item::Line(text)] = list else {
        return None;
    };
    let label = text.strip_prefix("goto ")?.strip_suffix(';')?;
    label.bytes().all(ident_byte).then_some(label)
}

fn first_label(list: &[Item]) -> Option<&str> {
    match list.first() {
        Some(Item::Label(label)) => Some(label),
        _ => None,
    }
}

/// A statement that may go into the test behind it, and that test.
fn tested(list: &[Item]) -> Option<(Option<Given<'_>>, usize)> {
    match list.first()? {
        Item::Line(text) => Some((Some(assigned(text)?), 1)),
        Item::If { .. } => Some((None, 0)),
        _ => None,
    }
}

/// `if (a) { v = e; if (b) goto L; R } else { L: T }`, or with the arms the
/// other way round.
fn around(list: &[Item], index: usize) -> Option<Join<'_>> {
    let Item::If {
        head,
        then_,
        else_: Some(else_),
        chained,
        ..
    } = &list[index]
    else {
        return None;
    };
    for (home, arm, holds) in [(then_, else_, true), (else_, then_, false)] {
        let Some(label) = first_label(home) else {
            continue;
        };
        let Some((before, at)) = tested(arm) else {
            continue;
        };
        let Some(Item::If {
            head: inner,
            then_,
            else_,
            ..
        }) = arm.get(at)
        else {
            continue;
        };
        let else_ = else_.as_ref().unwrap_or(NONE);
        let (jumps, other) = if lone_jump(then_) == Some(label) {
            (true, else_)
        } else if lone_jump(else_) == Some(label) {
            (false, then_)
        } else {
            continue;
        };
        // One list of two: no name of the one is another in the other.
        let made: Vec<String> = other.iter().flat_map(declares).collect();
        let (mut read, mut again) = (Vec::new(), Vec::new());
        mentions(&arm[at + 1..], &mut read, &mut again);
        if made
            .iter()
            .any(|name| read.contains(name) || again.contains(name))
        {
            continue;
        }
        let ((first, one), (second, other_note)) = (noted(head)?, noted(inner)?);
        return Some(Join {
            items: 1,
            label: Some(label),
            first: (first, holds),
            second: (second, jumps),
            before,
            home,
            rest: other.iter().chain(&arm[at + 1..]).cloned().collect(),
            chained: *chained,
            note: notes(&[one, other_note]),
            room: usize::MAX,
            bools: None,
            late: None,
        });
    }
    None
}

/// `if (a) goto L; v = e; if (b) { L: T } else R`, or with the arms the other
/// way round.
fn behind(list: &[Item], index: usize) -> Option<Join<'_>> {
    let Item::If {
        head,
        then_,
        else_: None,
        ..
    } = &list[index]
    else {
        return None;
    };
    let label = lone_jump(then_)?;
    let (before, at) = tested(&list[index + 1..])?;
    let Item::If {
        head: second,
        then_,
        else_,
        ..
    } = list.get(index + 1 + at)?
    else {
        return None;
    };
    let else_ = else_.as_ref().unwrap_or(NONE);
    let (home, rest, holds) = if first_label(then_) == Some(label) {
        (then_, else_, true)
    } else if first_label(else_) == Some(label) {
        (else_, then_, false)
    } else {
        return None;
    };
    let ((first, one), (test, other_note)) = (noted(head)?, noted(second)?);
    Some(Join {
        items: at + 2,
        label: Some(label),
        first: (first, true),
        second: (test, holds),
        before,
        home,
        rest: rest.clone(),
        chained: false,
        note: notes(&[one, other_note]),
        room: usize::MAX,
        bools: None,
        late: None,
    })
}

/// `T v = e;` or `v = e;`, as (`T`, `v`, `e`).
pub(super) fn assigned(text: &str) -> Option<Given<'_>> {
    let ranges = code_ranges(text);
    let end = text.strip_suffix(';')?;
    if (text.match_indices(';')).any(|(at, _)| at != end.len() && in_code(&ranges, at)) {
        return None;
    }
    let (left, value) = end.split_once(" = ")?;
    if value.starts_with('{') || !top(value, &[","]).is_empty() {
        return None;
    }
    let word =
        |name: &str| name.bytes().all(ident_byte) && !name.starts_with(|c: char| c.is_numeric());
    if word(left) {
        return Some(("", left, value));
    }
    let names = declared(text);
    let [name] = names.as_slice() else {
        return None;
    };
    let kind = left.strip_suffix(name.as_str())?;
    // (No array, and no pointer to a function.)
    (!kind.contains(['(', '[', '/', '"', '&']) && kind.ends_with([' ', '*'])).then_some((
        kind,
        &left[kind.len()..],
        value,
    ))
}

/// The tree with `join`, found at `index` of the list at `path`, as one `if`.
pub(super) fn made(
    tree: &Vec<Item>,
    path: &Path,
    index: usize,
    join: &Join<'_>,
) -> Option<Vec<Item>> {
    // Two labels are one place; and an arm of remarks only prints nothing.
    let named = usize::from(join.label.is_some());
    if named == 1 && matches!(join.home.get(1), Some(Item::Label(_)))
        || join.home[named..].iter().all(remark)
    {
        return None;
    }
    let copied = join.label.is_none();
    let mut out = tree.clone();
    let mut second = join.second.0.to_owned();
    let mut declaration = None;
    let mut assigns = false;
    let mut given = None;
    let mut in_front = 0;
    let mut comma = None;
    let (mut place, mut at) = (path.clone(), index);
    let late = |test: &str, name: &str, value: &str| {
        let (_, own) = join.late?;
        with_variables(tree, own, test, name, value).or_else(|| beside(test, name, value))
    };
    if let Some((kind, name, value)) = join.before {
        // (In a remark too.)
        let all = |line: &str| 0..line.len();
        let mentioned: usize = (printed(tree).iter())
            .map(|line| identifier_places(line, name, std::slice::from_ref(&all(line))).len())
            .sum();
        // The type `name` has, and whether nothing but the test needs it.
        let (kind, own) = if kind.is_empty() {
            let (at, line) = seen(tree, path, index, name)?;
            let Item::Line(text) = &list_at(tree, &at)[line] else {
                return None;
            };
            let (kind, names) = listed(text)?;
            // (`T v = e;` declares it with a value, and stays.)
            let bare = *text == format!("{kind} {};", names.join(", "));
            (kind.to_owned(), mentioned == 3 && bare)
        } else {
            (kind.trim_end().to_owned(), mentioned == 2)
        };
        if !is_type(&kind) {
            return None;
        }
        given = Some((name, kind.clone()));
        let alone = own
            .then(|| {
                let value = converted(&kind, value);
                inside(&second, name, &value)
                    .or_else(|| copied.then(|| beside(&second, name, &value))?)
                    .or_else(|| late(&second, name, &value))
            })
            .flatten();
        if let Some(test) = alone {
            second = test;
            if join.before?.0.is_empty() {
                undeclared(&mut out, (&mut place, &mut at), name)?;
            }
        } else {
            assigns = copied;
            let given = format!("({name} = {value})");
            let test = inside(&second, name, &given)
                .or_else(|| copied.then(|| beside(&second, name, &given))?)
                .or_else(|| late(&second, name, &given));
            match test {
                Some(test) => second = test,
                None if join.late.is_some() => comma = Some(format!("{name} = {value}")),
                None => return None,
            }
            assigns |= join.late.is_some();
            if !join.before?.0.is_empty() {
                // It is declared in front of the `if` now.
                let list = list_at(tree, path);
                // (Behind a label it would be no statement in C.)
                let labels = (list[..index].iter().rev())
                    .take_while(|item| copied && matches!(item, Item::Label(_)))
                    .count();
                let labelled = (index.checked_sub(labels + 1).map(|at| &list[at]))
                    .is_some_and(|item| matches!(item, Item::Label(_) | Item::Case(_)));
                in_front = labels;
                let others = (list.iter().enumerate())
                    .filter(|(at, _)| !(index..index + join.items).contains(at));
                if join.chained && !copied
                    || labelled
                    || !numbered(name)
                    || seen(tree, path, index, name).is_some()
                    || others
                        .flat_map(|(_, item)| declares(item))
                        .any(|other| other == name)
                {
                    return None;
                }
                declaration = Some(format!("{}{name};", join.before?.0));
            }
        }
    }
    let kinds = |name: &str| match &given {
        Some((given, kind)) if *given == name => Some(kind.clone()),
        _ => kind_of(tree, path, index + join.items, name, join.bools),
    };
    let certain = |name: &str| kinds(name).map(|kind| is_type(&kind));
    let read = |text: &str| {
        let test = Test::read(text, 0)?;
        test.whole_numbers(&certain).then_some(test)
    };
    let (first, second) = (read(join.first.0)?, read(&second)?);
    if first.len() + second.len() > MAX_TESTS {
        return None;
    }
    let when = |test: &Test, holds: bool| match holds {
        true => Some(test.clone()),
        false if copied || join.late.is_some() => test.clone().turned(&kinds),
        false => test.clone().negated(),
    };
    let head = |any: bool| {
        let mut test = when(&second, join.second.1 == any)?;
        if let Some(given) = &comma {
            test = Test::One(format!("({given}, {})", test.text(0)));
        }
        let parts = vec![when(&first, join.first.1 == any)?, test];
        Some(format!("if ({})", Test::Many { any, parts }.text(0)))
    };
    let (to_home, to_rest) = (head(true), head(false).filter(|_| !join.rest.is_empty()));
    // With as few negations as can be, then in the order of the text.
    let mut home = join.home.to_vec();
    if join.label.is_some_and(|label| !jumps_to(tree, label, 2)) {
        home.remove(0);
    }
    let (head, then_, else_) = match (to_home, to_rest) {
        (Some(head), other) if join.first.1 || other.is_none() => (
            head,
            home,
            (!join.rest.is_empty()).then(|| join.rest.clone()),
        ),
        (_, Some(head)) => (head, join.rest.clone(), Some(home)),
        _ => return None,
    };
    let room = if assigns {
        join.room.min(match join.late {
            Some(_) => LATE_ASSIGNED,
            None => ASSIGNED,
        })
    } else {
        join.room
    };
    if head.len() > room {
        return None;
    }
    let short = (copied || join.late.is_some())
        && else_.is_none()
        && !join.chained
        && join.note.is_empty()
        && super::equal_ends::one_line(&head, &then_);
    let item = Item::If {
        head: head + &join.note,
        then_,
        else_,
        short,
        chained: join.chained && declaration.is_none(),
    };
    let list = list_at_mut(&mut out, &place)?;
    list.splice(at..at + join.items, [item]);
    if let Some(declaration) = declaration {
        list.insert(at - in_front, Item::Line(declaration));
    }
    // Each label that is named is still there.
    join.label
        .is_none_or(|label| {
            find_label(&out, &mut Vec::new(), label).is_some() || !jumps_to(&out, label, 1)
        })
        .then_some(out)
}

/// The type the text declares `name` with, as seen from `index` of the list at
/// `path`; `bool` for a member or a call that `bools` says it of.
pub(super) fn kind_of(
    tree: &Vec<Item>,
    path: &[(usize, usize)],
    index: usize,
    name: &str,
    bools: Option<&Bools>,
) -> Option<String> {
    if !name.bytes().all(ident_byte) {
        return (bools.is_some_and(|bools| super::truth::is_bool(name, bools)))
            .then(|| "bool".to_owned());
    }
    let (at, line) = seen(tree, path, index, name)?;
    match &list_at(tree, &at)[line] {
        Item::Line(text) => listed(text).map(|(kind, _)| kind.to_owned()),
        _ => None,
    }
}

/// `if (..)` that holds where the condition `text` does not. `kinds` gives the
/// types of variables. None where a test may be of a class.
pub(super) fn opposed(text: &str, kinds: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let test = Test::read(text, 0)?;
    test.whole_numbers(&|name| kinds(name).map(|kind| is_type(&kind)))
        .then(|| test.turned(kinds))?
        .map(|test| format!("if ({})", test.text(0)))
}

/// `if (one && other)`. None where a test may be of a class.
pub(super) fn both(
    one: &str,
    other: &str,
    kinds: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut parts = Vec::new();
    for text in [one, other] {
        match Test::read(text, 0)? {
            Test::Many {
                any: false,
                parts: inner,
            } => parts.extend(inner),
            test => parts.push(test),
        }
    }
    let test = Test::Many { any: false, parts };
    (test.len() <= MAX_TESTS && test.whole_numbers(&|name| kinds(name).map(|kind| is_type(&kind))))
        .then(|| format!("if ({})", test.text(0)))
}

/// `if (..)` that holds where one of `tests` comes out as told, each made only
/// where none before it did. None where one may be of a class.
pub(super) fn any_of(
    tests: &[(&str, bool)],
    kinds: &dyn Fn(&str) -> Option<String>,
) -> Option<String> {
    let certain = |name: &str| kinds(name).map(|kind| is_type(&kind));
    let mut parts = Vec::new();
    for &(text, holds) in tests {
        let test = Test::read(text, 0)?;
        if !test.whole_numbers(&certain) {
            return None;
        }
        match if holds { test } else { test.turned(kinds)? } {
            Test::Many {
                any: true,
                parts: inner,
            } => parts.extend(inner),
            test => parts.push(test),
        }
    }
    let test = Test::Many { any: true, parts };
    (test.len() <= MAX_TESTS).then(|| format!("if ({})", test.text(0)))
}

/// What the condition `text` comes to, where `one` says it of the tests C makes.
/// None where it says nothing of one of them.
pub(super) fn outcome(text: &str, one: &dyn Fn(&str) -> Option<bool>) -> Option<bool> {
    fn of(test: &Test, one: &dyn Fn(&str) -> Option<bool>) -> Option<bool> {
        match test {
            Test::One(text) => one(text),
            Test::Many { any, parts } => {
                for part in parts {
                    if of(part, one)? == *any {
                        return Some(*any);
                    }
                }
                Some(!any)
            }
        }
    }
    of(&Test::read(text, 0)?, one)
}

/// The operands of the one comparison `text` is, and its sign.
pub(super) fn compared(text: &str) -> Option<(&str, &str, &str)> {
    const OTHERS: [&str; 5] = [" ? ", " && ", " || ", "= ", ","];
    let [(at, sign)] = top(text, &COMPARES)[..] else {
        return None;
    };
    let (left, right) = (&text[..at], &text[at + sign.len()..]);
    ([left, right].iter())
        .all(|side| top(side, &OTHERS).is_empty())
        .then(|| (left, sign.trim(), right))
}

/// The type and the names of `T a, b;` or `T a = e;`, where the names have it
/// as it is written.
pub(super) fn listed(text: &str) -> Option<(&str, Vec<String>)> {
    let names = declared(text);
    let first = names.first()?;
    let ranges = code_ranges(text);
    let at = *identifier_places(text, first, &ranges).first()?;
    let kind = text[..at].trim_end();
    let more = names.len() > 1 && (kind.ends_with('*') || text.contains('*'));
    // (Neither an array nor a pointer to a function.)
    let ends = text[at + first.len()..].starts_with([';', ',', ' ']);
    (!more && ends && !kind.contains(['(', '[', '/', '"', '&'])).then_some((kind, names))
}

/// Take `name` out of the line that only declares it. `place`, a path and an
/// index, stays that of the same item.
fn undeclared(
    tree: &mut Vec<Item>,
    (path, index): (&mut Path, &mut usize),
    name: &str,
) -> Option<()> {
    let (home, at) = seen(tree, path, *index, name)?;
    let list = list_at_mut(tree, &home)?;
    let Item::Line(text) = &mut list[at] else {
        return None;
    };
    let (kind, mut names) = listed(text)?;
    if *text != format!("{kind} {};", names.join(", ")) {
        return None;
    }
    names.retain(|other| other != name);
    if names.is_empty() {
        list.remove(at);
        match path.get_mut(home.len()) {
            Some((parent, _)) => *parent -= 1,
            None => *index -= 1,
        }
    } else {
        *text = format!("{kind} {};", names.join(", "));
    }
    Some(())
}

/// `value` as a `kind`.
pub(super) fn converted(kind: &str, value: &str) -> String {
    let cast = format!("({kind})");
    if !one(value) {
        return format!("{cast}({value})");
    }
    match value.starts_with(&cast) {
        true => value.to_owned(),
        false => format!("{cast}{value}"),
    }
}

/// Whether `text` is one operand of whatever stands beside it.
pub(super) fn one(text: &str) -> bool {
    let ranges = code_ranges(text);
    let mut depth = 0_i32;
    text.bytes().enumerate().all(|(at, byte)| {
        if !in_code(&ranges, at) {
            // (A remark is no part of it.)
            return depth > 0 || !text[at..].starts_with("/*");
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b' ' | b',' if depth == 0 => return false,
            _ => {}
        }
        true
    })
}

/// `test` with `value` in the place of `name`, which it compares with a
/// literal, or a bit of it, before all else.
pub(super) fn inside(test: &str, name: &str, value: &str) -> Option<String> {
    let ranges = code_ranges(test);
    let at = *identifier_places(test, name, &ranges).first()?;
    let (before, behind) = (&test[..at], &test[at + name.len()..]);
    let mut left = before;
    let mut open = 0;
    while !left.is_empty() {
        if let Some(rest) = left.strip_prefix('!') {
            left = rest;
            continue;
        }
        let inner = left.strip_prefix('(')?;
        left = match inner.split_once(')') {
            Some((kind, rest)) if is_type(kind) => rest,
            _ => {
                open += 1;
                inner
            }
        };
    }
    let mut left = behind;
    loop {
        // An operator and a literal, as often as there are parentheses.
        for sign in [" & ", " == ", " != ", " < ", " > ", " <= ", " >= "] {
            if let Some(rest) = left.strip_prefix(sign) {
                let rest = rest.strip_prefix('-').unwrap_or(rest);
                let length = (rest.bytes())
                    .take_while(|&byte| ident_byte(byte) || byte == b'.')
                    .count();
                if !rest.starts_with(|c: char| c.is_ascii_digit()) {
                    return None;
                }
                left = &rest[length..];
                break;
            }
        }
        match left.strip_prefix(')') {
            Some(rest) if open > 0 => {
                open -= 1;
                left = rest;
            }
            _ => break,
        }
    }
    let ends = left.is_empty() || left.starts_with(" && ") || left.starts_with(" || ");
    ends.then(|| format!("{before}{value}{behind}"))
}

/// `test` with `value` in the place of `name`, which its first operand of `||`
/// or `&&` compares with a literal or a variable of this function that `value`
/// has no way to change: C may read that one before `value` runs or behind it.
fn with_variables(
    tree: &[Item],
    own: &[String],
    test: &str,
    name: &str,
    value: &str,
) -> Option<String> {
    let end = (top(test, &[" && ", " || "]).first()).map_or(test.len(), |(at, _)| *at);
    let (left, _, right) = compared(&test[..end])?;
    let bare = |mut side: &str| -> Option<usize> {
        let whole = side.len();
        while let Some(rest) = side.strip_prefix('(') {
            let (kind, rest) = rest.split_once(')')?;
            if !is_type(kind) {
                return None;
            }
            side = rest;
        }
        (!side.is_empty() && side.bytes().all(ident_byte)).then_some(whole - side.len())
    };
    let (one, other) = (bare(left)?, bare(right)?);
    let (at, against) = match (&left[one..] == name, &right[other..] == name) {
        (true, false) => (one, &right[other..]),
        (false, true) => (end - right.len() + other, &left[one..]),
        _ => return None,
    };
    let steady = against.starts_with(|c: char| c.is_ascii_digit())
        || (numbered(against) || own.iter().any(|word| word == against))
            && !addressed(tree, against)
            && !writes(value, against);
    steady.then(|| format!("{}{value}{}", &test[..at], &test[at + name.len()..]))
}

/// `test` with `value` in the place of `name` where all of its first operand of
/// `||` or `&&` only reads, and `value` too: which of them C reads first
/// makes no difference.
pub(super) fn beside(test: &str, name: &str, value: &str) -> Option<String> {
    let end = (top(test, &[" && ", " || "]).first()).map_or(test.len(), |(at, _)| *at);
    let leaf = &test[..end];
    let ranges = code_ranges(leaf);
    let places = identifier_places(leaf, name, &ranges);
    let [at] = places.as_slice() else {
        return None;
    };
    let (before, behind) = (&test[..*at], &test[at + name.len()..]);
    let given = whole(value)
        .and_then(|inner| inner.strip_prefix(name)?.strip_prefix(" = "))
        .unwrap_or(value);
    if !reads_only(leaf)
        || !reads_only(given)
        || [" && ", " || ", " ? ", ", "]
            .iter()
            .any(|sign| leaf.contains(sign))
        || before.ends_with('&')
    {
        return None;
    }
    let alone = behind.is_empty() || behind.starts_with([' ', ')', ']']) || whole(value).is_some();
    Some(match alone {
        true => format!("{before}{value}{behind}"),
        false => format!("{before}({value}){behind}"),
    })
}

/// Whether `text`, a value, has no call, no assignment and no cast to a
/// volatile type. (That a variable or a member is one, it does not say.)
pub(super) fn reads_only(text: &str) -> bool {
    let code: String = (code_ranges(text).into_iter())
        .map(|range| &text[range])
        .collect();
    let bytes = code.as_bytes();
    !["++", "--", "volatile", "{", ";"]
        .iter()
        .any(|sign| code.contains(sign))
        && (code.match_indices('=')).all(|(at, _)| {
            let sign = |at: Option<usize>, of: &[u8]| {
                at.and_then(|at| bytes.get(at))
                    .is_some_and(|byte| of.contains(byte))
            };
            // `==`, `!=`, `<=` and `>=`, and not `<<=`.
            sign(Some(at + 1), b"=")
                || sign(at.checked_sub(1), b"=!")
                || sign(at.checked_sub(1), b"<>") && !sign(at.checked_sub(2), b"<>")
        })
        && (code.match_indices('(')).all(|(at, _)| {
            let before = code[..at].trim_end();
            match before.bytes().last() {
                Some(b')') => (before.rfind('('))
                    .is_some_and(|open| is_type(before[open + 1..before.len() - 1].trim_end())),
                Some(b'>') => before.len() != at,
                Some(byte) => !(ident_byte(byte) || byte == b']' || byte >= 0x80),
                None => true,
            }
        })
}

/// Whether `text` is the type of a number, or of a pointer: `uint32_t`,
/// `struct s *`. Another `name_t` may be a class.
pub(super) fn is_type(text: &str) -> bool {
    const NUMBERS: [&str; 23] = [
        "bool",
        "char",
        "short",
        "int",
        "float",
        "double",
        "int8_t",
        "int16_t",
        "int32_t",
        "int64_t",
        "uint8_t",
        "uint16_t",
        "uint32_t",
        "uint64_t",
        "size_t",
        "ssize_t",
        "ptrdiff_t",
        "intptr_t",
        "uintptr_t",
        "wchar_t",
        "char8_t",
        "char16_t",
        "char32_t",
    ];
    let pointed = text.strip_prefix("const ").filter(|_| text.ends_with('*'));
    let word = pointed.unwrap_or(text).trim_end_matches('*').trim_end();
    let word = word.strip_prefix("struct ").unwrap_or(word);
    !word.is_empty()
        && word.bytes().all(ident_byte)
        && (NUMBERS.contains(&text) || text.ends_with('*'))
}

/// Where each of `signs` stands in `text` outside all parentheses, literals
/// and remarks.
fn top(text: &str, signs: &[&'static str]) -> Vec<(usize, &'static str)> {
    let ranges = code_ranges(text);
    let mut depth = 0_i32;
    let mut found = Vec::new();
    for (at, byte) in text.bytes().enumerate() {
        if !in_code(&ranges, at) {
            continue;
        }
        match byte {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth == 0 => {
                if let Some(sign) = signs.iter().find(|sign| text[at..].starts_with(**sign)) {
                    found.push((at, *sign));
                }
            }
            _ => {}
        }
    }
    found
}

pub(super) const COMPARES: [&str; 6] = [" == ", " != ", " <= ", " >= ", " < ", " > "];

/// A condition as its tests.
#[derive(Debug, Clone)]
enum Test {
    One(String),
    Many { any: bool, parts: Vec<Test> },
}

impl Test {
    /// Reads `text`. None where it has a `?:`, an assignment or a comma
    /// outside parentheses.
    fn read(text: &str, depth: usize) -> Option<Self> {
        if depth > 32
            || !top(text, &[" ? ", "= ", ","]).iter().all(|&(at, sign)| {
                // `==`, `!=`, `<=` and `>=`, and not `<<=`.
                let left = &text[..at];
                sign == "= "
                    && left.ends_with(['=', '!', '<', '>'])
                    && left[..left.len() - 1].ends_with(' ')
            })
        {
            return None;
        }
        for (any, sign) in [(true, " || "), (false, " && ")] {
            let places = top(text, &[sign]);
            if places.is_empty() {
                continue;
            }
            let mut parts = Vec::new();
            let mut from = 0;
            for (at, _) in places {
                parts.push(Self::read(&text[from..at], depth + 1)?);
                from = at + sign.len();
            }
            parts.push(Self::read(&text[from..], depth + 1)?);
            return Some(Self::Many { any, parts });
        }
        if let Some(inner) = text.strip_prefix('!').and_then(whole)
            && !top(inner, &[" && ", " || "]).is_empty()
        {
            return Self::read(inner, depth + 1)?.negated();
        }
        // `(a || b)`, and not `(v = e)`.
        if let Some(inner) = whole(text)
            && !top(inner, &[" && ", " || "]).is_empty()
            && let Some(read) = Self::read(inner, depth + 1)
        {
            return Some(read);
        }
        Some(Self::One(text.to_owned()))
    }

    fn len(&self) -> usize {
        match self {
            Self::One(_) => 1,
            Self::Many { parts, .. } => parts.iter().map(Self::len).sum(),
        }
    }

    /// Whether each test is of a number or a pointer, as far as its text says:
    /// a comparison, a variable of such a type (`certain`), or what a cast
    /// makes one.
    fn whole_numbers(&self, certain: &dyn Fn(&str) -> Option<bool>) -> bool {
        match self {
            Self::Many { parts, .. } => parts.iter().all(|part| part.whole_numbers(certain)),
            Self::One(text) => {
                if !top(text, &COMPARES).is_empty() {
                    return true;
                }
                let bare = text.trim_start_matches('!');
                let bare = whole(bare).unwrap_or(bare);
                if compared(bare).is_some() {
                    return true;
                }
                let given = (bare.split_once(" = "))
                    .is_some_and(|(name, _)| numbered(name) && certain(name) == Some(true));
                let cast = (bare.strip_prefix('('))
                    .and_then(|rest| rest.split_once(')'))
                    .is_some_and(|(kind, _)| is_type(kind));
                given || cast && one(bare) || certain(bare) == Some(true)
            }
        }
    }

    /// The test that holds where this one does not. None where the text
    /// of that is not certain.
    fn negated(self) -> Option<Self> {
        match self {
            Self::Many { any, parts } => Some(Self::Many {
                any: !any,
                parts: parts
                    .into_iter()
                    .map(Self::negated)
                    .collect::<Option<_>>()?,
            }),
            Self::One(text) => behind_comma(&text, Self::negated)
                .or_else(|| opposite(&text))
                .map(Self::One),
        }
    }

    /// [`Self::negated`], with `!(a < b)` where the text has no other form for
    /// that. Of whole numbers (`kinds` gives the types of variables) it is
    /// `a >= b`.
    fn turned(self, kinds: &dyn Fn(&str) -> Option<String>) -> Option<Self> {
        match self {
            Self::Many { any, parts } => Some(Self::Many {
                any: !any,
                parts: (parts.into_iter())
                    .map(|part| part.turned(kinds))
                    .collect::<Option<_>>()?,
            }),
            Self::One(text) => behind_comma(&text, |test| test.turned(kinds))
                .or_else(|| opposite(&text))
                .or_else(|| other_order(&text, kinds))
                .or_else(|| (!top(&text, &COMPARES).is_empty()).then(|| format!("!({text})")))
                .map(Self::One),
        }
    }

    /// `level`: 0 alone, 1 in an `||`, 2 in an `&&`.
    fn text(&self, level: u8) -> String {
        match self {
            Self::One(text) => text.clone(),
            Self::Many { any, parts } => {
                let own = if *any { 1 } else { 2 };
                let text = (parts.iter())
                    .map(|part| part.text(own))
                    .collect::<Vec<_>>()
                    .join(if *any { " || " } else { " && " });
                match level > own || level == 1 && !any {
                    true => format!("({text})"),
                    false => text,
                }
            }
        }
    }
}

/// What the parentheses around all of `text` hold.
pub(super) fn whole(text: &str) -> Option<&str> {
    let end = text
        .strip_prefix('(')
        .and(closing(text, 0, &code_ranges(text)))?;
    (end + 1 == text.len()).then(|| &text[1..end])
}

/// `(v = e, !test)` for the opposite of `(v = e, test)`.
fn behind_comma(text: &str, opposite: impl Fn(Test) -> Option<Test>) -> Option<String> {
    let inner = whole(text)?;
    let &(at, _) = top(inner, &[", "]).last()?;
    let test = opposite(Test::read(&inner[at + 2..], 0)?)?;
    Some(format!("({}, {})", &inner[..at], test.text(0)))
}

/// The opposite of one test.
fn opposite(text: &str) -> Option<String> {
    let signs = top(
        text,
        &[
            " == ", " != ", " <= ", " >= ", " < ", " > ", " & ", " | ", " ^ ", " << ", " >> ",
            " + ", " - ", " * ", " / ", " % ",
        ],
    );
    let lower = |sign: &str| [" & ", " | ", " ^ "].contains(&sign);
    let compares: Vec<_> = signs
        .iter()
        .filter(|(_, sign)| COMPARES.contains(sign))
        .collect();
    match compares.as_slice() {
        [] if one(text) => match text.strip_prefix('!') {
            // `!(a)` and `!(a < b)`, and not `!(v = e)`.
            Some(rest) => Some(
                whole(rest)
                    .filter(|inner| one(inner) || compared(inner).is_some())
                    .unwrap_or(rest)
                    .to_owned(),
            ),
            None => Some(format!("!{text}")),
        },
        [(at, sign @ (" == " | " != "))] if !signs.iter().any(|(_, sign)| lower(sign)) => {
            let other = if *sign == " == " { " != " } else { " == " };
            Some(format!("{}{other}{}", &text[..*at], &text[at + 4..]))
        }
        _ => None,
    }
}

/// `a >= b` for `a < b`, where both are whole numbers or addresses.
fn other_order(text: &str, kinds: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let whole_type = |kind: &str| is_type(kind) && !["float", "double"].contains(&kind);
    let counts = |operand: &str| {
        let digits = operand.strip_prefix('-').unwrap_or(operand);
        let given = whole(operand).and_then(|inner| inner.split_once(" = "));
        let name = given.map_or(operand, |(name, _)| name);
        // (`1e5` and `1.0f` are none.)
        digits
            .strip_prefix("0x")
            .is_some_and(|rest| rest.bytes().all(|b| b.is_ascii_hexdigit()))
            || !digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit())
            || one(operand)
                && (operand.strip_prefix('('))
                    .and_then(|rest| rest.split_once(')'))
                    .is_some_and(|(kind, _)| whole_type(kind))
            || numbered(name) && kinds(name).is_some_and(|kind| whole_type(&kind))
    };
    if !top(text, &[" & ", " | ", " ^ ", " && ", " || "]).is_empty() {
        return None;
    }
    let [(at, sign)] = top(text, &COMPARES)[..] else {
        return None;
    };
    let other = match sign {
        " < " => " >= ",
        " >= " => " < ",
        " > " => " <= ",
        " <= " => " > ",
        _ => return None,
    };
    let (left, right) = (&text[..at], &text[at + sign.len()..]);
    (counts(left) && counts(right)).then(|| format!("{left}{other}{right}"))
}

#[cfg(test)]
#[path = "jump_tests_tests.rs"]
mod tests;
