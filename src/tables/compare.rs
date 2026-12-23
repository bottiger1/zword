//! The tables two paired functions name, compared row by row.
//!
//! Rows are matched by a column of strings or symbols, else by position. A
//! cell is equal only where that is known: the same bytes, or pointers to
//! the same text, the same import, functions matched by name or by equal
//! code, or data whose contents are equal in turn. Data the program can write
//! is equal only in the two files, which is a state of its own. Where neither equal nor
//! changed can be told, the row is listed as unproven. A row that is equal
//! but has another index is listed as moved: code may ask for it by index.

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    ops::Range,
};

use serde_json::{Value as Json, json};

use super::{
    Hints, Kind, Layout, Pointer, Word,
    lookup::{Found, Reader},
    show::{self, Column, Form},
};
use crate::onecall::Session;

/// Rows listed of each sort for one table.
const MAX_LISTED: usize = 64;
/// Tables listed for one pair.
const MAX_TABLES: usize = 16;
/// Pointers followed from a table to data and on.
const MAX_DEPTH: usize = 4;
/// Words compared for one pair of functions.
const MAX_WORDS: usize = 1 << 20;
/// Rows of a table compared.
const MAX_ROWS: usize = 1 << 14;
/// Differences given for one object without rows.
const MAX_DIFFERENCES: usize = 16;

/// Whether two cells say the same.
enum Same {
    Equal,
    /// With what differs, where the two print alike.
    Changed(Option<String>),
    /// Why it cannot be told.
    Unproven(String),
}

/// What the matching of the two builds says of a function of each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Functions {
    /// Paired with each other, by name or with equal code.
    Paired,
    /// At least one is certainly another function.
    Different,
    Unknown,
}

/// The two builds.
pub(crate) struct Pair<'a> {
    old: Reader,
    new: Reader,
    functions: &'a dyn Fn(u32, u32) -> Functions,
    /// Objects being compared or found equal: a table that points back at
    /// itself is equal where nothing else differs.
    open: RefCell<Vec<(u64, u64)>>,
    words: Cell<usize>,
    /// Data compared for this table can be written, so it is equal or changed
    /// only in the two files.
    writable: Cell<bool>,
}

impl Pair<'_> {
    /// Begin with another table. What was found equal for the last one is
    /// compared again: it may rest on data the program can write.
    fn begin(&self, writable: bool) {
        self.writable.set(writable);
        self.open.borrow_mut().clear();
    }

    /// The word for a result that is known.
    fn status(&self, changed: bool) -> &'static str {
        match (changed, self.writable.get()) {
            (false, false) => "equal",
            (false, true) => "same_in_file",
            (true, false) => "changed",
            (true, true) => "changed_in_file",
        }
    }

    fn same_pointer(&self, old: &Pointer, new: &Pointer, strings: bool, depth: usize) -> Same {
        let (from, to) = match (old, new) {
            (Pointer::Import(old, _), Pointer::Import(new, _))
                if old.is_empty() || new.is_empty() =>
            {
                return Same::Unproven("a relocation of a kind not read".to_owned());
            }
            (Pointer::Import(..), Pointer::Import(..)) if old == new => return Same::Equal,
            (Pointer::To(old), Pointer::To(new)) => (*old, *new),
            _ => return Same::Changed(None),
        };
        let kinds = (self.old.data.kind(old), self.new.data.kind(new));
        let strings = strings || kinds.0 == Kind::Text || kinds.1 == Kind::Text;
        let text = |kind: Kind| kind == Kind::Text || strings && kind == Kind::ShortText;
        match kinds {
            (old_kind, new_kind) if text(old_kind) && text(new_kind) => {
                let (a, b) = (self.old.data.text(from), self.new.data.text(to));
                match a == b {
                    true => Same::Equal,
                    false => Same::Changed(Some("the texts differ past what is shown".to_owned())),
                }
            }
            (Kind::Code, Kind::Code) => {
                let (Some(a), Some(b)) =
                    (self.old.index.at_entry(from), self.new.index.at_entry(to))
                else {
                    return Same::Unproven("code that is no known function".to_owned());
                };
                match (self.functions)(a.ordinal as u32, b.ordinal as u32) {
                    Functions::Paired => Same::Equal,
                    Functions::Different => Same::Changed(None),
                    Functions::Unknown => {
                        Same::Unproven("the functions are not matched for certain".to_owned())
                    }
                }
            }
            (Kind::Code, _) | (_, Kind::Code) => Same::Changed(None),
            (old_kind, new_kind) if text(old_kind) != text(new_kind) => {
                Same::Unproven("text on one side only".to_owned())
            }
            _ => self.same_data(from, to, depth),
        }
    }

    /// Two places in data.
    fn same_data(&self, from: u64, to: u64, depth: usize) -> Same {
        let (old_name, new_name) = (self.old.data.name_of(from), self.new.data.name_of(to));
        let writable = self.old.data.writable(from) || self.new.data.writable(to);
        if writable {
            // Which object it is matters, not only what is in it.
            match (old_name, new_name) {
                (Some(old), Some(new)) => {
                    let single = self.old.data.one_place(old.0) && self.new.data.one_place(new.0);
                    if old != new && single {
                        return Same::Changed(None);
                    }
                    if !single {
                        return Same::Unproven(
                            "a name given to several places of the image".to_owned(),
                        );
                    }
                }
                _ => {
                    return Same::Unproven(
                        "writable data without a name to match it by".to_owned(),
                    );
                }
            }
        }
        let (Some(old), Some(new)) = (self.old.data.object_at(from), self.new.data.object_at(to))
        else {
            return Same::Unproven(self.unbounded(from, to, depth));
        };
        if from - old.start != to - new.start {
            return Same::Changed(Some("another place in the data".to_owned()));
        }
        if depth == 0 {
            return Same::Unproven("data behind several pointers, not compared".to_owned());
        }
        match self.same_objects(old, new, depth - 1) {
            Ok(differences) if differences.is_empty() => Same::Equal,
            Ok(differences) => Same::Changed(Some(format!(
                "its contents differ: {}",
                differences.join(", ")
            ))),
            Err(reason) => Same::Unproven(reason),
        }
    }

    /// What can be said of data no symbol gives the size of: whether it
    /// differs before the next place something names. That is no proof
    /// either way.
    fn unbounded(&self, from: u64, to: u64, depth: usize) -> String {
        const MOST: u64 = 512;
        let length = |reader: &Reader, at: u64| (reader.next_start(at, MOST) - at) & !7;
        let length = length(&self.old, from).min(length(&self.new, to));
        let unknown = "data of unknown extent".to_owned();
        if depth == 0 || length == 0 || !from.is_multiple_of(8) || !to.is_multiple_of(8) {
            return unknown;
        }
        match self.object_differences(from..from + length, to..to + length, 0) {
            Ok(differences) if differences.is_empty() => {
                format!("{unknown}, the same in its first {length:#x} bytes")
            }
            Ok(differences) => format!(
                "{unknown}, which differs in its first {length:#x} bytes: {}",
                differences.join(", ")
            ),
            Err(_) => unknown,
        }
    }

    /// The differences between two whole objects. An error where they cannot
    /// be told; a difference that is certain comes before one.
    fn same_objects(
        &self,
        old: Range<u64>,
        new: Range<u64>,
        depth: usize,
    ) -> Result<Vec<String>, String> {
        let key = (old.start, new.start);
        let before = self.open.borrow().len();
        if self.open.borrow().contains(&key) {
            return Ok(Vec::new());
        }
        self.open.borrow_mut().push(key);
        let result = self.object_differences(old, new, depth);
        // What was found equal meanwhile may rest on this one being equal.
        if !matches!(&result, Ok(differences) if differences.is_empty()) {
            self.open.borrow_mut().truncate(before);
        }
        result
    }

    fn object_differences(
        &self,
        old: Range<u64>,
        new: Range<u64>,
        depth: usize,
    ) -> Result<Vec<String>, String> {
        let sizes = (old.end - old.start, new.end - new.start);
        if sizes.0 != sizes.1 {
            return Ok(vec![format!("size {:#x} -> {:#x}", sizes.0, sizes.1)]);
        }
        if self.old.data.writable(old.start) || self.new.data.writable(new.start) {
            self.writable.set(true);
        }
        let (a, b) = (contents(&self.old, old)?, contents(&self.new, new)?);
        self.words.set(self.words.get() + a.len());
        if self.words.get() > MAX_WORDS {
            return Err("more data than is compared in one call".to_owned());
        }
        let mut out = Vec::new();
        let mut unproven = None;
        for (at, (old, new)) in a.iter().zip(&b).enumerate() {
            if old == new && old.pointer.is_none() {
                continue;
            }
            for half in [0, 4] {
                if half == 4 && (old.pointer.is_some() || new.pointer.is_some()) {
                    continue;
                }
                let pointer = old.pointer.is_some() || new.pointer.is_some();
                let column = Column {
                    offset: half,
                    size: if pointer { 8 } else { 4 },
                    name: None,
                    form: if pointer {
                        Form::Pointer { text: true }
                    } else {
                        Form::Number
                    },
                };
                let (old, new) = (std::slice::from_ref(old), std::slice::from_ref(new));
                match self.same_cell(old, new, &column, depth) {
                    Same::Equal => {}
                    Same::Changed(more) => {
                        let place = 8 * at as u64 + half;
                        out.push(format!(
                            "+{place:#x} {}",
                            self.change(old, new, &column, more)
                        ));
                    }
                    Same::Unproven(reason) => {
                        unproven.get_or_insert(reason);
                    }
                }
            }
            if out.len() >= MAX_DIFFERENCES {
                out.push("...".to_owned());
                break;
            }
        }
        match (out.is_empty(), unproven) {
            (true, Some(reason)) => Err(reason),
            _ => Ok(out),
        }
    }

    fn same_cell(&self, old: &[Word], new: &[Word], column: &Column, depth: usize) -> Same {
        // A column of more than one word: word by word.
        let end = column.offset + column.size;
        if column.offset / 8 != (end - 1) / 8 {
            let mut worst = Same::Equal;
            let mut at = column.offset;
            while at < end {
                let next = (at / 8 * 8 + 8).min(end);
                let part = Column {
                    offset: at,
                    size: next - at,
                    ..column.clone()
                };
                match self.same_cell(old, new, &part, depth) {
                    Same::Equal => {}
                    Same::Changed(more) => return Same::Changed(more),
                    unproven => worst = unproven,
                }
                at = next;
            }
            return worst;
        }
        let word = (column.offset / 8) as usize;
        let strings = !matches!(column.form, Form::Pointer { text: false });
        match (&old[word].pointer, &new[word].pointer) {
            (Some(old), Some(new)) => self.same_pointer(old, new, strings, depth),
            (None, None) => {
                let bytes = (column.offset % 8) as usize..((end - 1) % 8) as usize + 1;
                if old[word].bytes[bytes.clone()] == new[word].bytes[bytes] {
                    Same::Equal
                } else {
                    Same::Changed(None)
                }
            }
            _ => Same::Changed(None),
        }
    }

    /// `old -> new`, with `more` where the two print alike.
    fn change(&self, old: &[Word], new: &[Word], column: &Column, more: Option<String>) -> String {
        let zero = |row: &[Word]| match row[(column.offset / 8) as usize].pointer {
            None if matches!(column.form, Form::Pointer { .. }) => "null".to_owned(),
            _ => "0".to_owned(),
        };
        let a = show::cell(&self.old, old, column).unwrap_or_else(|| zero(old));
        let b = show::cell(&self.new, new, column).unwrap_or_else(|| zero(new));
        match more {
            Some(more) if a == b => format!("{a}: {more}"),
            None if a == b => {
                let at = |row: &[Word]| u64::from_le_bytes(row[(column.offset / 8) as usize].bytes);
                format!("{a} (at {:#x}) -> {b} (at {:#x})", at(old), at(new))
            }
            Some(more) if more.starts_with("its contents") => format!("{a} -> {b}, {more}"),
            _ => format!("{a} -> {b}"),
        }
    }

    /// What names a row: text, an import, a named function or data.
    fn key(reader: &Reader, row: &[Word], column: u64) -> Option<String> {
        let word = &row[(column / 8) as usize];
        if word.stored == 0xff && word.pointer.is_none() && word.bytes == [0; 8] {
            // Told apart by their order alone.
            return Some("(named at start-up)".to_owned());
        }
        let pointer = word.pointer.as_ref()?;
        match (pointer, reader.data.kind(pointer)) {
            (Pointer::To(target), Kind::Text | Kind::ShortText) => {
                reader.data.text(*target).map(|text| format!("{text:?}"))
            }
            (Pointer::To(target), Kind::Code) => {
                let function = reader.index.at_entry(*target)?;
                reader.index.function_name(&function)?;
                Some(show::pointer(reader, pointer, true))
            }
            (Pointer::To(target), _) => {
                reader.data.name_of(*target)?;
                Some(show::pointer(reader, pointer, true))
            }
            (Pointer::Import(name, _), _) if !name.is_empty() => {
                Some(show::pointer(reader, pointer, true))
            }
            _ => None,
        }
    }

    /// The key of every row that is not empty, from the best column: one
    /// that names each row of both sides, with the most different names,
    /// text before symbols.
    fn keys(&self, old: &Layout, new: &Layout) -> Option<(u64, [Keys; 2])> {
        let side = |reader: &Reader, layout: &Layout, column: u64| -> Option<(Keys, bool)> {
            let (mut text, mut short) = (false, false);
            let keys = (0..layout.rows())
                .filter(|at| !layout.is_empty_row(*at))
                .map(|at| {
                    let key = Self::key(reader, layout.row(at), column)?;
                    if key.starts_with('"') {
                        // Four characters between quotes are text by themselves.
                        let long = key.chars().count() >= 6;
                        text |= long;
                        short |= !long;
                    }
                    Some((at, key))
                })
                .collect::<Option<Keys>>()?;
            // Only short texts: they may as well be numbers.
            (text || !short).then_some((keys, text))
        };
        let mut best: Option<((bool, usize), u64, [Keys; 2])> = None;
        for column in 0..old.width().min(new.width()) {
            let column = 8 * column as u64;
            let (Some((a, text)), Some((b, _))) =
                (side(&self.old, old, column), side(&self.new, new, column))
            else {
                continue;
            };
            let different = a
                .iter()
                .chain(&b)
                .map(|(_, key)| key)
                .collect::<HashSet<_>>()
                .len();
            if best
                .as_ref()
                .is_none_or(|(known, _, _)| (text, different) > *known)
            {
                best = Some(((text, different), column, [a, b]));
            }
        }
        best.map(|(_, column, keys)| (column, keys))
    }

    /// Two tables with rows.
    fn tables(&self, old: &Found, new: &Found, a: &Layout, b: &Layout) -> Json {
        let writable = self.old.data.writable(a.start) || self.new.data.writable(b.start);
        let layout = if a.proven && b.proven && !writable {
            "certain"
        } else {
            "likely"
        };
        if a.rows().max(b.rows()) > MAX_ROWS {
            return json!({
                "status": "unproven",
                "layout": layout,
                "row_count": { "old": a.rows(), "new": b.rows() },
                "unproven": [format!("more than {MAX_ROWS} rows are not compared")],
            });
        }
        self.begin(writable);
        let columns = match (&old.record_type, &new.record_type) {
            (_, Some(_)) => show::columns_of(&self.new, new, b),
            (Some(_), None) => show::columns_of(&self.old, old, a),
            _ => {
                let rows = |layout: &Layout, reader: &Reader| {
                    let rows: Vec<&[Word]> = (0..layout.rows()).map(|at| layout.row(at)).collect();
                    show::columns(reader, &rows)
                };
                joined(rows(a, &self.old), rows(b, &self.new))
            }
        };
        let same_record = a.record == b.record;
        let keyed = self.keys(a, b);
        let label = |key: &str, count: usize| {
            if count == 0 {
                format!("row {key}")
            } else {
                format!("row {key} (number {})", count + 1)
            }
        };
        // Rows by key and how many of that key came before.
        let numbered = |keys: &Keys| -> Vec<(usize, String, usize)> {
            let mut seen: HashMap<&str, usize> = HashMap::new();
            keys.iter()
                .map(|(at, key)| {
                    let count = seen.entry(key).or_default();
                    *count += 1;
                    (*at, key.clone(), *count - 1)
                })
                .collect()
        };
        let by_position = |layout: &Layout| -> Vec<(usize, String, usize)> {
            (0..layout.rows())
                .filter(|at| !layout.is_empty_row(*at))
                .map(|at| (at, format!("[{at}]"), 0))
                .collect()
        };
        let (old_rows, new_rows) = match &keyed {
            Some((_, [a, b])) => (numbered(a), numbered(b)),
            None => (by_position(a), by_position(b)),
        };
        let place: HashMap<(&str, usize), usize> = new_rows
            .iter()
            .map(|(at, key, count)| ((key.as_str(), *count), *at))
            .collect();
        let mut matched = Vec::new();
        let mut removed = Vec::new();
        let (mut changed, mut unproven) = (Vec::new(), Vec::new());
        let mut equal = 0_usize;
        for (at, key, count) in &old_rows {
            let Some(&other) = place.get(&(key.as_str(), *count)) else {
                let shown = show::row(
                    &self.old,
                    &if same_record {
                        columns.clone()
                    } else {
                        show::columns_of(&self.old, old, a)
                    },
                    a.row(*at),
                );
                removed.push(json!(format!("[{at}] {shown}")));
                continue;
            };
            matched.push((*at, other, label(key, *count)));
            if !same_record {
                continue;
            }
            let (left, right) = (a.row(*at), b.row(other));
            let mut differences = Vec::new();
            let mut unknown = Vec::new();
            for column in &columns {
                match self.same_cell(left, right, column, MAX_DEPTH) {
                    Same::Equal => {}
                    Same::Changed(more) => differences.push(format!(
                        "{} {}",
                        column.label(),
                        self.change(left, right, column, more)
                    )),
                    Same::Unproven(reason) => unknown.push(format!("{}: {reason}", column.label())),
                }
            }
            // Bytes in no column: zero on both sides, or shown raw.
            for (word, (old, new)) in left.iter().zip(right).enumerate() {
                let covered = |byte: usize| {
                    let at = (8 * word + byte) as u64;
                    columns
                        .iter()
                        .any(|column| column.offset <= at && at < column.offset + column.size)
                };
                let bare = (0..8).any(|byte| !covered(byte) && old.bytes[byte] != new.bytes[byte]);
                if bare {
                    differences.push(format!(
                        "+{:#x} {:02x?} -> {:02x?}",
                        8 * word,
                        old.bytes,
                        new.bytes
                    ));
                }
            }
            let row = label(key, *count);
            if !unknown.is_empty() {
                unproven.push(json!(format!("{row}: {}", unknown.join(", "))));
            }
            if !differences.is_empty() {
                changed.push(json!(format!("{row}: {}", differences.join(", "))));
            } else if unknown.is_empty() {
                equal += 1;
            }
        }
        let known: HashSet<(&str, usize)> = old_rows
            .iter()
            .map(|(_, key, count)| (key.as_str(), *count))
            .collect();
        let added: Vec<Json> = new_rows
            .iter()
            .filter(|(_, key, count)| !known.contains(&(key.as_str(), *count)))
            .map(|(at, _, _)| {
                let shown = show::row(
                    &self.new,
                    &if same_record {
                        columns.clone()
                    } else {
                        show::columns_of(&self.new, new, b)
                    },
                    b.row(*at),
                );
                json!(format!("[{at}] {shown}"))
            })
            .collect();
        let moved = moved(&matched);
        let status = if !added.is_empty()
            || !removed.is_empty()
            || !changed.is_empty()
            || !moved.is_empty()
            || !same_record
            || a.rows() != b.rows()
        {
            self.status(true)
        } else if !unproven.is_empty() {
            "unproven"
        } else {
            self.status(false)
        };
        let same = if self.writable.get() {
            "rows_same_in_file"
        } else {
            "rows_equal"
        };
        let mut out = json!({
            "status": status,
            "layout": layout,
            "basis": { "old": a.basis, "new": b.basis },
            "record_size": b.record,
            "row_count": { "old": a.rows(), "new": b.rows() },
        });
        out[same] = json!(equal);
        if let Some(ty) = new.record_type.as_ref().or(old.record_type.as_ref()) {
            out["record_type"] = json!(ty.name);
        }
        out["rows_matched_by"] = match &keyed {
            Some((column, _)) => json!(format!("+{column:#x}")),
            None => json!("position"),
        };
        if !same_record {
            out["record_size"] = json!({ "old": a.record, "new": b.record });
            out["note"] = json!(
                "The record size read from the two differs, so the values of the rows both builds have are not compared: only added, removed and moved rows are listed."
            );
        }
        for (key, mut rows) in [
            ("added", added),
            ("removed", removed),
            ("changed", changed),
            ("moved", moved),
            ("unproven", unproven),
        ] {
            if rows.is_empty() {
                continue;
            }
            if rows.len() > MAX_LISTED {
                out[format!("{key}_total")] = json!(rows.len());
                rows.truncate(MAX_LISTED);
            }
            out[key] = json!(rows);
        }
        if self.writable.get() {
            out["values"] = json!(show::IN_FILE);
        }
        for (side, reader, found) in [("old", &self.old, old), ("new", &self.new, new)] {
            let mut said = json!({});
            show::say_values(reader, &found.values, &mut said);
            for key in [
                "written_by",
                "may_be_written_by",
                "writers_not_searched",
                "question_mark",
            ] {
                if let Some(value) = said.get(key) {
                    out[key][side] = value.clone();
                }
            }
        }
        out
    }
}

/// Rows and their keys, in order.
type Keys = Vec<(usize, String)>;

/// The words of a whole object in the file as the loader leaves them; bytes
/// past its end are zero.
fn contents(reader: &Reader, object: Range<u64>) -> Result<Vec<Word>, String> {
    let unread = || "data that could not be read".to_owned();
    let aligned = object.start & !7..object.end.checked_next_multiple_of(8).ok_or_else(unread)?;
    let mut words = reader.data.words(aligned.clone()).ok_or_else(unread)?;
    if !reader.data.in_this_file(object.start)
        || !reader
            .data
            .in_this_file(object.end.saturating_sub(1).max(object.start))
    {
        return Err("the file holds no bytes of it: it is filled at run time".to_owned());
    }
    if object.start.is_multiple_of(8) {
        let past = (aligned.end - object.end) as usize;
        if past != 0
            && let Some(last) = words.last_mut()
        {
            if last.pointer.is_some() {
                return Err(unread());
            }
            last.bytes[8 - past..].fill(0);
        }
        return Ok(words);
    }
    if words.iter().any(|word| word.pointer.is_some()) {
        return Err("data that is not aligned".to_owned());
    }
    let bytes: Vec<u8> = words.iter().flat_map(|word| word.bytes).collect();
    let lead = (object.start - aligned.start) as usize;
    let length = (object.end - object.start) as usize;
    Ok(bytes[lead..lead + length]
        .chunks(8)
        .map(|part| {
            let mut word = Word::default();
            word.bytes[..part.len()].copy_from_slice(part);
            word
        })
        .collect())
}

/// One set of columns for the rows of both sides: where the two cut a word
/// differently, the finer cut as plain numbers.
fn joined(old: Vec<Column>, new: Vec<Column>) -> Vec<Column> {
    let mut out: Vec<Column> = Vec::new();
    let words: std::collections::BTreeSet<u64> = old
        .iter()
        .chain(&new)
        .map(|column| column.offset / 8)
        .collect();
    for word in words {
        let of = |columns: &[Column]| -> Vec<Column> {
            columns
                .iter()
                .filter(|column| column.offset / 8 == word)
                .cloned()
                .collect()
        };
        let (a, b) = (of(&old), of(&new));
        if let Some(pointer) = [&a, &b]
            .into_iter()
            .flatten()
            .filter(|column| matches!(column.form, Form::Pointer { .. }))
            .max_by_key(|column| column.form == Form::Pointer { text: true })
        {
            out.push(pointer.clone());
            continue;
        }
        for half in [8 * word, 8 * word + 4] {
            let in_half = |columns: &[Column]| -> Vec<Column> {
                columns
                    .iter()
                    .filter(|column| column.offset & !3 == half)
                    .cloned()
                    .collect()
            };
            let (mut a, mut b) = (in_half(&a), in_half(&b));
            if a.len() < b.len() {
                std::mem::swap(&mut a, &mut b);
            }
            if a.len() == b.len() {
                for (a, b) in a.iter_mut().zip(&b) {
                    if a.form != b.form {
                        a.form = Form::Number;
                    }
                }
            }
            out.extend(a);
        }
    }
    out
}

/// The matched rows with another index, those that lie together and moved
/// together as one.
fn moved(matched: &[(usize, usize, String)]) -> Vec<Json> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < matched.len() {
        let (old, new, label) = &matched[at];
        let run = matched[at..]
            .iter()
            .enumerate()
            .take_while(|(by, row)| row.0 == old + by && row.1 == new + by)
            .count();
        if old != new {
            out.push(json!(if run == 1 {
                format!("{label}: [{old}] -> [{new}]")
            } else {
                format!(
                    "{run} rows: [{old}]..[{}] -> [{new}]..[{}]",
                    old + run - 1,
                    new + run - 1
                )
            }));
        }
        at += run;
    }
    out
}

/// The strings and symbols a table holds, to tell which it is without a
/// name.
fn words_of(reader: &Reader, found: &Found) -> HashSet<String> {
    let Ok(layout) = &found.layout else {
        return HashSet::new();
    };
    (0..layout.rows())
        .flat_map(|at| (0..layout.width()).map(move |column| (at, column)))
        .filter_map(|(at, column)| Pair::key(reader, layout.row(at), 8 * column as u64))
        .collect()
}

/// The tables the functions `old` and `new` name, compared: the `tables`
/// part of a pair's answer. `None` where neither names one.
pub(crate) fn tables(
    old: (&Session<'_>, u32),
    new: (&Session<'_>, u32),
    functions: &dyn Fn(u32, u32) -> Functions,
) -> Option<Json> {
    let (old_function, new_function) = (old.1, new.1);
    let pair = Pair {
        old: Reader::new(old.0)?,
        new: Reader::new(new.0)?,
        functions,
        open: RefCell::default(),
        words: Cell::new(0),
        writable: Cell::new(false),
    };
    let read = |reader: &Reader, function: u32| -> Vec<Found> {
        reader
            .named_by(function)
            .into_iter()
            .map(|(address, _)| reader.at(address, Some(function), &Hints::default()))
            .collect()
    };
    let (left, right) = (read(&pair.old, old.1), read(&pair.new, new.1));
    let name = |reader: &Reader, found: &Found| {
        reader
            .data
            .name_of(found.address)
            .map(|(name, _)| name.to_owned())
    };
    let names = |reader: &Reader, found: &[Found]| -> Vec<Option<String>> {
        found.iter().map(|found| name(reader, found)).collect()
    };
    let (old_names, new_names) = (names(&pair.old, &left), names(&pair.new, &right));
    let mut taken = vec![false; right.len()];
    let mut couples: Vec<(usize, Option<usize>, &str)> = Vec::new();
    for (at, wanted) in old_names.iter().enumerate() {
        let other = wanted.as_ref().and_then(|wanted| {
            (0..right.len())
                .find(|other| !taken[*other] && new_names[*other].as_ref() == Some(wanted))
        });
        if let Some(other) = other {
            taken[other] = true;
        }
        couples.push((at, other, "name"));
    }
    // Without a name on both sides: by what they hold, then by the order
    // the code takes them in.
    for couple in &mut couples {
        if couple.1.is_some() || old_names[couple.0].is_some() {
            continue;
        }
        let mine = words_of(&pair.old, &left[couple.0]);
        let other = (0..right.len())
            .filter(|other| !taken[*other] && new_names[*other].is_none())
            .map(|other| {
                let theirs = words_of(&pair.new, &right[other]);
                let common = mine.intersection(&theirs).count();
                (common, mine.len().min(theirs.len()), other)
            })
            .filter(|(common, least, _)| *common > 0 && 2 * common >= *least)
            .max_by_key(|(common, _, other)| (*common, std::cmp::Reverse(*other)));
        if let Some((_, _, other)) = other {
            taken[other] = true;
            *couple = (couple.0, Some(other), "contents");
        }
    }
    let open_old: Vec<usize> = couples
        .iter()
        .enumerate()
        .filter(|(_, couple)| couple.1.is_none() && old_names[couple.0].is_none())
        .map(|(at, _)| at)
        .collect();
    let open_new: Vec<usize> = (0..right.len())
        .filter(|other| !taken[*other] && new_names[*other].is_none())
        .collect();
    if open_old.len() == open_new.len() {
        for (couple, other) in open_old.into_iter().zip(open_new) {
            taken[other] = true;
            couples[couple] = (couples[couple].0, Some(other), "order in the code");
        }
    }
    let place = |reader: &Reader, found: &Found| {
        let start = reader
            .data
            .object_at(found.address)
            .map_or(found.address, |object| object.start);
        (reader.place(start), format!("{start:#x}"))
    };
    let mut listed: Vec<(u8, Json)> = Vec::new();
    let (mut equal, mut same_in_file, mut untold) = (0_usize, 0_usize, 0_usize);
    // Whether the code treats data without rows as a table: it gives a number
    // with it, the loader puts pointers in it, or an initialiser fills it.
    let table_like = |reader: &Reader, function: u32, found: &Found| {
        reader.filled_at_start(found.address)
            || reader.is_counted(function, found.address)
                && (!reader.data.in_file(found.address)
                    || show::worth_a_line(reader, found.address))
    };
    for (at, other, by) in couples {
        let old = &left[at];
        let Some(other) = other else {
            // A table only one side names: the other's code tells.
            if old.layout.is_ok() {
                let (name, address) = place(&pair.old, old);
                listed.push((
                    1,
                    json!({"name": name, "old": address, "status": "named_by_old_only"}),
                ));
            }
            continue;
        };
        let new = &right[other];
        // Records of two sizes in data of one length: one of the two readings
        // is not that of the program, so the bytes are compared.
        let comparable = |a: &Layout, b: &Layout| {
            a.record == b.record || a.words.len() != b.words.len() || a.proven && b.proven
        };
        let mut row = match (&old.layout, &new.layout) {
            (Ok(a), Ok(b)) if comparable(a, b) => pair.tables(old, new, a, b),
            (a, b) => {
                let objects = (
                    pair.old.data.object_at(old.address),
                    pair.new.data.object_at(new.address),
                );
                let differ = "the record size read from the two differs".to_owned();
                let reason = a.as_ref().err().or(b.as_ref().err()).or(Some(&differ));
                let named = table_like(&pair.old, old_function, old)
                    || table_like(&pair.new, new_function, new);
                let (Some(from), Some(to)) = objects else {
                    // Nothing says where it ends. Where that it is a table is
                    // plain and only its rows are not, the answer says so.
                    let several = reason.is_some_and(|reason| {
                        [
                            "all fit",
                            "run over",
                            "start-up",
                            "run time",
                            "more than",
                            "reads it as",
                        ]
                        .iter()
                        .any(|part| reason.contains(part))
                    });
                    if several || named {
                        let (name, from) = place(&pair.old, old);
                        let (_, to) = place(&pair.new, new);
                        listed.push((
                            2,
                            json!({
                                "status": "unproven",
                                "layout": "uncertain",
                                "reason": reason,
                                "name": name,
                                "old": from,
                                "new": to,
                                "unproven": ["the rows are not compared"],
                            }),
                        ));
                    } else {
                        untold += 1;
                    }
                    continue;
                };
                pair.begin(false);
                let mut row = match pair.same_objects(from, to, MAX_DEPTH) {
                    Ok(differences) if differences.is_empty() => {
                        json!({ "status": pair.status(false) })
                    }
                    Ok(differences) => {
                        json!({ "status": pair.status(true), "changed": differences })
                    }
                    Err(reason) => json!({ "status": "unproven", "unproven": [reason] }),
                };
                row["layout"] = json!("uncertain");
                row["reason"] = json!(reason);
                if row["status"] == "equal" {
                    equal += 1;
                    continue;
                }
                if row["status"] == "same_in_file" {
                    same_in_file += 1;
                    continue;
                }
                if pair.writable.get() {
                    row["values"] = json!(show::IN_FILE);
                }
                if row["status"] == "unproven" && !named {
                    untold += 1;
                    continue;
                }
                row
            }
        };
        let (name, from) = place(&pair.old, old);
        let (new_name, to) = place(&pair.new, new);
        row["name"] = json!(if by == "name" { name } else { new_name });
        row["old"] = json!(from);
        row["new"] = json!(to);
        if by != "name" {
            row["tables_matched_by"] = json!(by);
        }
        let order = match row["status"].as_str() {
            Some("changed" | "changed_in_file") => 0,
            Some("equal" | "same_in_file") => 3,
            _ => 2,
        };
        listed.push((order, row));
    }
    for (other, new) in right.iter().enumerate() {
        if !taken[other] && new.layout.is_ok() {
            let (name, address) = place(&pair.new, new);
            listed.push((
                1,
                json!({"name": name, "new": address, "status": "named_by_new_only"}),
            ));
        }
    }
    if listed.is_empty() && equal + same_in_file + untold == 0 {
        return None;
    }
    listed.sort_by_key(|(order, _)| *order);
    let total = listed.len();
    let rows: Vec<Json> = listed
        .into_iter()
        .take(MAX_TABLES)
        .map(|(_, row)| row)
        .collect();
    let mut out = json!({
        "compared": rows,
        "note": "Data the two functions name by address. equal and changed are said of data the program cannot write: every byte is the same, or every pointer goes to the same text, import, matched function or equal data. same_in_file and changed_in_file are said of data the program may change: they compare the two files and prove nothing of the running programs. unproven rows are neither. moved: the same row at another index. layout likely: the record size is inferred; uncertain: offsets are from the start of the data, not of a record. The *_without_rows counts are of data that shows no rows; of the not_compared nothing is said.",
    });
    if equal != 0 {
        out["equal_without_rows"] = json!(equal);
    }
    if same_in_file != 0 {
        out["same_in_file_without_rows"] = json!(same_in_file);
    }
    if untold != 0 {
        out["not_compared_without_rows"] = json!(untold);
    }
    if total > MAX_TABLES {
        out["not_shown"] = json!(total - MAX_TABLES);
    }
    Some(out)
}
