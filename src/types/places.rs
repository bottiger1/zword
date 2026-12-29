//! Where in a function a variable is shown to hold a type
//! ([`super::flow`]).
//!
//! What is written to a variable says what it holds from there on. What it is
//! used as (an argument, a store, a class's table stored at the start of what
//! it points to) says so only for the lines that place is on every way to:
//! `if (a->kind == 1) f_dog(a); else ...` says nothing of the `else`, where
//! the source may convert the same pointer to another class. So a type is one
//! of the whole variable only where, at each use, every way there last wrote
//! a value of the type or passed a place that takes it as one.
//!
//! The order of the lines is [`Flow`]'s, which takes a way in doubt to
//! exist; a text it does not read gives none, and then only what is written
//! says anything.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use crate::decompile::text_flow::Flow;

/// What a line does with a variable.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Event {
    /// Write `n` of [`super::flow::Evidence::writes`].
    Write(usize),
    /// Sink `n` of [`super::flow::Evidence::sinks`].
    Sink(usize),
    /// Bytes up to this offset are accessed through it, or its value goes on
    /// to where the type is told by it.
    Use(i64),
    /// Its value goes to where no type is told.
    Passed,
    /// Something is stored over the first bytes of what it points to.
    Started,
    /// The line only goes on by whether it is null: where it is, with
    /// `taken`, into the statement or block, else past it.
    Null { taken: bool, block: bool },
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Place {
    pub line: usize,
    /// Each run of the line comes to it.
    pub sure: bool,
    /// A write inside an expression, which other uses on the line may follow.
    pub nested: bool,
    /// The write is the last thing the line does.
    pub last: bool,
    pub reads: Reads,
    pub event: Event,
}

/// Whether a place reads what the memory held that the variable points to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Reads {
    /// It does not, or takes the variable as it is.
    Nothing,
    /// The address, or one of a part, goes on to where it may be read: to
    /// the call of this number as the address of an object, or elsewhere.
    Address(Option<usize>),
    /// Bytes are loaded.
    Bytes,
}

/// The lines of a body that run after one another.
#[derive(Debug, Clone, Default)]
pub(crate) struct Lines {
    next: Vec<Vec<usize>>,
    /// A run may end at the line.
    ends: Vec<bool>,
    /// The first line of the body.
    first: usize,
}

impl Lines {
    /// The order of `lines`, the body starting after the declaration at
    /// `header`: `None` where it is not known, or where code follows the body.
    pub(crate) fn read(lines: &[&str], header: usize) -> Option<Lines> {
        let first = header + 1;
        let end = first + lines[first..].iter().position(|line| *line == "}")?;
        if lines[end + 1..]
            .iter()
            .any(|line| !line.trim().is_empty() && !line.trim_start().starts_with("//"))
        {
            return None;
        }
        let body: Vec<String> = lines[first..end]
            .iter()
            .map(|&line| if last_call(line) { "return;" } else { line }.to_owned())
            .collect();
        let next = Flow::of(&body)?.into_next();
        let ends = next
            .iter()
            .zip(&body)
            .map(|(next, line)| next.is_empty() || returns(line))
            .collect();
        Some(Lines { next, ends, first })
    }

    /// The line of the text the body starts with.
    pub(crate) fn first(&self) -> usize {
        self.first
    }

    /// For each line of the body, those that may run next.
    pub(crate) fn next(&self) -> &[Vec<usize>] {
        &self.next
    }

    /// The line of the text each run of `line` comes to next, where that is
    /// the one after it.
    pub(crate) fn straight_on(&self, line: usize) -> Option<usize> {
        let at = line.checked_sub(self.first)?;
        (self.next.get(at)?[..] == [at + 1]).then_some(line + 1)
    }

    /// For each line of the text, which of `writes` a variable may have its
    /// value from when the line starts, or `None` for the value it had at the
    /// entry. A line with a write another part of the line may follow has
    /// that one as well. None where a write is on no line that is read.
    pub(crate) fn comes_from(
        &self,
        writes: &[&Place],
    ) -> Option<BTreeMap<usize, BTreeSet<Option<usize>>>> {
        let mut at = Vec::new();
        for write in writes {
            let line = write.line.checked_sub(self.first)?;
            at.push((line < self.next.len()).then_some(line)?);
        }
        let ends: HashSet<usize> = (at.iter().zip(writes))
            .filter(|(_, write)| write.sure)
            .map(|(&line, _)| line)
            .collect();
        let mut found: BTreeMap<usize, BTreeSet<Option<usize>>> = BTreeMap::new();
        let mut from = |value: Option<usize>, start: Vec<usize>| {
            let mut work = start;
            while let Some(line) = work.pop() {
                let values = found.entry(line + self.first).or_default();
                if values.insert(value) && !ends.contains(&line) {
                    work.extend(&self.next[line]);
                }
            }
        };
        if !self.next.is_empty() {
            from(None, vec![0]);
        }
        for (value, (&line, write)) in at.iter().zip(writes).enumerate() {
            from(Some(value), self.next[line].clone());
            if write.nested && !write.last {
                from(Some(value), vec![line]);
            }
        }
        Some(found)
    }

    /// Whether a run may end at each line of the body.
    pub(crate) fn ends(&self) -> &[bool] {
        &self.ends
    }
}

/// Whether a statement of `line` may end the run.
fn returns(line: &str) -> bool {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .any(|word| matches!(word, "return" | "throw"))
}

/// Whether `line` is a call and the return after it (`f(v1); return;`).
fn last_call(line: &str) -> bool {
    let code = line.split(" /* tail call */").next().unwrap_or(line).trim();
    let Some(call) = code.strip_suffix("; return;") else {
        return false;
    };
    let word = call
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .next()
        .unwrap_or("");
    call.ends_with(')')
        && !call.contains(['{', '}', ';', '"'])
        && !matches!(
            word,
            "if" | "else" | "for" | "while" | "do" | "switch" | "case" | "default"
        )
}

/// What `code`, a line, does with the variable `name` where it asks nothing
/// but whether that is null.
pub(crate) fn null_branch(code: &str, name: &str) -> Option<Event> {
    let code = code.trim();
    let rest = ["if (", "} else if (", "while ("]
        .iter()
        .find_map(|word| code.strip_prefix(word))?;
    let (rest, not) = match rest.strip_prefix('!') {
        Some(rest) => (rest, true),
        None => (rest, false),
    };
    let rest = rest.strip_prefix(name)?;
    let (taken, rest) = match (
        not,
        rest.strip_prefix(" == 0) "),
        rest.strip_prefix(" != 0) "),
    ) {
        (false, Some(rest), _) => (true, rest),
        (false, _, Some(rest)) => (false, rest),
        _ => (not, rest.strip_prefix(") ")?),
    };
    Some(Event::Null {
        taken,
        block: rest == "{",
    })
}

/// Whether `code` is one statement that every run comes to but those `name`
/// is null on: `if (v != 0) f(v);`.
pub(crate) fn runs_unless_null(code: &str, name: &str) -> bool {
    let code = code.trim();
    let guarded = Event::Null {
        taken: false,
        block: false,
    };
    code.starts_with("if (")
        && null_branch(code, name) == Some(guarded)
        && code
            .split_once(") ")
            .is_some_and(|(_, statement)| runs_whole(statement) && !statement.contains(" else "))
}

/// Whether every run of the code `line` runs all of it, once.
pub(crate) fn runs_whole(code: &str) -> bool {
    let code = code.trim();
    if code.contains(" ? ")
        || code.contains("&&")
        || code.contains("||")
        || code.starts_with("for ")
        || code.starts_with("for(")
    {
        return false;
    }
    let conditional = ["if ", "if(", "while ", "while(", "} else if "]
        .iter()
        .any(|word| code.starts_with(word));
    // The condition runs, a statement after it may not.
    !conditional || code.ends_with('{')
}

/// The lines with events of one variable, and the ways between them.
#[derive(Debug, Default)]
pub(crate) struct Ways {
    /// The places of each line, in the order of [`Ways::of`]'s.
    lines: Vec<Vec<Place>>,
    /// The next of them, but for the ways the variable is null on.
    next: Vec<Vec<usize>>,
    /// Those it is null on.
    null: Vec<Vec<usize>>,
    /// The first of them a run comes to, and whether it may come to none.
    entry: Vec<usize>,
    passes: bool,
    /// A run may end after the line without another.
    ends: Vec<bool>,
}

impl Ways {
    pub(crate) fn of(places: &[Place], lines: &Lines) -> Option<Ways> {
        let mut by_line: BTreeMap<usize, Vec<Place>> = BTreeMap::new();
        for place in places {
            let line = place
                .line
                .checked_sub(lines.first)
                .filter(|&line| line < lines.next.len())?;
            by_line.entry(line).or_default().push(place.clone());
        }
        let index: HashMap<usize, usize> = by_line
            .keys()
            .enumerate()
            .map(|(at, &line)| (line, at))
            .collect();
        let mut seen = vec![0usize; lines.next.len()];
        let mut mark = 0;
        let mut reach = |from: &[usize]| -> (Vec<usize>, bool) {
            mark += 1;
            let mut found = Vec::new();
            let mut ends = false;
            let mut work = from.to_vec();
            while let Some(at) = work.pop() {
                if std::mem::replace(&mut seen[at], mark) == mark {
                    continue;
                }
                match index.get(&at) {
                    Some(&node) => found.push(node),
                    None => {
                        ends |= lines.ends[at];
                        work.extend(&lines.next[at]);
                    }
                }
            }
            (found, ends)
        };
        let mut ways = Ways::default();
        if !lines.next.is_empty() {
            (ways.entry, ways.passes) = reach(&[0]);
        }
        for (&line, places) in &by_line {
            let next = &lines.next[line];
            let (mut some, mut null) = (next.clone(), Vec::new());
            let mut ends = lines.ends[line];
            if let [
                Place {
                    event: Event::Null { taken, block },
                    ..
                },
            ] = places.as_slice()
            {
                let inside = |to: usize| to == line + 1;
                if !block {
                    // `if (v == 0) return;`
                    ends &= !taken;
                } else if next.iter().filter(|&&to| inside(to)).count() == 1 {
                    (null, some) = next.iter().partition(|&&to| inside(to) == *taken);
                }
            }
            let (next, end) = reach(&some);
            ways.next.push(next);
            ways.ends.push(ends || end);
            ways.null.push(reach(&null).0);
        }
        ways.lines = by_line.into_values().collect();
        Some(ways)
    }

    /// On which lines the variable surely holds a type when they start,
    /// where `gives` says of a write that it gives one and of a sink that it
    /// takes one: `None` of a sink after which the object is no more what it
    /// was. `entry` says it of the value a run starts with; a variable
    /// without one is written before it is read. With `starts`, an object of
    /// the type begins with the address of its table, and is another one
    /// where something else is stored there.
    pub(crate) fn holds(
        &self,
        entry: bool,
        starts: bool,
        gives: &dyn Fn(&Event) -> Option<bool>,
    ) -> Vec<bool> {
        let mut before: Vec<Vec<usize>> = vec![Vec::new(); self.lines.len()];
        // Come to at all.
        let mut met = vec![false; self.lines.len()];
        for (from, next) in self.next.iter().enumerate() {
            for &to in next {
                before[to].push(from);
                met[to] = true;
            }
        }
        for &to in self.null.iter().flatten() {
            met[to] = true;
        }
        let after = |at: usize, mut held: bool| {
            // In what order the places of a line run is not said: one that
            // ends the type comes last.
            for ending in [false, true] {
                for place in &self.lines[at] {
                    match (&place.event, ending) {
                        (Event::Started, true) if starts => held = false,
                        (Event::Sink(_), _) => match gives(&place.event) {
                            Some(true) if place.sure && !ending => held = true,
                            None if ending => held = false,
                            _ => {}
                        },
                        _ => {}
                    }
                }
            }
            for place in &self.lines[at] {
                if matches!(place.event, Event::Write(_)) {
                    let given = gives(&place.event) == Some(true);
                    held = given && (place.sure || held);
                }
            }
            held
        };
        let mut held = vec![true; self.lines.len()];
        loop {
            let mut changed = false;
            for at in 0..held.len() {
                let first = self.entry.contains(&at);
                let now = held[at]
                    && (first || met[at])
                    && (!first || entry)
                    && before[at].iter().all(|&from| after(from, held[from]));
                changed |= now != held[at];
                held[at] = now;
            }
            if !changed {
                return held;
            }
        }
    }

    /// Whether every run comes from each line to a place that takes the
    /// variable as the type, before it is written again: before the line,
    /// and after it. A run on which it is null need not. One that comes to a
    /// place `made` says the object is made at has not come to another.
    pub(crate) fn comes(
        &self,
        takes: &dyn Fn(usize) -> bool,
        made: &dyn Fn(usize) -> bool,
    ) -> Vec<(bool, bool)> {
        let mut found = vec![(false, false); self.lines.len()];
        loop {
            let mut changed = false;
            for at in (0..found.len()).rev() {
                let after = !self.ends[at]
                    && !self.next[at].is_empty()
                    && self.next[at].iter().all(|&next| found[next].0);
                let here = self.lines[at].iter().any(|place| {
                    place.sure && matches!(place.event, Event::Sink(sink) if takes(sink))
                });
                let written = self.lines[at]
                    .iter()
                    .any(|place| matches!(place.event, Event::Write(_)));
                let made = self.lines[at]
                    .iter()
                    .any(|place| matches!(place.event, Event::Sink(sink) if made(sink)));
                let now = (!made && (here || !written && after), after);
                changed |= now != found[at];
                found[at] = now;
            }
            if !changed {
                return found;
            }
        }
    }

    /// The lines from which a run may come to a place `other` says is one of
    /// another object, before it passes a place that takes the variable as
    /// the type or writes it: a compiler leaves out the first of two tables
    /// stored in a row, so what is stored before the second one may be of the
    /// new object already.
    pub(crate) fn becomes(
        &self,
        takes: &dyn Fn(usize) -> bool,
        other: &dyn Fn(&Event) -> bool,
    ) -> Vec<bool> {
        let mut found = vec![false; self.lines.len()];
        loop {
            let mut changed = false;
            for at in (0..found.len()).rev() {
                let here = self.lines[at].iter().any(|place| other(&place.event));
                let kept = self.lines[at].iter().any(|place| {
                    place.sure
                        && match place.event {
                            Event::Write(_) => true,
                            Event::Sink(sink) => takes(sink),
                            _ => false,
                        }
                });
                let now = here || !kept && self.next[at].iter().any(|&next| found[next]);
                changed |= now != found[at];
                found[at] = now;
            }
            if !changed {
                return found;
            }
        }
    }

    /// The sinks for which `asked` says so of what `says` an earlier place
    /// tells of the variable, on some way with no write between.
    pub(crate) fn after<'t, T>(
        &self,
        says: &dyn Fn(&Event) -> Option<&'t T>,
        asked: &dyn Fn(&T, usize) -> bool,
    ) -> Vec<usize> {
        let sinks = || {
            self.lines.iter().enumerate().flat_map(|(at, line)| {
                line.iter().filter_map(move |place| match place.event {
                    Event::Sink(sink) => Some((at, sink)),
                    _ => None,
                })
            })
        };
        let written = |at: usize| {
            self.lines[at]
                .iter()
                .any(|place| matches!(place.event, Event::Write(_)))
        };
        let mut found = Vec::new();
        for (from, line) in self.lines.iter().enumerate() {
            for told in line.iter().filter_map(|place| says(&place.event)) {
                let wanted: Vec<(usize, usize)> = sinks()
                    .filter(|&(_, sink)| !found.contains(&sink) && asked(told, sink))
                    .collect();
                if wanted.is_empty() {
                    continue;
                }
                let mut seen = vec![false; self.lines.len()];
                let mut work = self.next[from].clone();
                while let Some(at) = work.pop() {
                    if std::mem::replace(&mut seen[at], true) || written(at) {
                        continue;
                    }
                    work.extend(&self.next[at]);
                }
                found.extend(
                    wanted
                        .iter()
                        .filter(|&&(at, _)| seen[at])
                        .map(|&(_, sink)| sink),
                );
            }
        }
        found
    }

    pub(crate) fn lines(&self) -> &[Vec<Place>] {
        &self.lines
    }

    /// Whether each run comes to a place `comes` found, before any write.
    pub(crate) fn entered(&self, comes: &[(bool, bool)]) -> bool {
        !self.passes && !self.entry.is_empty() && self.entry.iter().all(|&at| comes[at].0)
    }
}

#[cfg(test)]
#[path = "places_tests.rs"]
mod tests;
