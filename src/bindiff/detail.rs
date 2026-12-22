//! What differs inside one matched pair: basic blocks, calls, strings,
//! constants and data places from a fresh decode of both bodies, and a line
//! diff of the two pseudocode texts with addresses normalised.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
};

use serde_json::{Value, json};

use crate::{function_index::FunctionIndex, image::Image, onecall::hex};

use super::{
    extents::{Extents, Objects},
    features::{
        Decoded, Features, FunctionDecoder, Hash, Isa, Layout, mapped_bytes, short_string_at,
        string_at,
    },
    matcher::{
        DataMap, DeepKeys, Identity, KeyContext, OneTable, QUALIFIERS, READ_ONLY_VALUE, Resolver,
        Target, UNPROVEN, combined_tokens, dice, name_hash, objects_differ, observed_name,
        reference_keys, same_object, settle, source, thunk_import,
    },
    result::Diff,
};

/// Rows of each block and reference list in a reply.
const MAX_LISTED: usize = 64;
/// Block pairs scored after equal blocks are paired.
const MAX_BLOCK_SCORES: usize = 250_000;
const MIN_BLOCK_SCORE: u32 = 500;
/// Pseudocode lines compared on each side.
pub(crate) const MAX_DIFF_LINES: usize = 20_000;
/// Edit distance at which the line diff gives up.
const MAX_EDITS: usize = 2_000;
/// Levels of anchors the anchored diff looks for inside a part between
/// two anchors before it gives that part as replaced.
const MAX_ANCHOR_DEPTH: usize = 8;
/// Line comparisons the shortest diffs of the parts between anchors may
/// take in all (each costs up to its lines times [`MAX_EDITS`]).
const MAX_ANCHORED_WORK: usize = 100_000_000;
const CONTEXT_LINES: usize = 3;

/// One build of the pair.
pub(crate) struct PairSide<'a> {
    pub index: &'a FunctionIndex,
    pub features: &'a Features,
    pub image: &'a Image,
    pub ordinal: u32,
    /// The build's annotations (names imported from a symbol list).
    pub annotated: Option<&'a crate::annotations::AnnotationSet>,
}

/// Map ordinals of either build to pair indexes.
pub(crate) struct PairMap {
    old: HashMap<u32, u32>,
    new: HashMap<u32, u32>,
}

impl PairMap {
    pub fn new(diff: &Diff) -> Self {
        let mut map = Self {
            old: HashMap::with_capacity(diff.pairs.len()),
            new: HashMap::with_capacity(diff.pairs.len()),
        };
        for (at, pair) in diff.pairs.iter().enumerate() {
            map.old.insert(pair.old, at as u32);
            map.new.insert(pair.new, at as u32);
        }
        map
    }

    fn of(&self, is_new: bool, ordinal: u32) -> Option<u32> {
        if is_new {
            self.new.get(&ordinal).copied()
        } else {
            self.old.get(&ordinal).copied()
        }
    }
}

/// The name a matched pair shows in normalised text and call lists: a
/// readable name no other pair prints alike, else that name with `/fn_<pair>`,
/// else `fn_<pair>`. Two pairs never share a label, so two different
/// callees never read alike.
struct Labeller<'a> {
    diff: &'a Diff,
    pairs: &'a PairMap,
    old_index: &'a FunctionIndex,
    new_index: &'a FunctionIndex,
    old_annotated: Option<&'a crate::annotations::AnnotationSet>,
    new_annotated: Option<&'a crate::annotations::AnnotationSet>,
    /// How many pairs each readable name is the name of, counted on first
    /// use.
    shown: std::cell::OnceCell<HashMap<String, usize>>,
    /// The imports of either build by how pseudocode prints them.
    imports: std::cell::OnceCell<HashMap<String, HashSet<String>>>,
}

impl<'a> Labeller<'a> {
    fn new(diff: &'a Diff, pairs: &'a PairMap, old: &PairSide<'a>, new: &PairSide<'a>) -> Self {
        Self {
            diff,
            pairs,
            old_index: old.index,
            new_index: new.index,
            old_annotated: old.annotated,
            new_annotated: new.annotated,
            shown: std::cell::OnceCell::new(),
            imports: std::cell::OnceCell::new(),
        }
    }

    fn printed(&self, name: &str) -> String {
        crate::decompile::callees::display_name(name, &self.old_index.header.format)
    }

    /// The imports of either build by how pseudocode prints them.
    fn imports(&self) -> &HashMap<String, HashSet<String>> {
        self.imports.get_or_init(|| {
            let mut imports: HashMap<String, HashSet<String>> = HashMap::new();
            for index in [self.old_index, self.new_index] {
                for ordinal in 0..index.name_count() {
                    let name = index.name(ordinal);
                    let import = match name.kind {
                        crate::function_index::NameKind::Import
                        | crate::function_index::NameKind::ImportThunk => name.name,
                        _ => continue,
                    };
                    if !import.is_empty() {
                        imports
                            .entry(self.printed(import))
                            .or_default()
                            .insert(import.to_owned());
                    }
                }
                for ordinal in 0..index.len() {
                    if let Some(import) = thunk_import(index, ordinal) {
                        imports
                            .entry(self.printed(import))
                            .or_default()
                            .insert(import.to_owned());
                    }
                }
            }
            imports
        })
    }

    /// Whether an import prints like another import, or like a pair.
    fn import_shared(&self, import: &str) -> bool {
        let printed = self.printed(import);
        self.imports()
            .get(&printed)
            .is_some_and(|names| names.len() > 1)
            || self.shown().contains_key(&printed)
    }

    fn shown(&self) -> &HashMap<String, usize> {
        self.shown.get_or_init(|| {
            let mut shown: HashMap<String, usize> = HashMap::new();
            for other in 0..self.diff.pairs.len() as u32 {
                if let Some(name) = self.readable(other) {
                    *shown.entry(self.printed(&name)).or_default() += 1;
                }
            }
            shown
        })
    }

    fn label(&self, pair: u32) -> String {
        let Some(name) = self.readable(pair) else {
            return format!("fn_{pair}");
        };
        // Counted as pseudocode prints it: two symbols that demangle alike
        // (overloads) print alike. A name another pair or an import prints
        // too, or one that reads as a label of its own, keeps the pair it
        // names.
        let printed = self.printed(&name);
        if self.shown().get(&printed) == Some(&1)
            && !self.imports().contains_key(&printed)
            && !printed.starts_with("fn_")
        {
            name
        } else {
            format!("{name}/fn_{pair}")
        }
    }

    /// A pair's readable name: the name either build's tables give, else
    /// the annotated name both builds give (a name imported into stripped
    /// builds), as pseudocode prints it.
    fn readable(&self, pair: u32) -> Option<String> {
        let row = &self.diff.pairs[pair as usize];
        if let Some(name) = observed_name(self.old_index, row.old as usize)
            .or_else(|| observed_name(self.new_index, row.new as usize))
        {
            return Some(name.to_owned());
        }
        let annotated = |set: Option<&crate::annotations::AnnotationSet>,
                         index: &FunctionIndex,
                         ordinal: u32| {
            let address = index.function(ordinal as usize).address;
            set?.function_name(address)
                .map(|name| crate::decompile::callees::display_name(name, &index.header.format))
        };
        match (
            annotated(self.old_annotated, self.old_index, row.old),
            annotated(self.new_annotated, self.new_index, row.new),
        ) {
            (Some(old), Some(new)) if old == new => Some(old),
            _ => None,
        }
    }

    fn function(&self, is_new: bool, ordinal: u32, index: &FunctionIndex) -> String {
        match self.pairs.of(is_new, ordinal) {
            Some(pair) => self.label(pair),
            None => {
                let address = index.function(ordinal as usize).address;
                format!(
                    "{} function {} (unmatched)",
                    if is_new { "new" } else { "old" },
                    hex(address)
                )
            }
        }
    }
}

fn decode(side: &PairSide<'_>, isa: Isa) -> Decoded {
    let function = &side.features.functions[side.ordinal as usize];
    let mut decoded = FunctionDecoder::new(side.image, isa).decode(function.address, function.end);
    // What the function's switches say of its references, as stored: the
    // decoder alone does not know.
    for (reference, stored) in decoded
        .references
        .iter_mut()
        .zip(side.features.references_of(function))
    {
        if (reference.target, reference.instruction, reference.width)
            == (stored.target, stored.instruction, stored.width)
        {
            (reference.view, reference.indexed) = (stored.view, stored.indexed);
        }
    }
    decoded
}

/// The identities of one body's references, and the context they are keyed
/// in, for `run`.
#[allow(clippy::too_many_arguments)]
fn keyed<R>(
    decoded: &Decoded,
    side: &PairSide<'_>,
    resolver: &Resolver<'_>,
    pairs: &PairMap,
    is_new: bool,
    use_names: bool,
    map: &DataMap,
    slot_only: &dyn Fn(u32) -> bool,
    dependent: &dyn Fn(u32) -> bool,
    known: &dyn Fn(u32) -> bool,
    decided: &dyn Fn(u32) -> bool,
    run: impl FnOnce(&[Identity], &KeyContext<'_, '_>) -> R,
) -> R {
    let identities: Vec<Identity> = decoded
        .references
        .iter()
        .map(|reference| resolver.identity(reference.kind, reference.target, reference.width))
        .collect();
    let name_of = |ordinal| {
        use_names
            .then(|| observed_name(side.index, ordinal as usize).map(name_hash))
            .flatten()
    };
    let pair_of = |ordinal| pairs.of(is_new, ordinal).filter(|pair| known(*pair));
    let within = |ordinal| pairs.of(is_new, ordinal).filter(|pair| decided(*pair));
    let context = KeyContext {
        resolver,
        pair_of: &pair_of,
        name_of: &name_of,
        use_names,
        map,
        is_old: !is_new,
        deep: &DeepKeys::default(),
        slot_only,
        // The pair view lists a call into a group as unproven even where
        // the classification found every member the same.
        group_key: &|_| None,
        dependent,
        bare: false,
        within: Some(&within),
    };
    run(&identities, &context)
}

/// Per instruction: the strict token combined with what its references
/// name, as [`super::matcher::combined_tokens`] does from stored features.
fn tokens(decoded: &Decoded, keys: &[(u8, u64)]) -> Vec<u32> {
    let strict: Vec<u32> = decoded
        .instructions
        .iter()
        .map(|instruction| instruction.strict)
        .collect();
    combined_tokens(&strict, &decoded.references, keys)
}

/// The data places one body refers to that the other does not refer to
/// the same way (where it lies, or what it holds), as display labels:
/// those whose key tag is one of `tags` (places, or read-only values).
fn data_places(
    decoded: &Decoded,
    resolver: &Resolver<'_>,
    keys: &[(u8, u64)],
    other: &[(u8, u64)],
    tags: &[u8],
) -> Vec<String> {
    let mut counts: HashMap<(u8, u64), usize> = HashMap::new();
    for key in other {
        *counts.entry(*key).or_default() += 1;
    }
    let mut out = Vec::new();
    for (reference, key) in decoded.references.iter().zip(keys) {
        if reference.kind.is_transfer() || !tags.contains(&(key.0 & !QUALIFIERS)) {
            continue;
        }
        match counts.get_mut(key) {
            Some(count) if *count > 0 => *count -= 1,
            _ => out.push(resolver.data_label(reference.target)),
        }
    }
    out.sort();
    out.dedup();
    out
}

/// The key tags of data places listed under `data`: mapped, named,
/// read-only holding pointers, and unmapped places.
const DATA_TAGS: [u8; 4] = [5, 6, 7, 9];

/// The key tags of every place a body refers to as data: [`DATA_TAGS`]
/// and read-only values, which are listed under `constants`.
const PLACE_TAGS: [u8; 5] = [5, 6, 7, 9, READ_ONLY_VALUE];

/// The addresses of the data places of one body whose keys `other` does
/// not have, as [`data_places`] counts them.
fn differing_places(decoded: &Decoded, keys: &[(u8, u64)], other: &[(u8, u64)]) -> HashSet<u64> {
    let mut counts: HashMap<(u8, u64), usize> = HashMap::new();
    for key in other {
        *counts.entry(*key).or_default() += 1;
    }
    let mut out = HashSet::new();
    for (reference, key) in decoded.references.iter().zip(keys) {
        if reference.kind.is_transfer() || !PLACE_TAGS.contains(&(key.0 & !QUALIFIERS)) {
            continue;
        }
        match counts.get_mut(key) {
            Some(count) if *count > 0 => *count -= 1,
            _ => {
                out.insert(reference.target);
            }
        }
    }
    out
}

/// The references of one body whose keys are unproven (see
/// [`super::matcher::UNPROVEN`]), as display labels: a call or a function
/// taken as data by its name or address, a place by its data name and
/// address.
fn unproven_references(
    decoded: &Decoded,
    side: &PairSide<'_>,
    resolver: &Resolver<'_>,
    keys: &[(u8, u64)],
) -> Vec<String> {
    let mut out: Vec<String> = decoded
        .references
        .iter()
        .zip(keys)
        .filter(|(_, key)| key.0 & UNPROVEN != 0)
        .map(
            |(reference, _)| match side.index.at_entry(reference.target) {
                Some(function) => match side.index.function_name(&function) {
                    Some(name) if !name.name.is_empty() => {
                        format!("function {} ({})", name.name, hex(reference.target))
                    }
                    _ => format!("function at {}", hex(reference.target)),
                },
                None if reference.kind.is_transfer() => {
                    format!("code at {}", hex(reference.target))
                }
                None => resolver.data_label(reference.target),
            },
        )
        .collect();
    out.sort();
    out.dedup();
    out
}

fn block_json(decoded: &Decoded, first: u32, end: u32) -> Value {
    let start = decoded.instructions[first as usize].address;
    let last = decoded.instructions[end as usize - 1].address;
    json!({
        "address": hex(start),
        "last_instruction": hex(last),
        "instructions": end - first,
    })
}

fn sequence(tokens: &[u32], first: u32, end: u32) -> &[u32] {
    &tokens[first as usize..end as usize]
}

/// Pair the basic blocks of two bodies and list what changed.
fn blocks(old: &Decoded, old_tokens: &[u32], new: &Decoded, new_tokens: &[u32]) -> Value {
    let old_blocks = old.blocks();
    let new_blocks = new.blocks();
    let hash_of = |tokens: &[u32]| {
        let mut hash = Hash::new(b'B');
        for token in tokens {
            hash.u32(*token);
        }
        hash.finish()
    };
    let mut by_hash: BTreeMap<u64, Vec<usize>> = BTreeMap::new();
    for (at, block) in old_blocks.iter().enumerate() {
        by_hash
            .entry(hash_of(sequence(old_tokens, block.first, block.end)))
            .or_default()
            .push(at);
    }
    for list in by_hash.values_mut() {
        list.reverse();
    }
    let mut old_used = vec![false; old_blocks.len()];
    let mut new_used = vec![false; new_blocks.len()];
    let mut unchanged = 0;
    for (at, block) in new_blocks.iter().enumerate() {
        if let Some(list) = by_hash.get_mut(&hash_of(sequence(new_tokens, block.first, block.end)))
            && let Some(old_at) = list.pop()
        {
            old_used[old_at] = true;
            new_used[at] = true;
            unchanged += 1;
        }
    }
    let rest_old: Vec<usize> = (0..old_blocks.len()).filter(|at| !old_used[*at]).collect();
    let rest_new: Vec<usize> = (0..new_blocks.len()).filter(|at| !new_used[*at]).collect();
    let mut changed = Vec::new();
    let bounded = rest_old.len().saturating_mul(rest_new.len()) > MAX_BLOCK_SCORES;
    if !bounded {
        let sorted = |tokens: &[u32]| {
            let mut tokens = tokens.to_vec();
            tokens.sort_unstable();
            tokens
        };
        let old_sorted: Vec<Vec<u32>> = rest_old
            .iter()
            .map(|at| {
                let block = &old_blocks[*at];
                sorted(sequence(old_tokens, block.first, block.end))
            })
            .collect();
        let new_sorted: Vec<Vec<u32>> = rest_new
            .iter()
            .map(|at| {
                let block = &new_blocks[*at];
                sorted(sequence(new_tokens, block.first, block.end))
            })
            .collect();
        let mut scored = Vec::new();
        for (i, left) in old_sorted.iter().enumerate() {
            for (j, right) in new_sorted.iter().enumerate() {
                let score = dice(left, right).unwrap_or(0);
                if score >= MIN_BLOCK_SCORE {
                    scored.push((std::cmp::Reverse(score), rest_old[i], rest_new[j]));
                }
            }
        }
        scored.sort_unstable();
        for (std::cmp::Reverse(score), o, n) in scored {
            if !old_used[o] && !new_used[n] {
                old_used[o] = true;
                new_used[n] = true;
                changed.push((o, n, score));
            }
        }
        changed.sort_unstable_by_key(|(o, _, _)| *o);
    }
    let removed: Vec<usize> = (0..old_blocks.len()).filter(|at| !old_used[*at]).collect();
    let added: Vec<usize> = (0..new_blocks.len()).filter(|at| !new_used[*at]).collect();
    json!({
        "old_blocks": old_blocks.len(),
        "new_blocks": new_blocks.len(),
        "unchanged": unchanged,
        "changed_total": changed.len(),
        "changed": changed.iter().take(MAX_LISTED).map(|(o, n, score)| json!({
            "old": block_json(old, old_blocks[*o].first, old_blocks[*o].end),
            "new": block_json(new, new_blocks[*n].first, new_blocks[*n].end),
            "similarity": score,
        })).collect::<Vec<_>>(),
        "removed_total": removed.len(),
        "removed": removed.iter().take(MAX_LISTED).map(|at| block_json(old, old_blocks[*at].first, old_blocks[*at].end)).collect::<Vec<_>>(),
        "added_total": added.len(),
        "added": added.iter().take(MAX_LISTED).map(|at| block_json(new, new_blocks[*at].first, new_blocks[*at].end)).collect::<Vec<_>>(),
        "pairing": if bounded { "equal_blocks_only" } else { "equal_then_similar" },
    })
}

/// Calls of one body, each as what it calls (a pair, an import, an
/// unmatched function or an address) and its display label; strings and
/// constants as display labels.
fn references(
    decoded: &Decoded,
    side: &PairSide<'_>,
    resolver: &Resolver<'_>,
    labeller: &Labeller<'_>,
    is_new: bool,
) -> (Vec<(String, String)>, [Vec<String>; 2]) {
    let (mut calls, mut strings) = (Vec::new(), Vec::new());
    for reference in &decoded.references {
        let target = resolver.target(reference.kind, reference.target, reference.width);
        if reference.kind.is_transfer() {
            // An import at a version is named with it: `ext@VERS_1`. A
            // slot bound to a function of the image's own says so, with
            // the version that keys it.
            let defined = resolver.defined_at(reference.kind, reference.target);
            let import = |name: &str| match defined {
                Some((own, "")) => format!("{own} (defined)"),
                Some((own, version)) => format!("{own}@{version} (defined)"),
                None => match resolver.import_version(reference.kind, reference.target) {
                    Some(version) => format!("{name}@{version}"),
                    None => name.to_owned(),
                },
            };
            let label = match target {
                Target::Function(ordinal) => labeller.function(is_new, ordinal, side.index),
                Target::Import(name) => import(name),
                _ => format!("{} (no function or import)", hex(reference.target)),
            };
            let key = match target {
                Target::Function(ordinal) => match labeller.pairs.of(is_new, ordinal) {
                    Some(pair) => format!("pair {pair}"),
                    None => format!("unmatched {is_new} {ordinal}"),
                },
                Target::Import(name) => format!("import {}", import(name)),
                _ => format!("address {is_new} {}", reference.target),
            };
            calls.push((key, label));
        } else if let Target::String(_) = target
            && let Some(text) = string_at(side.image, reference.target)
                .or_else(|| short_string_at(side.image, reference.target))
        {
            strings.push(text);
        }
    }
    let constants = decoded.constants.iter().map(|value| hex(*value)).collect();
    (calls, [strings, constants])
}

/// The labels of calls of `left` whose callee `right` does not call as
/// often.
fn calls_minus(left: &[(String, String)], right: &[(String, String)]) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for (key, _) in right {
        *counts.entry(key).or_default() += 1;
    }
    let mut out = Vec::new();
    for (key, label) in left {
        match counts.get_mut(key.as_str()) {
            Some(count) if *count > 0 => *count -= 1,
            _ => out.push(label.clone()),
        }
    }
    out.sort();
    out
}

/// Items of `left` missing from `right`, with multiplicity.
fn minus(left: &[String], right: &[String]) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for item in right {
        *counts.entry(item).or_default() += 1;
    }
    let mut out = Vec::new();
    for item in left {
        match counts.get_mut(item.as_str()) {
            Some(count) if *count > 0 => *count -= 1,
            _ => out.push(item.clone()),
        }
    }
    out.sort();
    out
}

fn listed(items: Vec<String>) -> Value {
    json!({
        "total": items.len(),
        "items": items.into_iter().take(MAX_LISTED).collect::<Vec<_>>(),
    })
}

/// Blocks and references of a pair, and the addresses of each side's
/// data places the other side has nothing compared equal to (old, new).
pub(crate) fn code(
    diff: &Diff,
    pairs: &PairMap,
    old: &PairSide<'_>,
    new: &PairSide<'_>,
    isa: Isa,
) -> (Value, [HashSet<u64>; 2]) {
    let old_resolver = Resolver::new(old.features, old.index, new.features, new.index);
    let new_resolver = Resolver::new(new.features, new.index, old.features, old.index);
    let old_decoded = decode(old, isa);
    let new_decoded = decode(new, isa);
    let use_names = diff.header.use_names;
    let map = DataMap::build(
        &old_resolver,
        &new_resolver,
        diff.pairs
            .iter()
            .enumerate()
            // As in the matcher: a slot pairing casts no vote on data.
            .filter(|(_, pair)| pair.basis != super::matcher::basis::VTABLE_SLOT)
            // Nor does a late one.
            .filter(|(_, pair)| pair.sources & source::BARE == 0)
            .map(|(at, pair)| (at as u32, pair.old, pair.new, pair.basis)),
        use_names,
    );
    let slot_only = |pair: u32| {
        diff.pairs
            .get(pair as usize)
            .is_some_and(|pair| pair.basis == super::matcher::basis::VTABLE_SLOT)
    };
    // As in the matcher: a call to a pair that rests on its callers'
    // evidence is not proven by it.
    let dependent = |pair: u32| {
        diff.pairs
            .get(pair as usize)
            .is_some_and(super::matcher::rests_on_callers)
    };
    let late = |pair: u32| {
        let pair = diff.pairs.get(pair as usize);
        pair.filter(|pair| pair.sources & source::BARE != 0)
    };
    // The references of both bodies, where `known` says which pairs count.
    let old_keyed = |known: &dyn Fn(u32) -> bool,
                     run: &mut dyn FnMut(&[Identity], &KeyContext<'_, '_>)| {
        keyed(
            &old_decoded,
            old,
            &old_resolver,
            pairs,
            false,
            use_names,
            &map,
            &slot_only,
            &dependent,
            known,
            &|pair| late(pair).is_none(),
            run,
        );
    };
    let new_keyed = |known: &dyn Fn(u32) -> bool,
                     run: &mut dyn FnMut(&[Identity], &KeyContext<'_, '_>)| {
        keyed(
            &new_decoded,
            new,
            &new_resolver,
            pairs,
            true,
            use_names,
            &map,
            &slot_only,
            &dependent,
            known,
            &|pair| late(pair).is_none(),
            run,
        );
    };
    let (mut old_keys, mut new_keys) = (Vec::new(), Vec::new());
    let not_late = |pair: u32| late(pair).is_none();
    old_keyed(&not_late, &mut |identities, context| {
        old_keys = reference_keys(identities, &old_decoded.references, context);
    });
    new_keyed(&not_late, &mut |identities, context| {
        new_keys = reference_keys(identities, &new_decoded.references, context);
    });
    // As in the matcher: what one symbol table alone keeps apart, for a late
    // pair and for one found the same without it. No other compares so.
    let own = pairs
        .of(false, old.ordinal)
        .and_then(|pair| diff.pairs.get(pair as usize))
        .map_or(0, |pair| pair.sources);
    if own & (source::BARE | source::SETTLED) != 0 {
        // A pair settled so is to the others the changed one it was.
        let known = |pair: u32| {
            diff.pairs.get(pair as usize).is_some_and(|pair| {
                (pair.identical || pair.same_code) && pair.sources & source::SETTLED == 0
            })
        };
        let extents = Extents {
            old: Objects::new(old.image),
            new: Objects::new(new.image),
        };
        let references = [&old_decoded.references, &new_decoded.references];
        old_keyed(&known, &mut |old_identities, old_context| {
            new_keyed(&known, &mut |new_identities, new_context| {
                let one = OneTable {
                    by_late: &|| {
                        [
                            reference_keys(old_identities, references[0], old_context),
                            reference_keys(new_identities, references[1], new_context),
                        ]
                    },
                    object: &|at| {
                        same_object(
                            &extents,
                            [old_context, new_context],
                            references.map(|references| &references[at]),
                        )
                    },
                    differs: &|at| {
                        objects_differ(
                            &extents,
                            [old_context, new_context],
                            references.map(|references| &references[at]),
                        )
                    },
                    only: &|at| {
                        let [old, new] = references.map(|references| references[at].target);
                        extents.only(old, new)
                    },
                    late: false,
                };
                settle(&mut old_keys, &mut new_keys, Some(&one));
            });
        });
    }
    let old_tokens = tokens(&old_decoded, &old_keys);
    let new_tokens = tokens(&new_decoded, &new_keys);
    let labeller = Labeller::new(diff, pairs, old, new);
    let (old_calls, [old_strings, old_constants]) =
        references(&old_decoded, old, &old_resolver, &labeller, false);
    let (new_calls, [new_strings, new_constants]) =
        references(&new_decoded, new, &new_resolver, &labeller, true);
    let differing = [
        differing_places(&old_decoded, &old_keys, &new_keys),
        differing_places(&new_decoded, &new_keys, &old_keys),
    ];
    let value = json!({
        "blocks": blocks(&old_decoded, &old_tokens, &new_decoded, &new_tokens),
        "calls": {
            "added": listed(calls_minus(&new_calls, &old_calls)),
            "removed": listed(calls_minus(&old_calls, &new_calls)),
        },
        "strings": {
            "added": listed(minus(&new_strings, &old_strings)),
            "removed": listed(minus(&old_strings, &new_strings)),
        },
        "constants": {
            "added": listed([minus(&new_constants, &old_constants), data_places(&new_decoded, &new_resolver, &new_keys, &old_keys, &[READ_ONLY_VALUE])].concat()),
            "removed": listed([minus(&old_constants, &new_constants), data_places(&old_decoded, &old_resolver, &old_keys, &new_keys, &[READ_ONLY_VALUE])].concat()),
        },
        "data": {
            "added": listed(data_places(&new_decoded, &new_resolver, &new_keys, &old_keys, &DATA_TAGS)),
            "removed": listed(data_places(&old_decoded, &old_resolver, &old_keys, &new_keys, &DATA_TAGS)),
        },
        "unproven": {
            "old": listed(unproven_references(&old_decoded, old, &old_resolver, &old_keys)),
            "new": listed(unproven_references(&new_decoded, new, &new_resolver, &new_keys)),
        },
        "instructions": {"old": old_decoded.instructions.len(), "new": new_decoded.instructions.len()},
    });
    (value, differing)
}

/// One pseudocode line and, per token, the addresses of the instructions
/// it was printed from (`None` where that is not known).
pub(crate) struct SourceText {
    pub text: String,
    pub tokens: Vec<(usize, usize, Option<Vec<u64>>)>,
    /// The functions the decompiler printed by name: start, length and
    /// entry address.
    pub functions: Vec<(usize, usize, u64)>,
}

/// What the operands of a function's instructions use as addresses.
#[derive(Default)]
pub(crate) struct OperandAddresses {
    /// Per instruction: the addresses its operands name (a target, a
    /// proven immediate) and the displacements it adds to a register.
    by_instruction: HashMap<u64, (Vec<u64>, Vec<u64>)>,
    /// Every address an operand names.
    targets: Vec<u64>,
    /// The data places the other build has nothing compared equal to.
    differing: HashSet<u64>,
}

/// Most displacements combined with the targets when a line's
/// instructions are not known.
const MAX_FOLDED: usize = 1 << 16;

impl OperandAddresses {
    fn new(side: &PairSide<'_>, isa: Isa, decoded: &Decoded) -> Self {
        let mut out = Self::default();
        for reference in &decoded.references {
            let Some(instruction) = decoded.instructions.get(reference.instruction as usize) else {
                continue;
            };
            out.by_instruction
                .entry(instruction.address)
                .or_default()
                .0
                .push(reference.target);
            out.targets.push(reference.target);
        }
        out.targets.sort_unstable();
        out.targets.dedup();
        if let Isa::X86 { bits } = isa {
            let function = &side.features.functions[side.ordinal as usize];
            let bytes = mapped_bytes(side.image, function.address, function.end);
            let mut decoder = iced_x86::Decoder::with_ip(
                bits,
                &bytes,
                function.address,
                iced_x86::DecoderOptions::NONE,
            );
            for instruction in &mut decoder {
                for operand in 0..instruction.op_count() {
                    if instruction.op_kind(operand) == iced_x86::OpKind::Memory
                        && !instruction.is_ip_rel_memory_operand()
                        && (instruction.memory_base() != iced_x86::Register::None
                            || instruction.memory_index() != iced_x86::Register::None)
                        && instruction.memory_displacement64() != 0
                    {
                        out.by_instruction
                            .entry(instruction.ip())
                            .or_default()
                            .1
                            .push(instruction.memory_displacement64());
                    }
                }
            }
        }
        out
    }

    /// Whether `value` is an address the operands of `instructions` use:
    /// one they name, or one they compute by adding a displacement to an
    /// address the function names (`lea` of a table, then an index with an
    /// offset; MSVC's image base plus an offset), as decompile folds them
    /// into one number. `None`: any instruction of the function.
    fn contains(&self, value: u64, instructions: Option<&[u64]>) -> bool {
        let facts = |address: &u64| self.by_instruction.get(address);
        let folded = |displacement: &u64| {
            self.targets
                .iter()
                .any(|target| target.wrapping_add(*displacement) == value)
        };
        match instructions {
            Some(instructions) => instructions
                .iter()
                .filter_map(facts)
                .any(|(named, added)| named.contains(&value) || added.iter().any(folded)),
            None => {
                self.targets.binary_search(&value).is_ok()
                    || self
                        .by_instruction
                        .values()
                        .flat_map(|(_, added)| added)
                        .take(MAX_FOLDED)
                        .any(folded)
            }
        }
    }
}

/// Rewrites the addresses in pseudocode of one build so the text of two
/// builds compares: a function becomes its pair label, an address inside
/// the function `L<n>`, a string its quoted text, other mapped addresses
/// `data_<n>`, and the offset from the address of a data name or label
/// `off_<n>`, numbered by first use. Data and offsets are renamed only
/// where the place compares equal to one of the other build (the same
/// bytes, moved); a place the comparison lists as differing stays as
/// printed. A number is rewritten only where the instructions the
/// decompiler printed it from use it as an address: a constant that
/// equals an address used elsewhere, or that falls in a mapped range,
/// stays a number, as decompile shows it.
pub(crate) struct Normaliser<'a> {
    labeller: &'a Labeller<'a>,
    side: &'a PairSide<'a>,
    layout: Layout,
    addresses: &'a OperandAddresses,
    is_new: bool,
    labels: HashMap<u64, String>,
    offsets: HashMap<u64, String>,
    data_names: Option<HashMap<&'a str, u64>>,
    /// The address last written as a label on the current line, and where
    /// its label starts and ends in the output.
    last: Option<(usize, usize, u64)>,
    next_label: usize,
    next_data: usize,
    next_offset: usize,
}

impl<'a> Normaliser<'a> {
    fn new(
        labeller: &'a Labeller<'a>,
        side: &'a PairSide<'a>,
        is_new: bool,
        addresses: &'a OperandAddresses,
    ) -> Self {
        Self {
            labeller,
            side,
            layout: Layout::new(side.image),
            addresses,
            is_new,
            labels: HashMap::new(),
            offsets: HashMap::new(),
            data_names: None,
            last: None,
            next_label: 0,
            next_data: 0,
            next_offset: 0,
        }
    }

    /// The address of a data name the tables give.
    fn data_name(&mut self, name: &str) -> Option<u64> {
        let index = self.side.index;
        self.data_names
            .get_or_insert_with(|| {
                (0..index.name_count())
                    .map(|ordinal| index.name(ordinal))
                    .filter(|name| name.kind == crate::function_index::NameKind::Data)
                    .map(|name| (name.name, name.address))
                    .collect()
            })
            .get(name)
            .copied()
    }

    /// The text for a number of the decompiled text; `named` when the
    /// decompiler wrote it as an address (`sub_`, `g_`, `L_`); `from` the
    /// instructions it was printed from, when known.
    fn address(
        &mut self,
        value: u64,
        label: bool,
        named: bool,
        from: Option<&[u64]>,
    ) -> Option<String> {
        let used = match from {
            Some(_) => self.addresses.contains(value, from),
            None => named || self.addresses.contains(value, None),
        };
        // A name the decompiler gave a value no operand uses as an address
        // (an immediate with no relocation) stays as printed.
        if !used && !label {
            return None;
        }
        if let Some(known) = self.labels.get(&value) {
            return Some(known.clone());
        }
        let function = &self.side.features.functions[self.side.ordinal as usize];
        let inside = value >= function.address && value < function.end.max(function.address + 1);
        let text = if label {
            self.next_label += 1;
            format!("L{}", self.next_label)
        } else if let Some(entry) = self.side.index.at_entry(value) {
            match self.labeller.pairs.of(self.is_new, entry.ordinal as u32) {
                Some(pair) => self.labeller.label(pair),
                None => "fn_unmatched".to_owned(),
            }
        } else if inside && value >= 0x1000 {
            self.next_label += 1;
            format!("L{}", self.next_label)
        } else if !(value >= 0x1000 && self.layout.is_mapped(value)) {
            return None;
        } else if let Some(text) = string_at(self.side.image, value) {
            format!("{text:?}")
        } else if self.addresses.differing.contains(&value) {
            // A place the data comparison found different (another field
            // or element) stays as decompile prints it, so the text shows
            // the difference.
            return None;
        } else {
            self.next_data += 1;
            format!("data_{}", self.next_data)
        };
        self.labels.insert(value, text.clone());
        Some(text)
    }

    pub fn line(&mut self, source: &SourceText) -> String {
        let line = source.text.as_str();
        let instructions_at = |at: usize| -> Option<&[u64]> {
            source
                .tokens
                .iter()
                .find(|(start, len, _)| *start <= at && at < start + len)
                .and_then(|(_, _, from)| from.as_deref())
        };
        let bytes = line.as_bytes();
        self.last = None;
        let mut out = String::with_capacity(line.len());
        let mut at = 0;
        while at < bytes.len() {
            let start = at;
            // A function printed by a name another pair shows too keeps the
            // pair it names, as its label does.
            if let Some(&(_, len, address)) = source
                .functions
                .iter()
                .find(|(start, len, _)| *start == at && *len > 0)
                && let Some(entry) = self.side.index.at_entry(address)
                && let Some(name) = line.get(at..at + len)
                // A function printed as its address (`sub_<hex>`) takes its
                // label below.
                && !name
                    .strip_prefix("sub_")
                    .is_some_and(|digits| u64::from_str_radix(digits, 16).is_ok())
            {
                // An import thunk is the import it jumps through, as in the
                // call lists: one printed like another reads with its symbol.
                if let Some(import) = thunk_import(self.side.index, entry.ordinal) {
                    out.push_str(name);
                    if self.labeller.import_shared(import) {
                        // Another import printed alike has another symbol.
                        if self.labeller.printed(import) == import {
                            out.push_str("/import");
                        } else {
                            out.push_str(&format!("/{import}"));
                        }
                    }
                    at += len;
                    continue;
                }
                if let Some(pair) = self.labeller.pairs.of(self.is_new, entry.ordinal as u32) {
                    out.push_str(name);
                    if let Some(readable) = self.labeller.readable(pair)
                        && self.labeller.label(pair) != readable
                    {
                        out.push_str(&format!("/fn_{pair}"));
                    }
                    at += len;
                    continue;
                }
            }
            if bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_' {
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                let word = &line[start..at];
                let parsed = if let Some(digits) = word.strip_prefix("0x") {
                    u64::from_str_radix(digits, 16)
                        .ok()
                        .map(|v| (v, false, false))
                } else if let Some(digits) = word.strip_prefix("sub_") {
                    u64::from_str_radix(digits, 16)
                        .ok()
                        .map(|v| (v, false, true))
                } else if let Some(digits) = word.strip_prefix("L_") {
                    u64::from_str_radix(digits, 16)
                        .ok()
                        .map(|v| (v, true, true))
                } else if let Some(digits) = word.strip_prefix("g_") {
                    u64::from_str_radix(digits, 16)
                        .ok()
                        .map(|v| (v, false, true))
                } else {
                    None
                };
                // An address note after a name or a string (`&table /*
                // 0x8020 */`) is the number of the token before it: left
                // out when its instructions use it as an address, kept
                // when they use it as a number.
                if let Some((value, false, false)) = parsed
                    && out.ends_with(" /* ")
                    && line[at..].starts_with(" */")
                {
                    let before = start - " /* ".len();
                    let from = before
                        .checked_sub(1)
                        .and_then(instructions_at)
                        .map(<[u64]>::to_vec);
                    if self.addresses.contains(value, from.as_deref())
                        || from.is_none() && self.layout.is_mapped(value)
                    {
                        out.truncate(out.len() - " /* ".len());
                        at += " */".len();
                    } else {
                        out.push_str(word);
                    }
                    continue;
                }
                let from = instructions_at(start).map(<[u64]>::to_vec);
                // An offset is printed in hex or, when small, in decimal:
                // both read the same way, so two builds name it alike.
                let number = match parsed {
                    Some((value, false, false)) => Some(value),
                    Some(_) => None,
                    None => word
                        .bytes()
                        .all(|byte| byte.is_ascii_digit())
                        .then(|| word.parse().ok())
                        .flatten(),
                };
                let offset =
                    number.and_then(|value| self.name_offset(&out, value, from.as_deref()));
                let is_offset = offset.is_some();
                let label_start = out.len();
                match offset.or_else(|| {
                    parsed.and_then(|(value, label, named)| {
                        self.address(value, label, named, from.as_deref())
                    })
                }) {
                    Some(text) => {
                        out.push_str(&text);
                        if !is_offset && let Some((value, false, _)) = parsed {
                            self.last = Some((label_start, out.len(), value));
                        }
                    }
                    None => out.push_str(word),
                }
            } else {
                let character = line[at..].chars().next().unwrap_or(' ');
                out.push(character);
                at += character.len_utf8();
            }
        }
        out
    }
}

impl Normaliser<'_> {
    /// The offset in `&name + 0x10` or `&data_1 + 0x10`, where the address
    /// it makes is one the instructions use and a place the other build
    /// has one compared equal to: `off_<n>`, numbered by first use. `None`
    /// keeps the number.
    fn name_offset(&mut self, before: &str, offset: u64, from: Option<&[u64]>) -> Option<String> {
        let rest = before.strip_suffix(" + ")?;
        let base = match self.last {
            // Only the address of a label (`&data_1 + 8`): a label read as
            // a value (`data_1 + 8`) adds to what it holds.
            Some((start, end, value)) if end == rest.len() => {
                if !rest[..start].ends_with('&') {
                    return None;
                }
                value
            }
            _ => {
                let start = rest
                    .rfind(|character: char| {
                        !(character.is_ascii_alphanumeric() || character == '_')
                    })
                    .map_or(0, |at| at + 1);
                let name = rest[start..].to_owned();
                if !rest[..start].ends_with('&') || name.is_empty() {
                    return None;
                }
                self.data_name(&name)?
            }
        };
        let value = base.wrapping_add(offset);
        // A place the data comparison found different (another field or
        // element) keeps its offset, so the text shows the difference.
        if !self.addresses.contains(value, from) || self.addresses.differing.contains(&value) {
            return None;
        }
        if let Some(known) = self.offsets.get(&value) {
            return Some(known.clone());
        }
        self.next_offset += 1;
        let text = format!("off_{}", self.next_offset);
        self.offsets.insert(value, text.clone());
        Some(text)
    }
}

/// One line of a hunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Edit {
    Same(usize, usize),
    Removed(usize),
    Added(usize),
}

/// Myers' diff of two line lists. `None` when the edit distance passes
/// [`MAX_EDITS`].
pub(crate) fn line_diff(old: &[String], new: &[String]) -> Option<Vec<Edit>> {
    let (n, m) = (old.len() as isize, new.len() as isize);
    let max = (n + m) as usize;
    let limit = max.min(MAX_EDITS);
    let offset = limit as isize + 1;
    let mut v = vec![0_isize; 2 * limit + 3];
    let mut trace: Vec<Vec<isize>> = Vec::new();
    let mut found = None;
    for d in 0..=limit as isize {
        // The frontier before step d, for k in -d-1..=d+1.
        trace.push(v[(offset - d - 1) as usize..=(offset + d + 1) as usize].to_vec());
        let mut k = -d;
        while k <= d {
            let index = (k + offset) as usize;
            let mut x = if k == -d || (k != d && v[index - 1] < v[index + 1]) {
                v[index + 1]
            } else {
                v[index - 1] + 1
            };
            let mut y = x - k;
            while x < n && y < m && old[x as usize] == new[y as usize] {
                x += 1;
                y += 1;
            }
            v[index] = x;
            if x >= n && y >= m {
                found = Some(d);
                break;
            }
            k += 2;
        }
        if found.is_some() {
            break;
        }
    }
    let distance = found?;
    // Walk back through the saved frontiers.
    let mut edits = Vec::new();
    let (mut x, mut y) = (n, m);
    for d in (1..=distance).rev() {
        let v = &trace[d as usize];
        let k = x - y;
        let index = |k: isize| (k + d + 1) as usize;
        let previous_k = if k == -d || (k != d && v[index(k - 1)] < v[index(k + 1)]) {
            k + 1
        } else {
            k - 1
        };
        let previous_x = v[index(previous_k)];
        let previous_y = previous_x - previous_k;
        while x > previous_x && y > previous_y {
            x -= 1;
            y -= 1;
            edits.push(Edit::Same(x as usize, y as usize));
        }
        if x == previous_x {
            y -= 1;
            edits.push(Edit::Added(y as usize));
        } else {
            x -= 1;
            edits.push(Edit::Removed(x as usize));
        }
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        edits.push(Edit::Same(x as usize, y as usize));
    }
    edits.reverse();
    Some(edits)
}

/// A line diff whose work is bounded however much the texts differ, not
/// always the shortest: lines found once in each text, in the same order
/// in both (the longest such run), are taken as equal anchors; the parts
/// between anchors are diffed by [`line_diff`], or, when one of those is
/// still too far apart, anchored again on the lines unique within it,
/// and at the last level given as replaced (all removed, all added).
/// Returns the edits and the number of parts given as replaced.
pub(crate) fn anchored_diff(old: &[String], new: &[String]) -> (Vec<Edit>, usize) {
    let mut state = Anchoring {
        edits: Vec::with_capacity(old.len().max(new.len())),
        replaced: 0,
        work: MAX_ANCHORED_WORK,
    };
    anchored(old, new, 0..old.len(), 0..new.len(), 0, &mut state);
    (state.edits, state.replaced)
}

struct Anchoring {
    edits: Vec<Edit>,
    replaced: usize,
    /// Line comparisons left for shortest diffs.
    work: usize,
}

fn anchored(
    old: &[String],
    new: &[String],
    mut a: Range<usize>,
    mut b: Range<usize>,
    depth: usize,
    state: &mut Anchoring,
) {
    while a.start < a.end && b.start < b.end && old[a.start] == new[b.start] {
        state.edits.push(Edit::Same(a.start, b.start));
        a.start += 1;
        b.start += 1;
    }
    let mut suffix = Vec::new();
    while a.start < a.end && b.start < b.end && old[a.end - 1] == new[b.end - 1] {
        a.end -= 1;
        b.end -= 1;
        suffix.push(Edit::Same(a.end, b.end));
    }
    if a.is_empty() || b.is_empty() {
        state.replace(a, b);
    } else if let Some(part) = state.shortest(old, new, &a, &b, depth) {
        state.edits.extend(part.into_iter().map(|edit| match edit {
            Edit::Same(o, n) => Edit::Same(o + a.start, n + b.start),
            Edit::Removed(o) => Edit::Removed(o + a.start),
            Edit::Added(n) => Edit::Added(n + b.start),
        }));
    } else {
        let anchors = unique_anchors(old, new, a.clone(), b.clone());
        if anchors.is_empty() || depth >= MAX_ANCHOR_DEPTH {
            state.replaced += 1;
            state.replace(a, b);
        } else {
            let (mut o, mut n) = (a.start, b.start);
            for (anchor_old, anchor_new) in anchors {
                anchored(old, new, o..anchor_old, n..anchor_new, depth + 1, state);
                state.edits.push(Edit::Same(anchor_old, anchor_new));
                (o, n) = (anchor_old + 1, anchor_new + 1);
            }
            anchored(old, new, o..a.end, n..b.end, depth + 1, state);
        }
    }
    state.edits.extend(suffix.into_iter().rev());
}

impl Anchoring {
    /// Every old line of a part removed and every new line added.
    fn replace(&mut self, a: Range<usize>, b: Range<usize>) {
        self.edits.extend(a.map(Edit::Removed));
        self.edits.extend(b.map(Edit::Added));
    }

    /// The shortest diff of a part, while work is left. The first level
    /// is the whole text, which the shortest diff already gave up on.
    fn shortest(
        &mut self,
        old: &[String],
        new: &[String],
        a: &Range<usize>,
        b: &Range<usize>,
        depth: usize,
    ) -> Option<Vec<Edit>> {
        // Up to MAX_EDITS steps, each over at most both parts' lines.
        let lines = a.len() + b.len();
        let cost = lines.saturating_mul(lines.min(MAX_EDITS));
        if depth == 0 || a.len().abs_diff(b.len()) > MAX_EDITS || cost > self.work {
            return None;
        }
        self.work -= cost;
        line_diff(&old[a.clone()], &new[b.clone()])
    }
}

/// The lines found exactly once in `a` of `old` and once in `b` of `new`,
/// the longest run of them in the same order on both sides, as (old line,
/// new line).
fn unique_anchors(
    old: &[String],
    new: &[String],
    a: Range<usize>,
    b: Range<usize>,
) -> Vec<(usize, usize)> {
    // Per line text: (count in old, line in old, count in new, line in new).
    let mut seen: HashMap<&str, (u32, usize, u32, usize)> = HashMap::new();
    for at in a {
        let entry = seen.entry(&old[at]).or_insert((0, at, 0, 0));
        entry.0 += 1;
    }
    for at in b {
        if let Some(entry) = seen.get_mut(new[at].as_str()) {
            entry.2 += 1;
            entry.3 = at;
        }
    }
    let mut unique: Vec<(usize, usize)> = seen
        .into_values()
        .filter(|(old_count, _, new_count, _)| *old_count == 1 && *new_count == 1)
        .map(|(_, o, _, n)| (o, n))
        .collect();
    unique.sort_unstable();
    // The longest increasing run of new lines (patience sorting).
    let mut tails: Vec<usize> = Vec::new();
    let mut previous = vec![usize::MAX; unique.len()];
    for (at, (_, n)) in unique.iter().enumerate() {
        let place = tails.partition_point(|tail| unique[*tail].1 < *n);
        if place > 0 {
            previous[at] = tails[place - 1];
        }
        if place == tails.len() {
            tails.push(at);
        } else {
            tails[place] = at;
        }
    }
    let mut run = Vec::with_capacity(tails.len());
    let mut at = tails.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        run.push(unique[at]);
        at = previous[at];
    }
    run.reverse();
    run
}

/// Hunk lines: every changed line with up to three equal lines around it,
/// and a `@@` header line per hunk.
pub(crate) fn hunk_lines(edits: &[Edit], old: &[String], new: &[String]) -> Vec<Value> {
    let changed: Vec<bool> = edits
        .iter()
        .map(|edit| !matches!(edit, Edit::Same(..)))
        .collect();
    let mut keep = vec![false; edits.len()];
    for (at, is_changed) in changed.iter().enumerate() {
        if *is_changed {
            let low = at.saturating_sub(CONTEXT_LINES);
            let high = (at + CONTEXT_LINES + 1).min(edits.len());
            keep[low..high].iter_mut().for_each(|slot| *slot = true);
        }
    }
    let mut lines = Vec::new();
    let mut at = 0;
    while at < edits.len() {
        if !keep[at] {
            at += 1;
            continue;
        }
        let end = (at..edits.len()).find(|i| !keep[*i]).unwrap_or(edits.len());
        let first_old = edits[at..end].iter().find_map(|edit| match edit {
            Edit::Same(o, _) | Edit::Removed(o) => Some(*o),
            Edit::Added(_) => None,
        });
        let first_new = edits[at..end].iter().find_map(|edit| match edit {
            Edit::Same(_, n) | Edit::Added(n) => Some(*n),
            Edit::Removed(_) => None,
        });
        lines.push(json!({
            "kind": "hunk",
            "old_line": first_old.map(|line| line + 1),
            "new_line": first_new.map(|line| line + 1),
        }));
        for edit in &edits[at..end] {
            lines.push(match edit {
                Edit::Same(o, _) => json!({"kind": " ", "text": old[*o]}),
                Edit::Removed(o) => json!({"kind": "-", "text": old[*o]}),
                Edit::Added(n) => json!({"kind": "+", "text": new[*n]}),
            });
        }
        at = end;
    }
    lines
}

/// Normalise two pseudocode texts and diff them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pseudocode(
    diff: &Diff,
    pairs: &PairMap,
    old: &PairSide<'_>,
    new: &PairSide<'_>,
    isa: Isa,
    old_text: &[SourceText],
    new_text: &[SourceText],
    differing: [HashSet<u64>; 2],
    cuts: [Option<&str>; 2],
    offset: usize,
    limit: usize,
) -> Value {
    // The addresses each body's instructions use as addresses (memory
    // operands, transfers, immediates the decoder proved to be addresses,
    // and those plus a displacement).
    let [old_differing, new_differing] = differing;
    let old_addresses = OperandAddresses {
        differing: old_differing,
        ..OperandAddresses::new(old, isa, &decode(old, isa))
    };
    let new_addresses = OperandAddresses {
        differing: new_differing,
        ..OperandAddresses::new(new, isa, &decode(new, isa))
    };
    let labeller = Labeller::new(diff, pairs, old, new);
    let mut cut = false;
    let mut normalise = |text: &[SourceText],
                         side: &PairSide<'_>,
                         is_new: bool,
                         addresses: &OperandAddresses|
     -> Vec<String> {
        let mut normaliser = Normaliser::new(&labeller, side, is_new, addresses);
        // Header comments are left out, but for `// partial:`, which says
        // why a text is incomplete (its address dropped: it moves).
        let lines: Vec<String> = text
            .iter()
            .filter(|line| !line.text.starts_with("// ") || line.text.starts_with("// partial:"))
            .take(MAX_DIFF_LINES + 1)
            .map(|line| {
                if line.text.starts_with("// partial:") {
                    without_address(&line.text)
                } else {
                    normaliser.line(line)
                }
            })
            .collect();
        if lines.len() > MAX_DIFF_LINES {
            cut = true;
        }
        lines.into_iter().take(MAX_DIFF_LINES).collect()
    };
    let mut old_lines = normalise(old_text, old, false, &old_addresses);
    let mut new_lines = normalise(new_text, new, true, &new_addresses);
    // A text that ends before its function does ends with a line that says
    // so: a cut on one side only is a changed line.
    for (lines, cut) in [(&mut old_lines, cuts[0]), (&mut new_lines, cuts[1])] {
        if let Some(reason) = cut {
            lines.push(format!("// cut: {reason}"));
        }
    }
    let mut reply = json!({
        "old_lines": old_lines.len(),
        "new_lines": new_lines.len(),
        "lines_cut_at": if cut { Some(MAX_DIFF_LINES) } else { None },
    });
    diff_reply(&mut reply, &old_lines, &new_lines, cut, offset, limit);
    reply
}

/// A `// partial:` line without the ` (at 0x...)` of its reason.
fn without_address(line: &str) -> String {
    if let Some(start) = line.find(" (at 0x")
        && let Some(length) = line[start..].find(')')
    {
        format!("{}{}", &line[..start], &line[start + length + 1..])
    } else {
        line.to_owned()
    }
}

/// The line diff of two normalised texts into `reply`: the shortest when
/// the texts are within [`MAX_EDITS`] of each other, else the anchored one.
fn diff_reply(
    reply: &mut Value,
    old_lines: &[String],
    new_lines: &[String],
    cut: bool,
    offset: usize,
    limit: usize,
) {
    let (edits, method, replaced) = match line_diff(old_lines, new_lines) {
        Some(edits) => (edits, "shortest", 0),
        None => {
            let (edits, replaced) = anchored_diff(old_lines, new_lines);
            (edits, "anchored", replaced)
        }
    };
    let added = edits.iter().filter(|e| matches!(e, Edit::Added(_))).count();
    let removed = edits
        .iter()
        .filter(|e| matches!(e, Edit::Removed(_)))
        .count();
    let lines = hunk_lines(&edits, old_lines, new_lines);
    let total = lines.len();
    let end = offset.saturating_add(limit).min(total);
    reply["status"] = json!(if cut { "partial" } else { "complete" });
    reply["equal"] = json!(added == 0 && removed == 0);
    reply["lines_added"] = json!(added);
    reply["lines_removed"] = json!(removed);
    reply["total"] = json!(total);
    reply["offset"] = json!(offset);
    reply["hunk_lines"] = json!(lines.get(offset.min(total)..end).unwrap_or_default());
    reply["next_offset"] = json!((end < total).then_some(end));
    reply["method"] = json!(method);
    if method == "anchored" {
        reply["note"] = json!(format!(
            "The texts differ in more than {MAX_EDITS} lines, so the diff is anchored on lines found once in each text, in the same order: every line is listed, but the edits are not always the fewest. {replaced} parts between anchors were too far apart to diff and are given as replaced: all their old lines removed, all their new lines added."
        ));
        reply["replaced_parts"] = json!(replaced);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.split(' ').map(str::to_owned).collect()
    }

    fn apply(edits: &[Edit], old: &[String], new: &[String]) -> (Vec<String>, Vec<String>) {
        let mut left = Vec::new();
        let mut right = Vec::new();
        for edit in edits {
            match edit {
                Edit::Same(o, n) => {
                    assert_eq!(old[*o], new[*n]);
                    left.push(old[*o].clone());
                    right.push(new[*n].clone());
                }
                Edit::Removed(o) => left.push(old[*o].clone()),
                Edit::Added(n) => right.push(new[*n].clone()),
            }
        }
        (left, right)
    }

    #[test]
    fn line_diff_reproduces_both_sides_with_minimal_edits() {
        for (a, b, distance) in [
            ("a b c a b b a", "c b a b a c", 5),
            ("x", "x", 0),
            ("a b", "c d", 4),
            ("a b c d", "a c d e", 2),
        ] {
            let (old, new) = (lines(a), lines(b));
            let edits = line_diff(&old, &new).unwrap();
            let (left, right) = apply(&edits, &old, &new);
            assert_eq!(left, old);
            assert_eq!(right, new);
            let changes = edits
                .iter()
                .filter(|e| !matches!(e, Edit::Same(..)))
                .count();
            assert_eq!(changes, distance, "{a} -> {b}");
        }
        let empty: Vec<String> = Vec::new();
        assert_eq!(line_diff(&empty, &empty).unwrap(), Vec::new());
        assert_eq!(
            line_diff(&empty, &lines("a")).unwrap(),
            vec![Edit::Added(0)]
        );
    }

    #[test]
    fn hunks_keep_three_lines_of_context() {
        let old: Vec<String> = (0..20).map(|i| i.to_string()).collect();
        let mut new = old.clone();
        new[10] = "ten".to_owned();
        let edits = line_diff(&old, &new).unwrap();
        let hunks = hunk_lines(&edits, &old, &new);
        // One header, three before, removed and added, three after.
        assert_eq!(hunks.len(), 1 + 3 + 2 + 3);
        assert_eq!(hunks[0]["old_line"], 8);
        assert_eq!(hunks[4]["kind"], "-");
        assert_eq!(hunks[5]["text"], "ten");
    }

    #[test]
    fn texts_too_far_apart_are_diffed_on_anchors_and_every_line_is_listed() {
        // Every other line differs: far more edits than the shortest diff
        // computes, so it gives up; the anchored diff keeps the equal
        // lines between them.
        let old: Vec<String> = (0..6_000).map(|i| format!("line {i}")).collect();
        let new: Vec<String> = (0..6_000)
            .map(|i| {
                if i % 2 == 0 {
                    format!("edited {i}")
                } else {
                    format!("line {i}")
                }
            })
            .collect();
        assert!(line_diff(&old, &new).is_none());
        let (edits, replaced) = anchored_diff(&old, &new);
        let (left, right) = apply(&edits, &old, &new);
        assert_eq!(left, old);
        assert_eq!(right, new);
        let same = edits.iter().filter(|e| matches!(e, Edit::Same(..))).count();
        assert_eq!(same, 3_000);
        assert_eq!(replaced, 0);
        let mut reply = json!({});
        diff_reply(&mut reply, &old, &new, false, 0, 8);
        assert_eq!(reply["status"], "complete");
        assert_eq!(reply["method"], "anchored");
        assert_eq!(reply["lines_added"], 3_000);
        // A part with no line unique to it and too far apart is replaced.
        let mut old = vec!["start".to_owned()];
        old.extend((0..3_000).map(|_| "x".to_owned()));
        old.push("end".to_owned());
        let new: Vec<String> = old
            .iter()
            .map(|line| {
                if line == "x" {
                    "y".to_owned()
                } else {
                    line.clone()
                }
            })
            .collect();
        let (edits, replaced) = anchored_diff(&old, &new);
        assert_eq!(replaced, 1);
        assert_eq!(apply(&edits, &old, &new), (old, new));
        // A moved block and repeated lines still reproduce both sides.
        let old = lines("a x x b c d x e f");
        let new = lines("a e f x b c x d x");
        let (edits, _) = anchored_diff(&old, &new);
        let (left, right) = apply(&edits, &old, &new);
        assert_eq!((left, right), (old, new));
    }
}
