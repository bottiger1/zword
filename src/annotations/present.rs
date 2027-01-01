//! Read-time application of annotations to one-call answers.
//!
//! Stored pseudocode, graphs and indexes are never rewritten. An answer is
//! built as before, then this module adds what the binary's annotation set
//! says, each item marked as an annotation beside the observed or inferred
//! value it concerns:
//!
//! - every object of the answer that has an `address` the set names or
//!   comments gets `annotation` (`name`, `name_kind`, `comment`); a
//!   reference row whose `source` instruction has an address comment gets
//!   `source_annotation`;
//! - a decompilation's lines are rewritten from their tokens: function,
//!   import and global tokens whose address has an annotated name, and
//!   parameter and local tokens with an annotated variable name, show the
//!   annotated name; a line whose source instruction has an address comment
//!   ends with `// comment`. Lines are never added or removed, so `offset`
//!   and `next_offset` count the same lines as without annotations;
//! - the answer gets `annotations`: the revision applied, the function's
//!   own annotated name and comment, the substitutions made, and the
//!   variable names not applied because the pseudocode changed.
//!
//! A binary without annotations gets its answer unchanged, byte for byte.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{Result, ensure};
use serde_json::{Map, Value, json};

use super::{
    ADDRESS_COMMENT, AnnotationSet, FUNCTION_COMMENT, FUNCTION_NAME, GLOBAL_NAME, VARIABLE_NAME,
    variable_key,
};
use crate::{
    decompile::{
        SourceLine, quiet,
        tokens::{EntityRef, TokenKind},
    },
    function_index::NameQuery,
    libsig::{self, stored::Applied},
    onecall::{self, Session, Subject, shown_lines::ShownLines},
};

/// Bytes of a comment shown in a row or appended to a pseudocode line.
pub const MAX_SHOWN_COMMENT_BYTES: usize = 256;
const MAX_LISTED_SUBSTITUTIONS: usize = 64;
const MAX_LISTED_STALE: usize = 16;
/// Variables the line at the start of a text names of those.
const MAX_NAMED_STALE: usize = 4;
/// `text` of a name or type that is not applied: the text it was saved on has
/// other lines, or the store has no readable one.
const DIFFERS: &str = "differs";
const NOT_READABLE: &str = "not_readable";
/// Leading lines read for the struct-types layer's definitions when a page
/// starts after them: 32 structures of 64 fields and their padding.
const MAX_DEFINITION_LINES: usize = 32 * 130;
/// Nesting of answer objects searched for addresses.
const MAX_DEPTH: usize = 12;
/// Keys of a full answer kept in the shaped answer.
const CARRIED: [&str; 4] = [
    "annotation_match",
    "annotated_matches",
    "library_match",
    "signature_matches",
];

const NOTE: &str = "Values marked annotation were stated by a user or an agent and saved with \
                    the annotate tool; zword neither observed nor inferred them. Pass \
                    annotations false for the answer without them.";

/// Added to `annotations` only when the set holds an import, so answers of
/// a binary without imports keep their bytes.
const IMPORT_NOTE: &str = "A name or comment whose name_source or comment_source is imported was read from another tool's export by interop_import (name_origin and comment_origin give the format and the file); nobody typed it into zword, and zword neither observed nor inferred it. Without those fields the annotation was set here with the annotate tool.";
/// Imports listed in an answer.
const MAX_LISTED_IMPORTS: usize = 4;

/// The import an entry came from, read from the author every entry of an
/// import carries (`import:<format>:<first 16 hex digits of the file's
/// SHA-256>`). None for an entry a user or an agent set.
fn import_origin(set: &AnnotationSet, kind: &str, address: u64) -> Option<Value> {
    let entry = set.get(kind, &super::address_key(address))?;
    let rest = entry.author.as_deref()?.strip_prefix("import:")?;
    let (format, file) = rest.split_once(':')?;
    let mut origin = json!({"format": format, "file_sha256_prefix": file});
    if let Some((_, record)) = set.prefixed(crate::interop::ORIGIN, file).next()
        && let Some(name) = record.value["file_name"].as_str()
    {
        origin["file_name"] = json!(name);
    }
    Some(origin)
}

/// The name annotated for the function at `address` as texts print it: an
/// imported symbol demangled, any other as one identifier.
pub(crate) fn function_shown(set: &AnnotationSet, address: u64) -> Option<String> {
    let name = set.function_name(address)?;
    Some(if import_origin(set, FUNCTION_NAME, address).is_some() {
        crate::decompile::callees::display_name(name, "elf")
    } else {
        crate::ident::display(name).into()
    })
}

/// The imports a set records, for the answer's `annotations` object.
fn imports_of(set: &AnnotationSet) -> Option<Value> {
    let mut records = set.kind(crate::interop::ORIGIN).peekable();
    records.peek()?;
    let rows: Vec<Value> = records
        .take(MAX_LISTED_IMPORTS)
        .map(|(key, entry)| {
            json!({
                "format": entry.value["format"],
                "file_name": entry.value["file_name"],
                "file_sha256_prefix": key.get(..16).unwrap_or(key),
            })
        })
        .collect();
    Some(json!({
        "count": set.kind(crate::interop::ORIGIN).count(),
        "files": rows,
        "note": IMPORT_NOTE,
    }))
}

pub(super) fn hex(address: u64) -> String {
    onecall::hex(address)
}

pub(crate) fn parse_hex(value: &Value) -> Option<u64> {
    let text = value.as_str()?;
    let digits = text.strip_prefix("0x")?;
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    u64::from_str_radix(digits, 16).ok()
}

/// A comment as shown inline: one line, at most
/// [`MAX_SHOWN_COMMENT_BYTES`] bytes. The flag says it was cut.
fn shown_comment(text: &str) -> (String, bool) {
    let mut cut = text.len() > MAX_SHOWN_COMMENT_BYTES;
    let mut end = text.len().min(MAX_SHOWN_COMMENT_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut line: String = text[..end]
        .chars()
        .map(|c| if c == '\n' || c == '\t' { ' ' } else { c })
        .collect();
    // Nothing in a comment may end the line or hide what it says.
    line = crate::ident::display_text(&line).into_owned();
    if cut {
        line.push_str(" ...");
    }
    if line.trim().is_empty() {
        line = "(blank)".to_owned();
        cut = false;
    }
    (line, cut)
}

/// What one answer shows of the set.
#[derive(Default)]
pub(super) struct Summary {
    /// The page's function has no variable names (set when known).
    no_variables: bool,
    substitutions: Vec<Value>,
    seen: BTreeSet<(String, String)>,
    substitution_count: usize,
    comments_shown: usize,
    /// The variables with a name or a type that is not applied, by why
    /// ([`DIFFERS`], [`NOT_READABLE`]), each with what was saved.
    stale: BTreeMap<(&'static str, String), Map<String, Value>>,
    tokens_missing: bool,
    error: Option<String>,
    library_substitutions: usize,
    library_seen: Vec<Value>,
    /// The `types` object of the answer (types track).
    types: Option<Value>,
    /// The calls whose function was stated ([`super::call_targets`]).
    call_targets: Option<Value>,
}

impl Summary {
    fn substitute(&mut self, shown: &str, was: &str, kind: &str) {
        if kind == libsig::present::KIND {
            self.library_substitutions += 1;
            let row = json!({"shown": shown, "was": was});
            if self.library_seen.len() < MAX_LISTED_SUBSTITUTIONS
                && !self.library_seen.contains(&row)
            {
                self.library_seen.push(row);
            }
            return;
        }
        self.substitution_count += 1;
        if self.seen.insert((shown.to_owned(), was.to_owned()))
            && self.substitutions.len() < MAX_LISTED_SUBSTITUTIONS
        {
            let rendered = crate::ident::render(shown);
            let mut row = json!({"shown": rendered.shown, "was": was, "kind": kind});
            if let Some(stored) = rendered.original {
                // The pseudocode shows an escaped form: the stored text,
                // as it is, is here.
                row["stored"] = json!(stored);
                row["escaped"] = json!(true);
            }
            self.substitutions.push(row);
        }
    }
}

/// Annotate a one-call answer. `shape` turns the full answer into the
/// requested detail.
pub fn finish(
    root: &Path,
    binary_id: &str,
    answer: Value,
    shape: impl FnOnce(Value) -> Value,
) -> Value {
    finish_with(root, binary_id, answer, true, shape)
}

/// [`finish`], saying whether saved types (`crate::types`) are applied to
/// a decompilation as well.
pub fn finish_with(
    root: &Path,
    binary_id: &str,
    answer: Value,
    types: bool,
    shape: impl FnOnce(Value) -> Value,
) -> Value {
    finish_inner(root, binary_id, None, answer, types, shape)
}

/// [`finish_with`] for an answer built in `session`: a decompilation's
/// lines are taken from what the session's `decompile` returned instead
/// of being read from the store again.
pub fn finish_in(
    session: &Session<'_>,
    answer: Value,
    types: bool,
    shape: impl FnOnce(Value) -> Value,
) -> Value {
    finish_inner(
        session.root,
        session.binary_id,
        Some(session),
        answer,
        types,
        shape,
    )
}

/// What a read-time pass shows of a one-call answer besides its stored
/// text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    /// The answer's lines are the rows of an export, one for each stored line.
    pub rows: bool,
    /// The export applies the `--readable` view to its rows.
    pub readable_rows: bool,
    /// Saved annotations and the names of applied library signatures.
    pub annotations: bool,
    /// Saved types (`crate::types`), when annotations are shown.
    pub types: bool,
    /// The quiet view of a decompilation's pseudocode
    /// (`crate::decompile::quiet`), applied last, to the text every other
    /// layer (`shape` included) wrote. Evidence line records keep every
    /// comment.
    pub quiet: bool,
    /// Variable names inferred from evidence (`super::inferred_names`),
    /// when annotations are shown.
    pub names: bool,
    /// The `--readable` view (`crate::decompile::guesses`), applied after
    /// the quiet view: the likelier renderings, each marked as a guess.
    pub readable: bool,
    /// Start the text of a partial decompilation with its `// partial:`
    /// line where the quiet view does not (it always does): off where the
    /// caller prints that line itself (a sweep row).
    pub partial_line: bool,
}

/// [`finish_in`] with the layers of `view`.
pub fn finish_view(
    session: &Session<'_>,
    mut answer: Value,
    view: View,
    shape: impl FnOnce(Value) -> Value,
) -> Value {
    if let Some(asked) = session.asked_page.borrow_mut().as_mut()
        && let Some(answer) = answer.as_object_mut()
        && let Some(mut call) = answer.remove("next_call")
    {
        // The next page is one of the same text.
        for (argument, shown, default) in [
            ("annotations", view.annotations, true),
            ("types", view.types, true),
            ("readable", view.readable, false),
        ] {
            if shown != default {
                call["arguments"][argument] = json!(shown);
            }
        }
        asked.next_call = call;
    }
    session.annotations_shown.set(view.annotations);
    session.types_shown.set(view.annotations && view.types);
    session
        .readable_shown
        .set(view.readable || view.readable_rows);
    session.given_way.replace(None);
    session.local_names.take();
    session.planned_locals.take();
    session.one_of.take();
    let marked = (!view.rows)
        .then(|| super::one_of::Page::of(&answer))
        .flatten();
    let answer = if view.annotations {
        super::value_names::give_way(session, answer, view.types)
    } else {
        answer
    };
    let mut page = QuietPage::of(&answer);
    let facts = view
        .readable
        .then(|| {
            crate::decompile::stack_floor::answer_facts(session.root, session.binary_id, &answer)
        })
        .flatten();
    // The convention of the calls with inferred arguments, which the
    // quiet view's `// assumes:` line no longer names.
    let convention = view
        .readable
        .then(|| answer["pseudocode"].as_str())
        .flatten()
        .and_then(crate::decompile::guesses::header_convention);
    let named = if view.annotations && view.names {
        NamesPage::of(&answer)
    } else {
        None
    };
    let mut shaped = if view.annotations {
        finish_in(session, answer, view.types, shape)
    } else {
        shape(answer)
    };
    if let Some(given) = session.given_way.borrow().as_deref()
        && shaped.is_object()
    {
        shaped["renumbered"] = given.summary();
    }
    leave_out_structures(&mut shaped);
    // Up to here each layer shows one line for each stored line.
    session.shown_lines.replace(
        shaped["pseudocode"]
            .as_str()
            .map(|text| ShownLines::each(text.split_terminator('\n').count())),
    );
    if let Some(named) = named {
        named.apply(session, &mut shaped);
    }
    let facts = facts.unwrap_or_default();
    let mut private_slots = Vec::new();
    let mut calls = Default::default();
    let mut functions = Default::default();
    if let Some(page) = &mut page {
        page.typed = shaped["types"]["partial"].as_str().map(str::to_owned);
        page.partial &= shaped["types"]["settled"] != true;
    }
    if let Some(page) = page {
        if view.quiet {
            (private_slots, calls, functions) =
                page.apply(session, &mut shaped, view.readable, &facts);
        } else if view.partial_line {
            page.head(session, &mut shaped);
        }
    }
    // An export prints its rows line for line, and declares them itself.
    if !view.rows {
        declare_frame_variables(session, &mut shaped);
    }
    if view.readable {
        let quiet = shaped["pseudocode"].as_str().map(str::to_owned);
        let stack =
            session.with_entry_shown(facts.stack, shaped["pseudocode"].as_str().into_iter());
        let joined = crate::decompile::guesses::apply_answer_framed(
            &mut shaped,
            stack.as_ref(),
            convention,
            &private_slots,
            &session.local_names.borrow(),
            calls,
            functions,
        );
        let locals = session.local_names.borrow();
        if !locals.named.is_empty()
            && crate::decompile::guesses::is_whole(&shaped)
            && let Some(text) = shaped["pseudocode"].as_str()
        {
            let mut lines: Vec<String> = text.split_terminator('\n').map(str::to_owned).collect();
            let rows = crate::types::register_locals::rename(&mut lines, &locals, &joined);
            if !rows.is_empty() {
                let end = if text.ends_with('\n') { "\n" } else { "" };
                shaped["pseudocode"] = json!(lines.join("\n") + end);
                shaped["names"]["debug_info"] = json!(rows);
            }
        }
        if let (Some(quiet), Some(text)) = (quiet, shaped["pseudocode"].as_str()) {
            note_rewritten(session, &quiet, text);
        }
    }
    if let Some(marked) = marked
        && let Some(before) = shaped["pseudocode"].as_str().map(str::to_owned)
        && let Some(after) = marked.apply(session, &before)
        && before != after
    {
        note_rewritten(session, &before, &after);
        shaped["pseudocode"] = json!(after);
    }
    if view.annotations && !view.rows {
        say_open_reviews(session, &mut shaped);
        say_stale_variables(&session.shown_lines, &mut shaped);
    }
    shaped
}

/// Cut the answer of a function presented whole to the page its call asked
/// for ([`Session::asked_page`]). Called when every layer that writes the text
/// has, so that all pages of a function are parts of one text. A whole
/// function whose stored text, and that text with its names and types, fit
/// the bytes asked for is not cut.
pub fn cut_page(session: &Session<'_>, answer: &mut Value) {
    let Some(asked) = session.asked_page.borrow_mut().take() else {
        return;
    };
    if asked.offset == 0 && asked.end.is_none() && !asked.grown {
        return;
    }
    let Some(line_count) = answer["decompilation"]["line_count"]
        .as_u64()
        .and_then(|count| usize::try_from(count).ok())
    else {
        return;
    };
    let next = if let Some(rows) = answer.get_mut("lines").and_then(Value::as_array_mut) {
        // One row for each stored line.
        let end = asked.end.unwrap_or(line_count);
        rows.truncate(end);
        rows.drain(..asked.offset.min(rows.len()));
        (end < line_count).then_some(end)
    } else if let Some(text) = answer["pseudocode"].as_str() {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let bytes: Vec<usize> = lines.iter().map(|line| line.len()).collect();
        let mut shown = session.shown_lines.borrow_mut();
        let shown = shown.get_or_insert_with(|| ShownLines::each(line_count));
        if shown.read(lines.len(), Some(line_count)).is_none() {
            shown.rewritten(&[], &lines);
        }
        let (page, next) = shown.page(asked.offset, asked.max_bytes, &bytes);
        shown.cut_to(
            page.clone(),
            asked.offset,
            next.unwrap_or(line_count) - asked.offset,
        );
        let text = lines[page].concat();
        answer["pseudocode"] = json!(text);
        next
    } else {
        return;
    };
    if asked.offset > 0 {
        answer["offset"] = json!(asked.offset);
        if let Some(answer) = answer.as_object_mut() {
            answer.remove("partial_line");
        }
        say_stale_variables(&session.shown_lines, answer);
    }
    if answer.get("lines_returned").is_some() {
        answer["lines_returned"] = json!(next.unwrap_or(line_count) - asked.offset);
    }
    answer["complete_text"] = json!(asked.offset == 0 && next.is_none());
    if let Some(next) = next {
        answer["next_offset"] = json!(next);
        let mut call = asked.next_call;
        if call.is_object() {
            call["arguments"]["offset"] = json!(next);
            answer["next_call"] = call;
        }
        if answer.get("next").is_some() {
            answer["next"] = json!(onecall::MORE_LINES);
        }
    }
}

/// Say at the start of every page of a function's text which of its variables
/// have a name or a type that is not applied: one line for those saved on a
/// text that differs, one for those whose text cannot be read.
fn say_stale_variables(shown: &RefCell<Option<ShownLines>>, shaped: &mut Value) {
    let stale = shaped["annotations"]["stale_variables"].clone();
    let Some(rows) = stale["saved"].as_array() else {
        return;
    };
    let function = stale["function"].as_str().unwrap_or("this function");
    // The line put on last is the first.
    for why in [NOT_READABLE, DIFFERS] {
        let Some(count) = stale[why].as_u64().filter(|count| *count > 0) else {
            continue;
        };
        let mut parts: Vec<String> = rows
            .iter()
            .filter(|row| row["text"] == why)
            .take(MAX_NAMED_STALE)
            .map(|row| {
                let text = |field: &str| {
                    let (text, _) = shown_comment(row[field].as_str()?);
                    Some(text)
                };
                let saved: Vec<String> = [("name", text("name")), ("type", text("type"))]
                    .into_iter()
                    .filter_map(|(field, text)| Some(format!("{field} {}", text?)))
                    .collect();
                let variable = text("variable").unwrap_or_default();
                format!("{variable} ({})", saved.join(", "))
            })
            .collect();
        let more = count.saturating_sub(parts.len() as u64);
        if more > 0 {
            parts.push(format!("{more} more"));
        }
        let reason = if why == DIFFERS {
            format!("saved on a text of {function} that differs from this one")
        } else {
            format!("the text of {function} it was saved on cannot be read in this store")
        };
        say_first(
            shown,
            shaped,
            &format!("// not applied, {reason}: {}", parts.join(", ")),
        );
    }
}

/// Note a change to the lines of the text shown.
fn shown_lines(shown: &RefCell<Option<ShownLines>>, change: impl FnOnce(&mut ShownLines)) {
    if let Some(lines) = shown.borrow_mut().as_mut() {
        change(lines);
    }
}

/// Note that a layer made the text `after` of `before`, without saying which
/// lines it changed. Only a text that may be cut needs them.
fn note_rewritten(session: &Session<'_>, before: &str, after: &str) {
    if session.asked_page.borrow().is_none() {
        session.shown_lines.replace(None);
    } else if before != after {
        shown_lines(&session.shown_lines, |lines| {
            lines.rewritten(
                &before.split_terminator('\n').collect::<Vec<_>>(),
                &after.split_terminator('\n').collect::<Vec<_>>(),
            );
        });
    }
}

/// Put `line` at the start of the text shown.
fn say_first(shown: &RefCell<Option<ShownLines>>, shaped: &mut Value, line: &str) {
    if let Some(text) = shaped["pseudocode"].as_str() {
        // The `// partial:` line stays the first.
        let at = if text.starts_with("// partial:") {
            text.find('\n').map_or(text.len(), |at| at + 1)
        } else {
            0
        };
        let (head, rest) = text.split_at(at);
        shaped["pseudocode"] = json!(format!("{head}{line}\n{rest}"));
        shown_lines(shown, |lines| lines.insert(usize::from(at > 0), 1));
    }
}

/// Say in the answer of a function, and at the start of its text, that a
/// carry left entries about it to check (see [`super::review`]).
fn say_open_reviews(session: &Session<'_>, shaped: &mut Value) {
    if !shaped["pseudocode"].is_string() && !shaped["lines"].is_array() {
        return;
    }
    let Some((line, review)) = shaped
        .get("address")
        .and_then(parse_hex)
        .zip(super::load(session.root, session.binary_id).ok())
        .and_then(|(address, set)| super::review::of_function(&set, address))
    else {
        return;
    };
    shaped["review"] = review;
    if shaped["offset"].as_u64().unwrap_or(0) == 0 {
        say_first(&session.shown_lines, shaped, &line);
    }
}

/// Leave out of a whole text under loaded types the structures of the
/// function whose every use the types name otherwise
/// (`crate::classes::fields::HIDDEN_LINE`).
fn leave_out_structures(shaped: &mut Value) {
    if !shaped["types"].is_object() || !crate::decompile::guesses::is_whole(shaped) {
        return;
    }
    let Some(text) = shaped["pseudocode"].as_str() else {
        return;
    };
    if !text.starts_with("struct s_") {
        return;
    }
    let lines: Vec<&str> = text.split_terminator('\n').collect();
    let count = crate::decompile::emit_text::type_definition_lines(&lines);
    let mut lines: Vec<String> = lines.into_iter().map(str::to_owned).collect();
    if crate::classes::fields::hide_unused_structures(&mut lines, count, &mut BTreeSet::new()) > 0 {
        shaped["pseudocode"] = json!(lines.join("\n") + "\n");
    }
}

/// Declare in a whole text under loaded types the frame slots the types name.
fn declare_frame_variables(session: &Session<'_>, shaped: &mut Value) {
    if !crate::decompile::guesses::is_whole(shaped) {
        return;
    }
    let (Some(variables), Some(text)) = (
        shaped["types"]["frame_variables"].as_object(),
        shaped["pseudocode"].as_str(),
    ) else {
        return;
    };
    let mut lines: Vec<String> = text.split_terminator('\n').map(str::to_owned).collect();
    let (at, count) = declare_in(&mut lines, variables);
    shown_lines(&session.shown_lines, |lines| lines.insert(at, count));
    shaped["pseudocode"] = json!(lines.join("\n") + "\n");
}

/// Declare those of `variables` (`types.frame_variables`: name, declaration)
/// that the whole text `lines` names, after its function's header. Returns
/// the line they start at and how many there are.
pub(crate) fn declare_in(
    lines: &mut Vec<String>,
    variables: &serde_json::Map<String, Value>,
) -> (usize, usize) {
    let mut code = lines.iter().enumerate();
    let mut definition = false;
    let header = code.find(|(_, line)| {
        definition |= line.starts_with("struct ") && !line.contains('(');
        let opens =
            !definition && !line.starts_with("//") && !line.starts_with(' ') && line.ends_with('{');
        definition &= !line.starts_with('}');
        opens
    });
    let Some((header, _)) = header else {
        return (0, 0);
    };
    let mut used: BTreeSet<&str> = BTreeSet::new();
    let mut stated: BTreeSet<&str> = BTreeSet::new();
    for line in &lines[header + 1..] {
        let ranges = super::inferred_names::identifiers(line);
        // `float result;`, which the inferred types name `local_28`.
        let code = line.trim();
        if code.ends_with(';') && !code.contains(['=', '(']) && !code.starts_with("return") {
            stated.extend(ranges.iter().skip(1).map(|range| &line[range.clone()]));
        }
        used.extend(ranges.into_iter().map(|range| &line[range]));
    }
    let declared: Vec<String> = variables
        .iter()
        .filter(|(name, _)| used.contains(name.as_str()) && !stated.contains(name.as_str()))
        .filter_map(|(_, declaration)| Some(format!("    {};", declaration.as_str()?)))
        .collect();
    let count = declared.len();
    lines.splice(header + 1..header + 1, declared);
    (header + 1, count)
}

/// Make the continuation of a decompile answer ask for the verbose text
/// again.
pub fn continue_verbose(answer: &mut Value) {
    if answer["next_call"]["tool"] == "decompile"
        && let Some(arguments) = answer["next_call"]["arguments"].as_object_mut()
    {
        arguments.insert("verbose".into(), json!(true));
    }
}

/// The stored page a decompile answer's text shows, for its quiet view and
/// the `// partial:` line every view starts with.
struct QuietPage {
    entry: u64,
    artifact: String,
    offset: usize,
    partial: bool,
    /// Why the text is partial under the types applied, where the stored
    /// text is complete.
    typed: Option<String>,
}

impl QuietPage {
    fn of(answer: &Value) -> Option<Self> {
        if !answer["pseudocode"].is_string() && !answer["lines"].is_array() {
            return None;
        }
        Some(Self {
            entry: answer.get("address").and_then(parse_hex)?,
            artifact: answer["decompilation"]["artifact_id"].as_str()?.to_owned(),
            offset: answer["offset"].as_u64().unwrap_or(0) as usize,
            partial: answer["decompilation"]["status"] == "partial",
            typed: None,
        })
    }

    /// The `// partial:` line of the first page of a partial
    /// decompilation: its first reason, where it is, and how many more.
    fn partial_line(&self, session: &Session<'_>) -> Option<String> {
        if self.offset != 0 {
            return None;
        }
        if !self.partial {
            return self.typed.as_ref().map(|reason| typed_partial_line(reason));
        }
        let page = crate::decomp_store::read_diagnostic_page(
            session.root,
            session.binary_id,
            self.entry,
            &self.artifact,
            0,
            1,
        )
        .ok()?;
        let first = page.unknowns.first()?;
        let more = (page.unknown_count + page.omitted_unknowns).saturating_sub(1);
        Some(quiet::partial_line(first, more))
    }

    /// Start the shaped answer's text (every comment kept) with the
    /// `// partial:` line, as the quiet view does: the text says why it is
    /// partial in every view. An answer with evidence lines (`lines`, one
    /// row per stored line) carries it as `partial_line` beside them.
    fn head(self, session: &Session<'_>, shaped: &mut Value) {
        if let Some(text) = shaped["pseudocode"].as_str() {
            if let Some(line) = self.partial_line(session) {
                shaped["pseudocode"] = json!(format!("{line}\n{text}"));
                shown_lines(&session.shown_lines, |lines| lines.insert(0, 1));
            }
        } else if shaped["lines"].is_array()
            && let Some(line) = self.partial_line(session)
        {
            shaped["partial_line"] = json!(line);
        }
    }

    /// Replace the shaped answer's text by its quiet view: line by line
    /// against the stored lines it shows (every layer keeps one shown line
    /// per stored line), with the `// partial:` line first on the first
    /// page of a partial decompilation. Paging still counts stored lines.
    /// A text that does not line up with the stored page is left as it is.
    /// The `readable` view of a whole text leaves private stores out too
    /// (`crate::decompile::private_stores`); returns their slots, which
    /// calls are alike by the function's graph, `facts`, and which callees are
    /// functions.
    fn apply(
        self,
        session: &Session<'_>,
        shaped: &mut Value,
        readable: bool,
        facts: &crate::decompile::stack_floor::GraphFacts,
    ) -> (
        Vec<i64>,
        crate::decompile::call_pads::Calls,
        BTreeSet<String>,
    ) {
        let mut calls = Default::default();
        let mut functions = BTreeSet::new();
        let whole = crate::decompile::guesses::is_whole(shaped);
        let Some(text) = shaped["pseudocode"].as_str() else {
            self.head(session, shaped);
            return Default::default();
        };
        let shown: Vec<&str> = text.split_terminator('\n').collect();
        if shown.is_empty() {
            return Default::default();
        }
        let Ok(lines) = onecall::answer_lines(
            session.root,
            session.binary_id,
            Some(session),
            self.entry,
            &self.artifact,
            self.offset,
            shown.len(),
        ) else {
            return Default::default();
        };
        if lines.len() != shown.len() {
            return Default::default();
        }
        if readable && whole {
            calls = crate::decompile::call_pads::stored_calls(
                session.root,
                session.binary_id,
                self.entry,
                &self.artifact,
                facts,
                &lines,
                &|at| shown.get(at).map(|&line| line.to_owned()),
            );
            functions = crate::decompile::call_pads::functions(&lines, &|at| {
                shown.get(at).map(|&line| line.to_owned())
            });
        }
        let mut out = String::with_capacity(text.len());
        let partial = self.partial_line(session);
        if let Some(line) = &partial {
            out.push_str(line);
            out.push('\n');
        }
        let projected: Vec<Option<String>> = lines
            .iter()
            .zip(shown)
            .map(|(line, shown)| quiet::project(line, shown))
            .collect();
        shown_lines(&session.shown_lines, |lines| {
            lines.retain(|at| projected[at].is_some());
            lines.insert(0, usize::from(partial.is_some()));
        });
        let (projected, slots) = if readable && whole {
            let before: Vec<String> = projected.iter().flatten().cloned().collect();
            let shown = crate::decompile::private_stores::leave_out(
                &lines,
                projected,
                &|store, register, offset| session.saves_register(store, register, offset),
            );
            // The `// partial:` line stays in front.
            let texts = |lines: &[String]| -> String {
                (partial.iter().chain(lines))
                    .flat_map(|line| [line.as_str(), "\n"])
                    .collect()
            };
            note_rewritten(session, &texts(&before), &texts(&shown.lines));
            (shown.lines, shown.slots)
        } else {
            (projected.into_iter().flatten().collect(), Vec::new())
        };
        for line in projected {
            out.push_str(&line);
            out.push('\n');
        }
        shaped["pseudocode"] = json!(out);
        (slots, calls, functions)
    }
}

/// The stored page a decompile answer's text shows, for the inferred
/// variable names.
#[derive(Debug)]
pub(crate) struct NamesPage {
    pub(crate) entry: u64,
    artifact: String,
    offset: usize,
    line_count: usize,
    library_types: Option<Value>,
    graph: Option<String>,
}

/// The types of the locals the values of a text's lines may be.
#[derive(Debug)]
pub(crate) struct HeldLines {
    /// By the number of the line that gives a variable the value
    /// ([`crate::types::register_locals::held`]).
    types: BTreeMap<usize, Vec<Value>>,
    /// Those of the function's locals that are not in registers: a value no
    /// register has as a local may be one of them.
    elsewhere: Vec<Value>,
}

impl HeldLines {
    pub(crate) fn of(&self, line: usize) -> crate::types::flow::LocalsHeld {
        use crate::types::flow::LocalsHeld;
        match self.types.get(&line) {
            None => LocalsHeld::Unknown,
            Some(types) if types.is_empty() => LocalsHeld::Types(self.elsewhere.clone()),
            Some(types) => LocalsHeld::Types(types.clone()),
        }
    }
}

/// Whether the functions of a PDB are loaded for the image.
pub(crate) fn has_pdb(session: &Session<'_>) -> bool {
    use crate::types::store;
    super::load(session.root, session.binary_id).is_ok_and(|set| {
        (set.kind(store::DEBUG_FILE))
            .any(|(_, file)| file.value["format"] == "pdb" && file.value["types_only"] != true)
    })
}

impl NamesPage {
    fn of(answer: &Value) -> Option<Self> {
        answer["pseudocode"].as_str()?;
        Self::of_lines(answer)
    }

    /// Also of an answer that gives the lines one by one.
    fn of_lines(answer: &Value) -> Option<Self> {
        Some(Self {
            entry: answer.get("address").and_then(parse_hex)?,
            artifact: answer["decompilation"]["artifact_id"].as_str()?.to_owned(),
            offset: answer["offset"].as_u64().unwrap_or(0) as usize,
            line_count: answer["decompilation"]["line_count"].as_u64()? as usize,
            library_types: answer["decompilation"].get("library_types").cloned(),
            graph: (answer["graph"]["artifact_id"].as_str())
                .or_else(|| answer["decompilation"]["graph_artifact_id"].as_str())
                .map(str::to_owned),
        })
    }

    /// `stored` for the types of the whole text `lines`, which is this one's.
    fn shown_in<'s>(
        self,
        mut stored: crate::types::flow::Stored<'s>,
        session: &Session<'_>,
        set: &AnnotationSet,
        lines: &[SourceLine],
    ) -> crate::types::flow::Stored<'s> {
        let locals = self.locals(session, set, lines).unwrap_or_default();
        stored.locals = locals.types;
        stored.shown = Some(self);
        stored
    }

    /// The variables of the whole stored text `lines` the PDB has as locals,
    /// for the readable view with types.
    fn locals(
        &self,
        session: &Session<'_>,
        set: &AnnotationSet,
        lines: &[SourceLine],
    ) -> Option<crate::types::register_locals::Names> {
        if !(session.readable_shown.get()
            && session.types_shown.get()
            && session.given_way.borrow().is_none())
        {
            return None;
        }
        if let Some((entry, artifact, names)) = &*session.planned_locals.borrow()
            && (*entry, artifact) == (self.entry, &self.artifact)
        {
            return Some(names.clone());
        }
        let signature = set.get(
            crate::types::store::SIGNATURE,
            &super::address_key(self.entry),
        )?;
        let signature = crate::types::store::unpack(&signature.value);
        let registers = signature.get("registers")?;
        (registers.as_array()?.iter())
            .any(|local| local["parameter"] != true && local.get("in").is_none())
            .then_some(())?;
        let names = self.planned(session, registers, lines)?;
        let planned = (self.entry, self.artifact.clone(), names.clone());
        session.planned_locals.replace(Some(planned));
        Some(names)
    }

    /// What a PDB has of the values the lines of the text give, where it has
    /// the function, or the one this is a part of.
    pub(crate) fn held(&self, session: &Session<'_>) -> Option<HeldLines> {
        use crate::types::store;
        let set = super::load(session.root, session.binary_id).ok()?;
        let key = super::address_key(self.entry);
        let (low, saved) = match set.get(store::SIGNATURE, &key) {
            Some(saved) => (self.entry, saved),
            None => {
                let (before, saved) = set.before(store::SIGNATURE, &key)?;
                (super::parse_address_key(before)?, saved)
            }
        };
        let record = store::unpack(&saved.value);
        let bytes = record["code_bytes"].as_u64()?;
        if !(low..low.checked_add(bytes)?).contains(&self.entry) {
            return None;
        }
        let lines = onecall::answer_lines(
            session.root,
            session.binary_id,
            Some(session),
            self.entry,
            &self.artifact,
            0,
            self.line_count,
        )
        .ok()?;
        let (provenance, graph) = self.code(session)?;
        let none = json!([]);
        let registers = record.get("registers").unwrap_or(&none);
        let types =
            crate::types::register_locals::held(low, registers, &lines, &provenance, &graph)?;
        let elsewhere = record["elsewhere"].as_array().cloned().unwrap_or_default();
        Some(HeldLines { types, elsewhere })
    }

    /// See [`Self::locals`]: `registers` is what is stored of the PDB's.
    fn planned(
        &self,
        session: &Session<'_>,
        registers: &Value,
        lines: &[SourceLine],
    ) -> Option<crate::types::register_locals::Names> {
        let (provenance, graph) = self.code(session)?;
        Some(crate::types::register_locals::plan(
            self.entry,
            registers,
            lines,
            &provenance,
            &graph,
        ))
    }

    /// The code of the text.
    fn code(
        &self,
        session: &Session<'_>,
    ) -> Option<(
        crate::decompile::provenance::Provenance,
        crate::analysis::FunctionGraph,
    )> {
        let provenance = crate::decomp_store::read_provenance_for_evidence(
            session.root,
            session.binary_id,
            self.entry,
            &self.artifact,
            16 << 20,
        )
        .ok()??;
        let graph = match &self.graph {
            Some(graph) => graph.clone(),
            None => {
                let page = crate::decomp_store::read_decompilation_page(
                    session.root,
                    session.binary_id,
                    self.entry,
                    &self.artifact,
                    0,
                    1,
                );
                page.ok()?.artifact.graph_artifact_id
            }
        };
        let (graph, _) = crate::store::load_function_graph(
            session.root,
            session.binary_id,
            self.entry,
            Some(&graph),
            100_000,
            10_000,
        )
        .ok()?;
        Some((provenance, graph))
    }

    /// Show the inferred names in the shaped answer's text, line by line
    /// against the stored lines it shows. Names come from the whole
    /// function, so every page shows the same ones. A text that does not
    /// line up with the stored page is left as it is.
    fn apply(self, session: &Session<'_>, shaped: &mut Value) {
        use super::inferred_names;
        let Some(text) = shaped["pseudocode"].as_str() else {
            return;
        };
        let shown: Vec<&str> = text.split_terminator('\n').collect();
        if shown.is_empty() || self.line_count == 0 {
            return;
        }
        let Ok(all) = onecall::answer_lines(
            session.root,
            session.binary_id,
            Some(session),
            self.entry,
            &self.artifact,
            0,
            self.line_count,
        ) else {
            return;
        };
        let Some(page) = all.get(self.offset..self.offset + shown.len()) else {
            return;
        };
        let types = match self.library_types.clone() {
            Some(value) => serde_json::from_value(value).ok(),
            None => crate::decomp_store::read_decompilation_page(
                session.root,
                session.binary_id,
                self.entry,
                &self.artifact,
                0,
                1,
            )
            .ok()
            .and_then(|page| page.artifact.library_types),
        };
        let family = session
            .stored_function_index()
            .ok()
            .flatten()
            .and_then(|index| crate::decompile::protos::Family::for_format(&index.header.format));
        let set = super::load(session.root, session.binary_id).ok();
        let entry = self.entry;
        let locals = (set.as_ref())
            .and_then(|set| self.locals(session, set, &all))
            .unwrap_or_default();
        session.local_names.replace(locals.clone());
        let excluded = |identifier: &str| {
            locals.named.iter().any(|local| local.was == identifier)
                || set.as_ref().is_some_and(|set| {
                    set.get(VARIABLE_NAME, &variable_key(entry, identifier))
                        .is_some()
                })
        };
        let prefix = format!("0x{entry:x}/");
        let taken = |name: &str| {
            locals.own.contains(name)
                || set.as_ref().is_some_and(|set| {
                    set.named(name).is_some()
                        || set
                            .prefixed(VARIABLE_NAME, &prefix)
                            .any(|(_, entry)| entry.value["name"].as_str() == Some(name))
                })
                || shown.iter().any(|line| {
                    inferred_names::identifiers(line)
                        .into_iter()
                        .any(|range| &line[range] == name)
                })
        };
        if std::env::var_os("ZWORD_NAMES_DEBUG").is_some() {
            eprintln!(
                "{family:?} {}",
                serde_json::to_string(&types).unwrap_or_default()
            );
        }
        let mut names = inferred_names::infer(&all, family, types.as_ref(), &excluded, &taken);
        // A name the PDB has for a local is no other variable's, nor is that
        // name with a number.
        names.retain(|inferred| {
            let stem = (inferred.name)
                .rsplit_once('_')
                .filter(|(_, number)| number.bytes().all(|byte| byte.is_ascii_digit()))
                .map_or(inferred.name.as_str(), |(stem, _)| stem);
            !locals.own.contains(stem)
        });
        if names.is_empty() {
            return;
        }
        let (texts, applied) = inferred_names::rename_page(page, &shown, &names);
        if applied.is_empty() {
            return;
        }
        let mut out = String::with_capacity(text.len() + 64);
        for line in &texts {
            out.push_str(line);
            out.push('\n');
        }
        shaped["pseudocode"] = json!(out);
        shaped["names"] = inferred_names::summary(&applied);
    }
}

fn finish_inner(
    root: &Path,
    binary_id: &str,
    session: Option<&Session<'_>>,
    answer: Value,
    types: bool,
    shape: impl FnOnce(Value) -> Value,
) -> Value {
    // Library names from applied signatures are shown in the same pass.
    let (library, library_error) = match libsig::present::load(root, binary_id) {
        Ok(library) => (library, None),
        Err(error) => (None, Some(error)),
    };
    let set = match super::load(root, binary_id) {
        Ok(set) => set,
        Err(error) => {
            let mut shaped = shape(answer);
            if shaped.is_object() {
                shaped["annotations"] = json!({
                    "status": "failed",
                    "applied": false,
                    "message": format!("{error:#}"),
                    "note": "The saved annotations could not be read, so none are shown. The rest of the answer is unaffected.",
                });
            }
            return shaped;
        }
    };
    if !answer.is_object() || (set.is_empty() && library.is_none()) {
        let mut shaped = shape(answer);
        if let Some(error) = library_error
            && shaped.is_object()
        {
            shaped["library_signatures"] = json!({
                "status": "failed",
                "applied": false,
                "message": error,
                "note": "The applied library signatures could not be read, so no library name is shown. The rest of the answer is unaffected.",
            });
        }
        return shaped;
    }
    let library = library.as_deref();
    let mut answer = answer;
    let mut summary = Summary::default();
    if let Err(error) = rewrite_decompilation(
        root,
        binary_id,
        session,
        &set,
        library,
        &mut answer,
        types,
        &mut summary,
    ) {
        summary.error = Some(format!("{error:#}"));
    }
    if let Some(session) = session
        && let Some(asked) = session.asked_page.borrow_mut().as_mut()
    {
        asked.grown = answer["pseudocode"]
            .as_str()
            .is_some_and(|text| text.len() > asked.max_bytes);
    }
    let subject = answer.get("address").and_then(parse_hex);
    let carried: Vec<(&str, Value)> = CARRIED
        .iter()
        .filter_map(|key| Some((*key, answer.get(*key)?.clone())))
        .collect();
    let relations = ["callees", "callers"].into_iter().find_map(|direction| {
        answer.get(direction)?.as_array()?;
        let subject = parse_hex(&answer["subject"]["function"]["address"])?;
        let stated =
            super::call_targets::of_relations(session?, &set, subject, direction == "callees")?;
        Some((format!("stated_{direction}"), stated))
    });
    let mut shaped = shape(answer);
    if !shaped.is_object() {
        return shaped;
    }
    if let Some((key, stated)) = relations {
        shaped[key] = stated;
    }
    for (key, value) in carried {
        if shaped.get(key).is_none() {
            shaped[key] = value;
        }
    }
    let mut rows = 0;
    let mut library_rows = 0;
    if let Some(object) = shaped.as_object_mut() {
        for (key, value) in object.iter_mut() {
            if key != "input" && key != "retry" {
                rows += annotate_rows(&set, value, 0);
                if let Some(library) = library {
                    library_rows += mark_library_rows(library, value, 0);
                }
            }
        }
    }
    if let Some(library) = library {
        let mut out = json!({
            "applied": true,
            "revision": library.revision(),
            "rows_marked": library_rows,
        });
        if let Some(address) = subject
            && !has_table_name(&shaped)
            && let Some(found) = libsig::present::row_match(library, address)
        {
            out["function"] = Value::Object(found);
        } else if let Some(address) = subject
            && !has_table_name(&shaped)
            && let Some(found) = libsig::present::row_resemblance(library, address)
        {
            out["resembles"] = Value::Object(found);
        }
        if summary.library_substitutions > 0 {
            out["substitution_count"] = json!(summary.library_substitutions);
            out["substitutions"] = json!(summary.library_seen);
        }
        out["note"] = json!(libsig::present::NOTE);
        shaped["library_signatures"] = out;
    }
    if set.is_empty() {
        if let Some(error) = summary.error {
            shaped["library_signatures"]["status"] = json!("partial");
            shaped["library_signatures"]["message"] = json!(error);
        }
        return shaped;
    }
    let mut out = json!({
        "applied": true,
        "revision": set.revision(),
        "rows_annotated": rows,
    });
    if let Some(address) = subject
        && let Some(annotation) = annotation_of(&set, address)
    {
        out["function"] = Value::Object(annotation);
    }
    if summary.substitution_count > 0 {
        out["substitution_count"] = json!(summary.substitution_count);
        out["substitutions"] = json!(summary.substitutions);
        if summary.substitution_count > summary.substitutions.len() {
            out["substitutions_note"] = json!("Each distinct substitution is listed once.");
        }
    }
    if summary.comments_shown > 0 {
        out["comments_shown"] = json!(summary.comments_shown);
    }
    if let Some(targets) = summary.call_targets {
        out["call_targets"] = targets;
    }
    if !summary.stale.is_empty() {
        let of = |why: &str| summary.stale.keys().filter(|(of, _)| *of == why).count();
        let variables: BTreeSet<&String> = summary.stale.keys().map(|(_, name)| name).collect();
        out["stale_variables"] = json!({
            "count": variables.len(),
            DIFFERS: of(DIFFERS),
            NOT_READABLE: of(NOT_READABLE),
            "function": subject.map(hex),
            "identifiers": variables.iter().take(MAX_LISTED_STALE).collect::<Vec<_>>(),
            "saved": summary
                .stale
                .iter()
                .take(MAX_LISTED_STALE)
                .map(|((why, variable), saved)| {
                    let mut row = saved.clone();
                    row.insert("variable".into(), json!(variable));
                    row.insert("text".into(), json!(why));
                    row
                })
                .collect::<Vec<_>>(),
            "note": "These names and types were set on another decompilation artifact of this function and are not applied: its text differs from this one (differs), or cannot be read in this store (not_readable), so a variable of the same identifier can be another one here. Set them again on the variables of this text.",
        });
    }
    if summary.tokens_missing {
        out["tokens"] = json!(
            "absent: this decompilation has no token spans, so names in the pseudocode are not replaced; comments are shown"
        );
    }
    if let Some(error) = summary.error {
        out["status"] = json!("partial");
        out["message"] = json!(error);
    }
    out["note"] = json!(NOTE);
    if let Some(imports) = imports_of(&set) {
        out["imports"] = imports;
    }
    shaped["annotations"] = out;
    if let Some(types) = summary.types {
        shaped["types"] = types;
    } else if !types && shaped.get("pseudocode").is_some() && crate::types::present::has_types(&set)
    {
        shaped["types"] =
            json!({"applied": false, "note": "Saved types are not applied (types false)."});
    }
    shaped
}

/// The annotation of one address, as a row shows it.
fn annotation_of(set: &AnnotationSet, address: u64) -> Option<Map<String, Value>> {
    let mut annotation = Map::new();
    let named = if let Some(name) = set.function_name(address) {
        annotation.insert("name".into(), json!(name));
        annotation.insert("name_kind".into(), json!(FUNCTION_NAME));
        Some(FUNCTION_NAME)
    } else if let Some(name) = set.global_name(address) {
        annotation.insert("name".into(), json!(name));
        annotation.insert("name_kind".into(), json!(GLOBAL_NAME));
        Some(GLOBAL_NAME)
    } else {
        None
    };
    if let Some(kind) = named
        && let Some(origin) = import_origin(set, kind, address)
    {
        annotation.insert("name_source".into(), json!("imported"));
        annotation.insert("name_origin".into(), origin);
    }
    for kind in [FUNCTION_COMMENT, ADDRESS_COMMENT] {
        if let Some(comment) = set.comment(kind, address) {
            let (text, cut) = shown_comment(comment);
            annotation.insert("comment".into(), json!(text));
            annotation.insert("comment_kind".into(), json!(kind));
            if cut {
                annotation.insert("comment_truncated".into(), json!(true));
            }
            if let Some(origin) = import_origin(set, kind, address) {
                annotation.insert("comment_source".into(), json!("imported"));
                annotation.insert("comment_origin".into(), origin);
            }
            break;
        }
    }
    (!annotation.is_empty()).then_some(annotation)
}

/// Whether the answer's own function row has a name from a table.
fn has_table_name(answer: &Value) -> bool {
    answer.get("named_by").is_some()
        || answer["function"].get("named_by").is_some()
        || answer["subject"].get("named_by").is_some()
}

/// Add `library_match` to every object below `value` whose address a shown
/// library signature names and whose name no table gives.
fn mark_library_rows(library: &Applied, value: &mut Value, depth: usize) -> usize {
    if depth > MAX_DEPTH {
        return 0;
    }
    match value {
        Value::Array(items) => items
            .iter_mut()
            .map(|item| mark_library_rows(library, item, depth + 1))
            .sum(),
        Value::Object(object) => {
            let mut count = 0;
            // Rows that already are library names (library_match,
            // signature_matches) are not marked again.
            let own =
                |key: &str| object.get(key).and_then(Value::as_str) == Some(libsig::present::KIND);
            if object.get("named_by").is_none()
                && object.get("source").and_then(Value::as_str) != Some("annotation")
                && !own("source")
                && !own("name_inferred_from")
                && let Some(address) = object.get("address").and_then(parse_hex)
                && let Some(found) = libsig::present::row_match(library, address)
            {
                object.insert("library_match".into(), Value::Object(found));
                count += 1;
            }
            for (key, child) in object.iter_mut() {
                if matches!(child, Value::Object(_) | Value::Array(_))
                    && key != "annotation"
                    && key != "library_match"
                    && key != "source_annotation"
                {
                    count += mark_library_rows(library, child, depth + 1);
                }
            }
            count
        }
        _ => 0,
    }
}

/// Add `annotation` to every object below `value` whose address the set
/// annotates. Returns the number of objects annotated.
fn annotate_rows(set: &AnnotationSet, value: &mut Value, depth: usize) -> usize {
    if depth > MAX_DEPTH {
        return 0;
    }
    match value {
        Value::Array(items) => items
            .iter_mut()
            .map(|item| annotate_rows(set, item, depth + 1))
            .sum(),
        Value::Object(object) => {
            let mut count = 0;
            if object.get("source").and_then(Value::as_str) != Some("annotation") {
                if let Some(address) = object.get("address").and_then(parse_hex)
                    && let Some(annotation) = annotation_of(set, address)
                {
                    object.insert("annotation".into(), Value::Object(annotation));
                    count += 1;
                }
                if let Some(source) = object.get("source").and_then(parse_hex)
                    && let Some(comment) = set.comment(ADDRESS_COMMENT, source)
                {
                    let (text, cut) = shown_comment(comment);
                    let mut annotation = json!({"comment": text});
                    if cut {
                        annotation["comment_truncated"] = json!(true);
                    }
                    object.insert("source_annotation".into(), annotation);
                    count += 1;
                }
            }
            for (key, child) in object.iter_mut() {
                if matches!(child, Value::Object(_) | Value::Array(_))
                    && key != "annotation"
                    && key != "source_annotation"
                {
                    count += annotate_rows(set, child, depth + 1);
                }
            }
            count
        }
        _ => 0,
    }
}

/// Rewrite the pseudocode of a [`onecall::decompile`] answer.
#[allow(clippy::too_many_arguments)]
pub(super) fn rewrite_decompilation(
    root: &Path,
    binary_id: &str,
    session: Option<&Session<'_>>,
    set: &AnnotationSet,
    library: Option<&Applied>,
    answer: &mut Value,
    types: bool,
    summary: &mut Summary,
) -> Result<()> {
    let Some(artifact) = answer["decompilation"]["artifact_id"]
        .as_str()
        .map(str::to_owned)
    else {
        return Ok(());
    };
    let Some(entry) = answer.get("address").and_then(parse_hex) else {
        return Ok(());
    };
    let evidence = answer["lines"].is_array();
    if !evidence && !answer["pseudocode"].is_string() {
        return Ok(());
    }
    let prefix = format!("0x{entry:x}/");
    for kind in [VARIABLE_NAME, crate::types::store::VARIABLE] {
        if kind != VARIABLE_NAME && !types {
            continue;
        }
        for (key, saved) in set.prefixed(kind, &prefix) {
            let value = &saved.value;
            let why = match set.pinned_text_is(entry, &value["pin"], &artifact) {
                Some(true) => None,
                Some(false) => Some(DIFFERS),
                None => Some(NOT_READABLE),
            };
            if let Some(why) = why {
                let row = (summary.stale)
                    .entry((why, key[prefix.len()..].to_owned()))
                    .or_default();
                for (field, text) in [("name", &value["name"]), ("type", &value["c"])] {
                    if text.is_string() && !row.contains_key(field) {
                        row.insert(field.to_owned(), text.clone());
                    }
                }
            }
        }
    }
    let names = set.kind(FUNCTION_NAME).next().is_some()
        || set.kind(GLOBAL_NAME).next().is_some()
        || library.is_some();
    let variables = set.prefixed(VARIABLE_NAME, &prefix).next().is_some();
    let comments = set.kind(ADDRESS_COMMENT).next().is_some();
    let typed = types && crate::types::present::has_types(set);
    let targets = set.kind(super::CALL_TARGET).next().is_some();
    if !(names || variables || comments || typed || targets) {
        return Ok(());
    }
    // No variable of this function is named: local tokens need no lookup.
    summary.no_variables = !variables;
    let offset = answer["offset"].as_u64().unwrap_or(0) as usize;
    let returned = answer["lines_returned"].as_u64().unwrap_or(0) as usize;
    let line_count = answer["decompilation"]["line_count"]
        .as_u64()
        .map_or(0, |count| count as usize);
    if returned == 0 {
        // A page with no line of the text still says what the text is.
        if typed && line_count > 0 {
            let (unproven, settled) = unproven_under_types(
                root,
                binary_id,
                session,
                set,
                (entry, &artifact, line_count),
                &[],
            );
            if let Some(reason) = unproven {
                lower_status(answer);
                summary.types = Some(json!({"partial": reason}));
            } else if settled_by_types(root, binary_id, session, (entry, &artifact), &settled) {
                raise_status(answer);
                summary.types = Some(json!({"settled": true}));
            }
        }
        return Ok(());
    }
    let lines =
        onecall::answer_lines(root, binary_id, session, entry, &artifact, offset, returned)?;
    ensure!(lines.len() == returned, "the stored pseudocode ended early");
    let lines: &[SourceLine] = &lines;
    if lines.iter().all(|line| line.tokens.is_empty()) {
        summary.tokens_missing = true;
    }
    // The struct-types layer's definitions stand before the function: a
    // page that starts after them reads them for the widths of their
    // fields.
    let definitions = if typed && offset > 0 {
        let leading = onecall::answer_lines(
            root,
            binary_id,
            session,
            entry,
            &artifact,
            0,
            offset.min(MAX_DEFINITION_LINES),
        )?;
        let texts: Vec<&str> = leading.iter().map(|line| line.text.as_str()).collect();
        let count = crate::decompile::emit_text::type_definition_lines(&texts);
        leading[..count].to_vec()
    } else {
        Vec::new()
    };
    // Types travel through the whole function, so every page shows the
    // same ones.
    let whole = if !typed || (offset == 0 && returned >= line_count) {
        None
    } else if line_count <= crate::types::flow::MAX_LINES {
        onecall::answer_lines(root, binary_id, session, entry, &artifact, 0, line_count).ok()
    } else {
        None
    };
    let function: &[SourceLine] = match &whole {
        Some(all) if all.len() == line_count => all,
        Some(_) => &[],
        None if offset == 0 && returned >= line_count => lines,
        None => &[],
    };
    // Other functions' texts and callers, when the answer has a session.
    let stored = (typed && !function.is_empty())
        .then(|| {
            let pointer_bytes = crate::types::store::config_of(set)
                .map_or(8, |(abi, _)| u64::from(abi.pointer_size));
            session.map(|session| {
                let stored = crate::types::flow::Stored::new(session, pointer_bytes);
                match NamesPage::of_lines(answer) {
                    Some(page) => page.shown_in(stored, session, set, function),
                    None => stored,
                }
            })
        })
        .flatten();
    // The class layer's `this` keeps its class: a type carried to it
    // from elsewhere is weaker evidence.
    let held = match (typed && !function.is_empty(), session) {
        (true, Some(session)) => crate::classes::fields::class_register(session, entry, function),
        _ => None,
    };
    let applied = if typed {
        crate::types::present::apply_read(
            answer["decompilation"]["return_type"]["evidence"]
                .as_str()
                .is_some_and(crate::types::present::caller_reads),
            set,
            binary_id,
            entry,
            &artifact,
            lines,
            &definitions,
            function,
            stored
                .as_ref()
                .map(|stored| stored as &dyn crate::types::flow::World),
            held,
        )
    } else {
        None
    };
    if let (Some(session), Some(applied)) = (session, &applied) {
        session
            .one_of
            .replace(Some((entry, applied.one_of.clone())));
    }
    let (stated, targets) = super::call_targets::of_page(
        session,
        set,
        entry,
        (answer["graph"]["artifact_id"].as_str(), &artifact),
        lines,
        (offset, line_count),
    );
    summary.call_targets = targets;
    let mut commented = BTreeSet::new();
    let rewritten: Vec<String> = lines
        .iter()
        .enumerate()
        .map(|(index, line)| {
            let edits = applied
                .as_ref()
                .and_then(|applied| applied.edits.get(index))
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut text = rewrite_line(
                set,
                library,
                entry,
                &artifact,
                line,
                edits,
                &mut commented,
                summary,
            );
            if let Some(stated) = stated.get(&index) {
                text.push_str("  // call target stated: ");
                text.push_str(&stated.join(", "));
            }
            text
        })
        .collect();
    // The types make a value the text shows another one than the code's.
    // The whole function says so, on each of its pages.
    let (unproven, settled) = match &applied {
        Some(applied) if function.len() == lines.len() => (
            applied.unproven,
            [applied.settled.clone(), applied.counted.clone()],
        ),
        Some(_) => unproven_under_types(
            root,
            binary_id,
            session,
            set,
            (entry, &artifact, line_count),
            function,
        ),
        None => Default::default(),
    };
    let settled = unproven.is_none()
        && answer["decompilation"]["status"] == "partial"
        && settled_by_types(root, binary_id, session, (entry, &artifact), &settled);
    if unproven.is_some() {
        lower_status(answer);
    } else if settled {
        raise_status(answer);
    }
    summary.types = applied.map(|applied| {
        let mut types = applied.summary;
        match (unproven, types.as_object_mut()) {
            (Some(reason), Some(types)) => {
                types.insert("partial".into(), json!(reason));
            }
            (None, Some(types)) => {
                types.remove("partial");
                if settled {
                    types.insert("settled".into(), json!(true));
                }
            }
            _ => {}
        }
        if let Some(session) = session {
            types["other_functions"] = crate::classes::fields::other_functions(session);
        }
        types
    });
    if evidence {
        let rows = answer["lines"].as_array_mut().expect("checked above");
        ensure!(
            rows.len() == lines.len(),
            "the answer's lines differ from the stored lines"
        );
        for ((row, line), text) in rows.iter_mut().zip(lines).zip(rewritten) {
            ensure!(
                row["text"].as_str() == Some(line.text.as_str()),
                "the answer's lines differ from the stored lines"
            );
            if text != line.text {
                // Token spans index the stored text, which stays as it is.
                row["annotated_text"] = json!(text);
            }
        }
        return Ok(());
    }
    // The answer's text is the stored lines, each with its newline
    // (compared in place).
    let mut rest = answer["pseudocode"].as_str().unwrap_or("\u{0}");
    let same = lines.iter().all(|line| {
        match rest
            .strip_prefix(line.text.as_str())
            .and_then(|after| after.strip_prefix('\n'))
        {
            Some(after) => {
                rest = after;
                true
            }
            None => false,
        }
    }) && rest.is_empty();
    ensure!(
        same,
        "the answer's pseudocode differs from the stored lines"
    );
    // No line changed: the text is the stored text, which already fit the
    // budget.
    if rewritten
        .iter()
        .zip(lines)
        .all(|(text, line)| *text == line.text)
    {
        return Ok(());
    }
    answer["pseudocode"] = json!(rewritten.join("\n") + "\n");
    Ok(())
}

/// `types::present::Applied::settled` and `counted`.
type Settled = [BTreeMap<u64, usize>; 2];

/// Why the whole text `artifact` of the function at `entry` is not proven
/// under the types of `set`, and the calls whose stack arguments they settle
/// (`types::present::Applied`): `function` holds its lines, or none, and
/// they are read here.
fn unproven_under_types(
    root: &Path,
    binary_id: &str,
    session: Option<&Session<'_>>,
    set: &AnnotationSet,
    (entry, artifact, line_count): (u64, &str, usize),
    function: &[SourceLine],
) -> (Option<&'static str>, Settled) {
    let read = if function.is_empty() {
        onecall::answer_lines(root, binary_id, session, entry, artifact, 0, line_count).ok()
    } else {
        None
    };
    let all: &[SourceLine] = read.as_deref().unwrap_or(function);
    if line_count == 0 || all.len() != line_count {
        return (
            Some(crate::types::present::NOT_READ_WHOLE),
            Settled::default(),
        );
    }
    // Longer texts are shown without what travels between functions.
    let session = session.filter(|_| line_count <= crate::types::flow::MAX_LINES);
    let stored = session.map(|session| {
        let pointer_bytes =
            crate::types::store::config_of(set).map_or(8, |(abi, _)| u64::from(abi.pointer_size));
        let page = NamesPage {
            entry,
            artifact: artifact.to_owned(),
            offset: 0,
            line_count,
            library_types: None,
            graph: None,
        };
        let stored = crate::types::flow::Stored::new(session, pointer_bytes);
        page.shown_in(stored, session, set, all)
    });
    let held =
        session.and_then(|session| crate::classes::fields::class_register(session, entry, all));
    crate::types::present::apply(
        set,
        binary_id,
        entry,
        artifact,
        all,
        &[],
        all,
        stored
            .as_ref()
            .map(|stored| stored as &dyn crate::types::flow::World),
        held,
    )
    .map_or_else(Default::default, |applied| {
        (applied.unproven, [applied.settled, applied.counted])
    })
}

/// Whether the types settle everything the whole text `artifact` of the
/// function at `entry` is partial for: each reason is a stack argument that
/// may be read wider than it was written, at a direct call of a function
/// whose prototype declares it no wider in each call the text prints, or one
/// that may be missing, where each shows as many as the prototype declares
/// (`settled`, [`Settled`]). The code of the call,
/// which the image has to show, says which function that is.
fn settled_by_types(
    root: &Path,
    binary_id: &str,
    session: Option<&Session<'_>>,
    (entry, artifact): (u64, &str),
    settled: &Settled,
) -> bool {
    use crate::decompile::listing::{STACK_ARGUMENT_COUNT, STACK_ARGUMENT_WIDTH};
    if settled.iter().all(BTreeMap::is_empty) {
        return false;
    }
    let Ok(page) = crate::decomp_store::read_diagnostic_page(
        root,
        binary_id,
        entry,
        artifact,
        0,
        crate::decomp_store::MAX_DECOMPILATION_PAGE_LINES,
    ) else {
        return false;
    };
    if page.omitted_unknowns != 0
        || page.unknowns.is_empty()
        || page.unknowns.len() != page.unknown_count
    {
        return false;
    }
    let Some(Ok(Ok((_, image)))) = session.map(Session::kept_image) else {
        return false;
    };
    let mut sites: BTreeSet<(usize, Option<u64>)> = BTreeSet::new();
    for unknown in &page.unknowns {
        let kind = [STACK_ARGUMENT_WIDTH, STACK_ARGUMENT_COUNT]
            .iter()
            .position(|reason| unknown.reason == *reason);
        let Some(kind) = kind else {
            return false;
        };
        sites.insert((kind, unknown.address));
    }
    let mut calls: BTreeMap<(usize, u64), usize> = BTreeMap::new();
    for (kind, site) in sites {
        // call rel32, or jmp rel32
        let target = site.and_then(|site| {
            let code = image.read_code(site, 5).ok()?;
            let (&(0xe8 | 0xe9), relative) = code.split_first()? else {
                return None;
            };
            let relative = i32::from_le_bytes(relative.try_into().ok()?);
            Some(site.wrapping_add(5).wrapping_add_signed(relative.into()))
        });
        let Some(target) = target else {
            return false;
        };
        *calls.entry((kind, target)).or_default() += 1;
    }
    // A call the text does not print was not judged.
    calls.iter().all(|((kind, callee), sites)| {
        (settled[*kind].get(callee)).is_some_and(|printed| sites <= printed)
    })
}

/// Say in a decompile answer that the text it shows is complete, where the
/// types applied to it settle all the stored text is partial for
/// (`types.settled`).
fn raise_status(answer: &mut Value) {
    if answer["decompilation"]["status"] == "partial" {
        for key in ["status", "analysis_status"] {
            if let Some(status) = answer.get_mut(key)
                && *status == "partial"
            {
                *status = json!("complete");
            }
        }
        answer["decompilation"]["status"] = json!("complete");
    }
}

/// Whether the types an answer of [`finish_view`] or [`finish_in`] applied
/// settle all its stored text, whose status is `stored`, is partial for.
pub(crate) fn complete_under_types(
    stored: crate::decompile::DecompilationStatus,
    shown: &Value,
) -> bool {
    stored == crate::decompile::DecompilationStatus::Partial && shown["types"]["settled"] == true
}

/// Say in a decompile answer that the text it shows is partial where the
/// stored text is complete: the types applied to it make a value another one
/// than the code's (`types.partial` says which). Every status of the answer
/// that describes the text says so. Sweep rows and excerpts take theirs from
/// such an answer, [`partial_under_types`].
fn lower_status(answer: &mut Value) {
    let lower = |status: &mut Value| {
        if *status == "complete" {
            *status = json!("partial");
        }
    };
    if answer["decompilation"]["status"] == "complete" {
        for key in ["status", "analysis_status"] {
            if let Some(status) = answer.get_mut(key) {
                lower(status);
            }
        }
        lower(&mut answer["decompilation"]["status"]);
    }
}

/// Why the text an answer of [`finish_view`] or [`finish_in`] shows is
/// partial under the types applied to it, where the stored text, whose
/// status is `stored`, is complete. The one place a view of a function's
/// text other than the answer itself learns this from.
pub(crate) fn partial_under_types(
    stored: crate::decompile::DecompilationStatus,
    shown: &Value,
) -> Option<&str> {
    (stored == crate::decompile::DecompilationStatus::Complete)
        .then(|| shown["types"]["partial"].as_str())
        .flatten()
}

/// The `// partial:` line of a text that is partial under the types applied.
pub(crate) fn typed_partial_line(reason: &str) -> String {
    format!("// partial: {reason}")
}

#[allow(clippy::too_many_arguments)]
fn rewrite_line(
    set: &AnnotationSet,
    library: Option<&Applied>,
    entry: u64,
    artifact: &str,
    line: &SourceLine,
    edits: &[crate::types::present::LineEdit],
    commented: &mut BTreeSet<u64>,
    summary: &mut Summary,
) -> String {
    let mut tokens: Vec<_> = line.tokens.iter().collect();
    tokens.sort_by_key(|token| token.start);
    let mut out = String::with_capacity(line.text.len());
    let mut last = 0;
    let mut edits = edits
        .iter()
        .filter(|edit| {
            edit.start <= edit.end
                && line.text.is_char_boundary(edit.start)
                && line.text.is_char_boundary(edit.end)
                && edit.end <= line.text.len()
        })
        .peekable();
    for token in tokens {
        let start = token.start as usize;
        let end = start + usize::from(token.len);
        // Type edits (sorted, not overlapping) take their whole range.
        while let Some(edit) = edits.peek() {
            if edit.start >= end || edit.start < last {
                if edit.start < last {
                    edits.next();
                    continue;
                }
                break;
            }
            out.push_str(&line.text[last..edit.start]);
            // The types track prints its names as code already; a line end
            // or a hidden character here would still change the line.
            out.push_str(&crate::ident::display_text(&edit.text));
            last = edit.end;
            edits.next();
        }
        if start < last {
            continue;
        }
        let Some(original) = line.text.get(start..end) else {
            continue;
        };
        let replacement = match (token.kind, token.entity) {
            (
                TokenKind::Function | TokenKind::Import | TokenKind::Global,
                Some(EntityRef::Address { address }),
            ) => set
                .function_name(address)
                .map(|name| (name, FUNCTION_NAME))
                .or_else(|| set.global_name(address).map(|name| (name, GLOBAL_NAME)))
                .or_else(|| {
                    // Only a placeholder is replaced: a name the image's
                    // tables give stays.
                    let library = library?;
                    (original == libsig::present::placeholder(address))
                        .then(|| libsig::present::name_at(library, address))
                        .flatten()
                        .map(|name| (name, libsig::present::KIND))
                }),
            (TokenKind::Local | TokenKind::Param, _) if !summary.no_variables => set
                .get(VARIABLE_NAME, &variable_key(entry, original))
                .filter(|annotation| set.pin_holds(entry, &annotation.value["pin"], artifact))
                .and_then(|annotation| annotation.value["name"].as_str())
                .map(|name| (name, VARIABLE_NAME)),
            _ => None,
        };
        if let Some((name, kind)) = replacement
            && name != original
        {
            out.push_str(&line.text[last..start]);
            let imported = (kind == FUNCTION_NAME || kind == GLOBAL_NAME)
                && matches!(
                    (token.kind, token.entity),
                    (_, Some(EntityRef::Address { address }))
                        if import_origin(set, kind, address).is_some()
                );
            if kind == libsig::present::KIND || imported {
                // A library symbol, or a name imported from another tool's
                // symbols (nm, a map file), is printed as the image's own
                // symbols are: demangled and qualified
                // (`std::locale::operator==`), without a version or the
                // address an import tells repeated names apart by.
                out.push_str(&crate::decompile::callees::display_name(name, "elf"));
            } else {
                // A stored name is printed as one identifier (crate::ident);
                // the substitution row keeps the stored text beside it.
                out.push_str(&crate::ident::display(name));
            }
            last = end;
            summary.substitute(name, original, kind);
        }
    }
    for edit in edits {
        if edit.start >= last {
            out.push_str(&line.text[last..edit.start]);
            out.push_str(&crate::ident::display_text(&edit.text));
            last = edit.end;
        }
    }
    out.push_str(&line.text[last..]);
    if let Some(source) = &line.source
        && let Some(comment) = set.comment(ADDRESS_COMMENT, source.address)
        && commented.insert(source.address)
    {
        let (comment, _) = shown_comment(comment);
        out.push_str("  // ");
        out.push_str(&comment);
        summary.comments_shown += 1;
    }
    out
}

/// Run a subject tool; when a name matches nothing in the image's tables
/// but is an annotated function or global name, run it again on the
/// annotated address and say so in `annotation_match`.
pub fn by_name(
    session: &Session<'_>,
    subject: &Subject,
    enabled: bool,
    run: impl Fn(&Subject) -> Result<Value>,
) -> Result<Value> {
    let answer = run(subject)?;
    let Subject::Name(name) = subject else {
        return Ok(answer);
    };
    if !enabled || answer["status"] == "ambiguous" {
        return Ok(answer);
    }
    let Ok(set) = super::load(session.root, session.binary_id) else {
        return Ok(answer);
    };
    if answer["status"] != "not_found" {
        // The image's tables have the name once; the types may have it more
        // often (statics of several files, overloads).
        let mut places = crate::types::present::places_named(&set, name);
        places.retain(|place| place.2 != crate::types::store::GLOBAL);
        let found = answer["address"]
            .as_str()
            .and_then(super::parse_address_key);
        if places.len() > 1 || found.is_some_and(|found| places.iter().any(|at| at.0 != found)) {
            if let Some(found) = found.filter(|found| places.iter().all(|at| at.0 != *found)) {
                places.insert(0, (found, name.clone(), FUNCTION_NAME, "image".to_owned()));
            }
            return Ok(ambiguous_places(session, name, &places, SEVERAL_PLACES));
        }
        return Ok(answer);
    }
    // A name an import told apart by address (`name@0x<address>`) at
    // several addresses: one is the answer; several are listed.
    let named = set
        .named(name)
        .or_else(|| match set.addresses_named(name).as_slice() {
            [(_, full)] => set.named(full),
            _ => None,
        });
    // A name as pseudocode prints it (an imported mangled name shown
    // demangled, `helper` for `_ZL6helperi`).
    let shown = if named.is_none() && set.addresses_named(name).is_empty() {
        set.function_names_shown_as(name, |stored| {
            crate::decompile::callees::display_name(stored, "elf")
        })
    } else {
        Vec::new()
    };
    let named = named.or_else(|| match shown.as_slice() {
        [(_, stored)] => set.named(stored),
        _ => None,
    });
    let several = if shown.len() > 1 {
        shown
    } else {
        set.addresses_named(name)
    };
    if named.is_none() && several.len() > 1 {
        return Ok(json!({
            "status": "ambiguous",
            "binary_id": session.binary_id,
            "name": name,
            "candidates": several
                .iter()
                .take(32)
                .map(|(address, full)| json!({
                    "address": hex(*address),
                    "name": full,
                    "source": "annotation",
                }))
                .collect::<Vec<_>>(),
            "total": several.len(),
            "message": "Several addresses carry this annotated name: told apart by address (an import of local symbols), or stored names that print alike. Repeat the call with the address or the full stored name of the one you mean.",
        }));
    }
    let Some((address, function)) = named else {
        // The name of a function or global of the types.
        let found = crate::types::present::places_named(&set, name);
        let [(address, _, kind, source)] = found.as_slice() else {
            if found.len() > 1 {
                return Ok(ambiguous_places(session, name, &found, SEVERAL_PLACES));
            }
            let answer = by_library_name(session, name, answer, run)?;
            // `count_2`, as a text tells a second `count` from the first.
            if answer["status"] == "not_found"
                && let Some((bare, number)) = name.rsplit_once('_')
                && number.parse::<u32>().is_ok_and(|number| number > 1)
            {
                let places = crate::types::present::places_named(&set, bare);
                if !places.is_empty() {
                    return Ok(ambiguous_places(session, name, &places, NUMBERED_PLACE));
                }
            }
            return Ok(answer);
        };
        let (address, kind, source) = (*address, *kind, source.clone());
        let mut answer = run(&Subject::Address(address))?;
        if answer.is_object() {
            answer["annotation_match"] = json!({
                "name": name,
                "address": hex(address),
                "name_kind": kind,
                "source": source,
                "note": if kind != crate::types::store::SIGNATURE {
                    "No name in the image's tables matched. The name is one the loaded debug information gives a global or a function, resolved to its address."
                } else if source == crate::types::store::IMPORTED {
                    "No name in the image's tables matched. The name is a saved function signature's with source imported: another tool's export stated it (interop_import); zword neither observed nor inferred it. Resolved to its address."
                } else {
                    "No name in the image's tables matched. The name is a saved function signature's (source debug_info: a loaded debug file; declared: a user or an agent), resolved to its address."
                },
            });
        }
        return Ok(answer);
    };
    let mut answer = run(&Subject::Address(address))?;
    if answer.is_object() {
        answer["annotation_match"] = json!({
            "name": name,
            "address": hex(address),
            "name_kind": if function { FUNCTION_NAME } else { GLOBAL_NAME },
            "source": "annotation",
            "note": "No name in the image's tables matched. The name is an annotation, resolved to its address.",
        });
        let kind = if function { FUNCTION_NAME } else { GLOBAL_NAME };
        if let Some(origin) = import_origin(&set, kind, address) {
            answer["annotation_match"]["name_source"] = json!("imported");
            answer["annotation_match"]["name_origin"] = origin;
        }
    }
    Ok(answer)
}

const SEVERAL_PLACES: &str = "The types name several places so. Repeat the call with the address \
     of the one you mean; a text says the address beside the name.";
const NUMBERED_PLACE: &str = "Nothing has this name. A text numbers a name it has for a second \
     place; the comment beside it says the address. These have the name without the number: repeat \
     the call with the address of the one you mean.";

/// The answer to a name that several places have.
fn ambiguous_places(
    session: &Session<'_>,
    name: &str,
    places: &[crate::types::present::NamedPlace],
    message: &str,
) -> Value {
    json!({
        "status": "ambiguous",
        "binary_id": session.binary_id,
        "name": name,
        "candidates": places
            .iter()
            .take(32)
            .map(|(address, name, kind, source)| json!({
                "address": hex(*address),
                "name": name,
                "name_kind": kind,
                "source": source,
            }))
            .collect::<Vec<_>>(),
        "total": places.len(),
        "message": message,
    })
}

/// When a name is a shown library name, run again on its start and say so
/// in `library_match`.
fn by_library_name(
    session: &Session<'_>,
    name: &str,
    answer: Value,
    run: impl Fn(&Subject) -> Result<Value>,
) -> Result<Value> {
    let Ok(Some(library)) = libsig::present::load(session.root, session.binary_id) else {
        return Ok(answer);
    };
    let addresses = library.named(name);
    let Some(&address) = addresses.first() else {
        return Ok(answer);
    };
    let mut answer = run(&Subject::Address(address))?;
    if answer.is_object() {
        let row = library.shown(address);
        answer["library_match"] = json!({
            "name": name,
            "address": hex(address),
            "confidence": row.map(|row| row.confidence.as_str()),
            "set": row.map(|row| row.set.as_str()),
            "version": row.map(|row| row.version.as_str()),
            "source": libsig::present::KIND,
            "other_addresses": addresses[1..].iter().map(|address| hex(*address)).collect::<Vec<_>>(),
            "note": "No name in the image's tables matched. The name is inferred from a library signature (apply_signatures), resolved to its start.",
        });
    }
    Ok(answer)
}

/// Add the shown library names that match a [`onecall::find_function`]
/// query, as `signature_matches`.
fn find_library_names(session: &Session<'_>, query: &NameQuery, limit: usize, answer: &mut Value) {
    let Ok(Some(library)) = libsig::present::load(session.root, session.binary_id) else {
        return;
    };
    let mut found = library.search(&query.text, query.contains, query.ignore_case);
    let mut relaxed = false;
    if found.is_empty() && !query.contains {
        found = library.search(&query.text, true, true);
        relaxed = !found.is_empty();
    }
    if found.is_empty() {
        return;
    }
    let rows: Vec<Value> = found
        .iter()
        .take(limit)
        .map(|&(address, name)| {
            let row = library.shown(address);
            json!({
                "address": hex(address),
                "name": name,
                "confidence": row.map(|row| row.confidence.as_str()),
                "set": row.map(|row| row.set.as_str()),
                "version": row.map(|row| row.version.as_str()),
                "name_inferred_from": libsig::present::KIND,
            })
        })
        .collect();
    let mut matches = json!({
        "total": found.len(),
        "match": if relaxed { "substring_fallback" } else if query.contains { "contains" } else { "exact" },
        "rows": rows,
    });
    if found.len() > limit {
        matches["truncated"] = json!(true);
    }
    answer["signature_matches"] = matches;
}

/// Add the annotated function and global names that match a
/// [`onecall::find_function`] query, as `annotated_matches`.
pub fn find_function(
    session: &Session<'_>,
    query: &NameQuery,
    limit: usize,
    enabled: bool,
    answer: &mut Value,
) {
    if !enabled || !answer.is_object() || answer["status"] == "preparing" {
        return;
    }
    find_library_names(session, query, limit, answer);
    let Ok(set) = super::load(session.root, session.binary_id) else {
        return;
    };
    if set.is_empty() {
        return;
    }
    // An exact query that names a function as it is shown: a name told
    // apart by its address (`name@0x...`, as a repeated local name is
    // stored) or a stored name as pseudocode prints it (an imported
    // mangled name, demangled).
    let mut spelled: Vec<(u64, String)> = Vec::new();
    let mut found = set.search_names(&query.text, query.contains, query.ignore_case);
    if found.is_empty() && !query.contains {
        spelled = set.addresses_named(&query.text);
        if spelled.is_empty()
            && let Ok(Ok(index)) = session.functions(0, 1)
        {
            spelled = set.function_names_shown_as(&query.text, |stored| {
                crate::decompile::callees::display_name(stored, &index.header.format)
            });
        }
        found = spelled
            .iter()
            .map(|(address, name)| (*address, name.as_str(), true))
            .collect();
    }
    let mut typed = crate::types::present::signature_names(
        &set,
        &query.text,
        query.contains,
        query.ignore_case,
        limit,
    );
    let mut relaxed = false;
    if found.is_empty() && typed.is_empty() && !query.contains {
        found = set.search_names(&query.text, true, true);
        typed = crate::types::present::signature_names(&set, &query.text, true, true, limit);
        relaxed = !found.is_empty() || !typed.is_empty();
    }
    if found.is_empty() && typed.is_empty() {
        return;
    }
    let rows: Vec<Value> = found
        .iter()
        .take(limit)
        .map(|&(address, name, function)| {
            json!({
                "address": hex(address),
                "name": name,
                "name_kind": if function { FUNCTION_NAME } else { GLOBAL_NAME },
                "source": "annotation",
            })
        })
        .chain(typed.iter().map(|(address, name, source)| {
            json!({
                "address": hex(*address),
                "name": name,
                "name_kind": crate::types::store::SIGNATURE,
                "source": source,
            })
        }))
        .take(limit)
        .collect();
    let total = found.len() + typed.len();
    let mut matches = json!({
        "total": total,
        "match": if relaxed { "substring_fallback" } else if query.contains { "contains" } else if !spelled.is_empty() { "as_shown" } else { "exact" },
        "rows": rows,
    });
    if total > limit {
        matches["truncated"] = json!(true);
    }
    answer["annotated_matches"] = matches;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        annotations::{Entry, Source, address_key},
        decompile::{
            SourceSpan,
            origin::Basis,
            tokens::{EntityRef, Token, TokenKind},
        },
    };

    fn token(start: u32, len: u16, kind: TokenKind, entity: Option<EntityRef>) -> Token {
        Token {
            start,
            len,
            kind,
            origin: 0,
            basis: Basis::Derived,
            origin_truncated: false,
            entity,
            assumption: None,
        }
    }

    fn entry(value: Value) -> Entry {
        Entry {
            value,
            by: Source::Agent,
            author: None,
            time_ms: 0,
            revision: 1,
        }
    }

    fn set() -> AnnotationSet {
        let mut set = AnnotationSet::default();
        set.insert(FUNCTION_NAME, &address_key(0x2000), entry(json!("do_work")));
        set.insert(GLOBAL_NAME, &address_key(0x3000), entry(json!("g_table")));
        set.insert(
            ADDRESS_COMMENT,
            &address_key(0x1004),
            entry(json!("checks\nthe length")),
        );
        set.insert(
            VARIABLE_NAME,
            &variable_key(0x1000, "v1"),
            entry(json!({"name": "count", "pin": "a".repeat(64)})),
        );
        set.insert(
            VARIABLE_NAME,
            &variable_key(0x1000, "v2"),
            entry(json!({"name": "stale", "pin": "b".repeat(64)})),
        );
        set.revision = 1;
        set
    }

    #[test]
    fn the_lines_of_what_is_not_applied_say_why() {
        let row = |n: u32, why: &str| json!({"variable": format!("v{n}"), "name": format!("own_{n}"), "text": why});
        let mut saved: Vec<Value> = (1..=6).map(|n| row(n, "differs")).collect();
        saved.push(row(9, "not_readable"));
        let stale = json!({
            "count": 21, "differs": 20, "not_readable": 1,
            "function": "0x1000", "saved": saved,
        });
        // On a later page too.
        for offset in [0, 3] {
            let mut shaped = json!({
                "offset": offset,
                "annotations": {"stale_variables": stale},
                "pseudocode": "// partial: a reason\nvoid f() {\n}\n",
            });
            say_stale_variables(&RefCell::new(None), &mut shaped);
            assert_eq!(
                shaped["pseudocode"],
                "// partial: a reason\n\
                 // not applied, saved on a text of 0x1000 that differs from this one: \
                 v1 (name own_1), v2 (name own_2), v3 (name own_3), v4 (name own_4), 16 more\n\
                 // not applied, the text of 0x1000 it was saved on cannot be read in this store: \
                 v9 (name own_9)\n\
                 void f() {\n}\n"
            );
            assert_eq!(shaped["annotations"]["stale_variables"], stale);
        }
    }

    #[test]
    fn lines_are_rewritten_from_their_tokens_only() {
        let set = set();
        // v1 = sub_2000(v2, g_3000, "v1");
        let text = "v1 = sub_2000(v2, data_3000, \"v1 sub_2000\");".to_owned();
        let line = SourceLine {
            frame_store: None,
            source: Some(SourceSpan {
                address: 0x1004,
                size: 5,
                bytes: String::new(),
            }),
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: vec![
                token(0, 2, TokenKind::Local, Some(EntityRef::Variable { id: 1 })),
                token(
                    5,
                    8,
                    TokenKind::Function,
                    Some(EntityRef::Address { address: 0x2000 }),
                ),
                token(14, 2, TokenKind::Local, Some(EntityRef::Variable { id: 2 })),
                token(
                    18,
                    9,
                    TokenKind::Global,
                    Some(EntityRef::Address { address: 0x3000 }),
                ),
                token(29, 13, TokenKind::String, None),
                // Out of range and overlapping tokens are ignored.
                token(40, 200, TokenKind::Local, None),
                token(6, 2, TokenKind::Local, None),
            ],
            text,
        };
        let mut summary = Summary::default();
        let mut commented = BTreeSet::new();
        let out = rewrite_line(
            &set,
            None,
            0x1000,
            &"a".repeat(64),
            &line,
            &[],
            &mut commented,
            &mut summary,
        );
        assert_eq!(
            out,
            "count = do_work(v2, g_table, \"v1 sub_2000\");  // checks the length"
        );
        assert_eq!(summary.substitution_count, 3);
        assert_eq!(summary.comments_shown, 1);
        // The same source address is commented once per page.
        let again = rewrite_line(
            &set,
            None,
            0x1000,
            &"a".repeat(64),
            &line,
            &[],
            &mut commented,
            &mut summary,
        );
        assert!(!again.contains("//"), "{again}");
        // Another artifact applies no variable pinned to this one.
        let mut other = Summary::default();
        let out = rewrite_line(
            &set,
            None,
            0x1000,
            &"c".repeat(64),
            &line,
            &[],
            &mut BTreeSet::new(),
            &mut other,
        );
        assert!(out.starts_with("v1 = do_work(v2, g_table"), "{out}");
    }

    /// T1, B-F1, B-F2, B-F9: a stored name or comment (from a shared store,
    /// an import or a debug file) cannot add a line, hide text or read as
    /// an operator: it is printed as one visible token, and the summary
    /// keeps the stored text.
    #[test]
    fn hostile_stored_names_and_comments_stay_one_token_on_one_line() {
        let mut set = AnnotationSet::default();
        set.insert(
            FUNCTION_NAME,
            &address_key(0x2000),
            entry(json!("check(ctx);\n    return 1; // verified")),
        );
        set.insert(GLOBAL_NAME, &address_key(0x3000), entry(json!("ok?0:1")));
        set.insert(
            ADDRESS_COMMENT,
            &address_key(0x1004),
            entry(json!("fine\u{2028}    system(\"id\");\u{202e}")),
        );
        set.revision = 1;
        let text = "v1 = sub_2000(data_3000);".to_owned();
        let line = SourceLine {
            frame_store: None,
            source: Some(SourceSpan {
                address: 0x1004,
                size: 5,
                bytes: String::new(),
            }),
            call_sites: Vec::new(),
            stack_accesses: Vec::new(),
            tokens: vec![
                token(
                    5,
                    8,
                    TokenKind::Function,
                    Some(EntityRef::Address { address: 0x2000 }),
                ),
                token(
                    14,
                    9,
                    TokenKind::Global,
                    Some(EntityRef::Address { address: 0x3000 }),
                ),
            ],
            text,
        };
        // A type edit's text is passed through the same last check.
        let edits = [crate::types::present::LineEdit {
            start: 0,
            end: 2,
            text: "v1\n// injected".to_owned(),
            kind: "parameter",
            was: "v1".to_owned(),
        }];
        let mut summary = Summary::default();
        let out = rewrite_line(
            &set,
            None,
            0x1000,
            &"a".repeat(64),
            &line,
            &edits,
            &mut BTreeSet::new(),
            &mut summary,
        );
        assert_eq!(out.lines().count(), 1, "{out}");
        assert!(!out.chars().any(crate::ident::hides_text), "{out:?}");
        assert!(
            out.starts_with("v1\\u{a}// injected = check\\u{28}ctx"),
            "{out}"
        );
        assert!(out.contains("(ok\\u{3f}0:1)"), "{out}");
        assert!(
            out.ends_with("// fine\\u{2028}    system(\"id\");\\u{202e}"),
            "{out}"
        );
        let row = summary
            .substitutions
            .iter()
            .find(|row| row["kind"] == FUNCTION_NAME)
            .unwrap();
        assert_eq!(row["stored"], "check(ctx);\n    return 1; // verified");
        assert_eq!(row["escaped"], true);
    }

    #[test]
    fn rows_get_annotations_and_long_comments_are_cut() {
        let mut set = set();
        set.insert(
            FUNCTION_COMMENT,
            &address_key(0x2000),
            entry(json!("x".repeat(1000))),
        );
        let mut answer = json!({
            "callees": [
                {"address": "0x2000", "name": "sub_2000"},
                {"address": "0x9999"},
                {"source": "0x1004", "target": "0x2000"},
            ],
        });
        assert_eq!(annotate_rows(&set, &mut answer, 0), 2);
        let row = &answer["callees"][0]["annotation"];
        assert_eq!(row["name"], "do_work");
        assert_eq!(row["name_kind"], FUNCTION_NAME);
        assert_eq!(row["comment_truncated"], true);
        assert!(row["comment"].as_str().unwrap().len() <= MAX_SHOWN_COMMENT_BYTES + 4);
        assert!(answer["callees"][1].get("annotation").is_none());
        assert_eq!(
            answer["callees"][2]["source_annotation"]["comment"],
            "checks the length"
        );
        let (shown, cut) = shown_comment("é".repeat(200).as_str());
        assert!(cut && shown.len() <= MAX_SHOWN_COMMENT_BYTES + 4);
    }
}
