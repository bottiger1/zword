//! The order the lines of a printed body run in, for the passes of the
//! readable view that ask where the value of a variable goes
//! (`super::unread_text`).
//!
//! Every form the printer writes is read here, and a body with any other
//! line has no order: nothing is concluded from it. Where a path is in
//! doubt it is taken to exist (a call that never returns runs on), so a
//! value may be found to reach a reader it does not, never the other way.

use super::guesses::{closing, code_ranges, ident_byte, in_code};

/// Bodies longer than this are not followed.
const MAX_LINES: usize = 20_000;

/// For each line, the lines that may run next.
pub(crate) struct Flow {
    next: Vec<Vec<usize>>,
}

/// Where a walk goes from a line.
pub(super) enum Step {
    /// On to the lines after it.
    On,
    /// No further on this way.
    Stop,
    /// Nowhere: the walk is over.
    End,
}

/// What an open `{` belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    If,
    Else,
    Loop,
    Do,
    Switch,
    Plain,
}

struct Open {
    kind: Kind,
    /// The line of the `{`.
    head: usize,
    /// The lines that go on after the whole statement: the ends of the arms
    /// before this one, and every `break`.
    out: Vec<usize>,
    /// The lines of its `continue`s.
    again: Vec<usize>,
    /// A `default:` was seen, or a loop's condition always holds.
    closed: bool,
}

/// `line` with literals and comments blanked out.
pub(super) fn code(line: &str) -> String {
    let ranges = code_ranges(line);
    line.char_indices()
        .map(|(at, c)| if in_code(&ranges, at) { c } else { ' ' })
        .collect::<String>()
        .trim()
        .to_owned()
}

/// `text` past `word`, where it starts with that whole word.
fn after<'t>(text: &'t str, word: &str) -> Option<&'t str> {
    let rest = text.strip_prefix(word)?;
    (!rest.bytes().next().is_some_and(ident_byte)).then_some(rest.trim_start())
}

/// The bracket `text` starts with, without it, and what follows.
fn bracket(text: &str) -> Option<(&str, &str)> {
    if !text.starts_with('(') {
        return None;
    }
    let close = closing(text, 0, &code_ranges(text))?;
    Some((text[1..close].trim(), text[close + 1..].trim()))
}

fn name(text: &str) -> bool {
    !text.is_empty() && !text.as_bytes()[0].is_ascii_digit() && text.bytes().all(ident_byte)
}

impl Flow {
    /// The order of the lines of `body`, `None` where one is not read.
    pub(crate) fn of(body: &[String]) -> Option<Flow> {
        if body.len() > MAX_LINES {
            return None;
        }
        let mut reader = Reader {
            next: vec![Vec::new(); body.len()],
            before: Vec::new(),
            open: Vec::new(),
            labels: Vec::new(),
            gotos: Vec::new(),
        };
        for (at, line) in body.iter().enumerate() {
            reader.line(at, &code(line))?;
        }
        reader.finish()
    }

    /// For each line, the lines that may run next.
    pub(crate) fn into_next(self) -> Vec<Vec<usize>> {
        self.next
    }

    /// Go through the lines a run comes to after line `from`, each once, as
    /// far as `step` says.
    pub(super) fn walk(&self, from: usize, mut step: impl FnMut(usize) -> Step) {
        let mut seen = vec![false; self.next.len()];
        let mut work = self.next[from].clone();
        while let Some(at) = work.pop() {
            if std::mem::replace(&mut seen[at], true) {
                continue;
            }
            match step(at) {
                Step::On => work.extend(&self.next[at]),
                Step::Stop => {}
                Step::End => return,
            }
        }
    }
}

struct Reader {
    next: Vec<Vec<usize>>,
    /// The lines that go on to the next one.
    before: Vec<usize>,
    open: Vec<Open>,
    labels: Vec<(String, usize)>,
    gotos: Vec<(usize, String)>,
}

impl Reader {
    fn enter(&mut self, at: usize) {
        for from in std::mem::take(&mut self.before) {
            self.next[from].push(at);
        }
    }

    fn push(&mut self, kind: Kind, head: usize, out: Vec<usize>, closed: bool) {
        self.open.push(Open {
            kind,
            head,
            out,
            again: Vec::new(),
            closed,
        });
        self.before = vec![head];
    }

    fn line(&mut self, at: usize, text: &str) -> Option<()> {
        if let Some(rest) = text.strip_prefix('}') {
            return self.close(at, rest.trim());
        }
        if text == "default:" || after(text, "case").is_some() && text.ends_with(':') {
            let switch = self.open.last_mut()?;
            if switch.kind != Kind::Switch {
                return None;
            }
            switch.closed |= text == "default:";
            let head = switch.head;
            // The first label follows the head, which runs no statement on.
            self.before.retain(|&from| from != head);
            self.enter(at);
            self.next[head].push(at);
            self.before.push(at);
            return Some(());
        }
        // Nothing runs before the first label of a `switch`.
        if !text.is_empty()
            && let Some(switch) = self.open.last()
            && switch.kind == Kind::Switch
            && self.before == [switch.head]
        {
            return None;
        }
        self.enter(at);
        self.before.push(at);
        if text.is_empty() {
            return Some(());
        }
        if let Some(label) = text.strip_suffix(':') {
            if !name(label) {
                return None;
            }
            self.labels.push((label.to_owned(), at));
            return Some(());
        }
        if text == "{" {
            self.push(Kind::Plain, at, Vec::new(), false);
            return Some(());
        }
        if text == "do {" {
            self.push(Kind::Do, at, Vec::new(), false);
            return Some(());
        }
        if let Some(rest) = after(text, "if") {
            let (_, rest) = bracket(rest)?;
            if rest == "{" {
                self.push(Kind::If, at, Vec::new(), false);
                return Some(());
            }
            self.simple(at, rest)?;
            // The condition may be false.
            if !self.before.contains(&at) {
                self.before.push(at);
            }
            return Some(());
        }
        for word in ["while", "for"] {
            if let Some(rest) = after(text, word) {
                let (test, rest) = bracket(rest)?;
                let endless = word == "while" && matches!(test, "true" | "1");
                if rest == "{" {
                    self.push(Kind::Loop, at, Vec::new(), endless);
                    return Some(());
                }
                // The whole loop on one line.
                self.next[at].push(at);
                return (rest == ";" || self.plain(rest)).then_some(());
            }
        }
        if let Some(rest) = after(text, "switch") {
            let (_, rest) = bracket(rest)?;
            if rest != "{" {
                return None;
            }
            self.push(Kind::Switch, at, Vec::new(), false);
            return Some(());
        }
        if self.returns_behind(text) {
            self.before.retain(|&from| from != at);
            return Some(());
        }
        self.simple(at, text)
    }

    /// Whether `text` is statements that run on and a `return`, the line of a
    /// call that ends the function: `f(x); return;`.
    fn returns_behind(&self, text: &str) -> bool {
        let Some((last, rest)) = text.strip_suffix(';').and_then(|text| {
            let end = text.rfind(';')?;
            Some((text[end + 1..].trim(), &text[..=end]))
        }) else {
            return false;
        };
        after(last, "return").is_some()
            && !last.contains(['{', '}'])
            && rest
                .split_inclusive(';')
                .all(|part| self.plain(part.trim()))
    }

    /// Whether `text` is one statement that runs on.
    fn plain(&self, text: &str) -> bool {
        const WORDS: [&str; 14] = [
            "if", "else", "for", "while", "do", "switch", "case", "default", "goto", "return",
            "break", "continue", "try", "catch",
        ];
        text.strip_suffix(';')
            .is_some_and(|statement| !statement.contains(['{', '}', ';']))
            && !WORDS.iter().any(|word| after(text, word).is_some())
    }

    /// The statement `text` of line `at`, which `before` lists as running on.
    fn simple(&mut self, at: usize, text: &str) -> Option<()> {
        // Several on one line are the declarations of a function's variables.
        if self.plain(text)
            || text
                .split_inclusive(';')
                .all(|part| self.plain(part.trim()))
        {
            return Some(());
        }
        let statement = text.strip_suffix(';')?.trim_end();
        if statement.contains(['{', '}', ';']) {
            return None;
        }
        if after(statement, "return").is_some() {
        } else if let Some(label) = after(statement, "goto") {
            if !name(label) {
                return None;
            }
            self.gotos.push((at, label.to_owned()));
        } else if statement == "break" {
            self.open
                .iter_mut()
                .rev()
                .find(|open| matches!(open.kind, Kind::Loop | Kind::Do | Kind::Switch))?
                .out
                .push(at);
        } else if statement == "continue" {
            self.open
                .iter_mut()
                .rev()
                .find(|open| matches!(open.kind, Kind::Loop | Kind::Do))?
                .again
                .push(at);
        } else {
            return None;
        }
        self.before.retain(|&from| from != at);
        Some(())
    }

    /// The line `at` that starts with `}`, `rest` after it.
    fn close(&mut self, at: usize, rest: &str) -> Option<()> {
        let open = self.open.pop()?;
        let Open {
            kind,
            head,
            mut out,
            again,
            closed,
        } = open;
        if let Some(rest) = after(rest, "else") {
            if kind != Kind::If {
                return None;
            }
            out.append(&mut self.before);
            self.next[head].push(at);
            if rest == "{" {
                self.push(Kind::Else, at, out, true);
                return Some(());
            }
            let (_, rest) = bracket(after(rest, "if")?)?;
            if rest != "{" {
                return None;
            }
            self.push(Kind::If, at, out, false);
            return Some(());
        }
        if kind == Kind::Do {
            let (test, rest) = bracket(after(rest, "while")?)?;
            if rest != ";" {
                return None;
            }
            self.before.extend(again);
            self.enter(at);
            if !matches!(test, "0" | "false") {
                self.next[at].push(head);
            }
            self.before.push(at);
            self.before.extend(out);
            return Some(());
        }
        if !rest.is_empty() {
            return None;
        }
        match kind {
            Kind::Loop => {
                self.before.extend(again);
                self.enter(head);
            }
            Kind::If | Kind::Else | Kind::Switch | Kind::Plain | Kind::Do => {}
        }
        if matches!(kind, Kind::If | Kind::Loop | Kind::Switch)
            && !closed
            && !self.before.contains(&head)
        {
            self.before.push(head);
        }
        self.before.extend(out);
        Some(())
    }

    fn finish(mut self) -> Option<Flow> {
        if !self.open.is_empty() {
            return None;
        }
        let mut named = vec![false; self.labels.len()];
        for (from, label) in &self.gotos {
            let mut found = self
                .labels
                .iter()
                .enumerate()
                .filter(|(_, (name, _))| name == label);
            let (index, &(_, to)) = found.next()?;
            if found.next().is_some() {
                return None;
            }
            named[index] = true;
            self.next[*from].push(to);
        }
        // How the body comes to a label no `goto` names is not told.
        named
            .iter()
            .all(|&named| named)
            .then_some(Flow { next: self.next })
    }
}

#[cfg(test)]
#[path = "text_flow_tests.rs"]
mod tests;
