//! Where the lines of a text go in the passes over it.
//!
//! The readable view is made by passes that take the text as lines, write a
//! value into the line that reads it, join lines, give variables other names
//! and drop what nothing reads. A [`LineTrace`] compares the text before and
//! after each of them and notes which line shows what a line of the first
//! text said. It takes a line as shown only where the change of that one pass
//! has it: the line itself, a line in its place with every word of it, or,
//! for the value of a variable, a line that named the variable before and
//! has the words of the value instead. A line it cannot follow is lost, which
//! says nothing about the text.

use std::collections::{HashMap, HashSet};

/// What a pass may do besides rewriting lines, by its own rules.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Rewrite,
    /// Statements of one line get lines of their own.
    Split,
    /// `if (c) { v = a; } else { v = b; }` becomes `v = c ? a : b;`.
    Choose,
    /// Equal lines at several places become one.
    Join,
    /// A jump is left out where what it leads to follows it anyway or is
    /// written there again, and so is the `return;` a function ends with.
    Fall,
}

/// What became of a line.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fate {
    /// The text shows what it said.
    Shown,
    /// It gave a variable a value nothing read; the text has no trace of it.
    Unread,
    /// Not known.
    Lost,
}

#[derive(Clone)]
pub struct LineTrace {
    lines: Vec<String>,
    /// The pieces of the first text that each of `lines` shows.
    from: Vec<Vec<usize>>,
    /// Of each piece, the line of the first text it is of. A line is a piece
    /// until a pass splits it.
    line_of: Vec<Option<usize>>,
    /// Of each piece, what is settled: shown without a line of its own, or
    /// unread.
    settled: Vec<Option<Fate>>,
    /// How many lines the first text has.
    count: usize,
    /// The first text and what each step made of it, where that is asked for.
    texts: Option<Vec<Vec<String>>>,
}

/// The most pairs of lines a step compares.
const MAX_PAIRS: usize = 1 << 17;
/// The most pairs of an old and a new line whose words a step compares.
const MAX_COMPARED: usize = 1 << 22;

impl LineTrace {
    pub fn new(lines: &[String]) -> Self {
        let read_in_place = |line: &String| {
            (line.trim_start() == crate::types::present::READ_IN_PLACE).then_some(Fate::Shown)
        };
        Self {
            lines: lines.to_vec(),
            from: (0..lines.len()).map(|at| vec![at]).collect(),
            line_of: (0..lines.len()).map(Some).collect(),
            settled: lines.iter().map(read_in_place).collect(),
            count: lines.len(),
            texts: None,
        }
    }

    /// Keeps the text behind each step from here on.
    pub(crate) fn keep_texts(&mut self) {
        self.texts = Some(vec![self.lines.clone()]);
    }

    /// The texts kept, the first one in front.
    pub(crate) fn kept_texts(&mut self) -> Vec<Vec<String>> {
        self.texts.take().unwrap_or_default()
    }

    /// What became of each line of the first text: shown where each of its
    /// pieces is, but for what nothing read.
    pub fn fates(&self) -> Vec<Fate> {
        let mut pieces: Vec<Fate> = (self.settled.iter())
            .map(|settled| settled.unwrap_or(Fate::Lost))
            .collect();
        for &at in self.from.iter().flatten() {
            pieces[at] = Fate::Shown;
        }
        let mut fates = vec![Fate::Unread; self.count];
        for (line, piece) in self.line_of.iter().zip(pieces) {
            let Some(fate) = line.map(|at| &mut fates[at]) else {
                continue;
            };
            if *fate != Fate::Lost && piece != Fate::Unread {
                *fate = piece;
            }
        }
        fates
    }

    /// The lines of `after` that have the statements of the line `text`, one
    /// each.
    fn split(text: &str, after: &[String], run: Range) -> Option<Vec<usize>> {
        let mut free = run;
        let pieces: Option<Vec<usize>> = (text.trim().trim_end_matches(';').split("; "))
            .map(|piece| free.find(|&at| after[at].trim().trim_end_matches(';') == piece))
            .collect();
        pieces.filter(|pieces| pieces.len() > 1)
    }

    /// Note that a pass made `after` of the text.
    pub fn step(&mut self, after: &[String], step: Step) {
        if self.lines == after {
            return;
        }
        if let Some(texts) = &mut self.texts {
            texts.push(after.to_vec());
        }
        let before = std::mem::replace(&mut self.lines, after.to_vec());
        let from = std::mem::take(&mut self.from);
        let mut into: Vec<Vec<usize>> = vec![Vec::new(); after.len()];
        let hunks = hunks(&before, after, |old, new| {
            into[new].extend_from_slice(&from[old]);
        });
        let gone: Vec<usize> = hunks.iter().flat_map(|hunk| hunk.0.clone()).collect();
        let new: Vec<usize> = hunks.iter().flat_map(|hunk| hunk.1.clone()).collect();
        let pairs = |hunk: &(Range, Range)| hunk.0.len().saturating_mul(hunk.1.len());
        if hunks.iter().map(pairs).sum::<usize>() <= MAX_COMPARED {
            let mut change = Change::of(&before, after, &gone, &new);
            for (old, place) in change.places(&hunks, step) {
                match place {
                    Place::Line(at) => into[at].extend_from_slice(&from[old]),
                    Place::Split(places) => {
                        for &whole in &from[old] {
                            let line = self.line_of[whole].take();
                            for &at in &places {
                                into[at].push(self.line_of.len());
                                self.line_of.push(line);
                                self.settled.push(None);
                            }
                        }
                    }
                    Place::Settled(fate) => {
                        for &line in &from[old] {
                            self.settled[line] = Some(fate);
                        }
                    }
                }
            }
        }
        for lines in &mut into {
            lines.sort_unstable();
            lines.dedup();
        }
        self.from = into;
    }
}

type Range = std::ops::Range<usize>;

/// The runs of lines that differ but for their indentation. `same` gets each
/// pair of equal lines.
pub(super) fn hunks(
    before: &[String],
    after: &[String],
    mut same: impl FnMut(usize, usize),
) -> Vec<(Range, Range)> {
    // One number for equal lines, with how often each side has it.
    let mut numbers: HashMap<&str, (u32, u32, u32)> = HashMap::new();
    let mut old: Vec<u32> = Vec::with_capacity(before.len());
    for line in before {
        let next = numbers.len() as u32;
        let entry = numbers.entry(line.trim()).or_insert((next, 0, 0));
        entry.1 += 1;
        old.push(entry.0);
    }
    let mut new: Vec<u32> = Vec::with_capacity(after.len());
    for line in after {
        let next = numbers.len() as u32;
        let entry = numbers.entry(line.trim()).or_insert((next, 0, 0));
        entry.2 += 1;
        new.push(entry.0);
    }
    let mut once = vec![false; numbers.len()];
    for (number, before, after) in numbers.into_values() {
        once[number as usize] = (before, after) == (1, 1);
    }
    let mut found = Vec::new();
    let mut start = (0, 0);
    // Lines each side has once hold the two texts together.
    for (row, column) in anchors(&old, &new, &once)
        .into_iter()
        .chain([(old.len(), new.len())])
    {
        between(
            &old,
            &new,
            (start.0..row, start.1..column),
            &mut same,
            &mut found,
        );
        if row < old.len() {
            same(row, column);
        }
        start = (row + 1, column + 1);
    }
    found
}

/// The longest run of pairs of lines both sides have `once`, in the order of
/// both.
fn anchors(old: &[u32], new: &[u32], once: &[bool]) -> Vec<(usize, usize)> {
    let mut column_of = vec![usize::MAX; once.len()];
    for (column, &number) in new.iter().enumerate() {
        column_of[number as usize] = column;
    }
    let pairs: Vec<(usize, usize)> = (old.iter().enumerate())
        .filter(|(_, number)| once[**number as usize])
        .map(|(row, &number)| (row, column_of[number as usize]))
        .collect();
    // The pair each run of a length ends with, and the pair before each.
    let mut ends: Vec<usize> = Vec::new();
    let mut previous = vec![usize::MAX; pairs.len()];
    for (at, &(_, column)) in pairs.iter().enumerate() {
        let length = ends.partition_point(|&end| pairs[end].1 < column);
        if length > 0 {
            previous[at] = ends[length - 1];
        }
        if length == ends.len() {
            ends.push(at);
        } else {
            ends[length] = at;
        }
    }
    let mut run = Vec::with_capacity(ends.len());
    let mut at = ends.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        run.push(pairs[at]);
        at = previous[at];
    }
    run.reverse();
    run
}

/// [`hunks`] of a part of both texts without lines that hold them together.
fn between(
    old_lines: &[u32],
    new_lines: &[u32],
    (mut old, mut new): (Range, Range),
    same: &mut impl FnMut(usize, usize),
    found: &mut Vec<(Range, Range)>,
) {
    while !old.is_empty() && !new.is_empty() && old_lines[old.start] == new_lines[new.start] {
        same(old.start, new.start);
        old.start += 1;
        new.start += 1;
    }
    while !old.is_empty() && !new.is_empty() && old_lines[old.end - 1] == new_lines[new.end - 1] {
        old.end -= 1;
        new.end -= 1;
        same(old.end, new.end);
    }
    if old.is_empty() && new.is_empty() {
        return;
    }
    if old.is_empty() || new.is_empty() || old.len().saturating_mul(new.len()) > MAX_PAIRS {
        found.push((old, new));
        return;
    }
    // The longest common subsequence.
    let equal =
        |row: usize, column: usize| old_lines[old.start + row] == new_lines[new.start + column];
    let width = new.len() + 1;
    let mut longest = vec![0_u32; (old.len() + 1) * width];
    for row in (0..old.len()).rev() {
        for column in (0..new.len()).rev() {
            longest[row * width + column] = if equal(row, column) {
                longest[(row + 1) * width + column + 1] + 1
            } else {
                longest[(row + 1) * width + column].max(longest[row * width + column + 1])
            };
        }
    }
    let (mut row, mut column) = (0, 0);
    let mut start = (0, 0);
    let mut close = |start: (usize, usize), row: usize, column: usize| {
        if start != (row, column) {
            found.push((
                old.start + start.0..old.start + row,
                new.start + start.1..new.start + column,
            ));
        }
    };
    while row < old.len() && column < new.len() {
        if equal(row, column) {
            close(start, row, column);
            same(old.start + row, new.start + column);
            row += 1;
            column += 1;
            start = (row, column);
        } else if longest[(row + 1) * width + column] >= longest[row * width + column + 1] {
            row += 1;
        } else {
            column += 1;
        }
    }
    close(start, old.len(), new.len());
}

/// Where what a line said went.
enum Place {
    Line(usize),
    Split(Vec<usize>),
    Settled(Fate),
}

/// The lines one pass changed.
struct Change<'t> {
    before: &'t [String],
    after: &'t [String],
    old: HashMap<usize, Said<'t>>,
    /// What each new line has that no old one was found to have said.
    new: HashMap<usize, Said<'t>>,
    /// How often the old and the new lines name each word.
    named: HashMap<&'t str, (usize, usize)>,
}

impl<'t> Change<'t> {
    fn of(before: &'t [String], after: &'t [String], gone: &[usize], new: &[usize]) -> Self {
        let said = |lines: &'t [String], places: &[usize]| -> HashMap<usize, Said<'t>> {
            (places.iter().map(|&at| (at, Said::of(&lines[at])))).collect()
        };
        let (old, new) = (said(before, gone), said(after, new));
        let mut named: HashMap<&str, (usize, usize)> = HashMap::new();
        for word in old.values().flat_map(|said| &said.words) {
            named.entry(word).or_default().0 += 1;
        }
        for word in new.values().flat_map(|said| &said.words) {
            named.entry(word).or_default().1 += 1;
        }
        Self {
            before,
            after,
            old,
            new,
            named,
        }
    }

    /// Whether a line that did not change names `name`.
    fn unchanged(&self, name: &str) -> bool {
        (self.before.iter().enumerate()).any(|(at, line)| {
            line.contains(name)
                && !self.old.contains_key(&at)
                && Said::of(line).words.contains(&name)
        })
    }

    /// The lines that went into the head of a loop that tested behind its body
    /// and now tests in front of it: its `do {` and `} while (c);`, the `if`
    /// around it, and the start and the step of a `for`.
    fn headed(&self, hunks: &[(Range, Range)]) -> HashMap<usize, usize> {
        let indent = |line: &str| line.len() - line.trim_start().len();
        let mut heads: Vec<usize> = (hunks.iter().flat_map(|hunk| hunk.1.clone())).collect();
        let gone: HashSet<usize> = hunks.iter().flat_map(|hunk| hunk.0.clone()).collect();
        let mut found = HashMap::new();
        for end in hunks.iter().flat_map(|hunk| hunk.0.clone()) {
            let Some(test) = (self.before[end].trim().strip_prefix("} while ("))
                .and_then(|text| text.strip_suffix(");"))
            else {
                continue;
            };
            let (plain, middle) = (format!("while ({test}) {{"), format!("; {test}; "));
            let Some(at) = heads.iter().position(|&at| {
                let text = self.after[at].trim();
                text == plain || text.starts_with("for (") && text.contains(&middle)
            }) else {
                continue;
            };
            let depth = indent(&self.before[end]);
            let level = |at: &usize| indent(&self.before[*at]);
            let Some(start) = (0..end)
                .rev()
                .find(|at| level(at) == depth && self.before[*at].trim() == "do {")
            else {
                continue;
            };
            let Some(around) = (0..start).rev().find(|at| level(at) < depth) else {
                continue;
            };
            // (The other arm went in the same pass.)
            let text = |at: usize| self.before[at].trim();
            let guard = match text(around) {
                "} else {" => (0..around).rev().find(|at| level(at) <= level(&around)),
                _ => Some(around),
            };
            let Some(guard) = guard.filter(|&at| {
                gone.contains(&at)
                    && ["if (", "} else if ("]
                        .iter()
                        .any(|head| text(at).starts_with(head))
            }) else {
                continue;
            };
            let head = heads.remove(at);
            found.extend([guard, start, end].map(|old| (old, head)));
            if let Some((first, step)) = (self.after[head].trim().strip_prefix("for ("))
                .and_then(|text| text.strip_suffix(") {"))
                .and_then(|text| text.split_once(&middle))
            {
                let says = |at: &usize, what: &str| {
                    (self.before[*at].trim().strip_suffix(';')).is_some_and(|text| text == what)
                };
                let first = (around + 1..start).find(|at| says(at, first));
                let step = (start + 1..end)
                    .rev()
                    .find(|at| level(at) == depth + 4 && says(at, step));
                found.extend(first.into_iter().chain(step).map(|old| (old, head)));
            }
        }
        found
    }

    fn places(&mut self, hunks: &[(Range, Range)], step: Step) -> Vec<(usize, Place)> {
        let mut found: Vec<(usize, Place)> = Vec::new();
        let mut left: Vec<(usize, Range)> = Vec::new();
        // Moved as they were.
        let mut moved: HashMap<&str, Vec<usize>> = HashMap::new();
        let places: Vec<usize> = match step {
            Step::Join => (0..self.after.len()).collect(),
            _ => hunks.iter().flat_map(|hunk| hunk.1.clone()).collect(),
        };
        // A jump left out may turn the test in front of it round and take it
        // to another place.
        let elsewhere = match step {
            Step::Fall => places.clone(),
            _ => Vec::new(),
        };
        for new in places.into_iter().rev() {
            moved.entry(self.after[new].trim()).or_default().push(new);
        }
        let headed = match step {
            Step::Join => self.headed(hunks),
            _ => HashMap::new(),
        };
        for (old, new) in hunks {
            for at in old.clone() {
                let text = self.before[at].trim();
                if let Some(&place) = headed.get(&at) {
                    self.new.insert(place, Said::default());
                    found.push((at, Place::Line(place)));
                    continue;
                }
                let places = moved.get_mut(text);
                let place = match step {
                    Step::Join => places.and_then(|places| places.last().copied()),
                    _ => places.and_then(Vec::pop),
                };
                if let Some(place) = place {
                    self.new.insert(place, Said::default());
                    found.push((at, Place::Line(place)));
                } else if step == Step::Split
                    && let Some(places) = LineTrace::split(text, self.after, new.clone())
                {
                    found.push((at, Place::Split(places)));
                } else if step == Step::Fall
                    && (text == "return;" || text.starts_with("goto ") && text.ends_with(';'))
                {
                    found.push((at, Place::Settled(Fate::Shown)));
                } else {
                    left.push((at, new.clone()));
                }
            }
        }
        // `g(v);` in the line `if (c) g(v);`, by each of `left` that is alone in
        // such a run.
        if step == Step::Join {
            left.retain(|(at, run)| {
                let text = self.before[*at].trim();
                let mut behind = run.clone().filter(|new| {
                    (self.after[*new].trim().strip_suffix(text)).is_some_and(|head| {
                        head.starts_with("if (") && head.ends_with(") ") && text.ends_with(';')
                    })
                });
                let (Some(new), None) = (behind.next(), behind.next()) else {
                    return true;
                };
                if let Some(there) = self.new.get_mut(&new) {
                    there.take(&self.old[at].words);
                }
                found.push((*at, Place::Line(new)));
                false
            });
        }
        // The variables whose value a pass may have written where they were
        // read: assigned in a line that is gone, and named less often.
        let less = |name: &str| {
            (self.named.get(name)).is_some_and(|(old, new)| old.saturating_sub(*new) >= 2)
        };
        let assigned: HashMap<usize, (&str, Said<'t>)> = (left.iter())
            .filter_map(|(at, _)| {
                let (name, value) = assignment(&self.before[*at])?;
                // Of a copy either name may take the place of the other.
                if let [other] = value.words[..]
                    && value.shape == "#"
                    && less(other)
                    && !less(name)
                {
                    return Some((*at, (other, Said::of(name))));
                }
                Some((*at, (name, value)))
            })
            .collect();
        let folded: HashSet<&str> = (assigned.values())
            .map(|(name, _)| *name)
            .filter(|name| less(name))
            .collect();
        // Runs of one line for each old one, but for declarations.
        let aligned: HashMap<usize, usize> = (hunks.iter())
            .flat_map(|(old, new)| {
                let lines = |lines: &[String], run: &Range| -> Vec<usize> {
                    let kept =
                        |at: &usize| !declares(&lines[*at]) && !lines[*at].trim().starts_with("//");
                    run.clone().filter(kept).collect()
                };
                let (old, new) = (lines(self.before, old), lines(self.after, new));
                let same = old.len() == new.len();
                old.into_iter().zip(new).filter(move |_| same)
            })
            .collect();
        // The lines in the place of the old ones.
        let mut readers: HashMap<&str, Vec<usize>> = HashMap::new();
        left.retain(|(at, run)| {
            let said = &self.old[at];
            let across = aligned.get(at).copied();
            let numbers: Vec<&str> = (said.words.iter().copied())
                .filter(|word| word.starts_with(|first: char| first.is_ascii_digit()))
                .collect();
            let equal = |new: usize, there: &Said<'_>| {
                Some(new) == across
                    && !said.shape.is_empty()
                    && there.shape == said.shape
                    && there.has(&numbers)
            };
            // The other arm of a choice gives the same variable a value.
            let value = (step == Step::Choose).then(|| assigned.get(at)).flatten();
            let asked = value.map_or(&said.words, |(_, value)| &value.words);
            let kept: Vec<&str> = (asked.iter().copied())
                .filter(|word| !folded.contains(word))
                .collect();
            let elsewhere: &[usize] = match said.keyword {
                "if" => &elsewhere,
                _ => &[],
            };
            let near = across.into_iter().chain(run.clone());
            let place = near.chain(elsewhere.iter().copied()).find(|new| {
                let there = &self.new[new];
                if equal(*new, there) {
                    return true;
                }
                !there.shape.is_empty()
                    && (there.keyword == said.keyword || step == Step::Choose)
                    && (!kept.is_empty()
                        || kept.len() < asked.len()
                        || said.frame && Some(*new) == across)
                    && there.has(&kept)
            });
            let Some(place) = place else { return true };
            let there = self.new.get_mut(&place).expect("a new line");
            if equal(place, there) {
                there.words.clear();
                there.noted.clear();
            } else {
                there.take(asked);
            }
            for word in said.words.iter().filter(|word| folded.contains(*word)) {
                readers.entry(word).or_default().push(place);
            }
            found.push((*at, Place::Line(place)));
            false
        });
        // The values of variables, in the lines that read them.
        for (at, run) in left {
            let Some((name, value)) = assigned.get(&at) else {
                continue;
            };
            let value: Vec<&str> = (value.words.iter().copied())
                .filter(|word| !folded.contains(word))
                .collect();
            let reader = readers.get(name).and_then(|places| {
                (places.iter())
                    .find(|new| !value.is_empty() && self.new[new].has(&value))
                    .copied()
            });
            // `v = f(3);` as `f(3);`, where nothing reads `v`.
            let reader = reader.or_else(|| {
                (run.clone()).find(|new| {
                    let there = &self.new[new];
                    !there.words.is_empty()
                        && there.shape.strip_suffix(';') == Some(&assigned[&at].1.shape)
                        && there.has(&assigned[&at].1.words)
                })
            });
            if let Some(reader) = reader {
                let there = self.new.get_mut(&reader).expect("a new line");
                there.take(&value);
                found.push((at, Place::Line(reader)));
            } else if !self.unchanged(name)
                && (self.old.iter()).all(|(line, said)| {
                    !said.words.contains(name)
                        || assignment(&self.before[*line]).is_some_and(|(other, value)| {
                            other == *name && !value.words.contains(name)
                        })
                        || declares(&self.before[*line])
                })
                && !(self.new.values()).any(|said| said.words.contains(name))
            {
                found.push((at, Place::Settled(Fate::Unread)));
            }
        }
        found
    }
}

/// `uint32_t v1, v2;`
fn declares(line: &str) -> bool {
    line.trim()
        .strip_suffix(';')
        .is_some_and(|text| !text.contains(['=', '(']) && text.contains(' '))
        && !line.trim().starts_with("return ")
        && !line.trim().starts_with("goto ")
}

/// The variable a line gives a value, and what the value says.
fn assignment(line: &str) -> Option<(&str, Said<'_>)> {
    let (left, value) = line.trim().strip_suffix(';')?.split_once(" = ")?;
    let name = left.rsplit([' ', '*']).next()?;
    let plain = !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.chars().all(|c| c.is_alphanumeric() || c == '_')
        && !left.contains(['(', '[', '.', '>'])
        && !left.starts_with('*');
    plain.then(|| (name, Said::of(value)))
}

/// What a line says.
#[derive(Default)]
struct Said<'t> {
    /// Its first word where that is a keyword of a statement.
    keyword: &'t str,
    /// The line with one sign for each name that may be a variable's.
    shape: String,
    /// The names, numbers and strings in it, and `*`, `+`, `-`, `/`, `%`,
    /// `&`, `|`, `^` and `~` where they compute. No types, no address in the
    /// frame, and no zero something is compared with.
    words: Vec<&'t str>,
    /// The names and numbers in the notes of guesses, `/*~ v1 */`: a guess may
    /// put what the line said there, and the next pass may leave it out.
    noted: Vec<&'t str>,
    /// It has an address in the frame.
    frame: bool,
}

impl<'t> Said<'t> {
    /// `a.b += 1` says `a.b` twice. After a condition only the last word is
    /// known to be of the place that is written.
    fn again(&mut self) {
        let from = match self.keyword {
            "" => 0,
            _ => self.words.len().saturating_sub(1),
        };
        self.words.extend_from_within(from..);
    }

    /// Whether the line has each of `asked`, as often.
    fn has(&self, asked: &[&str]) -> bool {
        if asked.len() > self.words.len() + self.noted.len() {
            return false;
        }
        let there = || self.words.iter().chain(&self.noted);
        let times = |word: &&str| asked.iter().filter(|other| *other == word).count();
        (asked.iter()).all(|word| {
            let mut found = there().filter(|other| *other == word);
            found.next().is_some() && {
                let times = times(word);
                times < 2 || found.nth(times - 2).is_some()
            }
        })
    }

    fn take(&mut self, taken: &[&str]) {
        for word in taken {
            for words in [&mut self.words, &mut self.noted] {
                if let Some(at) = words.iter().position(|there| there == word) {
                    words.swap_remove(at);
                    break;
                }
            }
        }
    }

    fn of(line: &'t str) -> Self {
        let mut said = Self::default();
        let line = line.trim();
        let line = line.strip_prefix("} ").unwrap_or(line);
        let line = line.strip_prefix("else ").unwrap_or(line);
        if line.starts_with("//") {
            said.shape = line.to_owned();
            return said;
        }
        // The value of a return, read in a statement before it.
        if line.starts_with("(void)") {
            said.keyword = "return";
        }
        let tokens = tokens(line);
        let mut at = 0;
        while at < tokens.len() {
            let token = tokens[at];
            let previous = at.checked_sub(1).map_or("", |at| tokens[at]);
            let next = tokens.get(at + 1).copied().unwrap_or("");
            let first = token.chars().next().unwrap_or(' ');
            at += 1;
            if token == "/*~" {
                let end = tokens[at..].iter().position(|token| *token == "*/");
                let end = end.map_or(tokens.len(), |end| at + end);
                said.noted.extend(&tokens[at..end]);
                at = (end + 1).min(tokens.len());
                continue;
            }
            if at == 1 && matches!(token, "if" | "while" | "for" | "switch" | "case" | "return") {
                said.keyword = token;
            }
            if token == "rsp" && matches!(next, "+" | "-") {
                // A place in the frame, which may get a name, as what
                // `*(uint32_t*)(rsp + 0x20)` reads or writes does.
                if matches!(&tokens[..at - 1], [.., "(", "("] | [.., ")", "("])
                    && said.words.last() == Some(&"*")
                {
                    said.words.pop();
                }
                said.shape.push('#');
                said.frame = true;
                at += 2;
            } else if first.is_ascii_digit() {
                let number = token.trim_end_matches(['u', 'U', 'l', 'L']);
                said.shape.push_str(number);
                said.shape.push(' ');
                if !(matches!(previous, "==" | "!=") && number == "0") {
                    said.words.push(number);
                }
            } else if first.is_alphabetic() || first == '_' || first == '"' {
                let member = matches!(previous, "." | "->" | "::");
                if !member && (type_word(token) || matches!(previous, "struct" | "union" | "enum"))
                {
                    // A cast the view leaves out is no loss.
                    said.shape.push_str(token);
                    said.shape.push(' ');
                    continue;
                }
                if first == '"' || member || matches!(next, "(" | "::") {
                    said.shape.push_str(token);
                    said.shape.push(' ');
                } else {
                    said.shape.push('#');
                }
                // How a line reads or compares a float, a jump and its label:
                // the shape has them.
                if !matches!(
                    token,
                    "_mm_cvtss_f32" | "__m128" | "__result_xmm0" | "islessgreater" | "goto"
                ) && previous != "goto"
                {
                    said.words.push(token);
                }
            } else {
                said.shape.push_str(token);
                match token {
                    // `a += b`, `a++`.
                    "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=" => {
                        said.again();
                        said.words.push(&token[..token.len() - 1]);
                    }
                    "++" | "--" => {
                        said.again();
                        said.words.extend(["1", &token[..1]]);
                    }
                    // Not of a cast or a declaration.
                    "*" if next == ")" || type_word(previous) || type_name(&tokens[..at - 1]) => {}
                    "+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "~" | "<<" | ">>" => {
                        said.words.push(token);
                    }
                    _ => {}
                }
            }
        }
        said
    }
}

/// Whether `tokens` end in `struct name`.
fn type_name(tokens: &[&str]) -> bool {
    matches!(tokens, [.., "struct" | "union" | "enum", _])
}

/// The words and signs of a line, without its comments but for the note of a
/// guess, from `/*~` to `*/`.
fn tokens(line: &str) -> Vec<&str> {
    const SIGNS: [&str; 26] = [
        "<<=", ">>=", "->", "::", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=",
        "&=", "|=", "^=", "++", "--", "<<", ">>", "/*~", "/*", "*/", "//",
    ];
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(first) = rest.chars().next() {
        let mut length = first.len_utf8();
        if first == '"' || first == '\'' {
            let mut escaped = false;
            length = (rest.char_indices().skip(1))
                .find(|&(_, c)| {
                    let end = c == first && !escaped;
                    escaped = c == '\\' && !escaped;
                    end
                })
                .map_or(rest.len(), |(at, _)| at + 1);
        } else if first.is_alphanumeric() || first == '_' {
            let number = first.is_ascii_digit();
            let inside = |c: char| c.is_alphanumeric() || c == '_' || number && c == '.';
            length = rest.find(|c| !inside(c)).unwrap_or(rest.len());
        } else if let Some(sign) = SIGNS.iter().find(|sign| rest.starts_with(**sign)) {
            length = sign.len();
            match *sign {
                "//" => break,
                "/*" => {
                    rest = rest.find("*/").map_or("", |at| &rest[at + 2..]);
                    continue;
                }
                _ => {}
            }
        }
        if !first.is_whitespace() {
            found.push(&rest[..length]);
        }
        rest = &rest[length..];
    }
    found
}

/// Whether `word` is a keyword or a type every text spells.
fn type_word(word: &str) -> bool {
    word.ends_with("_t")
        || matches!(
            word,
            "if" | "else"
                | "while"
                | "for"
                | "do"
                | "return"
                | "break"
                | "continue"
                | "switch"
                | "case"
                | "default"
                | "void"
                | "bool"
                | "char"
                | "short"
                | "int"
                | "long"
                | "unsigned"
                | "signed"
                | "float"
                | "double"
                | "const"
                | "volatile"
                | "struct"
                | "union"
                | "enum"
                | "extern"
        )
}

#[cfg(test)]
mod tests {
    use super::Fate::{Lost, Shown, Unread};
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    fn fates(texts: &[&str], step: Step) -> Vec<Fate> {
        let mut trace = LineTrace::new(&lines(texts[0]));
        for text in &texts[1..] {
            trace.step(&lines(text), step);
        }
        trace.fates()
    }

    /// A value written into the line that read its variable.
    #[test]
    fn a_guard_whose_other_arm_went_is_shown() {
        let before = "if (n <= 0) {\n    g(1);\n    return 1;\n} else {\n    v1 = 0;\n    do {\n        v1 = v1 + 1;\n    } while (v1 < n);\n    g(1);\n    return 1;\n}";
        let after = "for (v1 = 0; v1 < n; v1 = v1 + 1) {\n}\ng(1);\nreturn 1;";
        let fates = fates(&[before, after], Step::Join);
        assert_eq!(fates[..3], [Shown; 3]);
        assert_eq!(fates[4..10], [Shown; 6]);
    }

    #[test]
    fn a_statement_behind_its_new_test_is_shown() {
        let before = "if (v1 == 0) {\n    *b = v2;\n    return v2;\n}\nv2 = v2 + k(v1);\n*b = v2;\nreturn v2;";
        let after = "if (v1 != 0) v2 = v2 + k(v1);\n*b = v2;\nreturn v2;";
        let fates = fates(&[before, after], Step::Join);
        assert_eq!(fates[..3], [Shown; 3]);
        assert_eq!(fates[4..], [Shown; 3]);
    }

    #[test]
    fn a_guard_that_went_into_the_head_of_its_loop_is_shown() {
        let before = "a();\nif (n > 0) {\n    v1 = 0;\n    do {\n        g(v1);\n        v1 = v1 + 1;\n    } while (v1 < n);\n}\nb();";
        let after = "a();\nfor (v1 = 0; v1 < n; v1 = v1 + 1) {\n    g(v1);\n}\nb();";
        let fates = fates(&[before, after], Step::Join);
        // (The brace of the `if` is gone.)
        assert_eq!(fates[..7], [Shown; 7]);
        assert_eq!(fates[8], Shown);
    }

    #[test]
    fn a_folded_value_is_followed_to_its_reader() {
        let before =
            "f() {\n    v1 = list->size;\n    v2 = step(list, 7);\n    count = v1 * v2;\n}";
        let after = "f() {\n    v2 = step(list, 7);\n    count = list->size * v2;\n}";
        assert_eq!(fates(&[before, after], Step::Rewrite), [Shown; 5]);
        // A copy and a constant too: the reader has them instead.
        let before = "f() {\n    v1 = v9;\n    v3 = 0;\n    note(v1, v3, 5);\n}";
        let after = "f() {\n    note(v9, 0, 5);\n}";
        assert_eq!(fates(&[before, after], Step::Rewrite), [Shown; 5]);
    }

    /// The reader has another value: the line is not taken as shown.
    #[test]
    fn a_line_that_is_gone_is_not_shown_though_it_looks_harmless() {
        let before = "f() {\n    v3 = 0;\n    v4 = v9;\n    note(v3, v4);\n}";
        let after = "f() {\n    note(v3, 6);\n}";
        assert_eq!(fates(&[before, after], Step::Rewrite)[1..3], [Lost, Lost]);
        let before = "f() {\n    if (v3 == 0) {\n        note(v3);\n    }\n}";
        let after = "f() {\n    note(v3);\n}";
        assert_eq!(fates(&[before, after], Step::Rewrite)[1], Lost);
        // Another line names the same member: it says nothing of this one.
        let before = "f() {\n    v1 = list->size;\n    g(v1);\n    note(list->size);\n}";
        let after = "f() {\n    g(8);\n    note(list->size);\n}";
        assert_eq!(fates(&[before, after], Step::Rewrite)[1], Lost);
    }

    /// Dropped because nothing reads the variable: the text has no trace.
    #[test]
    fn a_value_nothing_reads_is_unread() {
        let before = "f() {\n    uint32_t v1;\n    v1 = list->size;\n    note(3);\n}";
        let after = "f() {\n    note(3);\n}";
        assert_eq!(fates(&[before, after], Step::Rewrite)[2], Unread);
    }

    /// Other names of variables, a frame address that gets one, `x += 1` and
    /// a test turned round are the same lines.
    #[test]
    fn a_rewritten_line_is_the_line() {
        let before = "f() {\n    copy(rsp - 0x40, \".mdl\", 8);\n    v1 = v1 + 1;\n    if (v2 == 0) return;\n    v7 = v8;\n}";
        let after = "f() {\n    copy(local_40, \".mdl\", 8);\n    v1++;\n    if (!v2) return;\n    size = count;\n}";
        assert_eq!(fates(&[before, after], Step::Rewrite), [Shown; 6]);
    }

    /// Two equal ends become one only where the pass joins them.
    #[test]
    fn equal_lines_are_joined_by_the_pass_that_does_it() {
        let before = "f() {\n    if (a) {\n        b = 1;\n        note(2);\n    } else {\n        note(2);\n    }\n}";
        let after = "f() {\n    if (a) {\n        b = 1;\n    }\n    note(2);\n}";
        let joined = fates(&[before, after], Step::Join);
        assert_eq!((joined[3], joined[5]), (Shown, Shown));
        let not = fates(&[before, after], Step::Rewrite);
        assert_eq!(
            [not[3], not[5]]
                .iter()
                .filter(|fate| **fate == Lost)
                .count(),
            1
        );
    }

    /// The other way through the tests: the lines between keep their place, and
    /// the second test goes in front of them.
    #[test]
    fn a_test_turned_round_for_a_jump_is_shown() {
        let before = "f() {
    if ((v3 & 8) == 0) {
    L_1:
        v6 = v2[2];
        note(v6);
        note(v2);
        v1 += v6;
    } else if (v5 != 7) {
        v5 = v5[1];
        goto L_1;
    }
}";
        let after = "f() {
    if ((v3 & 8) != 0) {
        if (v5 == 7) return;
        v5 = v5[1];
    }
    v6 = v2[2];
    note(v6);
    note(v2);
    v1 += v6;
}";
        let told = fates(&[before, after], Step::Fall);
        assert_eq!((told[1], told[7]), (Shown, Shown), "{told:?}");
        assert_eq!(fates(&[before, after], Step::Rewrite)[7], Lost);
        // Another test.
        let other = after.replace("v5 == 7", "v4 == 7");
        assert_eq!(fates(&[before, &other], Step::Fall)[7], Lost);
    }

    /// A line that gets a line for each of its statements is shown where all
    /// of them are.
    #[test]
    fn a_split_line_is_shown_with_all_its_statements() {
        let one = "f() {\n    a.size = 1; a.flags = 2;\n}";
        let two = "f() {\n    a.size = 1;\n    a.flags = 2;\n}";
        let less = "f() {\n    a.size = 1;\n}";
        let mut trace = LineTrace::new(&lines(one));
        trace.step(&lines(two), Step::Split);
        assert_eq!(trace.fates(), [Shown; 3]);
        trace.step(&lines(less), Step::Rewrite);
        assert_eq!(trace.fates(), [Shown, Lost, Shown]);
    }

    /// What a function without a result returned, read all the same.
    #[test]
    fn a_returned_value_is_shown_by_the_statement_that_reads_it() {
        let one = "f() {\n    v1 = g();\n    return /*?*/ v1[2];\n}";
        let two = "f() {\n    v1 = g();\n    (void)v1[2];\n    return;\n}";
        assert_eq!(fates(&[one, two], Step::Rewrite), [Shown; 4]);
        let other = two.replace("(void)v1[2]", "(void)v1[3]");
        assert_eq!(fates(&[one, &other], Step::Rewrite)[2], Lost);
    }

    #[test]
    fn a_line_with_another_number_is_another_line() {
        let one = "f() {\n    v1->size = 1;\n    g(v1);\n}";
        let two = "f() {\n    v2->size = 4;\n    g(v2);\n}";
        let fates = fates(&[one, two], Step::Rewrite);
        assert_eq!([fates[1], fates[2]], [Lost, Shown]);
    }

    #[test]
    fn a_choice_shows_its_test_and_both_values() {
        let before =
            "f() {\n    if (v3 == 9) {\n        v1 = v3;\n    } else {\n        v1 = 7;\n    }\n}";
        let after = "f() {\n    v1 = v3 == 9 ? v3 : 7;\n}";
        let fates = fates(&[before, after], Step::Choose);
        assert_eq!([fates[1], fates[2], fates[4]], [Shown; 3]);
    }

    #[test]
    fn what_a_pass_lost_stays_lost() {
        let first = "f() {\n    note(3);\n    g(4);\n}";
        let second = "f() {\n    g(4);\n}";
        assert_eq!(
            fates(&[first, second, first], Step::Rewrite),
            [Shown, Lost, Shown, Shown]
        );
    }
}
