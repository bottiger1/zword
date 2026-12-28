//! Names zword gives values, where the program has the same name.
//!
//! The stored text numbers its values (`v8`) and calls stack slots by their
//! offset (`local_20`) before any types are loaded. Loaded types and names
//! may then put a global, a function, a type or an enumerator called `v8`
//! into the same text: one word for two things. The program's name stays,
//! and the value gets another one (`v108`, `local_20_2`) in the stored lines
//! every read-time layer starts from ([`crate::onecall::answer_lines`]), so
//! no layer ever sees one word for both. The names of the image itself are
//! left out when the text is made (`emit_text::numbers_of_names`).
//!
//! So it is with the structures zword finds: a user who saves `s_1000_1` as
//! the text prints it, perhaps with more members, has a type of that name, and
//! where the text shows it the structure of the text is `s_1000_101`.
//!
//! The other generated names have no such twin: `sub_`, `g_` and `L_` are
//! addresses, `field_`, `obj_`, `slot_` and `pad_` are members, and the
//! structure `frame` is made of the text shown, where no other `frame` is
//! (`decompile::stack_objects`).

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::ops::Range;
use std::sync::Arc;

use serde_json::{Value, json};

use super::{
    AnnotationSet, FUNCTION_NAME, GLOBAL_NAME, VARIABLE_NAME, inferred_names::identifiers,
};
use crate::decompile::{SourceLine, shared_structs::inferred, tokens::TokenKind};
use crate::onecall::{self, Session};
use crate::types::store;

/// What the names of stack slots start with.
const SLOTS: [&str; 2] = ["local_", "home_"];

const NOTE: &str = "The program or a saved type has the name the stored text gives this value or structure, so it is shown by another one. was is the stored name, which annotation keys use.";

/// The values of one function shown by other names than the stored ones.
#[derive(Debug)]
pub struct GivenWay {
    entry: u64,
    artifact: String,
    /// The shown name by the stored one.
    names: BTreeMap<String, String>,
}

/// Where a line has a renamed word, and the name shown there.
type Places<'g> = Vec<(Range<usize>, &'g str)>;

impl GivenWay {
    pub fn is_of(&self, entry: u64, artifact: &str) -> bool {
        self.entry == entry && self.artifact == artifact
    }

    /// The `renumbered` object of an answer.
    pub fn summary(&self) -> Value {
        let rows: Vec<Value> = self
            .names
            .iter()
            .map(|(was, name)| json!({"name": name, "was": was}))
            .collect();
        json!({"values": rows, "note": NOTE})
    }

    /// The stored `line` with the shown names.
    pub fn line(&self, line: &SourceLine) -> SourceLine {
        let places = self.places(line);
        let mut out = line.clone();
        if places.is_empty() {
            return out;
        }
        for (range, name) in places.iter().rev() {
            out.text.replace_range(range.clone(), name);
        }
        for token in &mut out.tokens {
            let (start, len) = moved(&places, token.start as usize, token.len.into());
            token.start = u32::try_from(start).unwrap_or(u32::MAX);
            token.len = u16::try_from(len).unwrap_or(u16::MAX);
        }
        out
    }

    fn places(&self, line: &SourceLine) -> Places<'_> {
        words(&line.text)
            .filter_map(|range| {
                let name = self.names.get(&line.text[range.clone()])?;
                (!of_program(line, &range)).then_some((range, name.as_str()))
            })
            .collect()
    }

    /// The evidence row of `line` with the shown names.
    fn row(&self, line: &SourceLine, row: &mut Value) {
        let places = self.places(line);
        if places.is_empty() {
            return;
        }
        row["text"] = json!(self.line(line).text);
        for token in row["tokens"].as_array_mut().into_iter().flatten() {
            if let (Some(start), Some(len)) = (token[0].as_u64(), token[1].as_u64()) {
                let (start, len) = moved(&places, start as usize, len as usize);
                token[0] = json!(start);
                token[1] = json!(len);
            }
        }
    }
}

/// The span of a token once the words at `places` are replaced.
fn moved(places: &Places<'_>, start: usize, len: usize) -> (usize, usize) {
    let at = |position: usize| {
        places
            .iter()
            .filter(|(range, _)| range.end <= position)
            .fold(position, |at, (range, name)| at + name.len() - range.len())
    };
    let end = at(start + len);
    let start = at(start);
    (start, end.saturating_sub(start))
}

/// Whether a token says that the word at `range` is no value.
fn of_program(line: &SourceLine, range: &Range<usize>) -> bool {
    line.tokens.iter().any(|token| {
        let start = token.start as usize;
        start <= range.start
            && range.end <= start + usize::from(token.len)
            && matches!(
                token.kind,
                TokenKind::Function
                    | TokenKind::Import
                    | TokenKind::Global
                    | TokenKind::String
                    | TokenKind::Field
            )
    })
}

fn word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$'
}

/// Whether what stands before a word makes it a member or a scoped name.
fn qualified(before: &str) -> bool {
    before.ends_with("->")
        || before.ends_with("::")
        || before.ends_with('.') && !before.ends_with("..")
}

/// The words of `text` that name something on their own, those of comments
/// included, those of strings not.
fn words(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let bytes = text.as_bytes();
    let mut at = 0;
    std::iter::from_fn(move || {
        while at < bytes.len() {
            let start = at;
            if bytes[at] == b'"' {
                let mut close = at + 1;
                while close < bytes.len() && bytes[close] != b'"' {
                    close += if bytes[close] == b'\\' { 2 } else { 1 };
                }
                // A quote alone, as in `'"'`, opens no string.
                at = if close < bytes.len() && !text[..start].ends_with('\'') {
                    close + 1
                } else {
                    at + 1
                };
            } else if word_byte(bytes[at]) {
                while at < bytes.len() && word_byte(bytes[at]) {
                    at += 1;
                }
                if !bytes[start].is_ascii_digit() && !qualified(&text[..start]) {
                    return Some(start..at);
                }
            } else {
                at += 1;
            }
        }
        None
    })
}

/// The number of `v8`.
fn number(name: &str) -> Option<u64> {
    let digits = name.strip_prefix('v')?;
    (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
}

/// The number of the structure `s_1000_8`, and what is before it.
fn structure(name: &str) -> Option<(&str, u64)> {
    let (start, number) = name.rsplit_once('_')?;
    (inferred(name)).then_some((start, number.parse().ok()?))
}

/// Whether zword may give a value, a stack slot or a structure this name.
fn generated(name: &str) -> bool {
    number(name).is_some()
        || structure(name).is_some()
        || SLOTS.iter().any(|slot| name.starts_with(slot))
}

/// The names of the program that read as one zword gives: those of the
/// saved names, and with `types` those of the types.
fn program_names(set: &AnnotationSet, types: bool) -> Arc<HashSet<String>> {
    set.memo(&format!("value_names.program/{types}"), || {
        let mut names = HashSet::new();
        let mut add = |raw: &str| {
            let needle = |at: usize| raw.as_bytes().get(at + 1).is_some_and(u8::is_ascii_digit);
            if generated(raw) {
                names.insert(raw.to_owned());
            } else if raw.starts_with(['_', '?'])
                && (raw.match_indices('v').any(|(at, _)| needle(at))
                    || SLOTS.iter().any(|slot| raw.contains(slot)))
            {
                // A symbol is shown as the image's own are.
                let shown = crate::decompile::callees::display_name(raw, "elf");
                let shown = shown.split('(').next().unwrap_or_default();
                if generated(shown) {
                    names.insert(shown.to_owned());
                }
            }
        };
        let kinds: &[&str] = if types {
            &[FUNCTION_NAME, GLOBAL_NAME, store::SIGNATURE, store::GLOBAL]
        } else {
            &[FUNCTION_NAME, GLOBAL_NAME]
        };
        for kind in kinds {
            for (_, entry) in set.kind(kind) {
                add(entry.value["name"].as_str().unwrap_or_default());
            }
        }
        if !types {
            return names;
        }
        for kind in [store::STRUCT, store::UNION, store::ENUM, store::TYPEDEF] {
            for (name, _) in set.kind(kind) {
                add(name);
            }
        }
        for kind in [store::ENUM, store::ENUM_PART] {
            for (_, entry) in set.kind(kind) {
                let packed = entry.value["packed"].as_str();
                if packed.is_some_and(|text| {
                    !["\"v", "\"local_", "\"home_"]
                        .iter()
                        .any(|start| text.contains(start))
                }) {
                    continue;
                }
                let value = store::unpack(&entry.value);
                for row in value["enumerators"].as_array().into_iter().flatten() {
                    add(row[0].as_str().unwrap_or_default());
                }
            }
        }
        names
    })
}

/// The names the types give the variables of the function at `entry`.
fn variable_names(set: &AnnotationSet, entry: u64) -> HashSet<String> {
    let mut names = HashSet::new();
    let prefix = format!("0x{entry:x}/");
    for (_, entry) in set.prefixed(store::VARIABLE, &prefix) {
        names.extend(entry.value["name"].as_str().map(str::to_owned));
    }
    if let Some(entry) = set.get(store::SIGNATURE, &super::address_key(entry))
        && let Ok(signature) =
            store::in_text::signature_from_json(set, &store::unpack(&entry.value))
    {
        names.extend(signature.params.into_iter().map(|(name, _)| name));
    }
    names.retain(|name| generated(name));
    names
}

/// Whether the program, or a name or type given to the function at `entry`, has
/// a name.
pub(crate) fn taken(set: &AnnotationSet, entry: u64) -> impl Fn(&str) -> bool {
    let program = program_names(set, true);
    let variables = variable_names(set, entry);
    move |name| program.contains(name) || variables.contains(name)
}

/// The names zword gave in the stored text `lines`: its numbered values, its
/// stack slots and its structures.
fn given(lines: &[SourceLine]) -> BTreeSet<&str> {
    let mut names = BTreeSet::new();
    for line in lines {
        for token in &line.tokens {
            let start = token.start as usize;
            if token.kind == TokenKind::Local
                && let Some(text) = line.text.get(start..start + usize::from(token.len))
                && let name = text.trim_start_matches('&')
                && generated(name)
            {
                names.insert(name);
            }
        }
        names.extend(
            words(&line.text)
                .filter(|range| line.text[..range.start].ends_with("struct "))
                .map(|range| &line.text[range])
                .filter(|name| structure(name).is_some()),
        );
    }
    names
}

/// Finds the values of the answer's function whose stored names the program
/// uses in the text shown, keeps their other names in `session`, and gives
/// the answer's text those. The answer of any other function stays as it is.
pub(crate) fn give_way(session: &Session<'_>, mut answer: Value, types: bool) -> Value {
    session.given_way.replace(None);
    let Some(found) = find(session, &answer, types) else {
        return answer;
    };
    let shown = Arc::new(found);
    if show(session, &mut answer, &shown).is_some() {
        session.given_way.replace(Some(shown));
    }
    answer
}

fn find(session: &Session<'_>, answer: &Value, types: bool) -> Option<GivenWay> {
    let set = super::load(session.root, session.binary_id).ok()?;
    if set.is_empty() {
        return None;
    }
    let entry = super::parse_address_key(answer["address"].as_str()?)?;
    let artifact = answer["decompilation"]["artifact_id"].as_str()?;
    let count = usize::try_from(answer["decompilation"]["line_count"].as_u64()?).ok()?;
    let program = program_names(&set, types);
    let variables = if types {
        variable_names(&set, entry)
    } else {
        HashSet::new()
    };
    if program.is_empty() && variables.is_empty() {
        return None;
    }
    let lines = onecall::answer_lines(
        session.root,
        session.binary_id,
        Some(session),
        entry,
        artifact,
        0,
        count,
    )
    .ok()?;
    // A value the user named is shown by that name.
    let named = |name: &str| {
        set.get(VARIABLE_NAME, &super::variable_key(entry, name))
            .is_some_and(|named| set.pin_holds(entry, &named.value["pin"], artifact))
    };
    let of_program = |name: &str| program.contains(name) || variables.contains(name);
    let given = given(&lines);
    let clashes: Vec<&str> = given
        .iter()
        .copied()
        .filter(|name| of_program(name) && !named(name))
        .collect();
    if clashes.is_empty() {
        return None;
    }
    // Each name depends on the stored text and the value alone, so types
    // loaded later leave the others as they were.
    let highest = given.iter().filter_map(|name| number(name)).max();
    let above = (2..)
        .map(|digits| 10u64.saturating_pow(digits))
        .find(|above| highest.is_none_or(|highest| highest < *above))?;
    let taken: HashSet<&str> = lines
        .iter()
        .flat_map(|line| words(&line.text).map(|range| &line.text[range]))
        .collect();
    let free = |name: &String| !of_program(name) && !taken.contains(name.as_str());
    let mut found = GivenWay {
        entry,
        artifact: artifact.to_owned(),
        names: BTreeMap::new(),
    };
    for name in clashes {
        let numbered = |start: &str, above: u64, number: u64| {
            (0..16)
                .map(|power| {
                    above
                        .saturating_mul(10u64.pow(power))
                        .saturating_add(number)
                })
                .map(|number| format!("{start}{number}"))
                .find(free)
        };
        let other = match (number(name), structure(name)) {
            (Some(number), _) => numbered("v", above, number)?,
            (None, Some((start, number))) => numbered(&format!("{start}_"), 100, number)?,
            (None, None) => (2..100)
                .map(|number| format!("{name}_{number}"))
                .find(free)?,
        };
        found.names.insert(name.to_owned(), other);
    }
    // Shown so, the text has the program's names alone. One it does not
    // show at all takes no value's name away.
    let mut text = String::new();
    for line in lines.iter() {
        text.push_str(&found.line(line).text);
        text.push('\n');
    }
    let mut whole = json!({
        "address": answer["address"],
        "decompilation": {"artifact_id": artifact, "line_count": count},
        "offset": 0,
        "lines_returned": count,
        "pseudocode": text,
    });
    drop(lines);
    let found = Arc::new(found);
    session.given_way.replace(Some(found.clone()));
    let read = super::present::rewrite_decompilation(
        session.root,
        session.binary_id,
        Some(session),
        &set,
        None,
        &mut whole,
        None,
        types,
        &mut Default::default(),
    );
    session.given_way.replace(None);
    let mut found = Arc::into_inner(found)?;
    if read.is_ok() {
        let text = whole["pseudocode"].as_str()?;
        let shown: HashSet<&str> = text
            .lines()
            .flat_map(|line| {
                identifiers(line)
                    .into_iter()
                    .filter(|range| !qualified(&line[..range.start]))
                    .map(|range| &line[range])
            })
            .collect();
        found.names.retain(|name, _| shown.contains(name.as_str()));
    }
    (!found.names.is_empty()).then_some(found)
}

/// Gives the text of `answer`, which holds stored lines, the names of
/// `found`. `None` for one that does not hold them.
fn show(session: &Session<'_>, answer: &mut Value, found: &GivenWay) -> Option<()> {
    let offset = usize::try_from(answer["offset"].as_u64()?).ok()?;
    let returned = usize::try_from(answer["lines_returned"].as_u64()?).ok()?;
    let lines = onecall::answer_lines(
        session.root,
        session.binary_id,
        Some(session),
        found.entry,
        &found.artifact,
        offset,
        returned,
    )
    .ok()?;
    if let Some(rows) = answer["lines"].as_array_mut() {
        let same = rows.len() == lines.len()
            && rows
                .iter()
                .zip(lines.iter())
                .all(|(row, line)| row["text"].as_str() == Some(line.text.as_str()));
        if !same {
            return None;
        }
        for (row, line) in rows.iter_mut().zip(lines.iter()) {
            found.row(line, row);
        }
    } else {
        let joined = |line: &dyn Fn(&SourceLine) -> String| {
            lines
                .iter()
                .fold(String::new(), |text, stored| text + &line(stored) + "\n")
        };
        let text = answer["pseudocode"].as_str()?;
        let shown = joined(&|line| found.line(line).text);
        if text != shown && text != joined(&|line| line.text.clone()) {
            return None;
        }
        answer["pseudocode"] = json!(shown);
    }
    if let Some(types) = answer["decompilation"].get_mut("library_types") {
        rename_rows(types, &found.names);
    }
    Some(())
}

/// The rows of a `library_types` object name the text's values.
fn rename_rows(value: &mut Value, names: &BTreeMap<String, String>) {
    match value {
        Value::Array(items) => items.iter_mut().for_each(|item| rename_rows(item, names)),
        Value::Object(fields) => {
            for (key, field) in fields {
                match field.as_str().and_then(|text| names.get(text)) {
                    Some(name) if key == "name" => *field = json!(name),
                    _ => rename_rows(field, names),
                }
            }
        }
        _ => {}
    }
}
