//! A test of a flag every way to it has set (the `--readable` view).
//!
//! ```c
//! if (a) { A; v = 0; } else { B; v = 1; }
//! if ((v & 1) != 0) { S }
//! ```
//!
//! is `if (a) { A } else { B; S }`: a compiler keeps such a flag for a
//! temporary that only one arm of a conditional expression makes, and tests it
//! where the expression ends. The test goes where all of this holds:
//!
//! - the variable is an integer of the function's own whose address nothing
//!   takes, and the statement before the test is an `if`;
//! - each way through that `if` ends with the variable at a known constant,
//!   or does not come to the test (a `return`, a jump). A label, a loop that
//!   gives it a value and any other assignment make it unknown;
//! - the constant decides the test, or its first part: `v && b` is `b` on the
//!   ways where `v` is set;
//! - the ways where it holds end in one place, and so do the others if the
//!   test has an `else`. So each statement still stands once, runs after the
//!   same ones, and no way runs one it did not.
//!
//! The assignments go with the last read of the variable.

use std::collections::BTreeSet;

use super::guesses::{closing, code_ranges, ident_byte, identifier_places, in_code};
use super::tail_copies::{
    Item, Kind, declared, leaves, lists, mentions, numbered, printed, remark, tree_of,
};
use super::unread_text::{address_taken, code_behind, idle, negated, parameters, places};

/// Tests taken out of one function, and the lines of one looked at.
const MAX_TESTS: usize = 64;
const MAX_LINES: usize = 4_000;
/// Values a variable may have where ways meet.
const MAX_VALUES: usize = 8;

/// The values a variable may have at a place: `None` where they are not
/// known, none of them where control does not come.
type Values = Option<BTreeSet<u64>>;

/// Take the tests of flags out of the function `lines`. Whether there was one.
pub(super) fn apply(lines: &mut Vec<String>) -> bool {
    let Some(at) = super::guesses::declaration(lines) else {
        return false;
    };
    let Some(end) = lines[at + 1..].iter().position(|line| line == "}") else {
        return false;
    };
    let end = at + 1 + end;
    if end - at > MAX_LINES || code_behind(&lines[end + 1..]) {
        return false;
    }
    let Some(mut tree) = tree_of(&lines[at], &lines[at + 1..=end]) else {
        return false;
    };
    let body = &lines[at + 1..end];
    let flags = flags(&tree, body);
    let own = parameters(&lines[at]);
    let mut left = MAX_TESTS;
    let mut decided: Vec<&Flag> = Vec::new();
    for flag in &flags {
        while left > 0 && decide(&mut tree, &None, flag) {
            left -= 1;
            if !decided.iter().any(|known| known.name == flag.name) {
                decided.push(flag);
            }
        }
    }
    if decided.is_empty() {
        return false;
    }
    for flag in decided {
        if only_set(&tree, flag) {
            unset(&mut tree, flag, &own);
        }
    }
    lines.splice(at + 1..end, printed(&tree));
    true
}

/// An integer variable of the function's own.
struct Flag {
    name: String,
    /// The largest constant it holds whatever the sign of its type is.
    most: u64,
}

/// The variables of `body` a constant is assigned to and an `if` tests.
fn flags(tree: &[Item], body: &[String]) -> Vec<Flag> {
    let mut tested = Vec::new();
    find_tested(tree, &mut tested);
    let mut out: Vec<Flag> = Vec::new();
    for name in tested {
        if out.iter().any(|flag| flag.name == name) || address_taken(body, &name) {
            continue;
        }
        let mut types = (body.iter())
            .filter(|line| !places(line, &name).is_empty())
            .filter(|line| declared(line).contains(&name))
            .map(|line| line.trim_start().split(' ').next().unwrap_or_default());
        let most = match types.next() {
            Some("bool") => 1,
            Some("uint8_t" | "int8_t" | "char") => 0x7f,
            Some("uint16_t" | "int16_t") => 0x7fff,
            Some("uint32_t" | "int32_t" | "int" | "uint64_t" | "int64_t") => 0x7fff_ffff,
            _ => continue,
        };
        if types.next().is_none() {
            out.push(Flag { name, most });
        }
    }
    out
}

/// The variables an `if` behind another one tests first.
fn find_tested(list: &[Item], out: &mut Vec<String>) {
    for (index, item) in list.iter().enumerate() {
        if let Item::If { head, .. } = item
            && index > 0
            && matches!(list[index - 1], Item::If { .. })
            && let Some(condition) = condition(head)
        {
            let from = condition.find(|c: char| c != '(' && c != '!').unwrap_or(0);
            let rest = &condition[from..];
            // `((uint8_t)v1 != 0)` starts with a cast.
            let rest = rest.split_once("_t)").map_or(rest, |(cast, rest)| {
                match cast.bytes().all(ident_byte) {
                    true => rest,
                    false => &condition[from..],
                }
            });
            let length = rest.bytes().take_while(|&byte| ident_byte(byte)).count();
            if numbered(&rest[..length]) {
                out.push(rest[..length].to_owned());
            }
        }
        for inner in lists(item) {
            find_tested(inner, out);
        }
    }
}

/// `c` of `if (c)`.
fn condition(head: &str) -> Option<&str> {
    head.strip_prefix("if (")?.strip_suffix(')')
}

fn number(text: &str) -> Option<u64> {
    let text = text.trim_end_matches(['u', 'U', 'l', 'L']);
    match text {
        "true" => Some(1),
        "false" => Some(0),
        _ => match text.strip_prefix("0x") {
            Some(digits) => u64::from_str_radix(digits, 16).ok(),
            None => text.parse().ok(),
        },
    }
}

impl Flag {
    fn known(&self, value: u64) -> Values {
        (value <= self.most).then(|| BTreeSet::from([value]))
    }

    /// Whether `text` may give the variable a value.
    fn sets(&self, text: &str) -> bool {
        places(text, &self.name).into_iter().any(|at| {
            let after = text[at + self.name.len()..].trim_start();
            let before = text[..at].trim_end();
            let assigned = after.find('=').is_some_and(|equals| {
                after[equals + 1..].bytes().next() != Some(b'=')
                    && after[..equals]
                        .bytes()
                        .all(|byte| b"+-*/%&|^<>".contains(&byte))
                    && !matches!(&after[..equals], "<" | ">")
            });
            assigned
                || ["++", "--"]
                    .iter()
                    .any(|step| after.starts_with(step) || before.ends_with(step))
        })
    }

    /// The values behind `text`, a statement, where it has `values` before.
    fn behind(&self, text: &str, values: Values) -> Values {
        if places(text, &self.name).is_empty() {
            return match leaves(&[Item::Line(text.to_owned())]) {
                true => Some(BTreeSet::new()),
                false => values,
            };
        }
        if let Some(value) = self.given(text) {
            if let Some(value) = number(value) {
                return self.known(value);
            }
            let (value, by) = value
                .strip_prefix(&*self.name)
                .and_then(|rest| rest.strip_prefix(' '))
                .and_then(|rest| rest.split_once(' '))
                .and_then(|(operator, by)| Some((operator, number(by)?)))?;
            let mut out = BTreeSet::new();
            for known in values? {
                let new = match value {
                    "&" => known & by,
                    "|" => known | by,
                    "^" => known ^ by,
                    "+" => known.checked_add(by)?,
                    _ => return None,
                };
                if new > self.most {
                    return None;
                }
                out.insert(new);
            }
            return Some(out);
        }
        if self.sets(text) || declared(text).contains(&self.name) {
            return None;
        }
        match leaves(&[Item::Line(text.to_owned())]) {
            true => Some(BTreeSet::new()),
            false => values,
        }
    }

    /// `x` of the statement `v = x;`, which may declare `v`.
    fn given<'t>(&self, text: &'t str) -> Option<&'t str> {
        let statement = text.trim().strip_suffix(';')?;
        let (target, value) = statement.split_once(" = ")?;
        let name = target.rsplit(' ').next()?;
        let plain = target.bytes().all(|byte| ident_byte(byte) || byte == b' ');
        (plain && name == self.name && !value.contains(['=', ',', ';', '"', '\''])).then_some(value)
    }

    /// The values behind `item`.
    fn past(&self, item: &Item, values: Values) -> Values {
        match item {
            Item::Line(text) => self.behind(text, values),
            // Something else may come here.
            Item::Label(_) | Item::Case(_) => None,
            Item::If {
                head, then_, else_, ..
            } => {
                if self.sets(head) {
                    return None;
                }
                let mut out = self.end(then_, values.clone())?;
                out.extend(match else_ {
                    Some(list) => self.end(list, values)?,
                    None => values?,
                });
                (out.len() <= MAX_VALUES).then_some(out)
            }
            Item::Block { head, close, .. } => {
                let same = !self.sets(head) && !self.sets(close) && self.keeps(lists(item)[0]);
                same.then_some(values).flatten()
            }
        }
    }

    /// Whether nothing in `list` gives the variable a value, and nothing jumps
    /// into it.
    fn keeps(&self, list: &[Item]) -> bool {
        list.iter().all(|item| {
            let own = match item {
                Item::Label(_) => false,
                Item::Case(_) => true,
                Item::Line(text) => !self.sets(text),
                Item::If { head, .. } => !self.sets(head),
                Item::Block { head, close, .. } => !self.sets(head) && !self.sets(close),
            };
            own && lists(item).into_iter().all(|inner| self.keeps(inner))
        })
    }

    /// The values at the end of `list`.
    fn end(&self, list: &[Item], values: Values) -> Values {
        list.iter()
            .fold(values, |values, item| self.past(item, values))
    }
}

/// A place in the arms of an `if`: the end of the list at `path`, or a new
/// `else` of its `if` at the index.
#[derive(PartialEq, Eq)]
struct Place {
    path: Vec<(usize, usize)>,
    new_else: Option<usize>,
}

/// A test of a flag against constants, and what follows its `&&`.
struct Test<'t> {
    /// The bits it takes.
    mask: u64,
    /// What it compares them with, and whether for being equal.
    with: u64,
    equal: bool,
    rest: Option<&'t str>,
}

impl<'t> Test<'t> {
    fn of(flag: &Flag, condition: &'t str) -> Option<Self> {
        let ranges = code_ranges(condition);
        let mut depth = 0usize;
        let mut first = condition.len();
        for (at, byte) in condition.bytes().enumerate() {
            if !in_code(&ranges, at) {
                continue;
            }
            match byte {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => depth = depth.checked_sub(1)?,
                b'?' | b',' if depth == 0 => return None,
                _ if depth == 0 && condition[at..].starts_with(" || ") => return None,
                _ if depth == 0 && condition[at..].starts_with(" && ") => {
                    first = first.min(at);
                }
                _ => {}
            }
        }
        let rest = condition.get(first + " && ".len()..);
        let (mask, with, equal) = Self::part(flag, &condition[..first])?;
        Some(Test {
            mask,
            with,
            equal,
            rest,
        })
    }

    fn part(flag: &Flag, text: &str) -> Option<(u64, u64, bool)> {
        if let Some(inner) = text.strip_prefix('!') {
            let (mask, with, equal) = Self::part(flag, inner)?;
            return Some((mask, with, !equal));
        }
        if text.starts_with('(') && closing(text, 0, &code_ranges(text)) == Some(text.len() - 1) {
            return Self::part(flag, &text[1..text.len() - 1]);
        }
        for (sign, equal) in [(" == ", true), (" != ", false)] {
            if let Some((left, right)) = text.split_once(sign) {
                return Some((Self::bits(flag, left)?, number(right)?, equal));
            }
        }
        // `v` and `v & 1` are tests for not being 0.
        Some((Self::bits(flag, text)?, 0, false))
    }

    /// The bits `v`, `(uint8_t)v`, `v & 1` or `(v & 1)` takes.
    fn bits(flag: &Flag, text: &str) -> Option<u64> {
        let text = match text.starts_with('(') && text.ends_with(')') {
            true => &text[1..text.len() - 1],
            false => text,
        };
        let (value, mask) = match text.split_once(" & ") {
            Some((value, mask)) => (value, number(mask)?),
            None => (text, u64::MAX),
        };
        let (value, narrow) = match value
            .strip_prefix('(')
            .and_then(|rest| rest.split_once(')'))
        {
            Some(("uint8_t" | "int8_t" | "bool", rest)) => (rest, 0x7f),
            Some(("uint16_t" | "int16_t", rest)) => (rest, 0x7fff),
            Some(("uint32_t" | "int32_t", rest)) => (rest, 0x7fff_ffff),
            Some(_) => return None,
            None => (value, u64::MAX),
        };
        // A cast that cuts nothing: every constant fits.
        (value == flag.name && flag.most <= narrow).then_some(mask)
    }

    fn holds(&self, value: u64) -> bool {
        (value & self.mask == self.with) == self.equal
    }

    /// What the test is for `values`: `None` for some of them this and for
    /// some that.
    fn decided(&self, values: &BTreeSet<u64>) -> Option<bool> {
        let mut each = values.iter().map(|&value| self.holds(value));
        let first = each.next().unwrap_or(false);
        each.all(|other| other == first).then_some(first)
    }

    /// The places at the ends of `list` where the test is `wanted`: the
    /// shortest list of them. `None` where a value is not known.
    fn places(
        &self,
        flag: &Flag,
        list: &[Item],
        before: Values,
        wanted: bool,
        path: &[(usize, usize)],
    ) -> Option<Vec<Place>> {
        let values = flag.end(list, before.clone())?;
        if let Some(decided) = self.decided(&values) {
            let here = decided == wanted && !values.is_empty();
            return Some(match here {
                true => vec![Place {
                    path: path.to_vec(),
                    new_else: None,
                }],
                false => Vec::new(),
            });
        }
        let last = list.iter().rposition(|item| !remark(item))?;
        let Item::If { then_, else_, .. } = &list[last] else {
            return None;
        };
        let before = flag.end(&list[..last], before);
        let within = |slot: usize| -> Vec<(usize, usize)> {
            path.iter().copied().chain([(last, slot)]).collect()
        };
        let mut out = self.places(flag, then_, before.clone(), wanted, &within(0))?;
        match else_ {
            Some(list) => out.extend(self.places(flag, list, before, wanted, &within(1))?),
            None => {
                let before = before?;
                if self.decided(&before)? == wanted && !before.is_empty() {
                    out.push(Place {
                        path: path.to_vec(),
                        new_else: Some(last),
                    });
                }
            }
        }
        Some(out)
    }
}

/// Take one test of `flag` out of `list`, which it has `values` before.
fn decide(list: &mut Vec<Item>, start: &Values, flag: &Flag) -> bool {
    let mut values = start.clone();
    for index in 0..list.len() {
        if index > 0
            && matches!(list[index - 1], Item::If { .. })
            && let Some(new) = decided(list, index, start, flag)
        {
            *list = new;
            return true;
        }
        let inner = match &list[index] {
            Item::If { head, .. } if !flag.sets(head) => values.clone(),
            _ => None,
        };
        let found = match &mut list[index] {
            Item::If { then_, else_, .. } => {
                decide(then_, &inner, flag)
                    || else_
                        .as_mut()
                        .is_some_and(|else_| decide(else_, &inner, flag))
            }
            Item::Block { kind, body, .. } if *kind != Kind::Type => decide(body, &None, flag),
            _ => false,
        };
        if found {
            return true;
        }
        values = flag.past(&list[index], values);
    }
    false
}

/// `list` without the test of `flag` at `index`, which has the values `start`
/// at its start.
fn decided(list: &[Item], index: usize, start: &Values, flag: &Flag) -> Option<Vec<Item>> {
    let Item::If {
        head,
        then_,
        else_,
        short,
        ..
    } = &list[index]
    else {
        return None;
    };
    let test = Test::of(flag, condition(head)?)?;
    if test.rest.is_some() && else_.is_some() {
        return None;
    }
    let one = |wanted: bool| -> Option<Place> {
        let mut found = test.places(flag, &list[..index], start.clone(), wanted, &[])?;
        let place = found.pop()?;
        let inside = !place.path.is_empty() || place.new_else.is_some();
        (found.is_empty() && inside).then_some(place)
    };
    let holds = one(true)?;
    let other = match else_ {
        Some(_) => Some(one(false)?),
        None => None,
    };
    let body = match test.rest {
        Some(rest) => vec![Item::If {
            head: format!("if ({rest})"),
            then_: then_.clone(),
            else_: None,
            short: *short,
            chained: false,
        }],
        None => then_.clone(),
    };
    let mut new = list.to_vec();
    new.remove(index);
    put(&mut new, &holds, body)?;
    if let (Some(other), Some(else_)) = (other, else_) {
        put(&mut new, &other, else_.clone())?;
    }
    Some(new)
}

/// Put `body` at `place`. `None` where a name would mean another variable.
fn put(list: &mut Vec<Item>, place: &Place, body: Vec<Item>) -> Option<()> {
    let (mut read, mut made) = (Vec::new(), Vec::new());
    mentions(&body, &mut read, &mut made);
    let mut at = list;
    for &(index, slot) in &place.path {
        let Item::If {
            then_,
            else_,
            short,
            ..
        } = &mut at[index]
        else {
            return None;
        };
        *short = false;
        at = match slot {
            0 => then_,
            _ => else_.as_mut()?,
        };
        let (mut there, mut own) = (Vec::new(), Vec::new());
        mentions(at, &mut there, &mut own);
        if own.iter().any(|name| read.contains(name))
            || made.iter().any(|name| there.contains(name))
        {
            return None;
        }
    }
    match place.new_else {
        Some(index) => {
            let Item::If { else_, short, .. } = &mut at[index] else {
                return None;
            };
            if else_.is_some() {
                return None;
            }
            *short = false;
            *else_ = Some(body);
        }
        None => at.extend(body),
    }
    Some(())
}

/// Whether nothing in `list` reads the variable but to give it a value.
fn only_set(list: &[Item], flag: &Flag) -> bool {
    list.iter().all(|item| {
        let own = match item {
            Item::Line(text) => {
                !names(text, flag) || set_alone(text, flag) || {
                    // `bool v1, v2;`
                    declared(text).contains(&flag.name)
                        && !text.contains(['=', '(', '/'])
                        && places(text, &flag.name).len() == 1
                }
            }
            Item::If { head, .. } => !names(head, flag),
            Item::Block { head, close, .. } => !names(head, flag) && !names(close, flag),
            Item::Label(_) | Item::Case(_) => true,
        };
        own && lists(item).into_iter().all(|inner| only_set(inner, flag))
    })
}

/// Whether `text` names the variable, in a comment too.
fn names(text: &str, flag: &Flag) -> bool {
    let all = 0..text.len();
    !identifier_places(text, &flag.name, std::slice::from_ref(&all)).is_empty()
}

/// Whether `text` is `v = 1;`, `bool v = 1;` or `v = v & 1;`.
fn set_alone(text: &str, flag: &Flag) -> bool {
    flag.given(text).is_some_and(|value| {
        number(value).is_some()
            || (value.strip_prefix(&*flag.name))
                .and_then(|rest| rest.strip_prefix(' '))
                .and_then(|rest| rest.split_once(' '))
                .is_some_and(|(_, by)| number(by).is_some())
    })
}

/// Leave out the assignments of `flag`, and the arms they were alone in.
fn unset(list: &mut Vec<Item>, flag: &Flag, own: &[String]) {
    let mut index = 0;
    while index < list.len() {
        let gone = match &mut list[index] {
            Item::Line(text) => set_alone(text, flag),
            Item::If {
                head,
                then_,
                else_,
                short,
                ..
            } => {
                let had = (
                    !then_.is_empty(),
                    else_.as_ref().is_some_and(|l| !l.is_empty()),
                );
                unset(then_, flag, own);
                if let Some(else_) = else_ {
                    unset(else_, flag, own);
                }
                if had.1 && else_.as_ref().is_some_and(Vec::is_empty) {
                    *else_ = None;
                }
                *short &= then_.len() == 1;
                let empty = had.0 && then_.is_empty();
                match (empty, else_.take(), condition(head).map(str::to_owned)) {
                    (true, Some(mut other), Some(condition)) if !other.is_empty() => {
                        if let [Item::If { chained, .. }] = other.as_mut_slice() {
                            *chained = false;
                        }
                        *head = format!("if ({})", negated(&condition));
                        *then_ = other;
                        false
                    }
                    (true, None, Some(condition)) => idle(&condition, own),
                    (_, other, _) => {
                        *else_ = other;
                        false
                    }
                }
            }
            Item::Block { kind, body, .. } if *kind != Kind::Type => {
                unset(body, flag, own);
                false
            }
            _ => false,
        };
        // A label needs a statement behind it.
        let labelled = index > 0
            && matches!(list[index - 1], Item::Label(_) | Item::Case(_))
            && index + 1 == list.len();
        match (gone, labelled) {
            (true, true) => {
                list[index] = Item::Line(";".to_owned());
                index += 1;
            }
            (true, false) => {
                list.remove(index);
            }
            _ => index += 1,
        }
    }
}

#[cfg(test)]
#[path = "known_flags_tests.rs"]
mod tests;
