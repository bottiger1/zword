//! Two variables of the text that are one (the readable view).
//!
//! `float v8 = rdx[0]; v9 = v8; if (v3 != v8) break;` is `v9 = rdx[0];
//! if (v3 != v9) break;`: a compiler copies a register to keep a value over
//! a join or a call, and the program has one variable. A copy `v9 = v8;`
//! between two variables of one type goes, and both get one name, where no
//! statement writes either of them while the other's value is still to be
//! read, on any way through the body. The two parts of a swap, or an old
//! value kept over a loop, are read after such a write and stay two.
//!
//! What an exception runs is printed behind the body (`landing_pad_1281`) and
//! reads its variables as the call that threw left them. No way of the body
//! leads there, so a copy goes only where neither of the two is named outside
//! the body.

use std::collections::BTreeSet;

use super::scan::Scan;
use super::stack_arrays::{Body, is_type, matching, word, words};
use super::text_flow::Flow;
use crate::types::register_locals::{Named, joined_name};

/// Copies looked at in one function.
const MOST: usize = 512;

/// What a line does with a variable.
#[derive(Clone, Copy, Default)]
struct Use {
    reads: bool,
    writes: bool,
    /// The line gives it a new value whichever way it runs.
    kills: bool,
}

/// Where a variable is declared.
struct Declared {
    name: String,
    line: usize,
    /// `float v1 = 2.0f;`, and not `float v1, v2;`.
    with_value: bool,
}

struct Text<'l> {
    body: Body<'l>,
    lines: Vec<String>,
    /// The code of each line (`Scan::code`).
    code: Vec<String>,
    /// The line of the declaration of the function.
    header: usize,
    next: Vec<Vec<usize>>,
    before: Vec<Vec<usize>>,
    parameters: BTreeSet<String>,
}

/// Makes one variable of two where a copy joins them.
/// Not where a variable of `named` would lose the name it is going to get.
pub(super) fn apply(lines: &mut Vec<String>, named: &[Named]) {
    let Some(header) = super::guesses::declaration(lines) else {
        return;
    };
    let copies: Vec<usize> = (header + 1..lines.len())
        .filter(|&at| copy(&lines[at]).is_some())
        .take(MOST)
        .collect();
    if copies.is_empty() {
        return;
    }
    let range = super::stack_objects::routine(lines, header);
    let Some(next) = Flow::of(&lines[range.clone()]).map(Flow::into_next) else {
        return;
    };
    let mut before = vec![Vec::new(); next.len()];
    for (at, after) in next.iter().enumerate() {
        for &to in after {
            before[to].push(at);
        }
    }
    let Some(body) = Body::of(lines, header) else {
        return;
    };
    let mut text = Text {
        parameters: parameters(&lines[header]),
        code: body.code.clone(),
        lines: lines.clone(),
        header,
        next,
        before,
        body,
    };
    let mut changed = false;
    for at in copies {
        if range.contains(&at) {
            changed |= text.join(at, named);
        }
    }
    if changed {
        let blank: Vec<bool> = (lines.iter().zip(&text.lines))
            .map(|(old, new)| !old.is_empty() && new.is_empty())
            .collect();
        let mut kept = text.lines;
        let mut blank = blank.into_iter();
        kept.retain(|_| blank.next() != Some(true));
        *lines = kept;
    }
}

/// The names of the parameters.
fn parameters(header: &str) -> BTreeSet<String> {
    let header = Scan::of(header).code();
    let list = header.split_once('(').map_or("", |(_, list)| list);
    list.split(',')
        .filter(|parameter| !parameter.contains('&'))
        .filter_map(|parameter| words(parameter).last())
        .map(|(_, name)| name.to_owned())
        .collect()
}

/// `v9` and `v8` of the line `v9 = v8;` or `float v9 = v8;`.
fn copy(line: &str) -> Option<(&str, &str)> {
    let (target, value) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    let plain = |name: &str| name.bytes().all(word) && name.starts_with(char::is_alphabetic);
    let (at, name) = words(target).last()?;
    let ty = &target[..at];
    (plain(value)
        && target.ends_with(name)
        && plain(name)
        && name != value
        && (ty.is_empty() || ty.ends_with([' ', '*']) && !ty.starts_with('*'))
        && ty
            .bytes()
            .all(|byte| word(byte) || matches!(byte, b' ' | b'*' | b':' | b'<' | b'>')))
    .then_some((name, value))
}

/// `v12`: a name that says nothing.
pub(super) fn numbered(name: &str) -> bool {
    name.strip_prefix('v')
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()))
}

/// `struct s*` and `struct s *` as one.
fn spelled(ty: &str) -> String {
    let base = ty.trim_end_matches(['*', ' ']);
    format!(
        "{base}{}",
        "*".repeat(ty[base.len()..].matches('*').count())
    )
}

impl Text<'_> {
    /// Joins the variables of the copy at `at`.
    fn join(&mut self, at: usize, names: &[Named]) -> bool {
        let Some((to, from)) = copy(&self.lines[at]) else {
            return false;
        };
        let (to, from) = (to.to_owned(), from.to_owned());
        if self.value_like(&to).is_none()
            || self.value_like(&to) != self.value_like(&from)
            || self.parameters.contains(&to)
        {
            return false;
        }
        let parameter = self.parameters.contains(&from);
        let Some(there) = self.declared(&to) else {
            return false;
        };
        let here = self.declared(&from);
        // The declaration that stays, the one that goes, and the name.
        let (dropped, name) = if parameter {
            (there, from.clone())
        } else {
            let Some(here) = here else {
                return false;
            };
            let one_list = here.line == there.line;
            let dropped = if one_list || self.encloses(&here, &there) {
                self.later(here, there)
            } else if self.encloses(&there, &here) {
                self.later(there, here)
            } else {
                return false;
            };
            let first = if dropped.line == at { &from } else { &to };
            let name = match (numbered(&to), numbered(&from)) {
                (true, true) => first.clone(),
                (true, false) => from.clone(),
                (false, true) => to.clone(),
                (false, false) => return false,
            };
            (dropped, name)
        };
        let gone = if name == to { from.clone() } else { to.clone() };
        let end = self.header + 1 + self.next.len();
        if !numbered(&gone)
            || super::literals::slot_name(&name)
            || self.named_outside(&gone, end)
            // What stands before the body tells of the value a parameter has
            // there; it is never written (below).
            || if parameter {
                named_in(&self.lines[end..], &name)
            } else {
                self.named_outside(&name, end)
            }
        {
            return false;
        }
        let Some((first, second)) = self.uses(&to).zip(self.uses(&from)) else {
            return false;
        };
        let same = |line: usize| {
            copy(&self.lines[line]).is_some_and(|(one, other)| {
                one == to && other == from || one == from && other == to
            })
        };
        let only_copies = |uses: &[Use]| {
            !(uses.iter().enumerate())
                .any(|(line, used)| used.writes && !same(self.header + 1 + line))
        };
        // The name of a parameter says what the caller passed, and another
        // name what its own values are: the nameless one brings no new ones.
        let named = if numbered(&name) {
            true
        } else {
            only_copies(if gone == to { &first } else { &second })
        };
        if !named || parameter && second.iter().any(|line| line.writes) {
            return false;
        }
        if self.interfere(&first, &second, parameter, same) {
            return false;
        }
        let copies = (self.header + 1..end).filter(|&line| same(line)).count();
        let Some(shown) = joined_name(&self.lines, names, (&gone, &name), copies) else {
            return false;
        };
        let (gone, name) = match shown == name {
            true => (&gone, &name),
            false if numbered(&name) => (&name, &gone),
            false => return false,
        };
        self.rename(gone, name, &dropped)
    }

    /// Whether a line that is not of the body, which ends at `end`, names
    /// `name`: how a value comes there is not told.
    fn named_outside(&self, name: &str, end: usize) -> bool {
        named_in(&self.lines[..=self.header], name) || named_in(&self.lines[end..], name)
    }

    /// The type of a variable that is the text's own and has no address.
    fn value_like(&self, name: &str) -> Option<String> {
        let own = self.body.locals.contains(name) || self.parameters.contains(name);
        let ty = self.body.types.get(name).filter(|ty| !ty.is_empty())?;
        (own && !self.body.addressed.contains(name)).then(|| spelled(ty))
    }

    /// The one declaration of `name`.
    fn declared(&self, name: &str) -> Option<Declared> {
        let mut found = None;
        for (line, code) in self.code.iter().enumerate().skip(self.header + 1) {
            let code = code.trim();
            if code.starts_with("extern ")
                || !code.starts_with(char::is_alphabetic)
                || !words(code).any(|(_, word)| word == name)
            {
                continue;
            }
            let declarator = code.split([';', '=']).next().unwrap_or("").trim_end();
            let with_value = code.contains(" = ");
            let mut names = declarator.split(", ");
            let first = names.next().unwrap_or("");
            let ty = first
                .strip_suffix(name)
                .filter(|ty| ty.ends_with([' ', '*']) && is_type(ty.trim_end()));
            let listed = !with_value
                && first
                    .rsplit_once([' ', '*'])
                    .is_some_and(|(ty, _)| is_type(ty.trim_end()))
                && names.any(|other| other.trim_start_matches('*') == name);
            // `for (uint32_t v1 = 0; ...) {` ends otherwise.
            if ty.is_none() && !listed {
                if code
                    .strip_prefix("for (")
                    .and_then(|code| code.split([';', '=']).next())
                    .is_some_and(|code| code.trim_end().ends_with(&format!(" {name}")))
                {
                    return None;
                }
                continue;
            }
            if found.is_some() || !code.ends_with(';') || code.matches(';').count() != 1 {
                return None;
            }
            found = Some(Declared {
                name: name.to_owned(),
                line,
                with_value,
            });
        }
        found
    }

    /// Whether what `outer` declares is known where `inner` stands.
    fn encloses(&self, outer: &Declared, inner: &Declared) -> bool {
        let block = self.body.inside[outer.line];
        let mut at = self.body.inside[inner.line];
        while at != block {
            let Some(line) = at else {
                return false;
            };
            at = self.body.inside[line];
        }
        outer.line < inner.line
    }

    /// The declaration of `outer` and `inner` that goes: the one inside, but
    /// `uint32_t v2;` where the other gives the first value in its block.
    fn later(&self, outer: Declared, inner: Declared) -> Declared {
        let names = |line: usize| {
            words(&self.code[line]).any(|(_, word)| word == outer.name || word == inner.name)
        };
        if !outer.with_value
            && inner.with_value
            && self.body.inside[outer.line] == self.body.inside[inner.line]
            && !(outer.line + 1..inner.line).any(names)
            && !words(&self.code[inner.line]).any(|(_, word)| word == outer.name)
        {
            outer
        } else {
            inner
        }
    }

    /// What each line of the body does with `name`; `None` where one is not
    /// read here.
    fn uses(&self, name: &str) -> Option<Vec<Use>> {
        let start = self.header + 1;
        let declared = self.declared(name).map(|known| known.line);
        (start..start + self.next.len())
            .map(|at| self.used(at, name, declared))
            .collect()
    }

    fn used(&self, at: usize, name: &str, declared: Option<usize>) -> Option<Use> {
        let line = &self.lines[at];
        let mut found = Use::default();
        if !line.contains(name) {
            return Some(found);
        }
        let scan = Scan::of(line);
        // A comment tells of the value; a literal has another `v1`.
        found.reads =
            (scan.comments()).any(|comment| words(&line[comment]).any(|(_, word)| word == name));
        for (start, _) in scan.words().filter(|(_, word)| *word == name) {
            let after = line[start + name.len()..].trim_start();
            let before = &line[..start];
            // `&rax=v1` of an instruction written out writes it.
            let other = ["&", "=", "++", "--", ".", "->", "::", "@"];
            if other
                .iter()
                .any(|end| before.trim_end_matches(' ').ends_with(end))
                && !before.ends_with(" = ")
                && !["== ", "!= ", "<= ", ">= ", "&& ", " & "]
                    .iter()
                    .any(|end| before.ends_with(end))
                || after.starts_with('.')
                || after.starts_with("::")
                || after.starts_with("++")
                || after.starts_with("--")
            {
                return None;
            }
            // `*v1 = 2;` and `*(uint64_t*)v1 = 2;` read it: only behind a type,
            // a bracket that opens, a blank or nothing it is given the value.
            let stored = before.ends_with(['*', ')']) && declared != Some(at);
            let sign = after.starts_with('=') && !after.starts_with("==");
            if sign && !stored && !(before.is_empty() || before.ends_with([' ', '(', '*'])) {
                return None;
            }
            let assigned = !stored && sign;
            if !assigned {
                let compound = after.starts_with("<<=")
                    || after.starts_with(">>=")
                    || after.get(1..2) == Some("=")
                        && after.starts_with(['+', '-', '*', '/', '%', '&', '|', '^']);
                if compound {
                    return None;
                }
                found.reads |= declared != Some(at);
                continue;
            }
            found.writes = true;
            // Behind `if (..)`, `else` or a label it may not run.
            let start = before.trim();
            found.kills = start.is_empty() || declared == Some(at) && is_type(start);
        }
        // Its own reads run first.
        found.kills &= self.statement(at).is_some();
        Some(found)
    }

    /// Whether line `at` is one assignment that may stand behind an `if`:
    /// what it reads it reads before it writes.
    fn statement(&self, at: usize) -> Option<()> {
        let code = self.code[at].trim().strip_suffix(';')?;
        if code.contains(';') || assignments(code) != 1 {
            return None;
        }
        let code = match code.strip_prefix("if ") {
            Some(rest) => &rest[matching(rest, 0)? + 1..],
            None => code,
        };
        let (target, _) = code.split_once(" = ")?;
        // `} while (c && (v2 = f(v1)) != v1);` goes on after it writes.
        if target.starts_with('}') || target.matches('(').count() != target.matches(')').count() {
            return None;
        }
        (!target.contains('?') && assignments(&format!("{target} = 0")) == 1).then_some(())
    }

    /// Whether one of two variables is written while the other's value is
    /// still to be read, at a line that is no copy between them (`same`).
    fn interfere(
        &self,
        first: &[Use],
        second: &[Use],
        parameter: bool,
        same: impl Fn(usize) -> bool,
    ) -> bool {
        let (one, two) = (self.live(first), self.live(second));
        // A line that nothing leads to: the ways to it are not known.
        if (1..self.next.len()).any(|at| self.before[at].is_empty() && (one[at].0 || two[at].0)) {
            return true;
        }
        // `second` has the caller's value from the start.
        if parameter && one.first().is_some_and(|&(before, _)| before) {
            return true;
        }
        (0..self.next.len()).any(|at| {
            let (a, b) = (first[at], second[at]);
            if !a.writes && !b.writes || same(self.header + 1 + at) {
                return false;
            }
            a.writes && two[at].1
                || b.writes && one[at].1
                || a.writes && b.writes
                || (a.writes && b.reads || b.writes && a.reads)
                    && self.statement(self.header + 1 + at).is_none()
        })
    }

    /// For each line, whether the value of a variable is still to be read
    /// before it and after it.
    fn live(&self, uses: &[Use]) -> Vec<(bool, bool)> {
        let mut live = vec![(false, false); uses.len()];
        let mut work: Vec<usize> = (0..uses.len()).filter(|&at| uses[at].reads).collect();
        while let Some(at) = work.pop() {
            if std::mem::replace(&mut live[at].0, true) {
                continue;
            }
            for &from in &self.before[at] {
                live[from].1 = true;
                if !uses[from].kills && !live[from].0 {
                    work.push(from);
                }
            }
        }
        live
    }

    /// Gives `gone` the name `name`, without its declaration and without the
    /// copies between the two.
    fn rename(&mut self, gone: &str, name: &str, dropped: &Declared) -> bool {
        let mut lines = self.lines.clone();
        for line in &mut lines[self.header + 1..self.header + 1 + self.next.len()] {
            let scan = Scan::of(line);
            let noted = scan.comments().flat_map(|comment| {
                let words = words(&line[comment.clone()]);
                words.map(move |(at, word)| (comment.start + at, word))
            });
            let mut places: Vec<usize> = (scan.words().chain(noted))
                .filter(|(_, word)| *word == gone)
                .map(|(at, _)| at)
                .collect();
            places.sort_unstable();
            for at in places.into_iter().rev() {
                line.replace_range(at..at + gone.len(), name);
            }
        }
        // The declaration that goes: of a value it leaves the assignment.
        let line = &lines[dropped.line];
        let indent = &line[..line.len() - line.trim_start().len()];
        let replaced = if dropped.with_value {
            let Some(at) = line.find(&format!("{name} = ")) else {
                return false;
            };
            format!("{indent}{}", &line[at..])
        } else {
            let old = self.lines[dropped.line].trim();
            let Some(list) = old.strip_suffix(';') else {
                return false;
            };
            let which = if words(old).any(|(_, word)| word == gone) {
                gone
            } else {
                name
            };
            let mut names = list.split(", ");
            let Some(first) = names.next() else {
                return false;
            };
            let Some((base, stars)) = words(first)
                .last()
                .map(|(at, _)| first[..at].trim_end())
                .map(|ty| ty.split_at(ty.trim_end_matches(['*', ' ']).len()))
            else {
                return false;
            };
            let first = format!(
                "{}{}",
                stars.trim(),
                words(first).last().map_or("", |w| w.1)
            );
            let left: Vec<&str> = std::iter::once(first.as_str())
                .chain(names)
                .filter(|item| item.trim_start_matches('*') != which)
                .collect();
            if left.is_empty() {
                String::new()
            } else {
                format!("{indent}{base} {};", left.join(", "))
            }
        };
        lines[dropped.line] = replaced;
        let start = self.header + 1;
        let own = format!("{name} = {name};");
        for at in start..start + self.next.len() {
            if lines[at].trim() == own || lines[at].trim().ends_with(&format!(" {own}")) {
                if lines[at].trim() != own && copy(&self.lines[at]).is_none() {
                    return false;
                }
                // A block or a label needs a statement.
                let before = (start..at).rev().find(|&line| !lines[line].is_empty());
                let after = (at + 1..lines.len()).find(|&line| !lines[line].is_empty());
                let closed = after.is_none_or(|line| lines[line].trim().starts_with('}'));
                let opened =
                    before.is_some_and(|line| lines[line].trim_end().ends_with(['{', ':']));
                if closed && opened {
                    return false;
                }
                lines[at].clear();
            }
        }
        for at in start..start + self.next.len() {
            if lines[at] != self.lines[at] {
                self.code[at] = Scan::of(&lines[at]).code();
            }
        }
        self.lines = lines;
        true
    }
}

/// Whether one of `lines` has the word `name`, in code or in a comment.
pub(super) fn named_in(lines: &[String], name: &str) -> bool {
    (lines.iter()).any(|line| words(line).any(|(_, word)| word == name))
}

/// How many assignments `code` has.
fn assignments(code: &str) -> usize {
    let bytes = code.as_bytes();
    code.match_indices('=')
        .filter(|&(at, _)| {
            bytes.get(at + 1) != Some(&b'=')
                && !(at > 0 && matches!(bytes[at - 1], b'=' | b'!'))
                && !(at > 0
                    && matches!(bytes[at - 1], b'<' | b'>')
                    && !(at > 1 && bytes[at - 2] == bytes[at - 1]))
        })
        .count()
}
