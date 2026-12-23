//! Compares the pseudocode of the two functions of a pair by what it says
//! rather than by how it is numbered.
//!
//! Both texts come with their variables, labels, structures, stack offsets
//! and places marked as entities. The comparison looks for a one-to-one
//! mapping from the new side's entities to the old side's, one for the whole
//! function, and compares the lines under it. The mapping is found from the
//! lines that match, by votes; how it was found does not matter for what is
//! called equal: two lines are equal only when they read the same after every
//! entity is replaced by the one it maps to, everywhere in the text. So two
//! texts without a changed line are one text with its names exchanged one for
//! one, and a swapped variable, argument or place always leaves a changed
//! line. What only use matched (a place or callee that nothing else proves to
//! correspond) is mapped too, but counted and listed apart.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use serde_json::{Value, json};

use super::detail::{CONTEXT_LINES, Edit, anchored_diff, line_diff};

/// The marks around an entity's number in a line.
pub(crate) const OPEN: char = '\u{E000}';
pub(crate) const CLOSE: char = '\u{E001}';

/// Rounds of looking for a better mapping.
const MAX_ROUNDS: usize = 8;
/// Rounds when the texts are too far apart for the shortest diff.
const MAX_FAR_ROUNDS: usize = 3;
/// Blocks tried as moved, and lines of either text up to which any is.
const MAX_MOVES: usize = 48;
const MAX_MOVE_LINES: usize = 6_000;
/// Places in one text that one line of the other is looked for at.
const MAX_CANDIDATES: usize = 48;
/// Names listed in a reply.
pub(crate) const MAX_LISTED: usize = 64;

/// The removed and the added lines of each hunk.
pub(crate) type Hunks = Vec<(Vec<String>, Vec<String>)>;

/// What a marked token of a text names.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Class {
    /// The same number on both sides: proven to correspond.
    Shared(u32),
    Variable,
    Label,
    Structure,
    /// A value the decompiler does not know, by the register that holds it:
    /// `unknown_r11_401080`.
    Unknown(String),
    /// An offset below the stack pointer the code is entered with.
    Stack(u64),
    /// A place at an address, by what it holds: nothing else says that it
    /// is the place of the other build. `other` is where the rest of the
    /// code puts it in the other build, when some of it does: at an
    /// address, or (`Some(None)`) at several, so that no one place of the
    /// other build may stand for it.
    Place {
        key: u64,
        address: u64,
        other: Option<Option<u64>>,
    },
    /// A callee: `exact` says which, `key` what may stand for it in the
    /// other build (the same code, or the same symbol bound to the image's
    /// own copy in one build and imported in the other).
    Callee {
        exact: u64,
        key: u64,
        imported: Option<bool>,
    },
    /// A place that differs between the builds: never equal. With what a
    /// read-only one holds, where the code reads it as so many bytes.
    Differs(Option<String>),
}

#[derive(Debug, Clone)]
pub(crate) struct Entity {
    pub class: Class,
    /// How this side shows it.
    pub text: String,
    /// How the decompiler prints it.
    pub printed: String,
}

/// One side's text.
#[derive(Debug, Default)]
pub(crate) struct Text {
    pub lines: Vec<String>,
    pub entities: Vec<Entity>,
    /// Functions this side's lines show by the other build's name, with how
    /// decompile prints them.
    pub unnamed: BTreeMap<String, String>,
    /// What the lines show alike without a proof that it is.
    pub open: BTreeSet<String>,
    /// The places the statements show as differing.
    pub shown: HashSet<u64>,
    /// The texts shown, by address.
    pub texts: HashMap<u64, String>,
}

impl Text {
    /// The lines with each entity as this side shows it.
    pub fn plain(&self) -> Vec<String> {
        self.lines
            .iter()
            .map(|line| {
                show(&pieces(line), |entity| {
                    self.entities[entity].text.as_str().into()
                })
            })
            .collect()
    }
}

/// `text` without the characters that mark entities.
pub(crate) fn unmarked(text: &str) -> std::borrow::Cow<'_, str> {
    if text.contains([OPEN, CLOSE]) {
        text.replace(OPEN, "\\u{e000}")
            .replace(CLOSE, "\\u{e001}")
            .into()
    } else {
        text.into()
    }
}

/// The mark of entity `at` in a line.
pub(crate) fn mark(at: usize) -> String {
    format!("{OPEN}{at}{CLOSE}")
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Piece {
    Text(String),
    Entity(usize),
}

fn pieces(line: &str) -> Vec<Piece> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(open) = rest.find(OPEN) {
        if open > 0 {
            out.push(Piece::Text(rest[..open].to_owned()));
        }
        let tail = &rest[open + OPEN.len_utf8()..];
        let Some(close) = tail.find(CLOSE) else {
            break;
        };
        if let Ok(at) = tail[..close].parse() {
            out.push(Piece::Entity(at));
        }
        rest = &tail[close + CLOSE.len_utf8()..];
    }
    if !rest.is_empty() {
        out.push(Piece::Text(rest.to_owned()));
    }
    out
}

fn show<'a>(line: &[Piece], name: impl Fn(usize) -> std::borrow::Cow<'a, str>) -> String {
    let mut out = String::new();
    for piece in line {
        match piece {
            Piece::Text(text) => out.push_str(text),
            Piece::Entity(entity) => out.push_str(&name(*entity)),
        }
    }
    out
}

/// One statement line of a text.
struct Row {
    /// The line's place in the text.
    line: usize,
    /// The line without its indentation, which says nothing the braces do
    /// not, and without the type it declares its variable with, which is
    /// compared per variable.
    body: Vec<Piece>,
}

/// A text split into its statements and what it declares.
struct Parsed {
    pieces: Vec<Vec<Piece>>,
    rows: Vec<Row>,
    /// Per declared item (as marked text): its type and a line that says so.
    declared: BTreeMap<String, (String, usize)>,
    /// Lines that only declare.
    declarations: usize,
    /// `rsp` is used other than as `rsp - <offset>` or `rsp + <offset>`.
    bare_stack: bool,
}

/// Words a line can start with that begin no type.
const NO_TYPE: [&str; 14] = [
    "return", "goto", "case", "else", "do", "throw", "delete", "if", "while", "switch", "for",
    "break", "continue", "default",
];

/// Whether a line's start (before the item it declares) reads as a type.
fn is_type(text: &str) -> bool {
    let mut words = text.split_whitespace();
    let first = words.next().unwrap_or_default();
    !first.is_empty()
        && !first.starts_with('*')
        && !NO_TYPE.contains(&first)
        && text.ends_with([' ', '*'])
        && text.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || "_ *:".contains(character)
                || character == OPEN
                || character == CLOSE
        })
}

/// The items a line declares and nothing else, as (item, type). `None` for
/// any other line. `item` accepts what may be declared.
fn declares(line: &str, item: impl Fn(&str) -> bool) -> Option<Vec<(String, String)>> {
    let list = line.strip_suffix(';')?;
    if list.contains(['(', '=', '<', '"']) {
        return None;
    }
    let mut parts = list.split(", ");
    let first = parts.next()?;
    let at = first.rfind([' ', '*'])? + 1;
    let (kind, first) = first.split_at(at);
    if !is_type(kind) {
        return None;
    }
    let base = kind.trim_end_matches('*');
    let mut out = Vec::new();
    for (stars, name) in std::iter::once((&kind[base.len()..], first)).chain(parts.map(|part| {
        let name = part.trim_start_matches('*');
        (&part[..part.len() - name.len()], name)
    })) {
        if !item(name) {
            return None;
        }
        out.push((name.to_owned(), format!("{base}{stars}").trim().to_owned()));
    }
    Some(out)
}

fn parse(text: &Text) -> Parsed {
    let mut out = Parsed {
        pieces: Vec::with_capacity(text.lines.len()),
        rows: Vec::with_capacity(text.lines.len()),
        declared: BTreeMap::new(),
        declarations: 0,
        bare_stack: false,
    };
    let is_local = |piece: Option<&Piece>| matches!(piece, Some(Piece::Entity(at)) if text.entities[*at].class == Class::Variable);
    let mut in_structure = false;
    for (line, source) in text.lines.iter().enumerate() {
        out.pieces.push(pieces(source));
        let trimmed = source.trim_start();
        let body = pieces(trimmed);
        for (at, piece) in body.iter().enumerate() {
            let Piece::Text(piece) = piece else { continue };
            for (start, _) in piece.match_indices("rsp") {
                let before = piece[..start].chars().next_back();
                let after = &piece[start + 3..];
                let word = |character: char| character.is_ascii_alphanumeric() || character == '_';
                if before.is_some_and(word) || after.chars().next().is_some_and(word) {
                    continue;
                }
                let below = after == " - "
                    && matches!(body.get(at + 1), Some(Piece::Entity(next))
                        if matches!(text.entities[*next].class, Class::Stack(_)));
                let above = after
                    .strip_prefix(" + ")
                    .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()));
                out.bare_stack |= !below && !above;
            }
        }
        let opens_structure = (trimmed.starts_with("struct ") || trimmed.starts_with("union "))
            && trimmed.ends_with('{')
            && !trimmed.contains('(');
        if in_structure || opens_structure {
            in_structure = !trimmed.starts_with("};");
            out.rows.push(Row { line, body });
            continue;
        }
        let external = trimmed.starts_with("extern ");
        let declared = declares(trimmed, |item| {
            let found = pieces(item);
            external || found.len() == 1 && is_local(found.first())
        });
        if let Some(items) = declared {
            out.declarations += 1;
            for (item, kind) in items {
                out.declare(item, kind, line);
            }
            continue;
        }
        // `type v1 = ...`: the type is the variable's, wherever it is
        // first set.
        let variable = body.iter().position(|piece| {
            matches!(piece, Piece::Entity(at) if text.entities[*at].class == Class::Variable)
        });
        if let Some(at) = variable
            && at > 0
            && matches!(body.get(at + 1), Some(Piece::Text(next)) if next.starts_with(" = "))
        {
            let kind = marked(&body[..at]);
            if is_type(&kind) {
                let item = marked(&body[at..=at]);
                out.declare(item, kind.trim().to_owned(), line);
                out.rows.push(Row {
                    line,
                    body: body[at..].to_vec(),
                });
                continue;
            }
        }
        out.rows.push(Row { line, body });
    }
    out
}

impl Parsed {
    fn declare(&mut self, item: String, kind: String, line: usize) {
        match self.declared.get_mut(&item) {
            Some((known, _)) if *known != kind => {
                known.push_str(" | ");
                known.push_str(&kind);
            }
            Some(_) => {}
            None => {
                self.declared.insert(item, (kind, line));
            }
        }
    }
}

/// Pieces as marked text again.
fn marked(line: &[Piece]) -> String {
    show(line, |entity| mark(entity).into())
}

/// The new side's entities under the old side's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Mapping {
    old: Vec<Option<usize>>,
    /// What is added to a new stack offset to give the old one.
    shift: i64,
}

/// How a line reads for comparison: each entity by what it is known as.
#[derive(Clone, Copy)]
enum Reading<'a> {
    Old,
    New(&'a Mapping),
}

fn known(entity: usize, class: &Class, reading: Reading<'_>) -> String {
    match (class, reading) {
        (Class::Shared(id), _) => format!("{OPEN}s{id}{CLOSE}"),
        (Class::Stack(offset), Reading::Old) => format!("{OPEN}k{offset}{CLOSE}"),
        (Class::Stack(offset), Reading::New(mapping)) => {
            format!("{OPEN}k{}{CLOSE}", *offset as i64 + mapping.shift)
        }
        (Class::Differs(_), Reading::Old) => format!("{OPEN}od{entity}{CLOSE}"),
        (Class::Differs(_), Reading::New(_)) => format!("{OPEN}nd{entity}{CLOSE}"),
        (_, Reading::Old) => format!("{OPEN}e{entity}{CLOSE}"),
        (_, Reading::New(mapping)) => match mapping.old[entity] {
            Some(old) => format!("{OPEN}e{old}{CLOSE}"),
            None => format!("{OPEN}n{entity}{CLOSE}"),
        },
    }
}

/// An entity by its kind alone: what lines that may correspond share.
fn kind_of(class: &Class) -> String {
    let kind = match class {
        Class::Shared(id) => format!("s{id}"),
        Class::Variable => "v".to_owned(),
        Class::Label => "l".to_owned(),
        Class::Structure => "t".to_owned(),
        Class::Unknown(register) => format!("q{register}"),
        Class::Stack(_) => "k".to_owned(),
        Class::Place { key, .. } => format!("p{key}"),
        Class::Callee { key, .. } => format!("c{key}"),
        Class::Differs(_) => "d".to_owned(),
    };
    format!("{OPEN}{kind}{CLOSE}")
}

/// Whether a new entity may stand for an old one at all.
fn compatible(old: &Class, new: &Class) -> bool {
    match (old, new) {
        (Class::Variable, Class::Variable)
        | (Class::Label, Class::Label)
        | (Class::Structure, Class::Structure) => true,
        (Class::Unknown(left), Class::Unknown(right)) => left == right,
        (
            Class::Place {
                key: left,
                address: from,
                other: forward,
            },
            Class::Place {
                key: right,
                address: to,
                other: back,
            },
        ) => {
            left == right
                && forward.is_none_or(|place| place == Some(*to))
                && back.is_none_or(|place| place == Some(*from))
        }
        (
            Class::Callee {
                exact: a,
                key: b,
                imported: c,
            },
            Class::Callee {
                exact: x,
                key: y,
                imported: z,
            },
        ) => {
            a == x
                || b == y
                    && match (c, z) {
                        (None, None) => true,
                        (Some(old), Some(new)) => old != new,
                        _ => false,
                    }
        }
        _ => false,
    }
}

/// Lines as numbers, equal numbers for equal lines.
#[derive(Default)]
struct Interner(HashMap<String, u32>);

impl Interner {
    fn number(&mut self, line: String) -> u32 {
        let next = self.0.len() as u32;
        *self.0.entry(line).or_insert(next)
    }
}

/// The edits between two line lists, and how many parts the diff gave up
/// on (`None` when it is the shortest).
fn edits(old: &[u32], new: &[u32]) -> (Vec<Edit>, Option<usize>) {
    match line_diff(old, new) {
        Some(edits) => (edits, None),
        None => {
            let (edits, replaced) = anchored_diff(old, new);
            (edits, Some(replaced))
        }
    }
}

fn changed(edits: &[Edit]) -> usize {
    edits
        .iter()
        .filter(|edit| !matches!(edit, Edit::Same(..)))
        .count()
}

struct Aligner<'a> {
    old: &'a Text,
    new: &'a Text,
    old_parsed: Parsed,
    new_parsed: Parsed,
    /// Per row: how it reads with every entity as its kind.
    old_kinds: Vec<u32>,
    new_kinds: Vec<u32>,
    /// Rows whose kinds are found once in each text.
    unique: HashSet<u32>,
    /// The entities both sides know to be the same.
    given: Vec<Option<usize>>,
}

/// Rows and the words after which control never goes on to the next line.
fn leaves(line: &str) -> bool {
    line.starts_with("return ")
        || line.starts_with("return;")
        || line.starts_with("goto ")
        || line == "break;"
        || line == "continue;"
}

impl<'a> Aligner<'a> {
    fn new(old: &'a Text, new: &'a Text) -> Self {
        let (old_parsed, new_parsed) = (parse(old), parse(new));
        let mut interner = Interner::default();
        let mut kinds = |text: &Text, parsed: &Parsed| -> Vec<u32> {
            parsed
                .rows
                .iter()
                .map(|row| {
                    interner.number(show(&row.body, |entity| {
                        kind_of(&text.entities[entity].class).into()
                    }))
                })
                .collect()
        };
        let old_kinds = kinds(old, &old_parsed);
        let new_kinds = kinds(new, &new_parsed);
        let mut counts: HashMap<u32, (u32, u32)> = HashMap::new();
        for kind in &old_kinds {
            counts.entry(*kind).or_default().0 += 1;
        }
        for kind in &new_kinds {
            counts.entry(*kind).or_default().1 += 1;
        }
        let unique = counts
            .into_iter()
            .filter(|(_, count)| *count == (1, 1))
            .map(|(kind, _)| kind)
            .collect();
        let mut exact: HashMap<u64, usize> = HashMap::new();
        for (at, entity) in old.entities.iter().enumerate() {
            if let Class::Callee { exact: which, .. } = entity.class {
                exact.entry(which).or_insert(at);
            }
        }
        let given = new
            .entities
            .iter()
            .map(|entity| match entity.class {
                Class::Callee { exact: which, .. } => exact.get(&which).copied(),
                _ => None,
            })
            .collect();
        Self {
            old,
            new,
            old_parsed,
            new_parsed,
            old_kinds,
            new_kinds,
            unique,
            given,
        }
    }

    /// The rows of both sides as numbers under `mapping`. With `loose`,
    /// entities without a counterpart read as their kind.
    fn readings(&self, mapping: &Mapping, loose: bool) -> (Vec<u32>, Vec<u32>) {
        let mut interner = Interner::default();
        let taken: HashSet<usize> = mapping.old.iter().flatten().copied().collect();
        let old = self
            .old_parsed
            .rows
            .iter()
            .map(|row| {
                interner.number(show(&row.body, |entity| {
                    let class = &self.old.entities[entity].class;
                    if loose && !taken.contains(&entity) {
                        kind_of(class).into()
                    } else {
                        known(entity, class, Reading::Old).into()
                    }
                }))
            })
            .collect();
        let new = self
            .new_parsed
            .rows
            .iter()
            .map(|row| {
                interner.number(show(&row.body, |entity| {
                    let class = &self.new.entities[entity].class;
                    if loose && mapping.old[entity].is_none() {
                        kind_of(class).into()
                    } else {
                        known(entity, class, Reading::New(mapping)).into()
                    }
                }))
            })
            .collect();
        (old, new)
    }

    /// Votes of two rows of one kind for their entities.
    fn vote(&self, old: usize, new: usize, weight: u64, votes: &mut Votes) {
        let entities = |row: &Row| -> Vec<usize> {
            row.body
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Entity(entity) => Some(*entity),
                    Piece::Text(_) => None,
                })
                .collect()
        };
        let (left_row, right_row) = (&self.old_parsed.rows[old], &self.new_parsed.rows[new]);
        let defines = |row: &Row| {
            matches!(row.body.first(), Some(Piece::Entity(_)))
                && matches!(row.body.get(1), Some(Piece::Text(next)) if next.starts_with(" = "))
        };
        let defined = defines(left_row) && defines(right_row);
        for (at, (left, right)) in entities(left_row)
            .into_iter()
            .zip(entities(right_row))
            .enumerate()
        {
            let weight = if at == 0 && defined {
                weight * 2
            } else {
                weight
            };
            let (a, b) = (
                &self.old.entities[left].class,
                &self.new.entities[right].class,
            );
            if let (Class::Stack(a), Class::Stack(b)) = (a, b) {
                *votes.shifts.entry(*a as i64 - *b as i64).or_default() += weight;
            } else if compatible(a, b) {
                *votes.entities.entry((left, right)).or_default() += weight;
            }
        }
    }

    /// The votes of the rows an alignment pairs, and of the rows it leaves
    /// that read alike by kind, near by or in runs elsewhere.
    fn votes(&self, edits: &[Edit]) -> Votes {
        let mut votes = Votes::default();
        let weight = |kind: u32, unique: u64, other: u64| {
            if self.unique.contains(&kind) {
                unique
            } else {
                other
            }
        };
        let (mut left, mut right) = (Vec::new(), Vec::new());
        let mut hunk: (Vec<usize>, Vec<usize>) = Default::default();
        let mut near = |hunk: &mut (Vec<usize>, Vec<usize>), votes: &mut Votes| {
            if !hunk.0.is_empty() && !hunk.1.is_empty() {
                let old: Vec<u32> = hunk.0.iter().map(|at| self.old_kinds[*at]).collect();
                let new: Vec<u32> = hunk.1.iter().map(|at| self.new_kinds[*at]).collect();
                for edit in self::edits(&old, &new).0 {
                    if let Edit::Same(o, n) = edit {
                        self.vote(hunk.0[o], hunk.1[n], weight(old[o], 6, 2), votes);
                    }
                }
            }
            left.append(&mut hunk.0);
            right.append(&mut hunk.1);
        };
        for edit in edits {
            match edit {
                Edit::Same(o, n) => {
                    near(&mut hunk, &mut votes);
                    if self.old_kinds[*o] == self.new_kinds[*n] {
                        self.vote(*o, *n, weight(self.old_kinds[*o], 12, 4), &mut votes);
                    }
                }
                Edit::Removed(o) => hunk.0.push(*o),
                Edit::Added(n) => hunk.1.push(*n),
            }
        }
        near(&mut hunk, &mut votes);
        // Runs of lines found elsewhere: blocks that moved.
        let mut places: HashMap<u32, Vec<usize>> = HashMap::new();
        for at in &left {
            places.entry(self.old_kinds[*at]).or_default().push(*at);
        }
        let mut free: HashSet<usize> = left.iter().copied().collect();
        let open: HashSet<usize> = right.iter().copied().collect();
        let mut at = 0;
        while at < right.len() {
            let start = right[at];
            let mut best = (0, 0);
            for from in places
                .get(&self.new_kinds[start])
                .into_iter()
                .flatten()
                .take(MAX_CANDIDATES)
            {
                let length = (0..)
                    .take_while(|step| {
                        free.contains(&(from + step))
                            && open.contains(&(start + step))
                            && self.old_kinds[from + step] == self.new_kinds[start + step]
                    })
                    .count();
                if length > best.0 {
                    best = (length, *from);
                }
            }
            if best.0 >= 2 {
                for step in 0..best.0 {
                    free.remove(&(best.1 + step));
                    let kind = self.old_kinds[best.1 + step];
                    self.vote(best.1 + step, start + step, weight(kind, 6, 2), &mut votes);
                }
            }
            let end = start + best.0.max(1);
            while at < right.len() && right[at] < end {
                at += 1;
            }
        }
        votes
    }

    /// The one-to-one mapping most votes speak for, taken by weight.
    fn mapping(&self, votes: &Votes) -> Mapping {
        let mut old = self.given.clone();
        let mut taken: HashSet<usize> = old.iter().flatten().copied().collect();
        let typed = |parsed: &Parsed, entity: usize| {
            parsed.declared.get(&mark(entity)).map(|(kind, _)| {
                pieces(kind).into_iter().find_map(|piece| match piece {
                    Piece::Text(text) => Some(text.trim().to_owned()),
                    Piece::Entity(_) => None,
                })
            })
        };
        let mut ranked: Vec<(u64, usize, usize)> = votes
            .entities
            .iter()
            .map(|((left, right), weight)| {
                let same_type = self.old.entities[*left].class != Class::Variable
                    || typed(&self.old_parsed, *left) == typed(&self.new_parsed, *right);
                (weight * if same_type { 2 } else { 1 }, *left, *right)
            })
            .collect();
        ranked.sort_unstable_by_key(|(weight, left, right)| {
            (std::cmp::Reverse(*weight), *left, *right)
        });
        // Places matched by use alone must lie in the same order.
        let mut ordered: BTreeMap<u64, u64> = BTreeMap::new();
        for (_, left, right) in ranked {
            if old[right].is_some() || taken.contains(&left) {
                continue;
            }
            if let (Class::Place { address: a, .. }, Class::Place { address: b, .. }) = (
                &self.old.entities[left].class,
                &self.new.entities[right].class,
            ) {
                let below = ordered.range(..*a).next_back();
                let above = ordered.range(a..).next();
                if below.is_some_and(|(_, other)| other >= b)
                    || above.is_some_and(|(_, other)| other <= b)
                {
                    continue;
                }
                ordered.insert(*a, *b);
            }
            old[right] = Some(left);
            taken.insert(left);
        }
        // One amount for the whole frame: how far its objects lie from
        // each other stays compared. Offsets read as more than a place in
        // the frame do not move.
        let shift = votes
            .shifts
            .iter()
            .max_by_key(|(shift, weight)| (**weight, std::cmp::Reverse(shift.abs()), **shift))
            .map_or(0, |(shift, _)| *shift);
        Mapping {
            old,
            shift: self.possible(shift),
        }
    }

    fn possible(&self, shift: i64) -> i64 {
        let stays = |text: &Text, shift: i64| {
            text.entities.iter().all(|entity| match entity.class {
                Class::Stack(offset) => offset as i64 + shift > 0,
                _ => true,
            })
        };
        if self.old_parsed.bare_stack
            || self.new_parsed.bare_stack
            || !stays(self.new, shift)
            || !stays(self.old, -shift)
        {
            0
        } else {
            shift
        }
    }

    /// The best mapping found, by how few lines it leaves changed.
    fn solve(&self) -> Mapping {
        let mut best = Mapping {
            old: self.given.clone(),
            shift: 0,
        };
        let score = |mapping: &Mapping| {
            let (old, new) = self.readings(mapping, false);
            let (edits, far) = edits(&old, &new);
            (changed(&edits), far.is_some())
        };
        let (mut least, far) = score(&best);
        let mut current = edits(&self.old_kinds, &self.new_kinds).0;
        for _ in 0..if far { MAX_FAR_ROUNDS } else { MAX_ROUNDS } {
            if least == 0 {
                break;
            }
            let mapping = self.mapping(&self.votes(&current));
            let mut candidates = vec![mapping.clone()];
            if mapping.shift != 0 {
                candidates.push(Mapping {
                    shift: 0,
                    ..mapping.clone()
                });
            }
            let mut better = false;
            for candidate in candidates {
                let (count, _) = score(&candidate);
                if count < least {
                    (best, least, better) = (candidate, count, true);
                }
            }
            let (old, new) = self.readings(&mapping, true);
            let next = edits(&old, &new).0;
            if !better && next == current {
                break;
            }
            current = next;
        }
        best
    }

    /// A row's text with marks, for what a statement does to the flow.
    fn text(&self, is_new: bool, row: usize) -> String {
        let parsed = if is_new {
            &self.new_parsed
        } else {
            &self.old_parsed
        };
        marked(&parsed.rows[row].body)
    }

    /// Whether control never goes from the statement that ends at `row` to
    /// the line after it.
    fn never_goes_on(&self, is_new: bool, row: usize) -> bool {
        let line = self.text(is_new, row);
        if leaves(&line) {
            return true;
        }
        if line != "}" {
            return false;
        }
        // An if whose every branch leaves, the last one an else.
        let (mut end, mut last) = (row, true);
        loop {
            let mut depth = 1_usize;
            let mut open = None;
            for at in (0..end).rev() {
                let line = self.text(is_new, at);
                if line.ends_with('{') {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(at);
                        break;
                    }
                }
                if line.starts_with('}') {
                    depth += 1;
                }
            }
            let Some(open) = open.filter(|open| *open + 1 < end) else {
                return false;
            };
            if !self.never_goes_on(is_new, end - 1) {
                return false;
            }
            let header = self.text(is_new, open);
            if last && header != "} else {" {
                return false;
            }
            last = false;
            if header.starts_with("} else") {
                end = open;
            } else {
                return header.starts_with("if (");
            }
        }
    }

    /// The rows of the block at a label, when it is entered only by a jump
    /// to a label and left only by a jump or return: up to the first
    /// statement of its own level that leaves.
    fn block(&self, is_new: bool, start: usize) -> Option<usize> {
        let rows = if is_new {
            self.new_parsed.rows.len()
        } else {
            self.old_parsed.rows.len()
        };
        if start == 0 || !self.never_goes_on(is_new, start - 1) {
            return None;
        }
        let mut open: Vec<bool> = Vec::new();
        for at in start..rows {
            let line = self.text(is_new, at);
            if line.starts_with("case ") || line.starts_with("default:") {
                return None;
            }
            if line.starts_with('}') {
                open.pop()?;
            }
            // Leaves or repeats a loop or switch around the block.
            if (line.contains("break;") || line.contains("continue;")) && !open.contains(&true) {
                return None;
            }
            if line.ends_with('{') {
                open.push(!(line.starts_with("if ") || line.starts_with("} else")));
            }
            if at > start && open.is_empty() && self.never_goes_on(is_new, at) {
                return Some(at + 1);
            }
        }
        None
    }

    /// Blocks that moved: at the same label on both sides, equal line for
    /// line under the mapping, entered and left only by jumps, so that where
    /// they stand says nothing. Taken when that leaves fewer lines changed.
    fn moves(&self, old: &[u32], new: &[u32], mapping: &Mapping) -> Vec<(usize, usize, usize)> {
        if old.len().max(new.len()) > MAX_MOVE_LINES {
            return Vec::new();
        }
        let label = |text: &Text, row: &Row| match row.body.as_slice() {
            [Piece::Entity(at), Piece::Text(rest)]
                if rest == ":" && text.entities[*at].class == Class::Label =>
            {
                Some(*at)
            }
            _ => None,
        };
        let at_label: HashMap<usize, usize> = self
            .old_parsed
            .rows
            .iter()
            .enumerate()
            .filter_map(|(at, row)| Some((label(self.old, row)?, at)))
            .collect();
        let mut blocks: Vec<(usize, usize, usize)> = self
            .new_parsed
            .rows
            .iter()
            .enumerate()
            .filter_map(|(n, row)| {
                let o = *at_label.get(&mapping.old[label(self.new, row)?]?)?;
                let length = self.block(false, o)? - o;
                (self.block(true, n)? - n == length && old[o..o + length] == new[n..n + length])
                    .then_some((o, n, length))
            })
            .collect();
        blocks.sort_unstable_by_key(|(o, _, length)| (std::cmp::Reverse(*length), *o));
        blocks.truncate(MAX_MOVES);
        let mut taken: Vec<(usize, usize, usize)> = Vec::new();
        let mut least = changed(&edits(old, new).0);
        for block in blocks {
            if least == 0 {
                break;
            }
            if taken.iter().any(|(o, n, length)| {
                block.0 < o + length && *o < block.0 + block.2
                    || block.1 < n + length && *n < block.1 + block.2
            }) {
                continue;
            }
            taken.push(block);
            let (left, right) = (
                without(old.len(), &taken, false),
                without(new.len(), &taken, true),
            );
            let left: Vec<u32> = left.iter().map(|at| old[*at]).collect();
            let right: Vec<u32> = right.iter().map(|at| new[*at]).collect();
            let count = changed(&edits(&left, &right).0);
            if count < least {
                least = count;
            } else {
                taken.pop();
            }
        }
        taken.sort_unstable();
        taken
    }
}

/// The rows of one side outside its moved blocks.
fn without(rows: usize, moves: &[(usize, usize, usize)], is_new: bool) -> Vec<usize> {
    (0..rows)
        .filter(|row| {
            !moves.iter().any(|(o, n, length)| {
                let start = if is_new { *n } else { *o };
                (start..start + length).contains(row)
            })
        })
        .collect()
}

#[derive(Default)]
struct Votes {
    entities: BTreeMap<(usize, usize), u64>,
    shifts: BTreeMap<i64, u64>,
}

/// Whether a line says that the decompiler does not know a value in it.
fn has_unknown(line: &str) -> bool {
    line.contains("(?)") || line.contains(", ?") || line.contains("(?, ") || line.contains("?:?")
}

/// What the comparison found.
pub(crate) struct Compared {
    /// Hunk lines, then one line per moved block.
    pub lines: Vec<Value>,
    /// The changed lines as shown, removed and added, per hunk: for notes.
    pub changed: Hunks,
    pub removed: usize,
    pub added: usize,
    pub moved: usize,
    /// What the lines called equal rest on without proof.
    pub open: BTreeSet<String>,
    pub method: &'static str,
    pub replaced: usize,
    pub summary: Value,
}

/// How the entities of both sides are shown: the old side's names, and new
/// ones that no old one reads like.
fn names(old: &Text, new: &Text, mapping: &Mapping) -> (Vec<String>, Vec<String>) {
    let mut words: HashSet<String> = HashSet::new();
    for line in old.lines.iter().chain(&new.lines) {
        for piece in pieces(line) {
            if let Piece::Text(text) = piece {
                words.extend(
                    text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                        .filter(|word| !word.is_empty())
                        .map(str::to_owned),
                );
            }
        }
    }
    let mut shared: HashMap<u32, String> = HashMap::new();
    let mut taken: HashSet<String> = HashSet::new();
    let free = |entity: &Entity, taken: &mut HashSet<String>| {
        let mut name = entity.text.clone();
        if matches!(entity.class, Class::Stack(_)) {
            return name;
        }
        if let Class::Differs(holds) = &entity.class {
            return match holds {
                Some(holds) => format!("{name} /* differs, holds {holds} */"),
                None => format!("{name} /* differs */"),
            };
        }
        let callee = matches!(entity.class, Class::Callee { .. });
        if taken.contains(&name) && callee {
            name = format!("{name}/{}", entity.printed);
        }
        while taken.contains(&name) || !callee && words.contains(&name) {
            name.push('_');
        }
        taken.insert(name.clone());
        name
    };
    let old_names: Vec<String> = old
        .entities
        .iter()
        .map(|entity| match entity.class {
            Class::Shared(id) => shared
                .entry(id)
                .or_insert_with(|| free(entity, &mut taken))
                .clone(),
            _ => free(entity, &mut taken),
        })
        .collect();
    let new_names = new
        .entities
        .iter()
        .enumerate()
        .map(|(at, entity)| match (&entity.class, mapping.old[at]) {
            (Class::Shared(id), _) => shared
                .entry(*id)
                .or_insert_with(|| free(entity, &mut taken))
                .clone(),
            (Class::Stack(offset), _) => {
                let old = *offset as i64 + mapping.shift;
                if mapping.shift == 0 {
                    entity.text.clone()
                } else {
                    format!("{old:#x}")
                }
            }
            (Class::Callee { .. }, None) => {
                // A callee has a name of its own: another only where the
                // old side shows another callee by it.
                if taken.contains(&entity.text) {
                    free(
                        &Entity {
                            text: format!("{}/new", entity.text),
                            ..entity.clone()
                        },
                        &mut taken,
                    )
                } else {
                    free(entity, &mut taken)
                }
            }
            (_, Some(old)) => old_names[old].clone(),
            (Class::Differs(_), None) => free(entity, &mut taken),
            (_, None) => free(
                &Entity {
                    text: format!("{}_new", entity.text),
                    ..entity.clone()
                },
                &mut taken,
            ),
        })
        .collect();
    (old_names, new_names)
}

/// Compare two texts.
pub(crate) fn compare(old: &Text, new: &Text) -> Compared {
    let aligner = Aligner::new(old, new);
    let mapping = aligner.solve();
    let (old_keys, new_keys) = aligner.readings(&mapping, false);
    let moves = aligner.moves(&old_keys, &new_keys, &mapping);
    let (left, right) = (
        without(old_keys.len(), &moves, false),
        without(new_keys.len(), &moves, true),
    );
    let left_keys: Vec<u32> = left.iter().map(|at| old_keys[*at]).collect();
    let right_keys: Vec<u32> = right.iter().map(|at| new_keys[*at]).collect();
    let (edits, replaced) = edits(&left_keys, &right_keys);
    let (old_names, new_names) = names(old, new, &mapping);
    let (old_parsed, new_parsed) = (&aligner.old_parsed, &aligner.new_parsed);
    let old_line = |row: usize| old_parsed.rows[row].line;
    let new_line = |row: usize| new_parsed.rows[row].line;
    let show_old = |line: usize| {
        show(&old_parsed.pieces[line], |entity| {
            old_names[entity].as_str().into()
        })
    };
    let show_new = |line: usize| {
        show(&new_parsed.pieces[line], |entity| {
            new_names[entity].as_str().into()
        })
    };

    // Lines called equal, by what that rests on.
    let (mut equal, mut renamed, mut by_use, mut unknown) = (0, 0, 0, 0);
    let mut matched: BTreeMap<usize, usize> = BTreeMap::new();
    let mut count = |o: usize, n: usize| {
        let mut other_name = false;
        let mut doubt = false;
        let mut unnamed = has_unknown(&show_old(old_line(o)));
        for (piece, before) in new_parsed.rows[n].body.iter().zip(&old_parsed.rows[o].body) {
            let (Piece::Entity(entity), Piece::Entity(before)) = (piece, before) else {
                continue;
            };
            unnamed |= matches!(new.entities[*entity].class, Class::Unknown(_));
            other_name |= new.entities[*entity].text != old.entities[*before].text;
            let doubted = match (&new.entities[*entity].class, mapping.old[*entity]) {
                (Class::Place { .. }, Some(_)) => true,
                (Class::Callee { exact, .. }, Some(old_entity)) => !matches!(
                    &old.entities[old_entity].class,
                    Class::Callee { exact: other, .. } if other == exact
                ),
                _ => false,
            };
            if doubted {
                doubt = true;
                matched.insert(*entity, *before);
            }
        }
        if other_name {
            renamed += 1;
        } else {
            equal += 1;
        }
        by_use += usize::from(doubt);
        unknown += usize::from(unnamed);
    };
    for edit in &edits {
        if let Edit::Same(o, n) = edit {
            count(left[*o], right[*n]);
        }
    }
    for (o, n, length) in &moves {
        for step in 0..*length {
            count(o + step, n + step);
        }
    }

    // What is declared: a type per variable, compared where the variable
    // (or place) has a counterpart.
    let mut hunks = Vec::new();
    let mut changes: Hunks = Vec::new();
    let (mut removed, mut added) = (0, 0);
    let read = |text: &Text, marked: &str, reading: Reading<'_>| {
        show(&pieces(marked), |entity| {
            known(entity, &text.entities[entity].class, reading).into()
        })
    };
    let mut new_declared: HashMap<String, (&String, &String)> = new_parsed
        .declared
        .iter()
        .map(|(item, (kind, _))| (read(new, item, Reading::New(&mapping)), (item, kind)))
        .collect();
    let mut only_old = Vec::new();
    let mut types: (Vec<String>, Vec<String>) = Default::default();
    for (item, (kind, _)) in &old_parsed.declared {
        let shown = |names: &[String], kind: &str, item: &str| {
            let name = |entity: usize| names[entity].as_str().into();
            let gap = if kind.ends_with('*') { "" } else { " " };
            format!(
                "{}{gap}{}",
                show(&pieces(kind), name),
                show(&pieces(item), name)
            )
        };
        match new_declared.remove(&read(old, item, Reading::Old)) {
            Some((new_item, new_kind)) => {
                if read(old, kind, Reading::Old) != read(new, new_kind, Reading::New(&mapping)) {
                    types.0.push(format!("{};", shown(&old_names, kind, item)));
                    types
                        .1
                        .push(format!("{};", shown(&new_names, new_kind, new_item)));
                }
            }
            None => only_old.push(shown(&old_names, kind, item)),
        }
    }
    let mut only_new: Vec<String> = new_declared
        .into_values()
        .map(|(item, kind)| {
            let name = |entity: usize| new_names[entity].as_str().into();
            let gap = if kind.ends_with('*') { "" } else { " " };
            format!(
                "{}{gap}{}",
                show(&pieces(kind), name),
                show(&pieces(item), name)
            )
        })
        .collect();
    only_new.sort_unstable();
    let retyped = types.0.len();

    let mut shown_entities: Vec<usize> = Vec::new();
    let mut keep = vec![false; edits.len()];
    for (at, edit) in edits.iter().enumerate() {
        if !matches!(edit, Edit::Same(..)) {
            let low = at.saturating_sub(CONTEXT_LINES);
            let high = (at + CONTEXT_LINES + 1).min(edits.len());
            keep[low..high].iter_mut().for_each(|slot| *slot = true);
        }
    }
    let mut hunk_count = 0;
    let mut at = 0;
    while at < edits.len() {
        if !keep[at] {
            at += 1;
            continue;
        }
        let end = (at..edits.len()).find(|i| !keep[*i]).unwrap_or(edits.len());
        let first_old = edits[at..end].iter().find_map(|edit| match edit {
            Edit::Same(o, _) | Edit::Removed(o) => Some(old_line(left[*o]) + 1),
            Edit::Added(_) => None,
        });
        let first_new = edits[at..end].iter().find_map(|edit| match edit {
            Edit::Same(_, n) | Edit::Added(n) => Some(new_line(right[*n]) + 1),
            Edit::Removed(_) => None,
        });
        hunk_count += 1;
        hunks.push(json!({"kind": "hunk", "old_line": first_old, "new_line": first_new}));
        let mut change: (Vec<String>, Vec<String>) = Default::default();
        for edit in &edits[at..end] {
            match edit {
                Edit::Same(_, n) => {
                    if !change.0.is_empty() || !change.1.is_empty() {
                        changes.push(std::mem::take(&mut change));
                    }
                    hunks.push(json!({"kind": " ", "text": show_new(new_line(right[*n]))}));
                }
                Edit::Removed(o) => {
                    removed += 1;
                    let text = show_old(old_line(left[*o]));
                    change.0.push(text.clone());
                    hunks.push(json!({"kind": "-", "text": text}));
                }
                Edit::Added(n) => {
                    added += 1;
                    let line = new_line(right[*n]);
                    shown_entities.extend(new_parsed.pieces[line].iter().filter_map(|piece| {
                        match piece {
                            Piece::Entity(entity) => Some(*entity),
                            Piece::Text(_) => None,
                        }
                    }));
                    let text = show_new(line);
                    change.1.push(text.clone());
                    hunks.push(json!({"kind": "+", "text": text}));
                }
            }
        }
        if !change.0.is_empty() || !change.1.is_empty() {
            changes.push(change);
        }
        at = end;
    }
    if retyped > 0 {
        hunk_count += 1;
        hunks.push(json!({
            "kind": "hunk", "old_line": null, "new_line": null,
            "what": "declared types of variables or places both sides have",
        }));
        for text in &types.0 {
            hunks.push(json!({"kind": "-", "text": text}));
        }
        for text in &types.1 {
            hunks.push(json!({"kind": "+", "text": text}));
        }
        removed += retyped;
        added += retyped;
    }
    let mut moved_lines = 0;
    for (o, n, length) in &moves {
        moved_lines += length;
        hunks.push(json!({
            "kind": "moved",
            "old_line": old_line(*o) + 1,
            "new_line": new_line(*n) + 1,
            "lines": length,
            "text": show_old(old_line(*o)).trim_start(),
        }));
    }

    // Names of the new build's own for what its lines show by the old
    // side's.
    shown_entities.sort_unstable();
    shown_entities.dedup();
    let mut names: serde_json::Map<String, Value> = shown_entities
        .iter()
        .filter(|entity| !matches!(new.entities[**entity].class, Class::Stack(_)))
        .filter(|entity| {
            let shared = matches!(new.entities[**entity].class, Class::Shared(_));
            (shared || mapping.old[**entity].is_some())
                && new_names[**entity] != new.entities[**entity].printed
        })
        .take(MAX_LISTED)
        .map(|entity| {
            (
                new_names[*entity].clone(),
                json!(new.entities[*entity].printed),
            )
        })
        .collect();
    for (name, printed) in &new.unnamed {
        let shown = hunks.iter().any(|line| {
            line["text"]
                .as_str()
                .is_some_and(|text| text.contains(name.as_str()))
        });
        if shown && names.len() < MAX_LISTED {
            names.insert(name.clone(), json!(printed));
        }
    }
    let clipped = |mut list: Vec<String>| {
        let total = list.len();
        list.truncate(MAX_LISTED);
        json!({"total": total, "items": list})
    };
    let by_use_list: Vec<String> = matched
        .iter()
        .map(|(entity, before)| {
            let (before, after) = (&old.entities[*before], &new.entities[*entity]);
            format!("{}: {} -> {}", before.text, before.printed, after.printed)
        })
        .collect();
    let mut open: BTreeSet<String> = by_use_list
        .iter()
        .map(|item| format!("matched by use: {item}"))
        .collect();
    if unknown > 0 {
        open.insert(format!(
            "{unknown} lines with a value the decompiler does not know (?)"
        ));
    }
    if mapping.shift != 0 {
        open.insert(format!(
            "frame offsets: all taken as moved by {}",
            -mapping.shift
        ));
    }
    open.extend(
        only_old
            .iter()
            .chain(&only_new)
            .map(|item| format!("declared on one side: {item}")),
    );
    let mut summary = json!({
        "hunks": hunk_count,
        "lines_equal": equal,
        "lines_equal_renamed": renamed,
        "lines_moved": moved_lines,
        "blocks_moved": moves.len(),
        "lines_removed": removed,
        "lines_added": added,
        "declaration_lines": {"old": old_parsed.declarations, "new": new_parsed.declarations},
    });
    if !only_old.is_empty() || !only_new.is_empty() {
        summary["declared_on_one_side"] =
            json!({"old": clipped(only_old), "new": clipped(only_new)});
    }
    if by_use > 0 {
        summary["lines_equal_by_use"] = json!(by_use);
        summary["matched_by_use"] = clipped(by_use_list);
    }
    if unknown > 0 {
        summary["lines_equal_with_unknown"] = json!(unknown);
    }
    if mapping.shift != 0 {
        summary["stack_offsets_moved_by"] = json!(-mapping.shift);
    }
    if !names.is_empty() {
        summary["new_names"] = Value::Object(names);
    }
    Compared {
        lines: hunks,
        changed: changes,
        removed,
        added,
        moved: moves.len(),
        open,
        method: if replaced.is_some() {
            "anchored"
        } else {
            "shortest"
        },
        replaced: replaced.unwrap_or(0),
        summary,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A text whose `v1` are variables, `L1` labels, `#40` stack offsets,
    /// `p1` places nothing else tells apart, `g1` places proven to be the
    /// same on both sides, and `x1` places that differ.
    fn text(source: &str) -> Text {
        let mut out = Text::default();
        let mut seen: HashMap<String, usize> = HashMap::new();
        for line in source.trim().lines() {
            let mut marked = String::new();
            let mut rest = line;
            while !rest.is_empty() {
                let word = rest
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '#'))
                    .unwrap_or(rest.len());
                if word == 0 {
                    let step = rest.chars().next().unwrap().len_utf8();
                    marked.push_str(&rest[..step]);
                    rest = &rest[step..];
                    continue;
                }
                let (token, tail) = rest.split_at(word);
                rest = tail;
                let number = token[1..].parse::<u64>();
                let class = match (&token[..1], number) {
                    ("v", Ok(_)) => Class::Variable,
                    ("L", Ok(_)) => Class::Label,
                    ("#", Ok(offset)) => Class::Stack(offset),
                    ("p", Ok(address)) => Class::Place {
                        key: 7,
                        address,
                        other: None,
                    },
                    // A place the rest of the code puts at 50.
                    ("q", Ok(address)) => Class::Place {
                        key: 7,
                        address,
                        other: Some(Some(50)),
                    },
                    // One it puts at several.
                    ("r", Ok(address)) => Class::Place {
                        key: 7,
                        address,
                        other: Some(None),
                    },
                    ("g", Ok(place)) => Class::Shared(place as u32),
                    ("x", Ok(_)) => Class::Differs(None),
                    _ => {
                        marked.push_str(token);
                        continue;
                    }
                };
                let shown = token.trim_start_matches('#').to_owned();
                let at = *seen.entry(token.to_owned()).or_insert_with(|| {
                    out.entities.push(Entity {
                        class,
                        text: shown.clone(),
                        printed: shown,
                    });
                    out.entities.len() - 1
                });
                marked.push_str(&mark(at));
            }
            out.lines.push(marked);
        }
        out
    }

    fn compared(old: &str, new: &str) -> Compared {
        compare(&text(old), &text(new))
    }

    /// The "-" and "+" lines.
    fn changes(compared: &Compared) -> Vec<String> {
        compared
            .lines
            .iter()
            .filter(|line| line["kind"] == "-" || line["kind"] == "+")
            .map(|line| {
                format!(
                    "{}{}",
                    line["kind"].as_str().unwrap(),
                    line["text"].as_str().unwrap().trim()
                )
            })
            .collect()
    }

    #[test]
    fn a_text_with_its_names_exchanged_one_for_one_is_equal() {
        let got = compared(
            "int f(int a) {\n    int v1 = get(a);\n    int v2 = put(v1);\n    if (v2 == 0) goto L1;\n    set(v1, v2);\n    L1:\n    return v2;\n}",
            "int f(int a) {\n    int v4 = get(a);\n    int v1 = put(v4);\n    if (v1 == 0) goto L7;\n    set(v4, v1);\n    L7:\n    return v1;\n}",
        );
        assert_eq!((got.removed, got.added), (0, 0), "{:?}", got.lines);
        assert!(got.open.is_empty());
    }

    #[test]
    fn exchanged_arguments_and_variables_stay_changes() {
        let old = "int f(int a) {\n    int v1 = get(a);\n    int v2 = put(a);\n    set(v1, v2);\n    return v1 - v2;\n}";
        for (new, want) in [
            (
                "int f(int a) {\n    int v1 = get(a);\n    int v2 = put(a);\n    set(v2, v1);\n    return v1 - v2;\n}",
                vec!["-set(v1, v2);", "+set(v2, v1);"],
            ),
            // The same under other numbers.
            (
                "int f(int a) {\n    int v8 = get(a);\n    int v9 = put(a);\n    set(v8, v9);\n    return v9 - v8;\n}",
                vec!["-return v1 - v2;", "+return v2 - v1;"],
            ),
        ] {
            assert_eq!(changes(&compared(old, new)), want);
        }
        // One variable used for two of the old build's.
        let got = compared(
            old,
            "int f(int a) {\n    int v1 = get(a);\n    v1 = put(a);\n    set(v1, v1);\n    return v1 - v1;\n}",
        );
        assert!(got.removed > 0 && got.added > 0);
    }

    #[test]
    fn a_variable_of_another_type_stays_a_change() {
        let got = compared(
            "int f(int a) {\n    int v1 = get(a);\n    return v1 / 2;\n}",
            "int f(int a) {\n    unsigned int v3 = get(a);\n    return v3 / 2;\n}",
        );
        assert!(got.removed > 0 && got.added > 0, "{:?}", got.lines);
    }

    #[test]
    fn a_frame_that_moved_as_a_whole_is_equal_and_an_offset_that_moved_alone_is_not() {
        let old = "void f() {\n    *(rsp - #40) = 1;\n    *(rsp - #48) = 2;\n    use(rsp - #40, rsp - #48);\n}";
        let got = compared(old, &old.replace("#40", "#56").replace("#48", "#64"));
        assert_eq!((got.removed, got.added), (0, 0), "{:?}", got.lines);
        assert_eq!(
            got.summary["stack_offsets_moved_by"].as_i64().map(i64::abs),
            Some(16)
        );
        let got = compared(old, &old.replace("#48", "#64"));
        assert!(got.removed > 0 && got.added > 0);
    }

    #[test]
    fn places_exchanged_or_told_to_differ_stay_changes() {
        let old = "void f(int a, int b) {\n    *g1 = a;\n    *g2 = b;\n}";
        let got = compared(old, "void f(int a, int b) {\n    *g2 = a;\n    *g1 = b;\n}");
        assert!(got.removed > 0 && got.added > 0);
        let got = compared(
            "void f(int a) {\n    *x1 = a;\n}",
            "void f(int a) {\n    *x1 = a;\n}",
        );
        assert_eq!((got.removed, got.added), (1, 1));
    }

    #[test]
    fn values_nothing_gives_are_alike_only_in_one_register() {
        let unknown = |register: &str| Class::Unknown(register.to_owned());
        assert!(compatible(&unknown("r11"), &unknown("r11")));
        assert!(!compatible(&unknown("r11"), &unknown("rax")));
        assert!(!compatible(&unknown("r11"), &Class::Variable));
    }

    #[test]
    fn a_place_only_its_use_matches_is_equal_but_counted_apart() {
        let got = compared(
            "void f(int a) {\n    *p10 = a;\n    done(a);\n}",
            "void f(int a) {\n    *p30 = a;\n    done(a);\n}",
        );
        assert_eq!((got.removed, got.added), (0, 0));
        assert_eq!(got.open.len(), 1);
        assert_eq!(got.summary["lines_equal_by_use"], 1);
    }

    /// The function writes another place than the one the rest of the code
    /// has for it.
    #[test]
    fn a_place_the_other_code_puts_elsewhere_is_not_matched_by_use() {
        let new = "void f(int a) {\n    *p30 = a;\n    done(a);\n}";
        for old in ["q10", "r10"] {
            let got = compared(
                &format!("void f(int a) {{\n    *{old} = a;\n    done(a);\n}}"),
                new,
            );
            assert_eq!((got.removed, got.added), (1, 1), "{old}: {:?}", got.lines);
        }
        let got = compared(
            "void f(int a) {\n    *q10 = a;\n    done(a);\n}",
            &new.replace("p30", "p50"),
        );
        assert_eq!((got.removed, got.added), (0, 0));
    }

    /// The error block stands before the rest in one build, after it in the
    /// other: jumps alone enter and leave it.
    #[test]
    fn a_block_that_only_moved_is_one_moved_line() {
        let block = "    L1:\n    log(1);\n    log(2);\n    log(3);\n    free(a);\n    return 0;\n";
        let main = "    L2:\n    int v1 = work(a);\n    step(v1);\n    step(v1 + 1);\n    save(v1);\n    more(v1);\n    return v1;\n";
        let head = "int f(int a) {\n    if (a == 0) goto L1;\n    goto L2;\n";
        let old = format!("{head}{block}{main}}}");
        let got = compared(&old, &format!("{head}{main}{block}}}"));
        assert_eq!((got.removed, got.added), (0, 0), "{:?}", got.lines);
        assert_eq!(got.moved, 1);
        assert_eq!(
            got.lines
                .iter()
                .filter(|line| line["kind"] == "moved")
                .count(),
            1
        );
        // A line of it changed: the block is not the same.
        let other = block.replace("log(2)", "log(4)");
        let got = compared(&old, &format!("{head}{main}{other}}}"));
        assert!(got.removed > 0 && got.added > 0);
        // Entered by falling into it: where it stands matters.
        let falls = main.replace("return v1;", "last(v1);");
        let got = compared(
            &format!("{head}{block}{falls}}}"),
            &format!("{head}{falls}{block}}}"),
        );
        assert!(got.removed > 0 && got.added > 0);
        // Another jump leads to it.
        let got = compared(
            &old,
            &format!("{head}{main}{block}}}").replace("goto L2", "goto L1"),
        );
        assert!(got.removed > 0 && got.added > 0);
    }

    #[test]
    fn statements_in_another_order_stay_changes() {
        let got = compared(
            "void f(int a) {\n    one(a);\n    two(a);\n    three(a);\n}",
            "void f(int a) {\n    two(a);\n    one(a);\n    three(a);\n}",
        );
        assert_eq!((got.removed, got.added, got.moved), (1, 1, 0));
    }
}
