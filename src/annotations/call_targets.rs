//! What a user states about one indirect call: the function it calls
//! ([`super::CALL_TARGET`]). The text keeps the call the code makes and says
//! the function in a comment, and answers list it apart from what the image
//! shows: nothing here is observed.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{AnnotationSet, CALL_TARGET, present};
use crate::decompile::SourceLine;
use crate::function_index::{Containing, FunctionIndex};
use crate::onecall::Session;

/// Rows an answer lists.
const MAX_ROWS: usize = 256;

pub(super) const NOTE: &str = "The function of each of these indirect calls was stated in an \
    annotation (call_target). It is not observed in the image, and the call may also reach others.";

/// The function a stated call goes to, as a text prints it.
fn shown(set: &AnnotationSet, index: Option<&FunctionIndex>, target: u64) -> String {
    if let Some(name) = present::function_shown(set, target) {
        return name;
    }
    let Some(index) = index else {
        return format!("sub_{target:x}");
    };
    let Some(function) = index.at_entry(target) else {
        return format!("{target:#x} (no function starts there)");
    };
    index
        .function_name(&function)
        .filter(|name| name.inferred_from.is_none())
        .map_or_else(
            || format!("sub_{target:x}"),
            |name| crate::decompile::callees::display_name(name.name, "elf"),
        )
}

/// Every stated call: its instruction and the function.
fn stated(set: &AnnotationSet) -> impl Iterator<Item = (u64, u64)> + '_ {
    set.kind(CALL_TARGET).filter_map(|(key, entry)| {
        Some((
            super::parse_address_key(key)?,
            super::parse_address_key(entry.value.as_str()?)?,
        ))
    })
}

fn within(index: Option<&FunctionIndex>, entry: u64, site: u64) -> bool {
    index.is_some_and(|index| {
        matches!(index.containing(site), Containing::Inside(function) if function.address == entry)
    })
}

/// The comments of a page of a decompilation, by line of the page, and what
/// the answer says of the calls stated in the function at `entry`.
pub(super) fn of_page(
    session: Option<&Session<'_>>,
    set: &AnnotationSet,
    entry: u64,
    (graph, artifact): (Option<&str>, &str),
    lines: &[SourceLine],
    (offset, line_count): (usize, usize),
) -> (BTreeMap<usize, Vec<String>>, Option<Value>) {
    let mut comments: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    if set.kind(CALL_TARGET).next().is_none() {
        return (comments, None);
    }
    let index = session.and_then(|session| session.stored_function_index().ok().flatten());
    let index = index.as_deref();
    let evidence = lines.iter().any(|line| !line.call_sites.is_empty());
    // A sweep's lines do not say which calls they print.
    let mut printed = None;
    let mut rows = Vec::new();
    for (site, target) in stated(set) {
        let mut places: Vec<usize> = Vec::new();
        let mut direct = false;
        for (at, line) in lines.iter().enumerate() {
            for call in line
                .call_sites
                .iter()
                .filter(|call| call.source.address == site)
            {
                if call.indirect {
                    places.push(at);
                } else {
                    direct = true;
                }
            }
        }
        let inside = within(index, entry, site);
        if places.is_empty() && !direct && !inside {
            continue;
        }
        if places.is_empty() && !direct && !evidence {
            let printed = printed.get_or_insert_with(|| {
                crate::classes::virtual_calls::printed_calls(
                    session?,
                    entry,
                    Some(graph?),
                    artifact,
                    line_count,
                )
            });
            if let Some(found) = printed
                .as_ref()
                .and_then(|printed| printed.calls.get(&site))
            {
                places.extend(
                    found
                        .iter()
                        .filter_map(|&line| line.checked_sub(offset))
                        .filter(|&at| at < lines.len()),
                );
            }
        }
        places.dedup();
        let name = shown(set, index, target);
        let mut row = json!({
            "site": present::hex(site),
            "target": present::hex(target),
            "name": name,
            "source": "annotation",
        });
        if places.is_empty() {
            row["shown"] = json!(false);
            row["reason"] = json!(if direct {
                "the instruction there is a direct call, whose function the code says"
            } else if lines.len() < line_count {
                "no indirect call of this address is on the lines returned"
            } else {
                "the text prints no indirect call of this address"
            });
        }
        for at in places {
            comments
                .entry(at)
                .or_default()
                .push(format!("{name} at {site:#x}"));
        }
        if rows.len() < MAX_ROWS {
            rows.push(row);
        }
    }
    let rows = (!rows.is_empty()).then(|| json!({"calls": rows, "note": NOTE}));
    (comments, rows)
}

/// What `callees` (or `callers`) of the function at `subject` adds: the
/// stated calls in it (or of it).
pub(super) fn of_relations(
    session: &Session<'_>,
    set: &AnnotationSet,
    subject: u64,
    callees: bool,
) -> Option<Value> {
    set.kind(CALL_TARGET).next()?;
    let index = session.stored_function_index().ok().flatten();
    let index = index.as_deref();
    let mut rows = Vec::new();
    let mut total = 0usize;
    for (site, target) in stated(set) {
        let row = if callees {
            if !within(index, subject, site) {
                continue;
            }
            json!({
                "site": present::hex(site),
                "target": present::hex(target),
                "name": shown(set, index, target),
                "source": "annotation",
            })
        } else {
            if target != subject {
                continue;
            }
            let caller = index.and_then(|index| match index.containing(site) {
                Containing::Inside(function) => Some(function.address),
                _ => None,
            });
            json!({
                "site": present::hex(site),
                "function": caller.map(|caller| json!({
                    "address": present::hex(caller),
                    "name": shown(set, index, caller),
                })),
                "source": "annotation",
            })
        };
        total += 1;
        if rows.len() < MAX_ROWS {
            rows.push(row);
        }
    }
    (total > 0).then(|| json!({"calls": rows, "total": total, "note": NOTE}))
}
