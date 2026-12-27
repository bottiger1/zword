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
//!
//! Nothing is copied, so `T` may have labels; it keeps its own for other
//! jumps. A test is negated only where the text of the opposite is certain
//! without its types: not `<`, whose opposite is no `>=` for floats. And a
//! test that may be of a class, whose `||` or `!` may be its own, joins none.

use super::guesses::{closing, code_ranges, ident_byte, identifier_places, in_code};
use super::tail_copies::{
    Item, Path, declared, declares, find_label, jumps_to, list_at, list_at_mut, lists, mentions,
    numbered, printed, remark, seen,
};

/// Tests of one condition made here.
const MAX_TESTS: usize = 12;
/// Conditions made in one function.
const MAX_JOINED: usize = 64;

/// Join the tests of `tree` that jump into the arm of another; whether any
/// was.
pub(super) fn joined(tree: &mut Vec<Item>) -> bool {
    let mut changed = false;
    for _ in 0..MAX_JOINED {
        let mut ifs = Vec::new();
        find_ifs(tree, &mut Vec::new(), &mut ifs);
        let next = (ifs.iter()).find_map(|(path, index)| {
            let list = list_at(tree, path);
            let join = around(list, *index).or_else(|| behind(list, *index))?;
            made(tree, path, *index, &join)
        });
        let Some(next) = next else {
            break;
        };
        *tree = next;
        changed = true;
    }
    changed
}

fn find_ifs(list: &[Item], path: &mut Path, found: &mut Vec<(Path, usize)>) {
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
type Given<'a> = (&'a str, &'a str, &'a str);

/// Two tests that lead to one arm.
struct Join<'a> {
    /// The items of the list that this takes the place of.
    items: usize,
    label: &'a str,
    /// The conditions, and whether the arm runs where each holds.
    first: (&'a str, bool),
    second: (&'a str, bool),
    /// What stands before the second.
    before: Option<Given<'a>>,
    /// The arm, its label first.
    home: &'a [Item],
    /// What runs otherwise.
    rest: Vec<Item>,
    chained: bool,
}

fn condition(head: &str) -> Option<&str> {
    head.strip_prefix("if (")?.strip_suffix(')')
}

/// The label of the one jump that is all of `list`.
fn lone_jump(list: &[Item]) -> Option<&str> {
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
        return Some(Join {
            items: 1,
            label,
            first: (condition(head)?, holds),
            second: (condition(inner)?, jumps),
            before,
            home,
            rest: other.iter().chain(&arm[at + 1..]).cloned().collect(),
            chained: *chained,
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
    Some(Join {
        items: at + 2,
        label,
        first: (condition(head)?, true),
        second: (condition(second)?, holds),
        before,
        home,
        rest: rest.clone(),
        chained: false,
    })
}

/// `T v = e;` or `v = e;`, as (`T`, `v`, `e`).
fn assigned(text: &str) -> Option<Given<'_>> {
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
fn made(tree: &Vec<Item>, path: &Path, index: usize, join: &Join<'_>) -> Option<Vec<Item>> {
    // Two labels are one place; and an arm of remarks only prints nothing.
    if matches!(join.home.get(1), Some(Item::Label(_))) || join.home[1..].iter().all(remark) {
        return None;
    }
    let mut out = tree.clone();
    let mut second = join.second.0.to_owned();
    let mut declaration = None;
    let (mut place, mut at) = (path.clone(), index);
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
        if own {
            second = inside(&second, name, &converted(&kind, value))?;
            if join.before?.0.is_empty() {
                undeclared(&mut out, (&mut place, &mut at), name)?;
            }
        } else {
            second = inside(&second, name, &format!("({name} = {value})"))?;
            if !join.before?.0.is_empty() {
                // It is declared in front of the `if` now.
                let list = list_at(tree, path);
                // (Behind a label it would be no statement in C.)
                let labelled = (index.checked_sub(1).map(|at| &list[at]))
                    .is_some_and(|item| matches!(item, Item::Label(_) | Item::Case(_)));
                let others = (list.iter().enumerate())
                    .filter(|(at, _)| !(index..index + join.items).contains(at));
                if join.chained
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
    let certain = |name: &str| {
        if join.before.is_some_and(|(_, given, _)| given == name) {
            return Some(true);
        }
        let (at, line) = seen(tree, path, index + join.items, name)?;
        match &list_at(tree, &at)[line] {
            Item::Line(text) => listed(text).map(|(kind, _)| is_type(kind)),
            _ => None,
        }
    };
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
        false => test.clone().negated(),
    };
    let head = |any: bool| {
        let parts = vec![
            when(&first, join.first.1 == any)?,
            when(&second, join.second.1 == any)?,
        ];
        Some(format!("if ({})", Test::Many { any, parts }.text(0)))
    };
    let (to_home, to_rest) = (head(true), head(false).filter(|_| !join.rest.is_empty()));
    // With as few negations as can be, then in the order of the text.
    let mut home = join.home.to_vec();
    if !jumps_to(tree, join.label, 2) {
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
    let item = Item::If {
        head,
        then_,
        else_,
        short: false,
        chained: join.chained,
    };
    list_at_mut(&mut out, &place)?.splice(
        at..at + join.items,
        declaration.map(Item::Line).into_iter().chain([item]),
    );
    // Each label that is named is still there.
    find_label(&out, &mut Vec::new(), join.label)
        .map_or(!jumps_to(&out, join.label, 1), |_| true)
        .then_some(out)
}

/// The type and the names of `T a, b;` or `T a = e;`, where the names have it
/// as it is written.
fn listed(text: &str) -> Option<(&str, Vec<String>)> {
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
fn converted(kind: &str, value: &str) -> String {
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
fn one(text: &str) -> bool {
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
fn inside(test: &str, name: &str, value: &str) -> Option<String> {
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

/// Whether `text` is the type of a number, or of a pointer: `uint32_t`,
/// `struct s *`. Another `name_t` may be a class.
fn is_type(text: &str) -> bool {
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

const COMPARES: [&str; 6] = [" == ", " != ", " <= ", " >= ", " < ", " > "];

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
                let given = (bare.split_once(" = "))
                    .is_some_and(|(name, _)| numbered(name) && certain(name) == Some(true));
                let cast = (bare.strip_prefix('('))
                    .and_then(|rest| rest.split_once(')'))
                    .is_some_and(|(kind, _)| is_type(kind));
                given
                    || cast && one(bare)
                    || bare.bytes().all(ident_byte) && certain(bare) == Some(true)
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
            Self::One(text) => opposite(&text).map(Self::One),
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
fn whole(text: &str) -> Option<&str> {
    let end = text
        .strip_prefix('(')
        .and(closing(text, 0, &code_ranges(text)))?;
    (end + 1 == text.len()).then(|| &text[1..end])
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
            // `!(a)`, and not `!(v = e)`.
            Some(rest) => Some(
                whole(rest)
                    .filter(|inner| one(inner))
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

#[cfg(test)]
#[path = "jump_tests_tests.rs"]
mod tests;
