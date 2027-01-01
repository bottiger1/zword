//! Whether a body whose lines were moved runs the same statements in the
//! same order, for the passes of the `--readable` view that change only the
//! layout.
//!
//! Both texts are read by [`Flow`]. Labels, jumps, `break;`, `continue;`,
//! `return;`, which is the end of the body, braces and declarations without a
//! value run nothing. For each other line the lines that run next, past
//! those, have to be the same ones in the same order, and so has the first
//! line that runs.

use std::collections::HashMap;

use super::text_flow::{Flow, code};

/// Whether the line opens or closes a block that runs once, or opens a loop
/// without a test.
fn opens(text: &str) -> bool {
    matches!(
        text,
        "do {" | "} while (0);" | "while (true) {" | "for (;;) {"
    )
}

/// Whether the line runs nothing and goes on to one place or the end.
fn passes(text: &str) -> bool {
    matches!(
        text,
        "" | ";" | "{" | "} else {" | "break;" | "continue;" | "return;"
    ) || text.starts_with("goto ")
        || text.ends_with(':')
        || text.ends_with(';')
            && !text.contains(['=', '('])
            && !text.starts_with("return")
            && !super::tail_copies::declared(text).is_empty()
}

/// A body as the lines that run and what each runs on with.
struct Order {
    texts: Vec<String>,
    next: Vec<Vec<usize>>,
    /// Whether the lines of [`opens`] run nothing.
    blocks: bool,
}

impl Order {
    fn passes(&self, line: usize) -> bool {
        passes(&self.texts[line]) || self.blocks && opens(&self.texts[line])
    }

    fn of(body: &[String], blocks: bool) -> Option<Order> {
        // The end of the body is a line that runs nothing.
        let mut body = body.to_vec();
        body.push("return;".to_owned());
        let next = Flow::of(&body)?.into_next();
        let texts = body.iter().map(|line| code(line)).collect();
        Some(Order {
            texts,
            next,
            blocks,
        })
    }

    /// The line that runs when control comes to `at`: `Some(None)` for the
    /// end of the body, `None` where it goes round for ever or two ways.
    fn first(&self, mut at: Option<usize>) -> Option<Option<usize>> {
        for _ in 0..=self.texts.len() {
            let Some(line) = at.filter(|&line| line < self.texts.len()) else {
                return Some(None);
            };
            if !self.passes(line) {
                return Some(Some(line));
            }
            at = match self.next[line][..] {
                [] => None,
                [one] => Some(one),
                _ => return None,
            };
        }
        None
    }

    /// The lines that run after `line`, by the names `name` gives them.
    fn after(&self, line: usize, name: impl Fn(usize) -> usize) -> Option<Vec<Option<usize>>> {
        let mut out = Vec::new();
        for &next in &self.next[line] {
            out.push(self.first(Some(next))?.map(&name));
        }
        out.dedup();
        Some(out)
    }
}

/// Whether `new`, whose line `at` was line `from[at]` of `old`, runs what
/// `old` runs. A new line is `None` there and may run nothing.
pub(super) fn same(old: &[String], new: &[String], from: &[Option<usize>]) -> bool {
    same_order(old, new, from, false, false).is_some()
}

/// The same where a `do { } while (0);` may come or go: its lines, and the
/// head of a loop without a test, count as none that run.
pub(super) fn same_statements(old: &[String], new: &[String], from: &[Option<usize>]) -> bool {
    same_order(old, new, from, true, false).is_some()
}

/// The same where a line of `old` may stand at several places of `new`: each
/// of them runs on as the line did.
pub(super) fn same_with_copies(old: &[String], new: &[String], from: &[Option<usize>]) -> bool {
    same_order(old, new, from, true, true).is_some()
}

fn same_order(
    old: &[String],
    new: &[String],
    from: &[Option<usize>],
    blocks: bool,
    copies: bool,
) -> Option<()> {
    let (was, now) = (Order::of(old, blocks)?, Order::of(new, blocks)?);
    if from.len() != new.len() {
        return None;
    }
    let from: Vec<Option<usize>> = from.iter().copied().chain([None]).collect();
    let mut places: HashMap<usize, Vec<usize>> = HashMap::new();
    for (at, text) in now.texts.iter().enumerate() {
        if now.passes(at) || text == "}" {
            continue;
        }
        let line = from[at]?;
        let place = places.entry(line).or_default();
        place.push(at);
        if old[line].trim_start() != new[at].trim_start() || place.len() > 1 && !copies {
            return None;
        }
    }
    let runs = |at: &usize| !was.passes(*at) && was.texts[*at] != "}";
    let known = |at: usize| from[at].unwrap_or(usize::MAX);
    if now.first(Some(0))?.map(known) != was.first(Some(0))? {
        return None;
    }
    for line in (0..old.len()).filter(runs) {
        let after = was.after(line, |line| line)?;
        for &at in places.get(&line)? {
            if now.after(at, known)? != after {
                return None;
            }
        }
    }
    Some(())
}

#[cfg(test)]
#[path = "same_order_tests.rs"]
mod tests;
