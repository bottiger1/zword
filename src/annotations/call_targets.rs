//! What a user states about one indirect call: the function it calls
//! ([`super::CALL_TARGET`]). The text keeps the call the code makes and says
//! the function in a comment, and answers list it apart from what the image
//! shows: nothing here is observed.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Value, json};

use super::{AnnotationSet, CALL_TARGET, present};
use crate::decompile::SourceLine;
use crate::function_index::{Containing, FunctionIndex};
use crate::onecall::{self, Session};

/// Rows an answer lists.
const MAX_ROWS: usize = 256;
/// Functions read to check the statements of one answer.
const MAX_CHECKED: usize = 32;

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

/// The calls whose function the answers of `session` show as stated.
pub(crate) fn sites_shown(session: &Session<'_>) -> BTreeSet<u64> {
    if !session.annotations_shown.get() {
        return BTreeSet::new();
    }
    super::load(session.root, session.binary_id)
        .map(|set| stated(&set).map(|(site, _)| site).collect())
        .unwrap_or_default()
}

/// Whether the code at `site` is of the function at `entry` or of a part of
/// it that stands apart. `build` as for [`onecall::function_holding`].
fn within(
    session: Option<&Session<'_>>,
    index: Option<&FunctionIndex>,
    entry: u64,
    site: u64,
    build: bool,
) -> bool {
    let Some((session, index)) = session.zip(index) else {
        return false;
    };
    match index.containing(site) {
        Containing::Inside(function) if function.address == entry => true,
        Containing::Inside(_) => onecall::function_holding(session, index, site, build)
            .and_then(|(_, parent)| parent)
            .is_some_and(|(parent, _)| parent.address == entry),
        _ => false,
    }
}

const DIRECT: &str = "the instruction there is a direct call, whose function the code says";

fn known(callee: &str) -> String {
    format!("the image itself says what the call there goes to: {callee}")
}

/// The instructions and calls of the function at `entry`, with the functions
/// its image or the exact class of an object proves for them.
fn read_calls(
    session: &Session<'_>,
    entry: u64,
    graph: Option<&str>,
) -> Option<crate::decompile::ReadCode> {
    let (instructions, mut calls) =
        crate::classes::virtual_calls::read_calls(session, entry, graph)?;
    for (site, name) in crate::classes::present::proven_callees(session, entry) {
        if let Some(call) = calls.get_mut(&site) {
            call.callee = Some(name);
        }
    }
    Some((instructions, calls))
}

/// What speaks against showing a call stated to go to `target`: that no
/// code is there, or no call the code leaves open.
struct Checks<'a, 's> {
    session: &'a Session<'s>,
    functions: HashMap<u64, std::result::Result<crate::decompile::ReadCode, String>>,
}

impl Checks<'_, '_> {
    fn read(&mut self, entry: u64) -> &std::result::Result<crate::decompile::ReadCode, String> {
        let session = self.session;
        self.functions.entry(entry).or_insert_with(|| {
            let answer = onecall::decompile(
                session,
                &onecall::Subject::Address(entry),
                onecall::DecompileOptions {
                    max_bytes: 1,
                    tables_first: true,
                    ..Default::default()
                },
            )
            .map_err(|error| format!("{error:#}"))?;
            let Some(graph) = answer["graph"]["artifact_id"].as_str() else {
                return Err(format!(
                    "the function there could not be read ({})",
                    answer["status"].as_str().unwrap_or("failed")
                ));
            };
            read_calls(session, entry, Some(graph))
                .ok_or_else(|| "the calls of the function there could not be read".to_owned())
        })
    }

    fn site(&mut self, index: &FunctionIndex, site: u64) -> Option<String> {
        let Containing::Inside(function) = index.containing(site) else {
            return Some("no function is known to hold this address: no text shows it".to_owned());
        };
        if self.functions.len() >= MAX_CHECKED && !self.functions.contains_key(&function.address) {
            return Some("not checked: too many functions in one answer".to_owned());
        }
        let (instructions, calls) = match self.read(function.address) {
            Ok(read) => read,
            Err(message) => return Some(format!("not checked: {message}")),
        };
        let reason = match calls.get(&site) {
            Some(call) if !call.indirect => DIRECT.to_owned(),
            Some(call) => known(call.callee.as_deref()?),
            None if instructions.contains(&site) => {
                "the instruction there is no call the text shows".to_owned()
            }
            None => format!(
                "no instruction starts there in the code read of {}",
                present::hex(function.address)
            ),
        };
        Some(format!("not shown: {reason}"))
    }

    /// What speaks against the statement that `site` calls `target`.
    fn of(&mut self, index: &FunctionIndex, site: u64, target: u64) -> Option<String> {
        let found: Vec<String> = [self.site(index, site), self.target(index, target)]
            .into_iter()
            .flatten()
            .collect();
        (!found.is_empty()).then(|| found.join("; "))
    }

    fn target(&self, index: &FunctionIndex, target: u64) -> Option<String> {
        if index.at_entry(target).is_some() {
            return None;
        }
        let Ok(Ok((_, image))) = self.session.image() else {
            return None;
        };
        let code = crate::function_index::executable_ranges(image)
            .iter()
            .any(|&(start, end)| (start..end).contains(&target));
        Some(if code {
            "no function is known to start at the target".to_owned()
        } else {
            "the target is outside the image's code".to_owned()
        })
    }
}

/// Adds to the rows of `answer[rows]` that state a call's function what
/// speaks against it: the statement is stored all the same, as a later
/// analysis may know more.
pub fn check(session: &Session<'_>, answer: &mut Value, rows: &str) {
    let is_stated = |row: &Value| row["kind"] == CALL_TARGET;
    let Some(rows) = answer.get_mut(rows).and_then(Value::as_array_mut) else {
        return;
    };
    if !rows.iter().any(is_stated) {
        return;
    }
    let (Ok(set), Ok(Some(index))) = (
        super::load(session.root, session.binary_id),
        session.stored_function_index(),
    ) else {
        return;
    };
    let mut checks = Checks {
        session,
        functions: HashMap::new(),
    };
    for row in rows.iter_mut().filter(|row| is_stated(row)) {
        let Some(site) = row["key"].as_str().and_then(super::parse_address_key) else {
            continue;
        };
        let Some(target) = set
            .get(CALL_TARGET, &super::address_key(site))
            .and_then(|entry| super::parse_address_key(entry.value.as_str()?))
        else {
            continue;
        };
        if let Some(warning) = checks.of(&index, site, target) {
            row["warning"] = json!(warning);
        }
    }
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
    let mut calls = None;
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
        let inside = within(session, index, entry, site, false);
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
        // The image may say the function of an indirect call too.
        let callee = (!places.is_empty())
            .then(|| {
                calls
                    .get_or_insert_with(|| {
                        let session = session?;
                        let (_, calls) = read_calls(session, entry, graph)?;
                        Some(calls)
                    })
                    .as_ref()?
                    .get(&site)?
                    .callee
                    .clone()
            })
            .flatten();
        if callee.is_some() {
            places.clear();
        }
        let name = shown(set, index, target);
        let mut row = json!({
            "site": present::hex(site),
            "target": present::hex(target),
            "name": name,
            "source": "annotation",
        });
        if places.is_empty() {
            row["shown"] = json!(false);
            row["reason"] = json!(if let Some(callee) = &callee {
                known(callee)
            } else if direct {
                DIRECT.to_owned()
            } else if lines.len() < line_count {
                "no indirect call of this address is on the lines returned".to_owned()
            } else {
                "the text prints no indirect call of this address".to_owned()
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
    let mut checks = Checks {
        session,
        functions: HashMap::new(),
    };
    for (site, target) in stated(set) {
        let mut row = if callees {
            if !within(Some(session), index, subject, site, true) {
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
            let caller =
                index.and_then(|index| onecall::function_holding(session, index, site, true));
            let mut row = json!({
                "site": present::hex(site),
                "function": caller.as_ref().map(|(caller, _)| json!({
                    "address": present::hex(caller.address),
                    "name": shown(set, index, caller.address),
                })),
                "source": "annotation",
            });
            // Its own code may be a part of a function, as in the other
            // callers.
            if let (Some(index), Some((_, Some((parent, basis))))) = (index, &caller) {
                let mut of = onecall::fragment_json(index, parent, basis);
                of["name"] = json!(shown(set, Some(index), parent.address));
                row["fragment_of"] = of;
            }
            row
        };
        total += 1;
        if rows.len() < MAX_ROWS
            && let Some(warning) = index.and_then(|index| checks.of(index, site, target))
        {
            row["warning"] = json!(warning);
        }
        if rows.len() < MAX_ROWS {
            rows.push(row);
        }
    }
    (total > 0).then(|| json!({"calls": rows, "total": total, "note": NOTE}))
}
