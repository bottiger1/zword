//! Tables as text: the columns of a record and the cells of a row.

use serde_json::{Value as Json, json};

use super::{
    Hints, Kind, Layout, Pointer, Word,
    lookup::{Found, Reader, RecordType},
    writers::{STORES, Values, Writer},
};
use crate::{
    onecall::Session,
    types::{
        c::Resolver as _,
        layout::{PathStep, member_at},
        model::{DefKind, Encoding, Ty},
    },
};

/// Functions listed that write or may write one table, and in a text.
const MAX_WRITERS: usize = 16;
const MAX_WRITERS_TEXT: usize = 4;
/// What the answers say of the values of data the program can write.
pub(crate) const IN_FILE: &str = "values in the file; the program may change them";
/// Rows of one table shown with a function, and in an answer about it.
const MAX_ROWS_BESIDE: usize = 48;
pub(crate) const MAX_ROWS_ASKED: usize = 1024;
/// Tables shown with one function.
const MAX_TABLES: usize = 8;
/// Bytes of rows shown with one function.
const MAX_TEXT_BYTES: usize = 24 * 1024;
/// Characters of one string shown.
const MAX_SHOWN: usize = 96;

/// How the bytes of a column are printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Form {
    /// Pointers; `text` where one of them is a string.
    Pointer {
        text: bool,
    },
    Signed,
    Unsigned,
    /// By size: a small number, else hexadecimal.
    Number,
    Hex,
    Float,
    Characters,
}

/// A part of a record.
#[derive(Debug, Clone)]
pub(crate) struct Column {
    pub offset: u64,
    pub size: u64,
    pub name: Option<String>,
    pub form: Form,
}

impl Column {
    pub fn label(&self) -> String {
        match &self.name {
            Some(name) => name.clone(),
            None => format!("+{:#x}", self.offset),
        }
    }
}

/// The bytes of a cell, and whether code stores to one at start-up.
fn bytes(row: &[Word], column: &Column) -> (Vec<u8>, bool) {
    let mut stored = false;
    let bytes = (column.offset..column.offset + column.size)
        .map(|at| {
            let word = &row[(at / 8) as usize];
            stored |= word.stored & (1 << (at % 8)) != 0;
            word.bytes[(at % 8) as usize]
        })
        .collect();
    (bytes, stored)
}

fn number(bytes: &[u8]) -> u64 {
    let mut all = [0; 8];
    all[..bytes.len()].copy_from_slice(bytes);
    u64::from_le_bytes(all)
}

fn signed(value: u64, size: u64) -> i64 {
    let shift = 64 - 8 * size as u32;
    ((value << shift) as i64) >> shift
}

/// A float short enough to have been written in a source.
fn short_float(text: &str, magnitude: f64) -> bool {
    (1e-4..=1e7).contains(&magnitude) && text.trim_start_matches('-').len() <= 8
}

fn float32(bits: u32) -> Option<String> {
    let value = f32::from_bits(bits);
    let text = format!("{value:?}");
    (bits == 0 || short_float(&text, f64::from(value.abs()))).then(|| format!("{text}f"))
}

fn float64(bits: u64) -> Option<String> {
    let value = f64::from_bits(bits);
    let text = format!("{value:?}");
    (bits == 0 || short_float(&text, value.abs())).then_some(text)
}

/// The columns of records without a type, from all their rows.
pub(crate) fn columns(reader: &Reader, rows: &[&[Word]]) -> Vec<Column> {
    let width = rows.first().map_or(0, |row| row.len());
    let mut out = Vec::new();
    for at in 0..width {
        let offset = 8 * at as u64;
        let mut push = |offset: u64, size: u64, form: Form| {
            out.push(Column {
                offset,
                size,
                name: None,
                form,
            });
        };
        if rows.iter().any(|row| row[at].pointer.is_some()) {
            let text = rows.iter().any(|row| {
                row[at]
                    .pointer
                    .as_ref()
                    .is_some_and(|pointer| reader.data.kind(pointer) == Kind::Text)
            });
            push(offset, 8, Form::Pointer { text });
            continue;
        }
        let words: Vec<u64> = rows
            .iter()
            .map(|row| u64::from_le_bytes(row[at].bytes))
            .collect();
        let some = |value: &&u64| **value != 0;
        let doubles = words.iter().any(|word| *word != 0)
            && words
                .iter()
                .filter(some)
                .all(|word| float64(*word).is_some());
        let low_used = words.iter().any(|word| *word & 0xffff_ffff != 0);
        for half in 0..2_u32 {
            let values: Vec<u32> = words
                .iter()
                .map(|word| (word >> (32 * half)) as u32)
                .collect();
            let used = values.iter().filter(|value| **value != 0).count();
            let place = offset + 4 * u64::from(half);
            // Where code stores something, the zero is shown.
            let stored = rows
                .iter()
                .any(|row| row[at].stored & (0xf << (4 * half)) != 0);
            if used == 0 && stored {
                push(place, 4, Form::Number);
            }
            if used == 0 {
                continue;
            }
            let floats = values
                .iter()
                .all(|value| *value == 0 || *value > 0xffff && float32(*value).is_some());
            // The high half of a double reads as a float as well: neither is
            // claimed.
            if floats && !(doubles && half == 1 && !low_used) {
                push(place, 4, Form::Float);
                continue;
            }
            if doubles && half == 1 {
                push(place, 4, Form::Hex);
                continue;
            }
            let small = |value: u32| value & 0xffff < 0x1000 && value >> 16 < 0x1000;
            let high = values.iter().filter(|value| **value >> 16 != 0).count();
            let low = values.iter().any(|value| *value & 0xffff != 0);
            if low && 2 * high > used && values.iter().all(|value| small(*value)) {
                push(place, 2, Form::Number);
                push(place + 2, 2, Form::Number);
            } else {
                push(place, 4, Form::Number);
            }
        }
    }
    out
}

/// The columns of records of a saved type, and those of the bytes it says
/// nothing of.
pub(crate) fn typed_columns(reader: &Reader, ty: &RecordType) -> Vec<Column> {
    reader
        .with_types(|abi, types| {
            let mut out: Vec<Column> = Vec::new();
            let mut at = 0;
            while at < ty.size {
                let member = [8_u64, 4, 2, 1].into_iter().find_map(|size| {
                    if !at.is_multiple_of(size) || at + size > ty.size {
                        return None;
                    }
                    let (path, member) = member_at(&ty.def, at, size, abi, types)?;
                    Some((size, path, member))
                });
                let Some((size, path, mut member)) = member else {
                    // One byte at a time, joined to a wider number where it
                    // is aligned.
                    match out.last_mut() {
                        Some(last)
                            if last.name.is_none()
                                && last.form == Form::Hex
                                && last.offset + last.size == at
                                && last.offset.is_multiple_of(4)
                                && last.size < 4 =>
                        {
                            last.size += 1;
                        }
                        _ => out.push(Column {
                            offset: at,
                            size: 1,
                            name: None,
                            form: Form::Hex,
                        }),
                    }
                    at += 1;
                    continue;
                };
                for _ in 0..16 {
                    member = match member {
                        Ty::Qualified { ty, .. } => *ty,
                        Ty::Named {
                            kind: DefKind::Typedef,
                            ref name,
                        } => match types
                            .lookup(DefKind::Typedef, name)
                            .and_then(|def| def.target)
                        {
                            Some(target) => target,
                            None => break,
                        },
                        _ => break,
                    };
                }
                let form = match &member {
                    Ty::Pointer { .. } => Form::Pointer { text: true },
                    Ty::Base { encoding, .. } => match encoding {
                        Encoding::Signed => Form::Signed,
                        Encoding::Float if size >= 4 => Form::Float,
                        Encoding::SignedChar | Encoding::UnsignedChar if size == 1 => {
                            Form::Characters
                        }
                        Encoding::Other => Form::Hex,
                        _ => Form::Unsigned,
                    },
                    Ty::Named {
                        kind: DefKind::Enum,
                        ..
                    } => Form::Signed,
                    _ => Form::Hex,
                };
                let mut path = path;
                let element = matches!(path.last(), Some(PathStep::Index(_)));
                if form == Form::Characters && element {
                    path.pop();
                }
                let mut name = String::new();
                for step in &path {
                    match step {
                        PathStep::Field(field) => {
                            if !name.is_empty() {
                                name.push('.');
                            }
                            name.push_str(field);
                        }
                        PathStep::Index(index) => name.push_str(&format!("[{index}]")),
                    }
                }
                let form = if form == Form::Characters && !element {
                    Form::Signed
                } else {
                    form
                };
                match out.last_mut() {
                    Some(last)
                        if form == Form::Characters
                            && last.form == form
                            && last.name.as_ref() == Some(&name) =>
                    {
                        last.size += 1;
                    }
                    _ => out.push(Column {
                        offset: at,
                        size,
                        name: Some(name),
                        form,
                    }),
                }
                at += size;
            }
            out
        })
        .unwrap_or_default()
}

/// The columns of a found table.
pub(crate) fn columns_of(reader: &Reader, found: &Found, layout: &Layout) -> Vec<Column> {
    if let Some(ty) = &found.record_type
        && ty.size == layout.record
    {
        let columns = typed_columns(reader, ty);
        if !columns.is_empty() {
            return columns;
        }
    }
    let rows: Vec<&[Word]> = (0..layout.rows()).map(|at| layout.row(at)).collect();
    columns(reader, &rows)
}

/// A text in quotes, cut where it is long.
pub(crate) fn quoted(text: &str) -> String {
    match text.char_indices().nth(MAX_SHOWN) {
        Some((end, _)) => format!("{:?}...", &text[..end]),
        None => format!("{text:?}"),
    }
}

/// A name for a line of text: nothing in it ends the line.
fn plain(name: String) -> String {
    if name.chars().any(char::is_control) {
        name.escape_debug().to_string()
    } else {
        name
    }
}

/// What a pointer points to. `strings`: others of its column are strings,
/// so a short text is one too.
pub(crate) fn pointer(reader: &Reader, pointer: &Pointer, strings: bool) -> String {
    let target = match pointer {
        Pointer::Import(name, _) if name.is_empty() => return "(another image)".to_owned(),
        Pointer::Import(name, addend) => {
            let name = plain(crate::decompile::callees::display_name(
                name,
                &reader.index.header.format,
            ));
            return match *addend as i64 {
                0 => name,
                addend if addend < 0 => format!("{name}-{:#x}", addend.unsigned_abs()),
                addend => format!("{name}+{addend:#x}"),
            };
        }
        Pointer::To(target) => *target,
    };
    let kind = reader.data.kind(pointer);
    if (kind == Kind::Text || kind == Kind::ShortText && strings)
        && let Some(text) = reader.data.text(target)
    {
        return quoted(&text);
    }
    if kind == Kind::Code {
        let name = match reader.function_name(target) {
            Some(name) => plain(name),
            None => format!("fn_{target:x}"),
        };
        return taken(reader, target, name);
    }
    taken(reader, target, format!("&{}", plain(reader.place(target))))
}

/// What a pointer prints as. In an image that is not relocated a number may
/// happen to be an address, so the number comes first.
fn taken(reader: &Reader, target: u64, name: String) -> String {
    if reader.data.fixed() {
        format!("{target:#x} ({name})")
    } else {
        name
    }
}

/// A cell as text; `None` for zero. A value that start-up code stores over
/// has a `?` behind it.
pub(crate) fn cell(reader: &Reader, row: &[Word], column: &Column) -> Option<String> {
    let (bytes, stored) = bytes(row, column);
    let text = value(reader, row, column, &bytes);
    if !stored {
        return text;
    }
    let zero = || match column.form {
        Form::Pointer { .. } => "null".to_owned(),
        _ => "0".to_owned(),
    };
    Some(format!("{}?", text.unwrap_or_else(zero)))
}

fn value(reader: &Reader, row: &[Word], column: &Column, bytes: &[u8]) -> Option<String> {
    let word = &row[(column.offset / 8) as usize];
    if let Some(target) = &word.pointer {
        let whole = column.offset.is_multiple_of(8) && column.size == 8;
        let strings = !matches!(column.form, Form::Pointer { text: false });
        return Some(if whole {
            pointer(reader, target, strings)
        } else {
            format!("(part of {})", pointer(reader, target, strings))
        });
    }
    if bytes.iter().all(|byte| *byte == 0) {
        return None;
    }
    if column.form == Form::Characters {
        let end = bytes
            .iter()
            .position(|byte| *byte == 0)
            .unwrap_or(bytes.len());
        let text = std::str::from_utf8(&bytes[..end]).ok();
        return Some(match text {
            Some(text) if bytes[end..].iter().all(|byte| *byte == 0) => quoted(text),
            _ => hex_bytes(bytes),
        });
    }
    let value = number(bytes);
    let narrow = signed(value, column.size);
    Some(match column.form {
        Form::Signed => narrow.to_string(),
        Form::Unsigned => value.to_string(),
        Form::Float if column.size == 4 => format!("{:?}f", f32::from_bits(value as u32)),
        Form::Float if column.size == 8 => format!("{:?}", f64::from_bits(value)),
        Form::Number if narrow < 0 && narrow > -0x10000 => narrow.to_string(),
        Form::Number if value < 0x10000 => value.to_string(),
        _ => format!("{value:#x}"),
    })
}

fn hex_bytes(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// The raw bytes of a row, in groups of eight.
fn raw(row: &[Word]) -> String {
    row.iter()
        .map(|word| {
            word.bytes
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// One row: every cell that is not zero.
pub(crate) fn row(reader: &Reader, columns: &[Column], row: &[Word]) -> String {
    let cells: Vec<String> = columns
        .iter()
        .filter_map(|column| {
            let text = cell(reader, row, column)?;
            Some(match &column.name {
                Some(name) => format!("{name}={text}"),
                None => format!("+{:#x} {text}", column.offset),
            })
        })
        .collect();
    if cells.is_empty() {
        "(empty)".to_owned()
    } else {
        cells.join(", ")
    }
}

/// Say in `out` what is known of the values: for data the program can write,
/// that they are the file's and which functions write it or may.
pub(crate) fn say_values(reader: &Reader, values: &Values, out: &mut Json) {
    let Values::InFile {
        writers,
        filled,
        cut,
    } = values
    else {
        out["values"] = json!("constant: the program cannot write this data");
        return;
    };
    out["values"] = json!(IN_FILE);
    let name = |writer: &Writer| {
        let function = writer.function;
        let name = reader
            .function_name(function)
            .map_or_else(|| format!("fn_{function:x}"), plain);
        format!("{name} ({function:#x})")
    };
    let (sure, maybe): (Vec<&Writer>, Vec<&Writer>) =
        writers.iter().partition(|writer| writer.does == STORES);
    let written: Vec<String> = sure
        .iter()
        .take(MAX_WRITERS)
        .map(|writer| {
            let when = if writer.at_start { " at start-up" } else { "" };
            format!("{}{when}", name(writer))
        })
        .collect();
    let may: Vec<String> = maybe
        .iter()
        .take(MAX_WRITERS)
        .map(|writer| {
            let when = if writer.at_start { "at start-up, " } else { "" };
            format!("{}, {when}which {}", name(writer), writer.does)
        })
        .collect();
    for (key, listed, all) in [
        ("written_by", written, sure.len()),
        ("may_be_written_by", may, maybe.len()),
    ] {
        if !listed.is_empty() {
            out[key] = json!(listed);
        }
        if all > MAX_WRITERS {
            out[format!("{key}_total")] = json!(all);
        }
    }
    if !filled.is_empty() {
        out["question_mark"] = json!("the value in the file, which start-up code stores over");
    }
    if let Some(cut) = cut {
        out["writers_not_searched"] = json!(cut);
    }
}

/// [`say_values`] as comment lines.
fn values_text(table: &Json) -> String {
    let mut out = format!("// {}\n", table["values"].as_str().unwrap_or_default());
    for (key, words) in [
        ("written_by", "written by"),
        ("may_be_written_by", "may be written by"),
    ] {
        let all: Vec<&str> = table[key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Json::as_str)
            .collect();
        if all.is_empty() {
            continue;
        }
        let total = table[format!("{key}_total")]
            .as_u64()
            .unwrap_or(all.len() as u64);
        let shown = &all[..all.len().min(MAX_WRITERS_TEXT)];
        out.push_str(&format!("// {words} {}", shown.join("; ")));
        if total > shown.len() as u64 {
            out.push_str(&format!("; and {} more", total - shown.len() as u64));
        }
        out.push('\n');
    }
    if let Some(cut) = table["writers_not_searched"].as_str() {
        out.push_str(&format!("// its writers were not looked for: {cut}\n"));
    }
    if let Some(mark) = table["question_mark"].as_str() {
        out.push_str(&format!("// ? {mark}\n"));
    }
    out
}

/// A found table as JSON.
pub(crate) fn table(reader: &Reader, found: &Found, limit: usize, with_raw: bool) -> Json {
    let layout = match &found.layout {
        Ok(layout) => layout,
        Err(reason) => {
            let mut out = json!({
                "address": format!("{:#x}", found.address),
                "layout": "uncertain",
                "reason": reason,
            });
            if let Some((_, 0..)) = reader.data.name_of(found.address) {
                out["name"] = json!(plain(reader.place(found.address)));
            }
            if let Some(object) = reader.data.object_at(found.address) {
                out["size"] = json!(object.end - object.start);
            }
            return out;
        }
    };
    let columns = columns_of(reader, found, layout);
    let rows: Vec<String> = (0..layout.rows())
        .take(limit)
        .map(|at| format!("[{at}] {}", row(reader, &columns, layout.row(at))))
        .collect();
    let mut out = json!({
        "name": plain(reader.place(layout.start)),
        "address": format!("{:#x}", layout.start),
        "record_size": layout.record,
        "row_count": layout.rows(),
        "layout": if layout.proven && *found.values == Values::Constant { "certain" } else { "likely" },
        "basis": layout.basis,
        "rows": rows,
    });
    if layout.first != 0 {
        out["first_row_named"] = json!(layout.first);
    }
    if layout.rows() > limit {
        out["rows_not_shown"] = json!(layout.rows() - limit);
    }
    if let Some(ty) = &found.record_type {
        out["record_type"] = json!(ty.name);
    }
    if with_raw {
        out["raw"] = (0..layout.rows())
            .take(limit)
            .map(|at| json!(raw(layout.row(at))))
            .collect();
    }
    say_values(reader, &found.values, &mut out);
    out
}

/// Whether an uncertain table is worth a line beside a function: the code
/// gives a count with it and the loader puts pointers in it.
pub(crate) fn worth_a_line(reader: &Reader, address: u64) -> bool {
    let Some(object) = reader.data.object_at(address) else {
        // Nothing says how long it is: a text in one of its first two words.
        let end = address + 16;
        return reader.data.words(address..end).is_some_and(|words| {
            words
                .iter()
                .filter_map(|word| word.pointer.as_ref())
                .any(|pointer| reader.data.kind(pointer) == Kind::Text)
        });
    };
    let start = object.start.next_multiple_of(8);
    let end = (object.end & !7).min(start + 4096);
    start < end
        && reader
            .data
            .words(start..end)
            .is_some_and(|words| words.iter().any(|word| word.pointer.is_some()))
}

/// Put the tables a decompiled function names into its answer.
pub fn attach(session: &Session<'_>, answer: &mut Json) {
    if !answer["pseudocode"].is_string() && !answer["lines"].is_array()
        || answer["offset"].as_u64().unwrap_or(0) != 0
    {
        return;
    }
    let Some(entry) = answer["address"]
        .as_str()
        .and_then(|text| u64::from_str_radix(text.strip_prefix("0x")?, 16).ok())
    else {
        return;
    };
    // Where the budget ended before an index was there, the answer is not
    // made to wait for it here, and says that nothing was read.
    let mut not_read = |reason: &str| {
        if let Ok(Ok(opened)) = session.image()
            && super::is_read(&opened.1)
        {
            answer["tables_not_read"] = json!(reason);
        }
    };
    if !matches!(session.stored_function_index(), Ok(Some(_))) {
        not_read("the function index is not built; callers, xrefs or diff builds it");
        return;
    }
    let Some(reader) = Reader::new(session) else {
        if session.out_of_budget() {
            not_read("the reference index was not built within the time budget; ask again");
        }
        return;
    };
    let Some(function) = reader.index.at_entry(entry) else {
        return;
    };
    let function = function.ordinal as u32;
    let mut tables = Vec::new();
    let mut bytes = 0;
    let mut left_out = 0;
    for (address, counted) in reader.named_by(function) {
        let found = reader.at(address, Some(function), &Hints::default());
        if let Err(reason) = &found.layout
            && !(counted && (reason.contains("run time") || worth_a_line(&reader, address)))
        {
            continue;
        }
        if tables.len() == MAX_TABLES || bytes > MAX_TEXT_BYTES {
            left_out += 1;
            continue;
        }
        let mut shown = table(&reader, &found, MAX_ROWS_BESIDE, false);
        bytes += shown.to_string().len();
        if bytes > MAX_TEXT_BYTES && !tables.is_empty() {
            let rows = shown["row_count"].clone();
            if let Some(shown) = shown.as_object_mut() {
                shown.remove("rows");
                shown.insert("rows_not_shown".into(), rows);
            }
        }
        tables.push(shown);
    }
    if tables.is_empty() {
        return;
    }
    answer["tables"] = json!(tables);
    if left_out != 0 {
        answer["tables_not_shown"] = json!(left_out);
    }
}

/// The tables of a decompile answer as comment lines, for its text.
pub fn comment(answer: &Json) -> String {
    let mut out = String::new();
    let text = |value: &Json| value.as_str().unwrap_or_default().to_owned();
    if let Some(reason) = answer["tables_not_read"].as_str() {
        out.push_str(&format!("\n// static tables not read: {reason}\n"));
    }
    for table in answer["tables"].as_array().into_iter().flatten() {
        let name = text(&table["name"]);
        let address = text(&table["address"]);
        let at = if name.is_empty() || name == address {
            address
        } else {
            format!("{name} ({address})")
        };
        // The answer's own fields say what is not known of it.
        if table["layout"] == "uncertain" {
            continue;
        }
        out.push('\n');
        out.push_str(&format!(
            "// table {at}: {} records of {:#x} bytes ({})\n",
            table["row_count"],
            table["record_size"].as_u64().unwrap_or(0),
            text(&table["basis"]),
        ));
        out.push_str(&values_text(table));
        for row in table["rows"].as_array().into_iter().flatten() {
            out.push_str(&format!("//   {}\n", text(row)));
        }
        if let Some(more) = table["rows_not_shown"].as_u64() {
            out.push_str(&format!(
                "//   ({more} more rows: zword read-native-bytes <binary-id> {} --rows)\n",
                text(&table["address"])
            ));
        }
    }
    if let Some(more) = answer["tables_not_shown"].as_u64() {
        out.push_str(&format!("\n// {more} more tables are not shown\n"));
    }
    out
}

/// What the caller of [`at_address`] asks for.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    /// The record size in bytes, or the name of a saved struct.
    pub record: Option<String>,
    /// The number of rows.
    pub count: Option<u64>,
    /// The bytes of each row too.
    pub raw: bool,
}

/// The table at an address, for `read-native-bytes --rows`.
pub fn at_address(session: &Session<'_>, address: u64, asked: &Asked) -> anyhow::Result<Json> {
    use anyhow::Context as _;
    let index = match session.functions(0, 2)? {
        Ok(index) => index,
        Err(reply) => return Ok(reply),
    };
    if let Err(reply) = session.references(&index, 1, 2, &|_| Json::Null)? {
        return Ok(reply);
    }
    let Some(reader) = Reader::new(session) else {
        return Ok(json!({
            "status": "unsupported",
            "message": "Tables are read in x86-64 ELF and PE images only.",
        }));
    };
    let mut hints = Hints::default();
    let mut record_type = None;
    if let Some(record) = &asked.record {
        let digits = record.strip_prefix("0x");
        let size = match digits {
            Some(digits) => u64::from_str_radix(digits, 16).ok(),
            None => record.parse().ok(),
        };
        let size = match size {
            Some(size) => size,
            None => {
                let ty = reader
                    .named_type(record)
                    .with_context(|| format!("no saved struct is named {record}"))?;
                let size = ty.size;
                record_type = Some(ty);
                size
            }
        };
        anyhow::ensure!(
            size != 0 && size.is_multiple_of(8) && size <= super::MAX_RECORD,
            "a record is 8 to {} bytes, a multiple of 8",
            super::MAX_RECORD
        );
        hints.record = Some((size, format!("records of {size:#x} bytes as asked")));
    }
    if let Some(rows) = asked.count {
        anyhow::ensure!(rows != 0, "a table has at least one row");
        hints.asked = Some(rows);
    }
    let mut found = reader.at(address, None, &hints);
    if record_type.is_some() {
        found.record_type = record_type;
    }
    let mut out = table(&reader, &found, MAX_ROWS_ASKED, asked.raw);
    if (asked.record.is_some() || asked.count.is_some()) && out["layout"] != "uncertain" {
        out["layout"] = json!("as_asked");
    }
    out["status"] = json!("complete");
    out["binary_id"] = json!(session.binary_id);
    Ok(out)
}
