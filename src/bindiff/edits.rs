//! The changed pairs by what they call and say: those that lost and gained
//! the same calls and texts are one row, for they are often one change of a
//! function that is compiled into all of them.
//!
//! Calls and the functions whose address is taken go by name, whichever way
//! a build binds them, and texts by what they hold. A pair where a call goes
//! to what has no name is counted apart: its edit is not known.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use super::{
    clip_to,
    facts::callee_label,
    features::Features,
    function_ref,
    matcher::{Pair, Resolver, Target, observed_name},
    weak::whole,
};
use crate::{function_index::FunctionIndex, image::Image};

const MAX_EDITS: usize = 16;
const MAX_FUNCTIONS: usize = 64;
const MAX_TEXT: usize = 120;
const MAX_COMMON: usize = 24;
const MAX_PARTS: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Item {
    Call(String),
    Uses(String),
    Text(u64),
}

/// One more or one less of something: whether more, and what.
type Edit = (bool, Item);

pub(super) struct Side<'a> {
    pub index: &'a FunctionIndex,
    pub features: &'a Features,
    pub resolver: Resolver<'a>,
    /// Unnamed functions by what both builds may call their pair.
    pub pairs: HashMap<u32, usize>,
}

impl Side<'_> {
    /// How often a function, the parts split off it included, has each item;
    /// `None` where a call goes to what cannot be named.
    fn items(&self, ordinal: u32, texts: &mut HashMap<u64, u64>) -> Option<BTreeMap<Item, i64>> {
        let name = |ordinal: u32| self.resolver.function_name(ordinal as usize).map(whole);
        let own = name(ordinal);
        let mut code = vec![ordinal];
        let mut out: BTreeMap<Item, i64> = BTreeMap::new();
        let mut at = 0;
        while let Some(&part) = code.get(at) {
            at += 1;
            let function = &self.features.functions[part as usize];
            for reference in self.features.references_of(function) {
                let target =
                    self.resolver
                        .target(reference.kind, reference.target, reference.width);
                let label = match target {
                    Target::Function(callee) | Target::Indirect(_, callee) => {
                        if name(callee).is_some() && name(callee) == own {
                            if !code.contains(&callee) && code.len() < MAX_PARTS {
                                code.push(callee);
                            }
                            continue;
                        }
                        match name(callee) {
                            Some(name) => callee_label(name),
                            None => {
                                format!("a function without a name ({})", self.pairs.get(&callee)?)
                            }
                        }
                    }
                    Target::Import(name) => callee_label(name),
                    Target::String(hash) => {
                        texts.entry(hash).or_insert(reference.target);
                        *out.entry(Item::Text(hash)).or_default() += 1;
                        continue;
                    }
                    Target::Other => {
                        let inside = code.iter().any(|part| {
                            let part = &self.features.functions[*part as usize];
                            (part.address..part.end).contains(&reference.target)
                        });
                        if reference.kind.is_transfer() && !inside {
                            return None;
                        }
                        continue;
                    }
                };
                let item = if reference.kind.is_transfer() {
                    Item::Call(label)
                } else {
                    Item::Uses(label)
                };
                *out.entry(item).or_default() += 1;
            }
        }
        Some(out)
    }
}

/// What [`groups`] found.
pub(super) struct Groups {
    pub rows: Vec<Value>,
    /// The edits most pairs have, whatever else changed in them.
    pub common: Vec<Value>,
    /// Pairs whose edit no other pair has, those without one, and those
    /// where it is not known.
    pub single: usize,
    pub without: usize,
    pub unread: usize,
}

pub(super) fn groups(
    pairs: &[&Pair],
    old: &Side<'_>,
    new: &Side<'_>,
    images: (&Image, &Image),
) -> Groups {
    let mut texts = [HashMap::new(), HashMap::new()];
    let mut by_edits: HashMap<Vec<Edit>, Vec<&Pair>> = HashMap::new();
    let mut by_edit: HashMap<Edit, usize> = HashMap::new();
    let (mut without, mut unread) = (0, 0);
    for pair in pairs {
        let (Some(left), Some(right)) = (
            old.items(pair.old, &mut texts[0]),
            new.items(pair.new, &mut texts[1]),
        ) else {
            unread += 1;
            continue;
        };
        let mut edits: Vec<Edit> = Vec::new();
        for (item, count) in &left {
            let other = right.get(item).copied().unwrap_or(0);
            if other != *count {
                edits.push((other > *count, item.clone()));
            }
        }
        edits.extend(
            right
                .keys()
                .filter(|item| !left.contains_key(item))
                .map(|item| (true, item.clone())),
        );
        if edits.is_empty() {
            without += 1;
            continue;
        }
        edits.sort();
        for edit in &edits {
            *by_edit.entry(edit.clone()).or_default() += 1;
        }
        by_edits.entry(edits).or_default().push(pair);
    }
    let text = |hash: &u64| {
        let read =
            |side: usize, image: &Image| super::features::string_at(image, *texts[side].get(hash)?);
        read(0, images.0).or_else(|| read(1, images.1)).map_or_else(
            || "a text that could not be read".to_owned(),
            |text| clip_to(&text, MAX_TEXT),
        )
    };
    let say = |(more, item): &Edit| {
        let sign = if *more { '+' } else { '-' };
        match item {
            Item::Call(name) => format!("{sign}call {name}"),
            Item::Uses(name) => format!("{sign}uses {name}"),
            Item::Text(hash) => format!("{sign}text {}", text(hash)),
        }
    };
    let single = by_edits.values().filter(|pairs| pairs.len() == 1).count();
    let mut found: Vec<(Vec<Edit>, Vec<&Pair>)> = by_edits
        .into_iter()
        .filter(|(_, pairs)| pairs.len() > 1)
        .collect();
    found.sort_by(|a, b| b.1.len().cmp(&a.1.len()).then_with(|| a.0.cmp(&b.0)));
    let rows = found
        .iter()
        .map(|(edits, pairs)| {
            let mut listed: Vec<String> = edits.iter().take(MAX_EDITS).map(&say).collect();
            if edits.len() > MAX_EDITS {
                listed.push(format!("and {} more", edits.len() - MAX_EDITS));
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
            json!({
                "pairs": pairs.len(),
                "edits": listed,
                "functions": functions,
                "functions_left_out": pairs.len().saturating_sub(MAX_FUNCTIONS),
            })
        })
        .collect();
    let mut common: Vec<(Edit, usize)> = by_edit
        .into_iter()
        .filter(|(_, pairs)| *pairs > 1)
        .collect();
    common.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let common = common
        .iter()
        .take(MAX_COMMON)
        .map(|(edit, pairs)| json!({ "edit": say(edit), "pairs": pairs }))
        .collect();
    Groups {
        rows,
        common,
        single,
        without,
        unread,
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
