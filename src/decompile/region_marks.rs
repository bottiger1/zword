//! Keeps each call on its side of the lines that mark a protected region
//! (`super::try_regions`) while the rules of the `--readable` view move lines.
//!
//! ```c
//! // try region 1 begins: exceptions go to a catch handler
//! v1 = may(b);
//! if (v1 > 77) goto L_10;
//! // try region 1 ends
//! ...
//! L_10:
//! nil(43);
//! ```
//!
//! With `nil(43);` in the place of the `goto` the text would say that the
//! handler of region 1 catches what `nil` throws. [`mark`] writes the regions a
//! call stands in into its arguments, [`held`] says of a tree the rules make
//! whether each call still stands in those, and [`unmark`] takes them out.

use super::call_pads::callees;
use super::tail_copies::{Item, printed};

/// What a marked call has as its first argument, with the numbers of its
/// regions.
const MARK: &str = "_within";

/// A line of a text that marks a region.
enum Marker {
    Begins(usize),
    Ends(usize),
    /// Of the calls of the next line.
    Next(usize),
}

fn marker(line: &str) -> Option<Marker> {
    let text = line.trim_start().strip_prefix("// ")?;
    let (keyword, rest) = text.split_once(" region ")?;
    if !super::try_regions::KEYWORDS.contains(&keyword) {
        return None;
    }
    let (number, rest) = rest.split_once(' ')?;
    let number = number.parse().ok()?;
    if rest == "ends" {
        Some(Marker::Ends(number))
    } else if rest.starts_with("covers the calls of the next line") {
        Some(Marker::Next(number))
    } else {
        Some(Marker::Begins(number))
    }
}

/// Gives `each` every line that is no marker, with what [`MARK`] says of the
/// regions around it. False: a region does not end in the block it begins in,
/// or `each` said so.
fn walk<'a>(
    lines: impl Iterator<Item = &'a mut String>,
    mut each: impl FnMut(&mut String, &str) -> bool,
) -> bool {
    let mut open: Vec<(usize, usize)> = Vec::new();
    let mut next: Vec<usize> = Vec::new();
    for line in lines {
        let depth = line.len() - line.trim_start().len();
        if !line.trim().is_empty() && open.last().is_some_and(|&(_, begun)| depth < begun) {
            return false;
        }
        match marker(line) {
            Some(Marker::Begins(number)) => open.push((number, depth)),
            Some(Marker::Ends(number)) => {
                if open.pop() != Some((number, depth)) {
                    return false;
                }
            }
            Some(Marker::Next(number)) => next.push(number),
            None => {
                next.extend(open.iter().map(|(number, _)| number));
                next.sort_unstable();
                next.dedup();
                let within: String = next.iter().map(|number| format!("_{number}")).collect();
                next.clear();
                if !each(line, &within) {
                    return false;
                }
            }
        }
    }
    open.is_empty() && next.is_empty()
}

/// Write the regions of each call of the body `lines` into its arguments.
/// False: it cannot be said of a call.
pub(super) fn mark(lines: &mut [String]) -> bool {
    if !lines.iter().any(|line| marker(line).is_some()) {
        return true;
    }
    if lines.iter().any(|line| line.contains(MARK)) {
        return false;
    }
    walk(lines.iter_mut(), |line, within| {
        for (_, place) in callees(line).into_iter().rev() {
            // (`delete v1;`)
            let Some(place) = place else {
                return false;
            };
            if within.is_empty() {
                continue;
            }
            let rest = if line[place..].starts_with(')') {
                ""
            } else {
                ", "
            };
            line.insert_str(place, &format!("{MARK}{within}{rest}"));
        }
        true
    })
}

/// Whether each call of `tree` stands in the regions that [`mark`] found it in.
pub(super) fn held(tree: &[Item]) -> bool {
    let mut lines = printed(tree);
    if !lines.iter().any(|line| marker(line).is_some()) {
        return !lines.iter().any(|line| line.contains(MARK));
    }
    walk(lines.iter_mut(), |line, within| {
        callees(line).into_iter().all(|(_, place)| {
            let own = place
                .and_then(|place| line[place..].strip_prefix(MARK))
                .map_or("", |rest| {
                    let end = rest.find(|c: char| c != '_' && !c.is_ascii_digit());
                    &rest[..end.unwrap_or(rest.len())]
                });
            own == within
        })
    })
}

/// Take out what [`mark`] wrote.
pub(super) fn unmark(line: &mut String) {
    while let Some(at) = line.find(MARK) {
        let from = at + MARK.len();
        let end = line[from..]
            .find(|c: char| c != '_' && !c.is_ascii_digit())
            .map_or(line.len(), |end| from + end);
        let end = end + if line[end..].starts_with(", ") { 2 } else { 0 };
        line.replace_range(at..end, "");
    }
}

#[cfg(test)]
#[path = "region_marks_tests.rs"]
mod tests;
