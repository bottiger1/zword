//! What a carry left to look at ([`super::carry`]): listing the
//! [`REVIEW`] entries of a binary, closing them one by one or, where they are
//! [`LIKELY`], all of one carry, and telling the reader of a function that it
//! has some.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    AnnotationSet, Applied, Edit, Entry, WriteOptions,
    carry::{
        CHECK, DEFAULT_LIMIT, LEVELS, LIKELY, MAX_LIMIT, REASONS, REVIEW, THROUGH, TOGETHER, level,
    },
    load, parse_address_key,
    tools::Writer,
};
use crate::onecall::{Session, hex};

/// Which review entries to list.
#[derive(Debug, Clone)]
pub struct Request {
    pub reason: Option<String>,
    /// likely or check.
    pub level: Option<String>,
    /// Of entries of this kind (function_name, ...).
    pub kind: Option<String>,
    /// Those about this address, of either build.
    pub address: Option<String>,
    /// open, closed or all.
    pub state: String,
    pub offset: usize,
    pub limit: usize,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            reason: None,
            level: None,
            kind: None,
            address: None,
            state: "open".to_owned(),
            offset: 0,
            limit: DEFAULT_LIMIT,
        }
    }
}

/// Entries by level.
type Levels = BTreeMap<&'static str, usize>;

fn levels() -> Levels {
    BTreeMap::from([(LIKELY, 0), (CHECK, 0)])
}

fn text<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

/// The addresses a review names as `names`, texts or lists of them.
fn addresses<'a>(value: &'a Value, names: &'a [&str]) -> impl Iterator<Item = u64> + 'a {
    names
        .iter()
        .filter_map(|name| value.get(*name))
        .flat_map(|value| match value {
            Value::Array(list) => list.as_slice(),
            one => std::slice::from_ref(one),
        })
        .filter_map(|value| parse_address_key(value.as_str()?.split('/').next()?))
}

pub fn list(session: &Session<'_>, request: &Request) -> Result<Value> {
    ensure!(
        (1..=MAX_LIMIT).contains(&request.limit),
        "limit must be 1..={MAX_LIMIT}"
    );
    ensure!(
        matches!(request.state.as_str(), "open" | "closed" | "all"),
        "state is open, closed or all"
    );
    ensure!(
        matches!(request.level.as_deref(), None | Some(LIKELY | CHECK)),
        "level is likely or check"
    );
    let address = match &request.address {
        Some(text) => match parse_address_key(text) {
            Some(address) => Some(address),
            None => bail!("address is a hex address as 0x401000"),
        },
        None => None,
    };
    let set = load(session.root, session.binary_id)?;
    let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
    let mut open: Levels = levels();
    let mut listed: Levels = levels();
    // The open ones by the build they were carried from.
    let mut carries: BTreeMap<&str, Levels> = BTreeMap::new();
    let mut rows = Vec::new();
    for (key, entry) in set.kind(REVIEW) {
        let value = &entry.value;
        let state = text(value, "state").unwrap_or("open");
        let level = level(value);
        if state == "open" {
            *open.entry(level).or_default() += 1;
            let old = text(value, "old_binary").unwrap_or_default();
            *carries
                .entry(old)
                .or_insert_with(levels)
                .entry(level)
                .or_default() += 1;
        }
        let is = |wanted: &Option<String>, name: &str| {
            wanted.is_none() || wanted.as_deref() == text(value, name)
        };
        let places = ["old_address", "new_key", "new_function", "candidates"];
        if (request.state != "all" && request.state != state)
            || !is(&request.reason, "reason")
            || !is(&request.kind, "kind")
            || request
                .level
                .as_deref()
                .is_some_and(|wanted| wanted != level)
            || address
                .is_some_and(|wanted| !addresses(value, &places).any(|address| address == wanted))
        {
            continue;
        }
        *listed.entry(level).or_default() += 1;
        *reasons
            .entry(text(value, "reason").unwrap_or_default())
            .or_default() += 1;
        rows.push((key, entry));
    }
    let page: Vec<Value> = rows
        .iter()
        .skip(request.offset)
        .take(request.limit)
        .map(|(key, entry)| {
            // `key` is the entry's own here: what closes it.
            let mut row = entry.value.clone();
            row["old_key"] = std::mem::take(&mut row["key"]);
            row["key"] = json!(key);
            row["level"] = json!(level(&entry.value));
            if text(&row, "state") == Some("closed") {
                row["closed_by"] = json!(entry.by);
                if let Some(author) = &entry.author {
                    row["closed_author"] = json!(author);
                }
            }
            row
        })
        .collect();
    let next = request.offset + page.len();
    let texts: BTreeMap<&str, &str> = REASONS
        .iter()
        .filter(|(reason, _)| {
            let also = |(_, entry): &(&str, &Entry)| text(&entry.value, "also") == Some(*reason);
            reasons.contains_key(reason) || rows.iter().any(also)
        })
        .copied()
        .collect();
    Ok(json!({
        "status": "complete",
        "binary_id": session.binary_id,
        "revision": set.revision(),
        "open": open.values().sum::<usize>(),
        "open_levels": open,
        "open_by_old_binary": carries,
        "total": rows.len(),
        "levels": listed,
        "level_texts": BTreeMap::from(LEVELS),
        "reasons": reasons,
        "reason_texts": texts,
        "offset": request.offset,
        "next_offset": (next < rows.len() && !page.is_empty()).then_some(next),
        "rows": page,
    }))
}

/// Close the review entry `key`, or open it again. What it says stays.
pub fn set_state(session: &Session<'_>, key: &str, open: bool, writer: &Writer) -> Result<Value> {
    let set = load(session.root, session.binary_id)?;
    let Some(entry) = set.get(REVIEW, key) else {
        return Ok(json!({
            "status": "not_found",
            "binary_id": session.binary_id,
            "key": key,
            "message": "no review entry has this key; the rows of the list give it as key",
        }));
    };
    let state = if open { "open" } else { "closed" };
    let mut value = entry.value.clone();
    let revision = set.revision();
    if text(&value, "state") == Some(state) {
        return Ok(json!({
            "status": "unchanged", "binary_id": session.binary_id,
            "revision": revision, "key": key, "state": state,
        }));
    }
    value["state"] = json!(state);
    if let Some(value) = value.as_object_mut() {
        value.remove(TOGETHER);
        if !open {
            // It is closed here, whatever the old build says since.
            value.remove(THROUGH);
        }
    }
    let options = WriteOptions {
        by: writer.by,
        author: writer.author.as_deref(),
        // The entry was read at this revision.
        expected_revision: Some(writer.expected_revision.unwrap_or(revision)),
    };
    let (status, revision) = write(session, &[Edit::set(REVIEW, key, value)], &options)?;
    Ok(json!({
        "status": status, "binary_id": session.binary_id,
        "revision": revision, "key": key, "state": state,
    }))
}

fn write(
    session: &Session<'_>,
    edits: &[Edit],
    options: &WriteOptions<'_>,
) -> Result<(&'static str, u64)> {
    Ok(
        match super::apply(session.root, session.binary_id, edits, options)? {
            Applied::Applied { revision, .. } => ("applied", revision),
            Applied::Unchanged { revision, .. } => ("unchanged", revision),
            Applied::Conflict { revision, .. } => ("conflict", revision),
            Applied::Rejected { errors, .. } => {
                bail!(
                    "the review entry was refused: {}",
                    errors.first().map_or("", |error| error.message.as_str())
                )
            }
        },
    )
}

/// Set the state of the entries `of` picks, as one revision.
fn set_states(
    session: &Session<'_>,
    writer: &Writer,
    close: bool,
    of: impl Fn(&Entry) -> bool,
) -> Result<(&'static str, u64, usize)> {
    let set = load(session.root, session.binary_id)?;
    let edits: Vec<Edit> = set
        .kind(REVIEW)
        .filter(|(_, entry)| of(entry))
        .map(|(key, entry)| {
            let mut value = entry.value.clone();
            value["state"] = json!(if close { "closed" } else { "open" });
            if close {
                value[TOGETHER] = json!(true);
            } else if let Some(value) = value.as_object_mut() {
                value.remove(TOGETHER);
            }
            Edit::set(REVIEW, key, value)
        })
        .collect();
    if edits.is_empty() {
        return Ok(("unchanged", set.revision(), 0));
    }
    let options = WriteOptions {
        by: writer.by,
        author: writer.author.as_deref(),
        // The entries were read at this revision.
        expected_revision: Some(writer.expected_revision.unwrap_or(set.revision())),
    };
    let (status, revision) = write(session, &edits, &options)?;
    let count = if status == "applied" { edits.len() } else { 0 };
    Ok((status, revision, count))
}

/// Close all open [`LIKELY`] entries carried from the build `old`, its ID or
/// the first 16 digits of it, without a look at each. No other entry is
/// closed. [`reopen_likely`] with the revision this writes undoes it.
pub fn close_likely(session: &Session<'_>, old: &str, writer: &Writer) -> Result<Value> {
    let old = old.to_ascii_lowercase();
    ensure!(
        matches!(old.len(), 16 | 64) && old.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "give the binary ID of the old build, or its first 16 digits: open_by_old_binary of the list has it"
    );
    let set = load(session.root, session.binary_id)?;
    let of_carry = |entry: &Entry| {
        text(&entry.value, "old_binary").is_some_and(|binary| binary.starts_with(&old))
    };
    if !set.kind(REVIEW).any(|(_, entry)| of_carry(entry)) {
        return Ok(json!({
            "status": "not_found", "binary_id": session.binary_id, "old_binary": old,
            "message": "no review entry is of a carry from this build; open_by_old_binary of the list names those there are",
        }));
    }
    let (status, revision, closed) = set_states(session, writer, true, |entry| {
        of_carry(entry)
            && text(&entry.value, "state") == Some("open")
            && entry.value["carried"] == true
            && level(&entry.value) == LIKELY
    })?;
    let left = load(session.root, session.binary_id)?;
    let left = left
        .kind(REVIEW)
        .filter(|(_, entry)| of_carry(entry) && text(&entry.value, "state") == Some("open"));
    let mut reply = json!({
        "status": status, "binary_id": session.binary_id, "old_binary": old,
        "revision": revision, "closed": closed, "still_open": left.count(),
    });
    if closed != 0 {
        reply["undo"] = json!(format!("reopen_likely (--reopen-likely) {revision}"));
    }
    Ok(reply)
}

/// Open the entries again that [`close_likely`] closed as `revision` and
/// nobody changed since.
pub fn reopen_likely(session: &Session<'_>, revision: u64, writer: &Writer) -> Result<Value> {
    let (status, now, opened) = set_states(session, writer, false, |entry| {
        entry.revision == revision
            && entry.value[TOGETHER] == true
            && text(&entry.value, "state") == Some("closed")
    })?;
    Ok(json!({
        "status": status, "binary_id": session.binary_id,
        "revision": now, "reopened": opened,
    }))
}

/// The open review entries of one function.
#[derive(Debug, Default, Clone)]
struct OfFunction {
    /// Carried to it, or known to be about it.
    about: usize,
    /// It may be the one they belong to.
    candidate: usize,
    reasons: BTreeMap<String, usize>,
    levels: Levels,
}

/// What the text and the answer of the function at `address` say about its
/// open review entries: a comment line and a JSON value. `None` without any.
pub(super) fn of_function(set: &AnnotationSet, address: u64) -> Option<(String, Value)> {
    let all = set.memo("review.open_by_function", || {
        let mut all: HashMap<u64, OfFunction> = HashMap::new();
        for (_, entry) in set.kind(REVIEW) {
            let value = &entry.value;
            if text(value, "state") != Some("open") {
                continue;
            }
            let reason = text(value, "reason").unwrap_or_default();
            let mut note = |address: u64, candidate: bool| {
                let of = all.entry(address).or_default();
                *of.reasons.entry(reason.to_owned()).or_default() += 1;
                *of.levels.entry(level(value)).or_default() += 1;
                if candidate {
                    of.candidate += 1;
                } else {
                    of.about += 1;
                }
            };
            let known = addresses(value, &["new_function"]).next();
            if let Some(address) = known {
                note(address, false);
            }
            // The place that has the name already is no candidate for it.
            if text(value, "reason") != Some("name_used_elsewhere") {
                for address in addresses(value, &["candidates"]) {
                    if Some(address) != known {
                        note(address, true);
                    }
                }
            }
        }
        all
    });
    let of = all.get(&address)?;
    let mut parts = Vec::new();
    if of.about > 0 {
        parts.push(format!(
            "{} annotation{} of the old build to check here",
            of.about,
            if of.about == 1 { "" } else { "s" }
        ));
    }
    if of.candidate > 0 {
        parts.push(format!("{} may belong here", of.candidate));
    }
    Some((
        format!(
            "// review: {} ({}); zword annotations-review lists them",
            parts.join(", "),
            [LIKELY, CHECK]
                .iter()
                .filter_map(|level| Some(format!("{} {level}", of.levels.get(level)?)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        json!({
            "open": of.about + of.candidate,
            "may_belong_here": of.candidate,
            "levels": of.levels,
            "reasons": of.reasons,
            "address": hex(address),
            "next": "review_annotations (zword annotations-review) with this address lists them and closes one by its key",
        }),
    ))
}
