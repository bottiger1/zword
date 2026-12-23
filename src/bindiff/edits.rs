//! The changed pairs by what they call and say: those that lost and gained
//! the same calls, texts and names are one row, for they are often one change
//! of a function that is compiled into all of them.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use super::{
    facts::{self, Build, Edit},
    features::Features,
    function_ref,
    matcher::{Pair, observed_name},
    weak::whole,
};
use crate::function_index::FunctionIndex;

const MAX_EDITS: usize = 16;
const MAX_FUNCTIONS: usize = 64;
const MAX_COMMON: usize = 24;

pub(super) const NOTE: &str = "Each row is a set of changed pairs that have the same calls, texts and uses of a name (of data, or of a function that is not called there) more (+) or less (-) often in the new build, with the parts split off a function read as its own code. Calls and data go by name, however a build binds them; a function without a name goes by its pair. The same edit in many functions is often one change of a function that is compiled into all of them, or of how the compiler does so. What else differs in a pair is not said here, and data without a name is not compared: a pair is not explained by its row. common_edits counts single edits over all the pairs, whatever else changed in them. pairs_alone_in_their_edit have a set of edits that no other pair has, pairs_without_edit differ in none of this, and pairs_not_read have a call or a text that is not known, or a name in one build where the other uses data without a name, which may be the same data; none of the three is in a row. One address may have two names (functions that the linker folded into one), and the end of an array is where other data begins: a name that may stand for the same in both builds is in no edit, and pairs_with_unsure_names counts the pairs that have one (for their other edits they are in a row or in one of the other counts); pairs_with_unsure_names_alone are those of them that have no other edit and are counted nowhere else: they, the pairs of the rows, pairs_alone_in_their_edit, pairs_without_edit and pairs_not_read are together changed_pairs; where a line may be of another name it says so.";

/// What [`groups`] found.
pub(super) struct Groups {
    pub rows: Vec<Value>,
    /// The edits most pairs have, whatever else changed in them.
    pub common: Vec<Value>,
    /// Pairs whose edits no other pair has, those without one, and those
    /// where they are not known.
    pub single: usize,
    pub without: usize,
    pub unread: usize,
    /// Pairs of the others in which a name differs that may be another name
    /// of the same.
    pub unsure: usize,
    /// Those of them without any other edit.
    pub unsure_alone: usize,
}

pub(super) fn groups<'a>(pairs: &[&Pair], old: &Build<'a>, new: &Build<'a>) -> Groups {
    let mut by_edits: BTreeMap<Vec<Edit>, Vec<&Pair>> = BTreeMap::new();
    let mut by_edit: BTreeMap<Edit, usize> = BTreeMap::new();
    let (mut without, mut unread) = (0, 0);
    let (mut unsure, mut unsure_alone) = (0, 0);
    for pair in pairs {
        let (left, right) = (old.uses(pair.old), new.uses(pair.new));
        let side = |build, facts| facts::Side { build, facts };
        let Some(found) = facts::edits(side(old, &left), side(new, &right)) else {
            unread += 1;
            continue;
        };
        unsure += usize::from(found.unsure);
        match found.lines {
            edits if edits.is_empty() && found.unsure => unsure_alone += 1,
            edits if edits.is_empty() => without += 1,
            edits => {
                for edit in &edits {
                    *by_edit.entry(edit.clone()).or_default() += 1;
                }
                by_edits.entry(edits).or_default().push(pair);
            }
        }
    }
    let single = by_edits.values().filter(|pairs| pairs.len() == 1).count();
    let mut found: Vec<(Vec<Edit>, Vec<&Pair>)> = by_edits
        .into_iter()
        .filter(|(_, pairs)| pairs.len() > 1)
        .collect();
    found.sort_by_key(|(_, pairs)| std::cmp::Reverse(pairs.len()));
    let rows = found
        .iter()
        .map(|(edits, pairs)| {
            let mut listed: Vec<&str> = edits
                .iter()
                .take(MAX_EDITS)
                .map(|edit| edit.text.as_str())
                .collect();
            let more = format!("and {} more", edits.len().saturating_sub(MAX_EDITS));
            if edits.len() > MAX_EDITS {
                listed.push(&more);
            }
            let functions: Vec<Value> = pairs
                .iter()
                .take(MAX_FUNCTIONS)
                .map(|pair| {
                    json!({
                        "old": function_ref(old.index, pair.old, false),
                        "new": function_ref(new.index, pair.new, false),
                    })
                })
                .collect();
            let mut row = json!({
                "pairs": pairs.len(),
                "edits": listed,
                "functions": functions,
            });
            if pairs.len() > MAX_FUNCTIONS {
                row["functions_not_listed"] = json!(pairs.len() - MAX_FUNCTIONS);
            }
            row
        })
        .collect();
    let mut common: Vec<(Edit, usize)> = by_edit
        .into_iter()
        .filter(|(_, pairs)| *pairs > 1)
        .collect();
    common.sort_by_key(|(_, pairs)| std::cmp::Reverse(*pairs));
    let common = common
        .iter()
        .take(MAX_COMMON)
        .map(|(edit, pairs)| json!({ "edit": edit.text, "pairs": pairs }))
        .collect();
    Groups {
        rows,
        common,
        single,
        without,
        unread,
        unsure,
        unsure_alone,
    }
}

/// The changed pairs of parts that belong to `pair`: those its code, or
/// that of a part of it, goes to in the old build.
pub(super) fn changed_parts<'p>(
    pair: &Pair,
    parts: &HashMap<u32, &'p Pair>,
    index: &FunctionIndex,
    features: &Features,
) -> Vec<&'p Pair> {
    let name = |ordinal: u32| observed_name(index, ordinal as usize).map(whole);
    let own = name(pair.old);
    let mut code = vec![pair.old];
    let mut seen: HashSet<u32> = HashSet::from([pair.old]);
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(&part) = code.get(at) {
        at += 1;
        for reference in features.references_of(&features.functions[part as usize]) {
            if !reference.kind.is_transfer() {
                continue;
            }
            let Some(function) = index.at_entry(reference.target) else {
                continue;
            };
            let ordinal = function.ordinal as u32;
            // Another function may call a part too: it is not that one's.
            if own.is_some() && name(ordinal).is_some_and(|name| Some(name) != own) {
                continue;
            }
            if let Some(found) = parts.get(&ordinal)
                && seen.insert(ordinal)
            {
                code.push(ordinal);
                if found.changes != 0 && !found.identical && !found.same_code {
                    out.push(*found);
                }
            }
        }
    }
    out
}
