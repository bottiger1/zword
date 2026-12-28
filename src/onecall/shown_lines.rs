//! Which lines of the text of a decompile answer are lines of its stored
//! text. Offsets count stored lines. The read-time layers put lines in the
//! text that are none, and leave some of the stored ones out: each says so
//! here, for the readers that cut the text to a byte budget.

use std::{collections::HashMap, ops::Range};

/// The lines of the text shown, set by `annotations::present::finish_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownLines {
    /// For each line shown, the stored lines read with it, counted from the
    /// first of the page: none for a line in front of the first. It does not
    /// fall from one line to the next.
    read: Vec<usize>,
    /// The stored lines of the page.
    stored: usize,
}

/// The page of a function a call asks for, where the function is presented
/// whole and cut last (`annotations::present::cut_page`).
#[derive(Debug, Clone)]
pub struct AskedPage {
    /// Its first stored line.
    pub offset: usize,
    /// The bytes it may have.
    pub max_bytes: usize,
    /// The stored line whose bytes no longer fit, before a layer changed
    /// the text.
    pub end: Option<usize>,
    /// Whether the text with its annotations and types is longer.
    pub grown: bool,
    /// The call that returns the next page, without its offset.
    pub next_call: serde_json::Value,
}

impl ShownLines {
    /// A text that shows each of `stored` lines as one line.
    pub fn each(stored: usize) -> Self {
        Self {
            read: (1..=stored).collect(),
            stored,
        }
    }

    /// `count` lines that are not stored ones were put before line `at`.
    pub fn insert(&mut self, at: usize, count: usize) {
        let at = at.min(self.read.len());
        let read = at.checked_sub(1).map_or(0, |last| self.read[last]);
        self.read.splice(at..at, std::iter::repeat_n(read, count));
    }

    /// The lines `kept` is false for were left out, by their index.
    pub fn retain(&mut self, kept: impl Fn(usize) -> bool) {
        let mut at = 0;
        self.read.retain(|_| {
            at += 1;
            kept(at - 1)
        });
    }

    /// A layer that does not say which lines it changed made `after` of the
    /// lines `before`. The lines that stand once in both keep their place,
    /// and those between two of them are spread over the ones they replace:
    /// what the offset of such a line says is where it stands, about. Texts
    /// that are equal give equal offsets.
    pub fn rewritten(&mut self, before: &[&str], after: &[&str]) {
        if before.len() != self.read.len() {
            // Not the text this was said of: spread over the whole of it.
            self.read = spread(&(1..=self.stored).collect::<Vec<_>>(), 0, after.len());
            return;
        }
        let mut read = Vec::with_capacity(after.len());
        let (mut old, mut new) = (0, 0);
        for (kept_old, kept_new) in kept_lines(before, after)
            .into_iter()
            .chain([(before.len(), after.len())])
        {
            let last = read.last().copied().unwrap_or(0);
            read.extend(spread(&self.read[old..kept_old], last, kept_new - new));
            if let Some(line) = self.read.get(kept_old) {
                read.push(*line);
            }
            (old, new) = (kept_old + 1, kept_new + 1);
        }
        self.read = read;
    }

    /// The lines shown of the page that starts at stored line `offset`, and
    /// the stored line the next page starts at: as many as `max_bytes` hold,
    /// and at least one stored line. `bytes` are those of each line shown.
    pub fn page(
        &self,
        offset: usize,
        max_bytes: usize,
        bytes: &[usize],
    ) -> (Range<usize>, Option<usize>) {
        let start = if offset == 0 {
            0
        } else {
            self.read.partition_point(|read| *read <= offset)
        };
        let mut end = start;
        let mut total = 0_usize;
        for (at, bytes) in bytes.iter().enumerate().skip(start) {
            total = total.saturating_add(*bytes);
            if total > max_bytes && end > start {
                break;
            }
            let next = self.read.get(at + 1);
            if next.is_none_or(|next| *next > self.read[at] && self.read[at] > offset) {
                end = at + 1;
            }
        }
        let next = (end < self.read.len()).then(|| self.read[end - 1]);
        (start..end, next)
    }

    /// Only the lines `shown` are left, a page of `stored` lines that starts
    /// at stored line `offset`.
    pub fn cut_to(&mut self, shown: Range<usize>, offset: usize, stored: usize) {
        self.read = self.read[shown]
            .iter()
            .map(|read| read.saturating_sub(offset))
            .collect();
        self.stored = stored;
    }

    /// For each line of a text of `shown` lines, the stored lines read with
    /// it; `None` where the text or the page has another number of lines.
    pub fn read(&self, shown: usize, stored: Option<usize>) -> Option<&[usize]> {
        (self.read.len() == shown && stored.is_none_or(|stored| stored == self.stored))
            .then_some(&self.read)
    }
}

/// What `count` lines read that stand for the ones that read `old`: the last
/// of them reads the last of these. Without any, they read `last`, as the
/// line before them.
fn spread(old: &[usize], last: usize, count: usize) -> Vec<usize> {
    (1..=count)
        .map(|at| {
            (at * old.len())
                .div_ceil(count)
                .checked_sub(1)
                .map_or(last, |at| old[at])
        })
        .collect()
}

/// The places of lines that are the same in both texts and stand once in
/// each, in the order of both. The mark of a guess and the numbers of the
/// variables do not count.
fn kept_lines(before: &[&str], after: &[&str]) -> Vec<(usize, usize)> {
    fn once(lines: &[&str]) -> HashMap<String, Option<usize>> {
        let mut places = HashMap::with_capacity(lines.len());
        for (at, line) in lines.iter().enumerate() {
            places
                .entry(without_numbers(line))
                .and_modify(|place| *place = None)
                .or_insert(Some(at));
        }
        places
    }
    let old = once(before);
    let new = once(after);
    let mut pairs: Vec<(usize, usize)> = old
        .iter()
        .filter_map(|(line, at)| Some(((*at)?, (*new.get(line)?)?)))
        .collect();
    pairs.sort_unstable();
    // The longest run of pairs that rises in both texts: `ends` has the pair
    // that ends the best run of each length, `from` the one before a pair.
    let mut ends: Vec<usize> = Vec::new();
    let mut from: Vec<Option<usize>> = Vec::with_capacity(pairs.len());
    for (at, (_, new)) in pairs.iter().enumerate() {
        let length = ends.partition_point(|end| pairs[*end].1 < *new);
        from.push(length.checked_sub(1).map(|before| ends[before]));
        if length == ends.len() {
            ends.push(at);
        } else {
            ends[length] = at;
        }
    }
    let mut kept = Vec::with_capacity(ends.len());
    let mut next = ends.last().copied();
    while let Some(at) = next {
        kept.push(pairs[at]);
        next = from[at];
    }
    kept.reverse();
    kept
}

/// `line` without the marks of guesses and the numbers of variables (`v12`).
fn without_numbers(line: &str) -> String {
    let line = line.replace(crate::decompile::guesses::MARKER, "");
    let mut out = String::with_capacity(line.len());
    let mut variable = false;
    let mut before = ' ';
    for c in line.chars() {
        variable = match c {
            'v' => !(before.is_ascii_alphanumeric() || before == '_'),
            '0'..='9' => variable,
            _ => false,
        };
        if !(variable && c.is_ascii_digit()) {
            out.push(c);
        }
        before = c;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_that_is_not_stored_reads_none() {
        let mut lines = ShownLines::each(4);
        // The page's first line is left out, then one is put first and two
        // after the next.
        lines.retain(|at| at != 0);
        lines.insert(0, 1);
        lines.insert(2, 2);
        assert_eq!(lines.read(6, Some(4)), Some(&[0, 2, 2, 2, 3, 4][..]));
        assert_eq!(lines.read(5, Some(4)), None);
        assert_eq!(lines.read(6, Some(5)), None);
    }

    #[test]
    fn a_rewritten_text_keeps_the_places_of_its_lines() {
        let before = ["// head", "a = 1;", "v1 = f();", "g(v1);", "b = 2;", "}"];
        let mut lines = ShownLines::each(5);
        lines.insert(0, 1);
        // One line for two, a new one after a kept one, the last kept.
        let mut shorter = lines.clone();
        shorter.rewritten(
            &before,
            &["// head", "a = 1;", "g(f());", "b = 2;", "c;", "}"],
        );
        assert_eq!(shorter.read(6, Some(5)), Some(&[0, 1, 3, 4, 4, 5][..]));
        // A variable of another number and a marked guess are the same line.
        let mut renamed = lines.clone();
        renamed.rewritten(
            &before,
            &[
                "// head",
                "a = 1;",
                "v7 = f/*~*/();",
                "x;",
                "g(v7);",
                "b = 2;",
                "}",
            ],
        );
        assert_eq!(renamed.read(7, Some(5)), Some(&[0, 1, 2, 2, 3, 4, 5][..]));
        // Nothing is left of the text.
        let mut other = lines.clone();
        other.rewritten(&before, &["x", "y", "z"]);
        assert_eq!(other.read(3, Some(5)), Some(&[1, 3, 5][..]));
        // Lines of another text.
        lines.rewritten(&["p"], &["x", "y"]);
        assert_eq!(lines.read(2, Some(5)), Some(&[3, 5][..]));
    }

    #[test]
    fn the_pages_of_a_text_are_all_of_it() {
        // Two lines in front, one put after the second stored line, the
        // fourth and the last left out.
        let mut lines = ShownLines::each(6);
        lines.retain(|at| at != 3 && at != 5);
        lines.insert(0, 2);
        lines.insert(4, 1);
        let bytes = [9, 9, 1, 3, 4, 5, 2];
        assert_eq!(lines.read(7, Some(6)), Some(&[0, 0, 1, 2, 2, 3, 5][..]));
        for max_bytes in 1..40 {
            let (mut offset, mut at) = (0, 0);
            loop {
                let (shown, next) = lines.page(offset, max_bytes, &bytes);
                assert_eq!(shown.start, at, "{max_bytes}");
                assert!(shown.end > at, "{max_bytes}");
                at = shown.end;
                let Some(next) = next else { break };
                assert!(next > offset, "{max_bytes}");
                offset = next;
            }
            assert_eq!(at, bytes.len(), "{max_bytes}");
        }
        // The lines in front go with the first stored line, and the line put
        // after the second with that.
        assert_eq!(lines.page(0, 1, &bytes), (0..3, Some(1)));
        assert_eq!(lines.page(1, 1, &bytes), (3..5, Some(2)));
        assert_eq!(lines.page(3, 1, &bytes), (6..7, None));
        assert_eq!(lines.page(6, 1, &bytes), (7..7, None));
        lines.cut_to(3..6, 1, 2);
        assert_eq!(lines.read(3, Some(2)), Some(&[1, 1, 2][..]));
    }
}
