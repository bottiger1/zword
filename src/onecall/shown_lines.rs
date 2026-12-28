//! Which lines of the text of a decompile answer are lines of its stored
//! page. Offsets count stored lines. The read-time layers put lines in the
//! text that are none, and leave some of the page's lines out: each says so
//! here, for the reader that cuts the text to a byte budget.

/// The lines of the text shown, set by `annotations::present::finish_view`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownLines {
    /// For each line shown, the stored lines of the page read with it: none
    /// for a line in front of the first.
    read: Vec<usize>,
    /// The stored lines of the page.
    stored: usize,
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

    /// A layer that does not say which lines it changed left `count` lines.
    /// Where that is one for each stored line and each line in front, they
    /// are taken for these.
    pub fn rewritten(&mut self, count: usize) {
        if count == self.read.len() {
            return;
        }
        let front = self.read.iter().take_while(|read| **read == 0).count();
        *self = Self::each(self.stored);
        self.insert(0, front);
    }

    /// What a part of the text shows is not what the whole does.
    pub fn cannot_be_cut(&mut self) {
        self.read.clear();
    }

    /// For each line of a text of `shown` lines, the stored lines read with
    /// it; `None` where the text or the page has another number of lines.
    pub fn read(&self, shown: usize, stored: Option<usize>) -> Option<&[usize]> {
        (self.read.len() == shown && stored.is_none_or(|stored| stored == self.stored))
            .then_some(&self.read)
    }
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
        lines.rewritten(6);
        assert_eq!(lines.read(6, None), Some(&[0, 2, 2, 2, 3, 4][..]));
        lines.rewritten(5);
        assert_eq!(lines.read(5, Some(4)), Some(&[0, 1, 2, 3, 4][..]));
        lines.rewritten(7);
        assert_eq!(lines.read(7, Some(4)), None);
        lines.rewritten(4);
        lines.cannot_be_cut();
        assert_eq!(lines.read(4, Some(4)), None);
    }
}
