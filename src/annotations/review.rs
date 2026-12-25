//! What a carry left to look at ([`super::carry`]): listing the
//! [`REVIEW`] entries of a binary, closing them one by one, and telling the
//! reader of a function that it has some.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};

use super::{
    AnnotationSet, Applied, Edit, WriteOptions,
    carry::{DEFAULT_LIMIT, MAX_LIMIT, REASONS, REVIEW},
    load, parse_address_key,
    tools::Writer,
};
use crate::onecall::{Session, hex};

/// Which review entries to list.
#[derive(Debug, Clone)]
pub struct Request {
    pub reason: Option<String>,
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
            kind: None,
            address: None,
            state: "open".to_owned(),
            offset: 0,
            limit: DEFAULT_LIMIT,
        }
    }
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
    let address = match &request.address {
        Some(text) => match parse_address_key(text) {
            Some(address) => Some(address),
            None => bail!("address is a hex address as 0x401000"),
        },
        None => None,
    };
    let set = load(session.root, session.binary_id)?;
    let mut reasons: BTreeMap<&str, usize> = BTreeMap::new();
    let mut open = 0;
    let mut rows = Vec::new();
    for (key, entry) in set.kind(REVIEW) {
        let value = &entry.value;
        let state = text(value, "state").unwrap_or("open");
        open += usize::from(state == "open");
        let is = |wanted: &Option<String>, name: &str| {
            wanted.is_none() || wanted.as_deref() == text(value, name)
        };
        let places = ["old_address", "new_key", "new_function", "candidates"];
        if (request.state != "all" && request.state != state)
            || !is(&request.reason, "reason")
            || !is(&request.kind, "kind")
            || address
                .is_some_and(|wanted| !addresses(value, &places).any(|address| address == wanted))
        {
            continue;
        }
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
        .filter(|(reason, _)| reasons.contains_key(reason))
        .copied()
        .collect();
    Ok(json!({
        "status": "complete",
        "binary_id": session.binary_id,
        "revision": set.revision(),
        "open": open,
        "total": rows.len(),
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
    let options = WriteOptions {
        by: writer.by,
        author: writer.author.as_deref(),
        // The entry was read at this revision.
        expected_revision: Some(writer.expected_revision.unwrap_or(revision)),
    };
    let edits = [Edit::set(REVIEW, key, value)];
    let (status, revision) = match super::apply(session.root, session.binary_id, &edits, &options)?
    {
        Applied::Applied { revision, .. } => ("applied", revision),
        Applied::Unchanged { revision, .. } => ("unchanged", revision),
        Applied::Conflict { revision, .. } => ("conflict", revision),
        Applied::Rejected { errors, .. } => {
            bail!(
                "the review entry was refused: {}",
                errors.first().map_or("", |error| error.message.as_str())
            )
        }
    };
    Ok(json!({
        "status": status, "binary_id": session.binary_id,
        "revision": revision, "key": key, "state": state,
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
            "// review: {}; zword annotations-review lists them",
            parts.join(", ")
        ),
        json!({
            "open": of.about + of.candidate,
            "may_belong_here": of.candidate,
            "reasons": of.reasons,
            "address": hex(address),
            "next": "review_annotations (zword annotations-review) with this address lists them and closes one by its key",
        }),
    ))
}
