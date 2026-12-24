//! What differs inside one matched pair: basic blocks, calls, strings,
//! constants and data places from a fresh decode of both bodies, and a line
//! diff of the two pseudocode texts with addresses normalised.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
};

use serde_json::{Value, json};

use crate::{function_index::FunctionIndex, image::Image, onecall::hex};

use super::{
    align::{self, Class, Entity, Text, mark, unmarked},
    features::{
        Decoded, Features, FunctionDecoder, Hash, Isa, Layout, mapped_bytes, short_string_at,
        string_at,
    },
    matcher::{
        DataMap, DeepKeys, Identity, KeyContext, QUALIFIERS, READ_ONLY_VALUE, RUNTIME, Resolver,
        Target, UNPROVEN, align_copies, combined_tokens, dice, name_hash, observed_name,
        reference_keys, thunk_import,
    },
    result::Diff,
};

/// Bindings one note names.
const MAX_NOTED: usize = 8;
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
pub(crate) const CONTEXT_LINES: usize = 3;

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

    pub(crate) fn of(&self, is_new: bool, ordinal: u32) -> Option<u32> {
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
            && numbered(&printed).is_none()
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
                let build = if is_new { "new" } else { "old" };
                match observed_name(index, ordinal as usize) {
                    Some(name) => format!("{name} ({build} function {}, unmatched)", hex(address)),
                    None => format!("{build} function {} (unmatched)", hex(address)),
                }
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

/// Give `take` how one body's references are keyed.
fn with_context<T>(
    resolver: &Resolver<'_>,
    pairs: &PairMap,
    is_new: bool,
    (use_names, map): (bool, &DataMap),
    slot_only: &dyn Fn(u32) -> bool,
    dependent: &dyn Fn(u32) -> bool,
    take: impl FnOnce(&KeyContext<'_, '_>) -> T,
) -> T {
    let name_of = |ordinal: u32| {
        use_names
            .then(|| resolver.function_name(ordinal as usize).map(name_hash))
            .flatten()
            .filter(|_| resolver.ifunc_slot(ordinal as usize).is_none())
    };
    let pair_of = |ordinal| pairs.of(is_new, ordinal);
    let deep = DeepKeys::default();
    take(&KeyContext {
        resolver,
        pair_of: &pair_of,
        name_of: &name_of,
        use_names,
        map,
        is_old: !is_new,
        deep: &deep,
        slot_only,
        // The pair view lists a call into a group as unproven even where
        // the classification found every member the same.
        group_key: &|_| None,
        dependent,
    })
}

/// The key of each reference of one body.
fn body_keys(decoded: &Decoded, context: &KeyContext<'_, '_>) -> Vec<(u8, u64)> {
    let references = &decoded.references;
    let identities: Vec<Identity> = references
        .iter()
        .map(|reference| {
            let resolver = context.resolver;
            resolver.identity(reference.kind, reference.target, reference.width)
        })
        .collect();
    reference_keys(&identities, references, context)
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
        .map(|(reference, key)| {
            let target = resolver.target(reference.kind, reference.target, reference.width);
            if let Target::Indirect(slot, _) = target {
                return resolver.indirect_label(slot);
            }
            let function = side.index.at_entry(reference.target);
            if let Some(label) =
                function.and_then(|function| resolver.resolver_label(function.ordinal))
            {
                return format!("function {label}");
            }
            match function {
                Some(function) => match side.index.function_name(&function) {
                    Some(name) if !name.name.is_empty() => {
                        format!("function {} ({})", name.name, hex(reference.target))
                    }
                    _ => format!("function at {}", hex(reference.target)),
                },
                None if reference.kind.is_transfer() => {
                    format!("code at {}", hex(reference.target))
                }
                None => match text_at(side.image, reference.target)
                    .filter(|_| key.0 & !QUALIFIERS == TEXT_TAG)
                {
                    Some(text) => format!(
                        "text {text:?} ({}): nothing says that the code reads no further",
                        hex(reference.target)
                    ),
                    None => resolver.data_label(reference.target),
                },
            }
        })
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

/// The text at `address`, short text too.
fn text_at(image: &Image, address: u64) -> Option<String> {
    string_at(image, address).or_else(|| short_string_at(image, address))
}

/// Calls of one body, each as what it calls (a pair, an import, an
/// unmatched function or an address) and its display label; strings and
/// constants as display labels.
fn references(
    decoded: &Decoded,
    side: &PairSide<'_>,
    resolver: &Resolver<'_>,
    labeller: &Labeller<'_>,
    keys: &[(u8, u64)],
    bound_alike: &[(u8, u64)],
    is_new: bool,
) -> (Vec<(String, String)>, [Vec<String>; 2]) {
    let (mut calls, mut strings) = (Vec::new(), Vec::new());
    for (reference, key) in decoded.references.iter().zip(keys) {
        let target = resolver.target(reference.kind, reference.target, reference.width);
        if reference.kind.is_transfer() {
            let (callee, label) = called(reference, side, resolver, labeller, is_new);
            // One bound in another way alone is the same callee: listed
            // under `bindings`.
            let known = unqualified(key);
            if bound_alike.binary_search(&known).is_ok() {
                calls.push((format!("bound {} {}", known.0, known.1), label));
            } else {
                calls.push((callee, label));
            }
        } else if (matches!(target, Target::String(_)) || key.0 & !QUALIFIERS == TEXT_TAG)
            && let Some(text) = text_at(side.image, reference.target)
        {
            // Also text whose end nothing proves to be its place's (see
            // `Place::text`): it reads the same in both builds or not.
            strings.push(text);
        }
    }
    let constants = decoded.constants.iter().map(|value| hex(*value)).collect();
    (calls, [strings, constants])
}

/// What a call or jump calls (a pair, an import, an unmatched function or an
/// address), and its display label.
fn called(
    reference: &super::features::Reference,
    side: &PairSide<'_>,
    resolver: &Resolver<'_>,
    labeller: &Labeller<'_>,
    is_new: bool,
) -> (String, String) {
    let target = resolver.target(reference.kind, reference.target, reference.width);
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
        Target::Function(ordinal) => resolver
            .resolver_label(ordinal as usize)
            .unwrap_or_else(|| labeller.function(is_new, ordinal, side.index)),
        Target::Indirect(slot, _) => resolver.indirect_label(slot),
        Target::Import(name) => import(name),
        _ => format!("{} (no function or import)", hex(reference.target)),
    };
    let key = match target {
        Target::Function(ordinal) => match labeller.pairs.of(is_new, ordinal) {
            Some(pair) => format!("pair {pair}"),
            None => format!("unmatched {is_new} {ordinal}"),
        },
        // By the resolver's pair: the function it returns.
        Target::Indirect(_, resolver) => match labeller.pairs.of(is_new, resolver) {
            Some(pair) => format!("indirect {pair}"),
            None => format!("indirect unmatched {is_new} {resolver}"),
        },
        Target::Import(name) => format!("import {}", import(name)),
        _ => format!("address {is_new} {}", reference.target),
    };
    (key, label)
}

/// What each read-only place a body reads holds, as wide as it is read at
/// most: as numbers of four bytes, or of the width where that is less.
/// Nothing for one that holds an address, or is read as text.
fn held(decoded: &Decoded, side: &PairSide<'_>) -> HashMap<u64, String> {
    let mut widths: HashMap<u64, u8> = HashMap::new();
    for reference in &decoded.references {
        if !reference.kind.is_transfer() && matches!(reference.width, 1 | 2 | 4 | 8 | 16) {
            let width = widths.entry(reference.target).or_default();
            *width = reference.width.max(*width);
        }
    }
    let mut out = HashMap::new();
    for (address, width) in widths {
        let read_only = side.features.place_any(address).is_some_and(|place| {
            !place.writable && !place.text && side.features.pointers_of(place).is_empty()
        });
        let width = usize::from(width);
        let Ok(read) = side.image.read_mapped_prefix(address, width) else {
            continue;
        };
        if !read_only || read.bytes.len() != width {
            continue;
        }
        let numbers = read.bytes.chunks(width.min(4)).map(|bytes| {
            let mut word = [0; 4];
            word[..bytes.len()].copy_from_slice(bytes);
            hex(u64::from(u32::from_le_bytes(word)))
        });
        out.insert(address, Vec::from_iter(numbers).join(", "));
    }
    out
}

/// Whether `text` ends with a number with a fraction, as the decompiler
/// prints a constant of floating point: `100.0f`.
fn is_float(text: &str) -> bool {
    let text = text.strip_suffix('f').unwrap_or(text);
    let start = text
        .trim_end_matches(|c: char| c.is_ascii_digit() || c == '.')
        .len();
    let number = &text[start..];
    number.starts_with(|c: char| c.is_ascii_digit())
        && number.contains('.')
        && !text[..start].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
}

/// What the two bodies refer to alike but for how a name is bound, with how
/// each build refers to it, from the keys [`bind_alike`] gave.
fn bindings(
    bodies: [(&Keyed<'_>, &PairSide<'_>); 2],
    labeller: &Labeller<'_>,
    given: &[(u8, u64)],
) -> Vec<Binding> {
    let mut out: Vec<Binding> = Vec::with_capacity(given.len());
    for key in given {
        let mut labels: [BTreeSet<String>; 2] = Default::default();
        let mut proven = true;
        for (at, ((decoded, keys, resolver), side)) in bodies.iter().enumerate() {
            for (reference, own) in decoded.references.iter().zip(*keys) {
                if unqualified(own) != *key {
                    continue;
                }
                proven &= own.0 & UNPROVEN == 0;
                labels[at].insert(if reference.kind.is_transfer() {
                    called(reference, side, resolver, labeller, at == 1).1
                } else {
                    resolver.data_label(reference.target)
                });
            }
        }
        let [old, new] = labels.map(|labels| Vec::from_iter(labels).join(", "));
        out.push(Binding { old, new, proven });
    }
    out.sort_unstable();
    out
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Binding {
    old: String,
    new: String,
    proven: bool,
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

/// A reference key without what qualifies it.
fn unqualified(key: &(u8, u64)) -> (u8, u64) {
    (key.0 & !QUALIFIERS, key.1)
}

/// Per body (old, then new): the references whose key no reference of the
/// other body has.
fn differing(keys: &[Vec<(u8, u64)>; 2]) -> [Vec<usize>; 2] {
    let known = [&keys[0], &keys[1]]
        .map(|keys| keys.iter().map(unqualified).collect::<HashSet<(u8, u64)>>());
    [0, 1].map(|side| {
        (0..keys[side].len())
            .filter(|at| !known[1 - side].contains(&unqualified(&keys[side][*at])))
            .collect()
    })
}

/// Give the references that differ in nothing but how names of the C++
/// runtime are bound the keys they have in `alike`, where those names are
/// bound alike in both builds. What is unproven of such a key stays so.
/// Returns the keys given.
///
/// Every reference that has such a key gets it, also one the other body has
/// the like of as it is: a body may reach one name in two ways.
fn bind_alike(keys: &mut [Vec<(u8, u64)>; 2], alike: &[Vec<(u8, u64)>; 2]) -> Vec<(u8, u64)> {
    let known = [&alike[0], &alike[1]]
        .map(|keys| keys.iter().map(unqualified).collect::<HashSet<(u8, u64)>>());
    let mut given: Vec<(u8, u64)> = Vec::new();
    for (side, differing) in differing(keys).into_iter().enumerate() {
        given.extend(
            differing
                .into_iter()
                .map(|at| unqualified(&alike[side][at]))
                .filter(|key| known[0].contains(key) && known[1].contains(key)),
        );
    }
    given.sort_unstable();
    given.dedup();
    for (keys, alike) in keys.iter_mut().zip(alike) {
        for (key, alike) in keys.iter_mut().zip(alike) {
            if given.binary_search(&unqualified(alike)).is_ok() {
                *key = *alike;
            }
        }
    }
    given
}

/// Blocks and references of a pair, and the addresses of each side's
/// data places the other side has nothing compared equal to (old, new).
pub(crate) fn code(
    diff: &Diff,
    pairs: &PairMap,
    old: &PairSide<'_>,
    new: &PairSide<'_>,
    isa: Isa,
) -> (Value, Correspondence) {
    let mut old_resolver = Resolver::new(old.features, old.index, new.features, new.index);
    let mut new_resolver = Resolver::new(new.features, new.index, old.features, old.index);
    old_resolver.read_object_ends(old.image);
    new_resolver.read_object_ends(new.image);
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
    let context = (use_names, &map);
    let both_keys = |old_resolver: &Resolver<'_>, new_resolver: &Resolver<'_>| {
        with_context(
            old_resolver,
            pairs,
            false,
            context,
            &slot_only,
            &dependent,
            |old_context| {
                with_context(
                    new_resolver,
                    pairs,
                    true,
                    context,
                    &slot_only,
                    &dependent,
                    |new_context| {
                        let mut old_keys = body_keys(&old_decoded, old_context);
                        let mut new_keys = body_keys(&new_decoded, new_context);
                        align_copies(
                            (old_resolver, &old_decoded.references, &mut old_keys),
                            (new_resolver, &new_decoded.references, &mut new_keys),
                        );
                        super::matcher::unprove_apart(
                            (old_context, &old_decoded.references, &mut old_keys),
                            (new_context, &new_decoded.references, &mut new_keys),
                            use_names,
                        );
                        [old_keys, new_keys]
                    },
                )
            },
        )
    };
    let mut keys = both_keys(&old_resolver, &new_resolver);
    // What differs is compared again as the list compares it: with the names
    // of the C++ runtime bound alike in both builds.
    let mut bound_alike = Vec::new();
    if use_names
        && !differing(&keys).iter().all(Vec::is_empty)
        && let Some(names) =
            super::matcher::BoundNames::of_every_function([&old_resolver, &new_resolver])
    {
        let features = [
            names.features(0, old.features),
            names.features(1, new.features),
        ];
        let alike = both_keys(
            &names.resolver(0, &old_resolver, &features[0]),
            &names.resolver(1, &new_resolver, &features[1]),
        );
        bound_alike = bind_alike(&mut keys, &alike);
    }
    let [old_keys, new_keys] = keys;
    let old_tokens = tokens(&old_decoded, &old_keys);
    let new_tokens = tokens(&new_decoded, &new_keys);
    let labeller = Labeller::new(diff, pairs, old, new);
    let (old_calls, [old_strings, old_constants]) = references(
        &old_decoded,
        old,
        &old_resolver,
        &labeller,
        &old_keys,
        &bound_alike,
        false,
    );
    let (new_calls, [new_strings, new_constants]) = references(
        &new_decoded,
        new,
        &new_resolver,
        &labeller,
        &new_keys,
        &bound_alike,
        true,
    );
    let bodies: [Keyed<'_>; 2] = [
        (&old_decoded, &old_keys, &old_resolver),
        (&new_decoded, &new_keys, &new_resolver),
    ];
    let bindings = bindings(
        [(&bodies[0], old), (&bodies[1], new)],
        &labeller,
        &bound_alike,
    );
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
        "bindings": listed(bindings.iter().map(|binding| format!("{} -> {}", binding.old, binding.new)).collect()),
        "unproven": {
            "old": listed(unproven_references(&old_decoded, old, &old_resolver, &old_keys)),
            "new": listed(unproven_references(&new_decoded, new, &new_resolver, &new_keys)),
        },
        "instructions": {"old": old_decoded.instructions.len(), "new": new_decoded.instructions.len()},
    });
    let mut correspondence = Correspondence::new(map, bodies);
    for (bound, (decoded, keys, _)) in correspondence.bound.iter_mut().zip(&bodies) {
        for (reference, key) in decoded.references.iter().zip(*keys) {
            let known = unqualified(key);
            if key.0 & UNPROVEN == 0 && bound_alike.binary_search(&known).is_ok() {
                let mut hash = Hash::new(b'b');
                hash.byte(known.0);
                hash.u64(known.1);
                bound.insert(reference.target, hash.finish());
            }
        }
    }
    for (holds, (decoded, side)) in correspondence
        .holds
        .iter_mut()
        .zip([(&old_decoded, old), (&new_decoded, new)])
    {
        *holds = held(decoded, side);
    }
    for (proven, rest) in [
        (true, "nothing else of them differs"),
        (
            false,
            "nothing else of them is seen to differ, which is not proven",
        ),
    ] {
        let rows: Vec<String> = bindings
            .iter()
            .filter(|binding| binding.proven == proven)
            .map(|binding| format!("{} -> {}", binding.old, binding.new))
            .collect();
        if rows.is_empty() {
            continue;
        }
        let more = rows.len().saturating_sub(MAX_NOTED);
        let mut text = rows[..rows.len() - more].join("; ");
        if more > 0 {
            text.push_str(&format!("; {more} more under code.bindings"));
        }
        correspondence.notes.push(json!({
            "kind": "binding",
            "text": format!("only how names are bound differs (an import, a symbol of the build's own by its name, or its address), {rest}: {text}"),
        }));
    }
    correspondence.own = pairs.of(false, old.ordinal);
    correspondence.open = [
        ("old", &old_decoded, old, &old_resolver, &old_keys),
        ("new", &new_decoded, new, &new_resolver, &new_keys),
    ]
    .into_iter()
    .flat_map(|(build, decoded, side, resolver, keys)| {
        unproven_references(decoded, side, resolver, keys)
            .into_iter()
            .map(move |label| format!("{build} code: {label}"))
    })
    .collect();
    (value, correspondence)
}

/// Which data places and callees of the two bodies correspond.
pub(crate) struct Correspondence {
    map: DataMap,
    /// The pair the bodies are of, whose own votes say nothing here.
    own: Option<u32>,
    /// Old, then new.
    sides: [Places; 2],
    /// The number a place both builds have goes by, per key that proves it:
    /// a reference key, or the new address the mapping of the builds gives.
    ids: std::cell::RefCell<HashMap<(u8, u64), u32>>,
    next_id: std::cell::Cell<u32>,
    /// Offsets that all moved alike, and places that hold other data, as
    /// lines of the reply.
    notes: Vec<Value>,
    /// Per body: the places nothing the other body refers to is like, that
    /// no note names, with their labels.
    unlike: [BTreeMap<u64, String>; 2],
    /// Per body: the functions and imports the other body refers to alike
    /// but for how the name is bound, by address, with what says which.
    bound: [HashMap<u64, u64>; 2],
    /// Per body: what the read-only places that differ hold, as the code
    /// reads them (see [`held`]).
    holds: [HashMap<u64, String>; 2],
    /// References the comparison of the code could not prove to correspond.
    open: BTreeSet<String>,
}

#[derive(Default)]
struct Places {
    known: HashMap<u64, Known>,
    /// Places no reference of the other body names the like of.
    differing: HashSet<u64>,
    /// What unmatched code the body refers to does, by its address.
    code: HashMap<u64, u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Known {
    /// The same place as the other build's of this number.
    Same(u32),
    /// Holds what the key says; nothing says which place it is.
    Holds(u64),
}

/// The key tag of text.
const TEXT_TAG: u8 = 4;
/// The key tag, of this module's own, of a place by its new address.
const MAPPED_TAG: u8 = 0xff;
/// The same, of a place by its name and offset.
const NAMED_TAG: u8 = 0xfe;
/// Places of one table that must have moved alike to be shown as one line.
const MIN_SHIFTED: usize = 3;

type Keyed<'a> = (&'a Decoded, &'a [(u8, u64)], &'a Resolver<'a>);

impl Correspondence {
    fn new(map: DataMap, bodies: [Keyed<'_>; 2]) -> Self {
        let mut out = Self {
            map,
            own: None,
            sides: Default::default(),
            ids: Default::default(),
            next_id: Default::default(),
            notes: Vec::new(),
            unlike: Default::default(),
            bound: Default::default(),
            holds: Default::default(),
            open: BTreeSet::new(),
        };
        let place = |tag: u8| {
            let tag = tag & !QUALIFIERS;
            PLACE_TAGS.contains(&tag) || matches!(tag, TEXT_TAG | RUNTIME)
        };
        let plain: [HashSet<(u8, u64)>; 2] = [bodies[0].1, bodies[1].1].map(|keys| {
            keys.iter()
                .map(|key| (key.0 & !QUALIFIERS, key.1))
                .collect()
        });
        for (side, (decoded, keys, _)) in bodies.iter().enumerate() {
            let mut proven: BTreeMap<u64, Vec<(u8, u64)>> = BTreeMap::new();
            let mut held: HashMap<u64, u64> = HashMap::new();
            let mut like: HashSet<u64> = HashSet::new();
            let mut all: Vec<u64> = Vec::new();
            for (reference, key) in decoded.references.iter().zip(*keys) {
                let known = (key.0 & !QUALIFIERS, key.1);
                if !place(key.0) || reference.kind.is_transfer() {
                    let mut hash = Hash::new(known.0);
                    hash.u64(known.1);
                    out.sides[side].code.insert(reference.target, hash.finish());
                    continue;
                }
                all.push(reference.target);
                if plain[1 - side].contains(&known) {
                    like.insert(reference.target);
                }
                // Text is what it says, wherever it lies.
                if key.0 & UNPROVEN == 0 || known.0 == TEXT_TAG {
                    let keys = proven.entry(reference.target).or_default();
                    keys.push(known);
                } else {
                    held.entry(reference.target).or_insert_with(|| {
                        let mut hash = Hash::new(known.0);
                        hash.u64(known.1);
                        hash.finish()
                    });
                }
            }
            for (address, mut keys) in proven {
                if !like.contains(&address) {
                    continue;
                }
                if keys
                    .iter()
                    .all(|key| key.0 != TEXT_TAG && key.0 != READ_ONLY_VALUE)
                    && let Some(new) = out.new_address(side == 1, address)
                {
                    keys.push((MAPPED_TAG, new));
                }
                let id = out.id(&keys);
                out.sides[side].known.insert(address, Known::Same(id));
            }
            for (address, key) in held {
                out.sides[side]
                    .known
                    .entry(address)
                    .or_insert(Known::Holds(key));
            }
            out.sides[side].differing = all
                .into_iter()
                .filter(|address| !like.contains(address))
                .collect();
        }
        out.moved_alike(&bodies);
        out.other_data(&bodies);
        for (side, (_, _, resolver)) in bodies.iter().enumerate() {
            out.unlike[side] = out.sides[side]
                .differing
                .iter()
                .map(|address| (*address, resolver.data_label(*address)))
                .collect();
        }
        out
    }

    /// The new build's address of a place the mapping of the builds puts
    /// in both.
    fn new_address(&self, is_new: bool, address: u64) -> Option<u64> {
        if is_new {
            self.map.covering(address).map(|_| address)
        } else {
            self.map.mapped(address)
        }
    }

    /// The number of the place `keys` prove.
    fn id(&self, keys: &[(u8, u64)]) -> u32 {
        let mut ids = self.ids.borrow_mut();
        let id = keys
            .iter()
            .find_map(|key| ids.get(key).copied())
            .unwrap_or_else(|| self.fresh());
        for key in keys {
            ids.entry(*key).or_insert(id);
        }
        id
    }

    fn fresh(&self) -> u32 {
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        id
    }

    fn known(&self, is_new: bool, address: u64) -> Option<Known> {
        let side = &self.sides[usize::from(is_new)];
        if side.differing.contains(&address) {
            return None;
        }
        if let Some(known) = side.known.get(&address) {
            return Some(*known);
        }
        let new = self.new_address(is_new, address)?;
        Some(Known::Same(self.id(&[(MAPPED_TAG, new)])))
    }

    /// Whether the comparison of the code compared what the place holds: no
    /// reference of the body names one that only [`Self::new_address`] gives.
    fn compared(&self, is_new: bool, address: u64) -> bool {
        self.sides[usize::from(is_new)].known.contains_key(&address)
    }

    fn differs(&self, is_new: bool, address: u64) -> bool {
        self.sides[usize::from(is_new)].differing.contains(&address)
    }

    /// Places both bodies name whose position corresponds (one name and
    /// offset, or a writable place where the mapping of the builds puts it)
    /// but whose data does not: the code names the same place, and one line
    /// each says that the data differs.
    fn other_data(&mut self, bodies: &[Keyed<'_>; 2]) {
        let mut found: [BTreeMap<(u8, u64), u64>; 2] = Default::default();
        for (side, (decoded, keys, resolver)) in bodies.iter().enumerate() {
            for (reference, key) in decoded.references.iter().zip(*keys) {
                let address = reference.target;
                if reference.kind.is_transfer() || !self.sides[side].differing.contains(&address) {
                    continue;
                }
                let position = match resolver.data_name_key(address) {
                    Some(name) if resolver.data_name_at(address).is_some() => {
                        Some((NAMED_TAG, name))
                    }
                    _ if matches!(key.0 & !QUALIFIERS, 5 | 9) => self
                        .new_address(side == 1, address)
                        .map(|new| (MAPPED_TAG, new)),
                    _ => None,
                };
                if let Some(position) = position {
                    found[side].insert(position, address);
                }
            }
        }
        for (position, old) in &found[0] {
            let Some(new) = found[1].get(position) else {
                continue;
            };
            let id = self.fresh();
            for (side, address) in [(0, *old), (1, *new)] {
                self.sides[side].differing.remove(&address);
                self.sides[side].known.insert(address, Known::Same(id));
            }
            self.notes.push(json!({
                "kind": "data",
                "text": format!(
                    "{} -> {}: the same place, but the data it holds differs, or where that data ends is not proven the same",
                    bodies[0].2.data_label(*old),
                    bodies[1].2.data_label(*new),
                ),
            }));
        }
    }

    /// Data symbols of both builds where every place the code names from some
    /// offset on lies the same distance further in the new build. That can
    /// be rows added before them or an edit of the function: nothing here
    /// says which, so the lines stay changes and one note gives the amount.
    fn moved_alike(&mut self, bodies: &[Keyed<'_>; 2]) {
        type Offsets = BTreeMap<u64, u64>;
        let mut tables: BTreeMap<&str, [Offsets; 2]> = BTreeMap::new();
        for (side, (decoded, keys, resolver)) in bodies.iter().enumerate() {
            for (reference, key) in decoded.references.iter().zip(*keys) {
                if !reference.kind.is_transfer()
                    && DATA_TAGS.contains(&(key.0 & !QUALIFIERS))
                    && let Some((name, offset)) = resolver.data_name_at(reference.target)
                {
                    tables.entry(name).or_default()[side].insert(offset, reference.target);
                }
            }
        }
        for (name, [old, new]) in tables {
            let differs = |side: usize, places: &Offsets| {
                places
                    .values()
                    .any(|address| self.sides[side].differing.contains(address))
            };
            if old.len() != new.len() || !differs(0, &old) || !differs(1, &new) {
                continue;
            }
            let rows: Vec<((u64, u64), (u64, u64))> = old
                .into_iter()
                .zip(new)
                .skip_while(|(old, new)| old.0 == new.0)
                .collect();
            let Some((first, last)) = rows.first().zip(rows.last()) else {
                continue;
            };
            let by = first.1.0.wrapping_sub(first.0.0) as i64;
            if rows.len() < MIN_SHIFTED
                || rows
                    .iter()
                    .any(|(old, new)| new.0.wrapping_sub(old.0) as i64 != by)
            {
                continue;
            }
            let sign = if by < 0 { "-" } else { "+" };
            self.notes.push(json!({"kind": "moved_offsets", "text": format!(
                "{name}: the {} offsets the old code names from +{:#x} to +{:#x} all moved by {sign}{:#x}",
                rows.len(),
                first.0.0,
                last.0.0,
                by.unsigned_abs(),
            )}));
        }
    }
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
    /// Immediates that are no address. `None` where they are not read.
    numbers: Option<HashSet<u64>>,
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
            let numbers = out.numbers.insert(HashSet::new());
            let mut decoder = iced_x86::Decoder::with_ip(
                bits,
                &bytes,
                function.address,
                iced_x86::DecoderOptions::NONE,
            );
            for instruction in &mut decoder {
                for operand in 0..instruction.op_count() {
                    if let Ok(value) = instruction.try_immediate(operand)
                        && !out
                            .by_instruction
                            .get(&instruction.ip())
                            .is_some_and(|(named, _)| named.contains(&value))
                    {
                        numbers.insert(value);
                    }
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

    /// Whether some operand of the function names `value` as an address.
    fn names(&self, value: u64) -> bool {
        self.targets.binary_search(&value).is_ok()
    }

    /// Whether no operand of the function has `value` as a number.
    fn is_no_number(&self, value: u64) -> bool {
        self.numbers
            .as_ref()
            .is_some_and(|numbers| !numbers.contains(&value))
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

/// The numbers places both builds have are shown with (`data_<n>`), by
/// their number in the [`Correspondence`].
type Numbers = std::cell::RefCell<HashMap<u32, usize>>;

/// Rewrites pseudocode of one build so the text of two builds compares. A
/// function becomes its pair label and a string its quoted text. What each
/// text numbers or places its own way becomes an entity of [`align`]: the
/// variables and labels the decompiler numbers, the structures it names by
/// the function's address, offsets in the frame, and data places: `data_<n>`
/// for one both builds are proven to have (`off_<n>` for an offset from a
/// name that makes its address), `data_u<n>` for one nothing proves to
/// correspond. A place the comparison finds nothing like in the other build
/// stays as printed. A number is rewritten only where the instructions the
/// decompiler printed it from use it as an address: a constant that equals
/// an address used elsewhere, or that falls in a mapped range, stays a
/// number, as decompile shows it.
pub(crate) struct Normaliser<'a> {
    labeller: &'a Labeller<'a>,
    side: &'a PairSide<'a>,
    layout: Layout,
    addresses: &'a OperandAddresses,
    places: &'a Correspondence,
    numbers: &'a Numbers,
    /// Names the images give to something of their own that read like a
    /// name the decompiler numbers.
    fixed: &'a HashSet<String>,
    is_new: bool,
    entities: Vec<Entity>,
    /// What an address inside the text's numbers reads as, once asked.
    labels: HashMap<u64, String>,
    offsets: HashMap<u64, String>,
    /// The entity of each numbered name, frame offset and callee.
    named: HashMap<String, usize>,
    /// The address of each data name as the tables and as the decompiler
    /// write it, `None` for one that several places have.
    data_names: Option<HashMap<String, Option<u64>>>,
    /// The address last written as a label on the current line, and where
    /// its label starts and ends in the output.
    last: Option<(usize, usize, u64)>,
    /// Functions shown by the other build's name, with how decompile
    /// prints them.
    unnamed: BTreeMap<String, String>,
    /// What the text shows alike without a proof that it is.
    open: BTreeSet<String>,
    /// The addresses shown as differing, by entity, and those of them a
    /// statement shows.
    differing: HashMap<usize, u64>,
    shown: HashSet<u64>,
    /// The texts shown, by address.
    texts: HashMap<u64, String>,
    next_label: usize,
    next_unproven: usize,
}

/// What a name the decompiler gives by counting, or by an address or
/// offset of this function, names: `v12`, `local_38`, `landing_pad_401080`,
/// `landing_pad_shared_401080`, `unknown_r11_401080`, `s_401000_2`.
fn numbered(word: &str) -> Option<Class> {
    let hex = |text: &str| {
        !text.is_empty() && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    };
    let decimal = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    if word.strip_prefix('v').is_some_and(decimal) || word.strip_prefix("local_").is_some_and(hex) {
        return Some(Class::Variable);
    }
    if let Some(pad) = word.strip_prefix("landing_pad_") {
        let pad = pad.strip_prefix("shared_").unwrap_or(pad);
        return hex(pad).then_some(Class::Label);
    }
    if let Some((register, address)) = word
        .strip_prefix("unknown_")
        .and_then(|rest| rest.rsplit_once('_'))
    {
        // The address of the instruction it is unknown behind.
        return hex(address).then(|| Class::Unknown(register.to_owned()));
    }
    let (address, number) = word.strip_prefix("s_")?.split_once('_')?;
    (hex(address) && decimal(number)).then_some(Class::Structure)
}

/// The names of either build that read as [`numbered`].
fn fixed_names(sides: [&PairSide<'_>; 2]) -> HashSet<String> {
    let mut out = HashSet::new();
    for side in sides {
        for ordinal in 0..side.index.name_count() {
            let name = side.index.name(ordinal);
            for text in [Some(name.name), name.detail].into_iter().flatten() {
                let last = text.split('(').next().unwrap_or(text);
                let last = last.rsplit(':').next().unwrap_or(last);
                if numbered(last).is_some() {
                    out.insert(last.to_owned());
                }
            }
        }
    }
    out
}

impl<'a> Normaliser<'a> {
    fn new(
        labeller: &'a Labeller<'a>,
        side: &'a PairSide<'a>,
        is_new: bool,
        addresses: &'a OperandAddresses,
        places: &'a Correspondence,
        numbers: &'a Numbers,
        fixed: &'a HashSet<String>,
    ) -> Self {
        Self {
            labeller,
            side,
            layout: Layout::new(side.image),
            addresses,
            places,
            numbers,
            fixed,
            is_new,
            entities: Vec::new(),
            labels: HashMap::new(),
            offsets: HashMap::new(),
            named: HashMap::new(),
            data_names: None,
            last: None,
            next_label: 0,
            unnamed: BTreeMap::new(),
            open: BTreeSet::new(),
            differing: HashMap::new(),
            shown: HashSet::new(),
            texts: HashMap::new(),
            next_unproven: 0,
        }
    }

    fn entity(&mut self, class: Class, text: String, printed: &str) -> String {
        self.entities.push(Entity {
            class,
            text,
            printed: printed.to_owned(),
        });
        mark(self.entities.len() - 1)
    }

    /// The entity of a name, frame offset or callee, made on first use.
    fn once(&mut self, key: String, class: Class, text: &str, printed: &str) -> String {
        if let Some(at) = self.named.get(&key) {
            return mark(*at);
        }
        let out = self.entity(class, text.to_owned(), printed);
        self.named.insert(key, self.entities.len() - 1);
        out
    }

    /// How a place both builds have is numbered.
    fn number(&self, id: u32) -> usize {
        let mut numbers = self.numbers.borrow_mut();
        let next = numbers.len() + 1;
        *numbers.entry(id).or_insert(next)
    }

    /// A function by its label: the pair it is of, or itself.
    fn callee(&mut self, ordinal: u32, shown: Option<&str>) -> String {
        let hash = |kind: u8, value: u64| {
            let mut hash = Hash::new(kind);
            hash.u64(value);
            hash.finish()
        };
        let address = self.side.index.function(ordinal as usize).address;
        let bound = self.places.bound[usize::from(self.is_new)]
            .get(&address)
            .copied();
        if let Some(pair) = self.labeller.pairs.of(self.is_new, ordinal) {
            let label = self.labeller.label(pair);
            let readable = self.labeller.readable(pair);
            let text = match (shown, &readable) {
                (Some(shown), Some(readable)) if *readable != label => format!("{shown}/fn_{pair}"),
                (Some(shown), _) => shown.to_owned(),
                (None, _) => label.clone(),
            };
            // A name one pair alone has is that pair's wherever it is read.
            if readable.is_some_and(|readable| readable == label) {
                // The other build's, where this one has none.
                if observed_name(self.side.index, ordinal as usize).is_none() {
                    self.unnamed
                        .insert(text.clone(), format!("sub_{address:x}"));
                }
                return text;
            }
            let symbol = observed_name(self.side.index, ordinal as usize);
            let class = Class::Callee {
                exact: bound.unwrap_or(hash(b'p', u64::from(pair))),
                key: symbol.map_or(hash(b'p', u64::from(pair)), name_hash),
                imported: symbol.is_some().then_some(false),
            };
            return self.once(format!("p{pair}"), class, &text, &hex(address));
        }
        let own = b"on"[usize::from(self.is_new)];
        let code = self.places.sides[usize::from(self.is_new)]
            .code
            .get(&address)
            .copied();
        let symbol = observed_name(self.side.index, ordinal as usize);
        let class = Class::Callee {
            exact: bound.unwrap_or(hash(own, address)),
            key: symbol.map_or_else(|| code.unwrap_or(hash(own, address)), name_hash),
            imported: symbol.is_some().then_some(false),
        };
        let printed = format!("sub_{address:x}");
        let text = shown
            .map(str::to_owned)
            .or_else(|| symbol.map(|name| self.labeller.printed(name)))
            .unwrap_or_else(|| printed.clone());
        self.once(format!("u{address:x}"), class, &text, &printed)
    }

    /// The address of a data name the tables give.
    fn data_name(&mut self, name: &str) -> Option<u64> {
        let index = self.side.index;
        let labeller = self.labeller;
        self.data_names
            .get_or_insert_with(|| {
                let mut out: HashMap<String, Option<u64>> = HashMap::new();
                for ordinal in 0..index.name_count() {
                    let name = index.name(ordinal);
                    if name.kind != crate::function_index::NameKind::Data {
                        continue;
                    }
                    let printed = labeller.printed(name.name);
                    for name in [name.name.to_owned(), printed] {
                        out.entry(name)
                            .and_modify(|address| {
                                if *address != Some(index.name(ordinal).address) {
                                    *address = None;
                                }
                            })
                            .or_insert(Some(index.name(ordinal).address));
                    }
                }
                out
            })
            .get(name)
            .copied()
            .flatten()
    }

    /// The text for a number of the decompiled text, printed as `word`;
    /// `named` when the decompiler wrote it as an address (`sub_`, `g_`,
    /// `L_`); `from` the instructions it was printed from, when known.
    fn address(
        &mut self,
        word: &str,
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
            if let Some(text) = self.bound_slot(value).filter(|_| named) {
                return Some(text);
            }
            // The instruction that names an address need not be among those
            // a line was printed from (`lea` of a table, then a load).
            if !self.addresses.names(value) || !self.layout.is_mapped(value) {
                return None;
            }
            if !named || !self.addresses.is_no_number(value) {
                self.open.insert(format!(
                    "{word}: a number, or an address the function names"
                ));
                return None;
            }
        }
        if let Some(known) = self.labels.get(&value) {
            return Some(known.clone());
        }
        let function = &self.side.features.functions[self.side.ordinal as usize];
        let inside = value >= function.address && value < function.end.max(function.address + 1);
        let entry = self.side.index.at_entry(value);
        let text = if label || entry.is_none() && inside && value >= 0x1000 {
            self.next_label += 1;
            self.entity(Class::Label, format!("L{}", self.next_label), word)
        } else if let Some(entry) = entry {
            self.callee(entry.ordinal as u32, None)
        } else if !(value >= 0x1000 && self.layout.is_mapped(value)) {
            return None;
        } else if let Some(text) = self.text(value) {
            text
        } else if self.places.differs(self.is_new, value) {
            // A place the data comparison found different (another field
            // or element, or one that holds other data) stays as decompile
            // prints it, so the text shows the difference.
            let holds = self.places.holds[usize::from(self.is_new)].get(&value);
            let text = self.entity(Class::Differs(holds.cloned()), word.to_owned(), word);
            self.differing.insert(self.entities.len() - 1, value);
            text
        } else {
            self.place(value, "data", word)
        };
        self.labels.insert(value, text.clone());
        Some(text)
    }

    /// Text at a read-only address. In writable data it is what a place
    /// starts out holding and says nothing of which place it is.
    fn text(&mut self, value: u64) -> Option<String> {
        let features = self.side.features;
        if features
            .place_any(value)
            .is_some_and(|place| place.writable)
        {
            return None;
        }
        let text = string_at(self.side.image, value)?;
        let wide = self
            .side
            .image
            .read_mapped_prefix(value, 2)
            .is_ok_and(|read| read.bytes.get(1) == Some(&0));
        let text = format!("{}{:?}", if wide { "u" } else { "" }, unmarked(&text));
        if !self.addresses.names(value) {
            self.open
                .insert(format!("text {text} ({value:#x}): no reference names it"));
        }
        self.texts.insert(value, text.clone());
        Some(text)
    }

    fn place(&mut self, value: u64, kind: &str, word: &str) -> String {
        match self.places.known(self.is_new, value) {
            Some(Known::Same(id)) => {
                let text = format!("{kind}_{}", self.number(id));
                if !self.places.compared(self.is_new, value) {
                    self.open.insert(format!(
                        "{text} ({value:#x}): where it lies corresponds, what it holds is not compared"
                    ));
                }
                let is_offset = u32::from(kind != "data");
                self.entity(Class::Shared(id * 2 + is_offset), text, word)
            }
            known => {
                self.next_unproven += 1;
                let text = format!("{kind}_u{}", self.next_unproven);
                let key = match known {
                    Some(Known::Holds(key)) => key,
                    _ => 0,
                };
                let class = Class::Place {
                    key,
                    address: value,
                    other: self
                        .places
                        .map
                        .elsewhere(self.is_new, value, self.places.own),
                };
                self.entity(class, text, word)
            }
        }
    }

    pub fn line(&mut self, source: &SourceText) -> String {
        let line = unmarked(&source.text);
        let line = line.as_ref();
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
        let mut quoted = false;
        while at < bytes.len() {
            let start = at;
            // What a string says is no name or number of the code.
            if quoted || bytes[at] == b'"' {
                let escaped = quoted && bytes[at] == b'\\';
                if bytes[at] == b'"' {
                    quoted = !quoted;
                }
                for _ in 0..=usize::from(escaped) {
                    if let Some(character) = line[at..].chars().next() {
                        out.push(character);
                        at += character.len_utf8();
                    }
                }
                continue;
            }
            if let Some(rest) = line[at..].strip_prefix("'\"'") {
                out.push_str("'\"'");
                at = line.len() - rest.len();
                continue;
            }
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
                at += len;
                if let Some(import) = thunk_import(self.side.index, entry.ordinal) {
                    // Another import printed alike has another symbol.
                    let text = if !self.labeller.import_shared(import) {
                        name.to_owned()
                    } else if self.labeller.printed(import) == import {
                        format!("{name}/import")
                    } else {
                        format!("{name}/{import}")
                    };
                    let bound = self.places.bound[usize::from(self.is_new)].get(&address);
                    let class = Class::Callee {
                        exact: bound.copied().unwrap_or_else(|| {
                            let mut hash = Hash::new(b'i');
                            hash.u64(name_hash(import));
                            hash.finish()
                        }),
                        key: name_hash(import),
                        imported: Some(true),
                    };
                    let printed = format!("{import} (import)");
                    let text = self.once(format!("i{import}"), class, &text, &printed);
                    out.push_str(&text);
                    continue;
                }
                let text = self.callee(entry.ordinal as u32, Some(name));
                out.push_str(&text);
                continue;
            }
            if bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_' {
                while at < bytes.len() && (bytes[at].is_ascii_alphanumeric() || bytes[at] == b'_') {
                    at += 1;
                }
                let word = &line[start..at];
                if let Some(class) = numbered(word)
                    && !self.fixed.contains(word)
                    && !out.ends_with(['.', ':', '>'])
                {
                    let text = self.once(word.to_owned(), class, word, word);
                    out.push_str(&text);
                    continue;
                }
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
                        // A constant whose value is printed, from where the
                        // function loads it.
                        || is_float(&line[..before])
                            && self.addresses.names(value)
                            && !self.addresses.is_no_number(value)
                        || from.is_none() && self.layout.is_mapped(value)
                        || self.says_name_and_offset(&line[..before], value)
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
                if let Some(value) = number.filter(|value| *value > 0)
                    && let Some(before) = out.strip_suffix("rsp - ")
                    && !before.ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_')
                {
                    let class = Class::Stack(value);
                    let text = self.once(format!("k{value}"), class, word, word);
                    out.push_str(&text);
                    continue;
                }
                let offset =
                    number.and_then(|value| self.name_offset(&out, value, word, from.as_deref()));
                let is_offset = offset.is_some();
                let label_start = out.len();
                match offset.or_else(|| {
                    parsed.and_then(|(value, label, named)| {
                        self.address(word, value, label, named, from.as_deref())
                    })
                }) {
                    // `&g_401000` where text lies there is the text, and
                    // `g_401000` what is read of it.
                    Some(text)
                        if text.starts_with(['"', 'u'])
                            && text.ends_with('"')
                            && matches!(parsed, Some((_, false, true)))
                            && !line[at..].starts_with(['[', '.', '-'])
                            && !line.trim_start().starts_with("extern ") =>
                    {
                        match out.strip_suffix('&') {
                            Some(before) if !before.ends_with('&') => {
                                out.truncate(before.len());
                            }
                            _ => out.push('*'),
                        }
                        out.push_str(&text);
                    }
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
        // The place is what a line shows by; a declaration alone shows none.
        if !line.trim_start().starts_with("extern ") {
            for (entity, address) in &self.differing {
                if out.contains(&mark(*entity)) {
                    self.shown.insert(*address);
                }
            }
        }
        out
    }
}

impl Normaliser<'_> {
    /// Whether `before` ends with `&name + 0x10)` and that makes `value`: a
    /// note of the number then says nothing the text does not.
    fn says_name_and_offset(&mut self, before: &str, value: u64) -> bool {
        let Some((base, offset)) = before
            .strip_suffix(')')
            .and_then(|text| text.rsplit_once(" + "))
        else {
            return false;
        };
        let offset = match offset.strip_prefix("0x") {
            Some(digits) => u64::from_str_radix(digits, 16).ok(),
            None => offset.parse().ok(),
        };
        let name = base
            .rsplit_once('&')
            .map(|(_, name)| name)
            .filter(|name| name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
            .and_then(|name| self.data_name(name));
        offset
            .zip(name)
            .is_some_and(|(offset, name)| name.wrapping_add(offset) == value)
    }

    /// A slot the loader fills with the address of a symbol of the image's
    /// own, by that symbol: where the linker put the slot says nothing.
    fn bound_slot(&self, slot: u64) -> Option<String> {
        let slots = &self.side.features.header.defined_slots;
        let (_, name, version, ..) = slots.iter().find(|bound| bound.0 == slot)?;
        Some(if version.is_empty() {
            format!("got_{}", unmarked(name))
        } else {
            format!("got_{}@{version}", unmarked(name))
        })
    }

    /// The offset in `&name + 0x10` or `&data_1 + 0x10`, where the address
    /// it makes is one the instructions use and a place both builds are
    /// proven to have: `off_<n>`. `None` keeps the number.
    fn name_offset(
        &mut self,
        before: &str,
        offset: u64,
        word: &str,
        from: Option<&[u64]>,
    ) -> Option<String> {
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
                    .trim_end_matches(|c: char| c.is_ascii_alphanumeric() || c == '_')
                    .len();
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
        if !self.addresses.contains(value, from) {
            return None;
        }
        if let Some(known) = self.offsets.get(&value) {
            return Some(known.clone());
        }
        // An offset that nothing proves to make the same place stays a
        // number.
        if !matches!(self.places.known(self.is_new, value), Some(Known::Same(_))) {
            return None;
        }
        let text = self.place(value, "off", word);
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
pub(crate) fn line_diff<T: PartialEq>(old: &[T], new: &[T]) -> Option<Vec<Edit>> {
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
pub(crate) fn anchored_diff<T: Eq + std::hash::Hash>(old: &[T], new: &[T]) -> (Vec<Edit>, usize) {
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

fn anchored<T: Eq + std::hash::Hash>(
    old: &[T],
    new: &[T],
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
    fn shortest<T: PartialEq>(
        &mut self,
        old: &[T],
        new: &[T],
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
fn unique_anchors<T: Eq + std::hash::Hash>(
    old: &[T],
    new: &[T],
    a: Range<usize>,
    b: Range<usize>,
) -> Vec<(usize, usize)> {
    // Per line text: (count in old, line in old, count in new, line in new).
    let mut seen: HashMap<&T, (u32, usize, u32, usize)> = HashMap::new();
    for at in a {
        let entry = seen.entry(&old[at]).or_insert((0, at, 0, 0));
        entry.0 += 1;
    }
    for at in b {
        if let Some(entry) = seen.get_mut(&new[at]) {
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

/// Normalise two pseudocode texts and compare them: by [`align`], or line
/// by line with each side's own names for `raw`. Also returns the changed
/// lines, removed and added, by hunk.
#[allow(clippy::too_many_arguments)]
pub(crate) fn pseudocode(
    diff: &Diff,
    pairs: &PairMap,
    old: &PairSide<'_>,
    new: &PairSide<'_>,
    isa: Isa,
    old_text: &[SourceText],
    new_text: &[SourceText],
    places: &Correspondence,
    cuts: [Option<&str>; 2],
    classed: Vec<String>,
    raw: bool,
    offset: usize,
    limit: usize,
) -> (Value, align::Hunks) {
    // The addresses each body's instructions use as addresses (memory
    // operands, transfers, immediates the decoder proved to be addresses,
    // and those plus a displacement).
    let old_addresses = OperandAddresses::new(old, isa, &decode(old, isa));
    let new_addresses = OperandAddresses::new(new, isa, &decode(new, isa));
    let numbers = Numbers::default();
    let fixed = fixed_names([old, new]);
    let labeller = Labeller::new(diff, pairs, old, new);
    let mut cut = false;
    let mut normalise = |text: &[SourceText],
                         side: &PairSide<'_>,
                         is_new: bool,
                         addresses: &OperandAddresses|
     -> Text {
        let mut normaliser =
            Normaliser::new(&labeller, side, is_new, addresses, places, &numbers, &fixed);
        // Header comments are left out, but for `// partial:`, which says
        // why a text is incomplete (its address dropped: it moves).
        let lines: Vec<String> = text
            .iter()
            .filter(|line| !line.text.starts_with("// ") || line.text.starts_with("// partial:"))
            .take(MAX_DIFF_LINES + 1)
            .map(|line| {
                if line.text.starts_with("// partial:") {
                    unmarked(&without_address(&line.text)).into_owned()
                } else {
                    normaliser.line(line)
                }
            })
            .collect();
        if lines.len() > MAX_DIFF_LINES {
            cut = true;
        }
        Text {
            lines: lines.into_iter().take(MAX_DIFF_LINES).collect(),
            entities: normaliser.entities,
            unnamed: normaliser.unnamed,
            open: normaliser.open,
            shown: normaliser.shown,
            texts: normaliser.texts,
        }
    };
    let mut old_lines = normalise(old_text, old, false, &old_addresses);
    let mut new_lines = normalise(new_text, new, true, &new_addresses);
    // A text that ends before its function does ends with a line that says
    // so: a cut on one side only is a changed line.
    for (lines, cut) in [(&mut old_lines, cuts[0]), (&mut new_lines, cuts[1])] {
        if let Some(reason) = cut {
            lines.lines.push(format!("// cut: {reason}"));
        }
    }
    let raw_lines = if raw {
        (old_lines.plain(), new_lines.plain())
    } else {
        Default::default()
    };
    let mut reply = json!({
        "old_lines": old_lines.lines.len(),
        "new_lines": new_lines.lines.len(),
        "lines_cut_at": if cut { Some(MAX_DIFF_LINES) } else { None },
    });
    let compared = align::compare(&old_lines, &new_lines);
    let changed = if raw {
        Vec::new()
    } else {
        compared.changed.clone()
    };
    // Every place without a like in the other body has a line: a changed
    // statement, or a note.
    let mut notes = places.notes.clone();
    let left =
        [(0, &old_lines, &new_lines), (1, &new_lines, &old_lines)].map(|(side, text, other)| {
            // Text the other body does not show makes its line a changed one.
            let own_text = |address: &u64| {
                text.texts
                    .get(address)
                    .is_some_and(|own| !other.texts.values().any(|text| text == own))
            };
            places.unlike[side]
                .iter()
                .filter(|(address, _)| !own_text(address) && (raw || !text.shown.contains(address)))
                .map(|(_, label)| label.as_str())
                .collect::<Vec<_>>()
        });
    if let ([old], [new]) = (left[0].as_slice(), left[1].as_slice()) {
        notes.push(json!({"kind": "data", "text": format!(
            "the old code refers to {old}, the new code to {new}: another place, or one that holds other data"
        )}));
    } else {
        for (labels, own, other) in [(&left[0], "old", "new"), (&left[1], "new", "old")] {
            notes.extend(labels.iter().map(|label| {
                json!({"kind": "data", "text": format!(
                    "the {own} code refers to {label}: the {other} code refers to nothing at that place that holds the same"
                )})
            }));
        }
    }
    let mut grounds = Grounds {
        changed: compared.removed + compared.added + compared.moved > 0,
        differs: notes.len(),
        open: compared.open.clone(),
    };
    grounds.open.extend(places.open.iter().cloned());
    grounds.open.extend(old_lines.open);
    grounds.open.extend(new_lines.open);
    grounds.open.extend(classed);
    if cut || cuts.iter().any(Option::is_some) {
        grounds
            .open
            .insert("lines past the end of a text that is cut".to_owned());
    }
    if raw {
        diff_reply(
            &mut reply,
            &raw_lines.0,
            &raw_lines.1,
            &compared,
            notes,
            grounds,
            cut,
            offset,
            limit,
        );
    } else {
        aligned_reply(&mut reply, compared, notes, grounds, cut, offset, limit);
    }
    (reply, changed)
}

/// What the comparison of two texts rests on, and so what `equal` may say.
/// Every reply takes `equal` from here and nowhere else.
#[derive(Default)]
struct Grounds {
    /// A line was removed, added or moved.
    changed: bool,
    /// Notes of places that lie elsewhere or hold other data.
    differs: usize,
    /// What was taken for the same without proof: a reference the
    /// comparison of the code leaves unproven (text whose end nothing gives
    /// among them), a place or callee only its use matches, a frame that
    /// moved, a value the decompiler does not know, a text that is cut.
    open: BTreeSet<String>,
}

impl Grounds {
    /// `false` when something is known to differ, `true` only when every
    /// line reads the same and nothing it names is open, else `null`.
    fn equal(&self) -> Value {
        if self.changed || self.differs > 0 {
            json!(false)
        } else if self.open.is_empty() {
            json!(true)
        } else {
            Value::Null
        }
    }

    /// `equal`, and what is open into the summary.
    fn answer(&self, reply: &mut Value) {
        reply["equal"] = self.equal();
        if !self.open.is_empty() {
            let items: Vec<_> = self.open.iter().take(align::MAX_LISTED).collect();
            reply["summary"]["not_proven"] = json!({"total": self.open.len(), "items": items});
        }
    }
}

/// The answer of [`align::compare`] into `reply`.
fn aligned_reply(
    reply: &mut Value,
    compared: align::Compared,
    notes: Vec<Value>,
    grounds: Grounds,
    cut: bool,
    offset: usize,
    limit: usize,
) {
    let mut lines = compared.lines;
    lines.extend(notes);
    reply["status"] = json!(if cut { "partial" } else { "complete" });
    reply["compared"] = json!("aligned");
    reply["lines_added"] = json!(compared.added);
    reply["lines_removed"] = json!(compared.removed);
    reply["summary"] = compared.summary;
    grounds.answer(reply);
    reply["method"] = json!(compared.method);
    if compared.method == "anchored" {
        reply["note"] = json!(anchored_note(compared.replaced));
        reply["replaced_parts"] = json!(compared.replaced);
    }
    page(reply, &lines, offset, limit);
}

/// One page of `lines` into `reply`.
fn page(reply: &mut Value, lines: &[Value], offset: usize, limit: usize) {
    let total = lines.len();
    let end = offset.saturating_add(limit).min(total);
    reply["total"] = json!(total);
    reply["offset"] = json!(offset);
    reply["hunk_lines"] = json!(lines.get(offset.min(total)..end).unwrap_or_default());
    reply["next_offset"] = json!((end < total).then_some(end));
}

fn anchored_note(replaced: usize) -> String {
    format!(
        "The texts differ in more than {MAX_EDITS} lines, so the diff is anchored on lines found once in each text, in the same order: every line is listed, but the edits are not always the fewest. {replaced} parts between anchors were too far apart to diff and are given as replaced: all their old lines removed, all their new lines added."
    )
}

/// The numbers that alone tell a removed line from an added line of its
/// hunk, as (old, new). An index of a table of pointers (`v1[0x10]`) counts
/// as the offset it makes too.
pub(crate) fn moved_numbers(changed: &[(Vec<String>, Vec<String>)]) -> BTreeSet<(i64, i64)> {
    fn split(line: &str) -> (String, Vec<(i64, bool)>) {
        let (mut shape, mut numbers) = (String::new(), Vec::new());
        // What a place holds is no number of the code.
        let mut line = line.trim_start().to_owned();
        while let Some(start) = line.find(", holds ")
            && let Some(length) = line[start..].find(" */")
        {
            line.replace_range(start..start + length, "");
        }
        let mut rest = line.as_str();
        while let Some(first) = rest.chars().next() {
            let end = rest
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                .unwrap_or(rest.len());
            if end == 0 {
                shape.push(first);
                rest = &rest[first.len_utf8()..];
                continue;
            }
            let word = &rest[..end];
            let value = match word.strip_prefix("0x") {
                Some(digits) => i64::from_str_radix(digits, 16).ok(),
                None => word.parse().ok(),
            };
            match value {
                Some(value) => {
                    numbers.push((value, shape.ends_with('[')));
                    shape.push('#');
                }
                None => shape.push_str(word),
            }
            rest = &rest[end..];
        }
        (shape, numbers)
    }
    let mut out = BTreeSet::new();
    for (removed, added) in changed {
        let added: Vec<_> = added.iter().map(|line| split(line)).collect();
        for (shape, old) in removed.iter().map(|line| split(line)) {
            let mut like = added.iter().filter(|(other, _)| *other == shape);
            let (Some((_, new)), None) = (like.next(), like.next()) else {
                continue;
            };
            for ((old, index), (new, _)) in old.iter().zip(new) {
                if old != new {
                    out.insert((*old, *new));
                    if *index
                        && let (Some(old), Some(new)) = (old.checked_mul(8), new.checked_mul(8))
                    {
                        out.insert((old, new));
                    }
                }
            }
        }
    }
    out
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
/// What `equal` says is what the aligned comparison (`compared`) proves:
/// two builds can number unlike things alike.
#[allow(clippy::too_many_arguments)]
fn diff_reply(
    reply: &mut Value,
    old_lines: &[String],
    new_lines: &[String],
    compared: &align::Compared,
    notes: Vec<Value>,
    mut grounds: Grounds,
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
    let mut lines = hunk_lines(&edits, old_lines, new_lines);
    lines.extend(notes);
    if grounds.changed && added + removed == 0 {
        lines.push(json!({"kind": "note", "text": format!(
            "the lines read alike but name different things: without raw lines {} are removed and {} added",
            compared.removed, compared.added,
        )}));
    }
    grounds.changed |= added + removed > 0;
    reply["status"] = json!(if cut { "partial" } else { "complete" });
    reply["compared"] = json!("raw_lines");
    reply["summary"] = json!({});
    if let Some(matched) = compared.summary.get("matched_by_use") {
        reply["summary"]["matched_by_use"] = matched.clone();
    }
    grounds.answer(reply);
    reply["lines_added"] = json!(added);
    reply["lines_removed"] = json!(removed);
    page(reply, &lines, offset, limit);
    reply["method"] = json!(method);
    if method == "anchored" {
        reply["note"] = json!(anchored_note(replaced));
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
    fn names_made_of_addresses_are_told_by_what_they_name() {
        assert_eq!(numbered("landing_pad_401080"), Some(Class::Label));
        assert_eq!(numbered("landing_pad_shared_401080"), Some(Class::Label));
        assert_eq!(numbered("landing_pad_shared"), None);
        assert_eq!(numbered("landing_pad_other"), None);
        let unknown = |register: &str| Some(Class::Unknown(register.to_owned()));
        assert_eq!(numbered("unknown_r11_401080"), unknown("r11"));
        assert_eq!(numbered("unknown_effects"), None);
        for (text, float) in [
            ("v1 * 100.0f", true),
            ("(1.5", true),
            ("v1.0", false),
            ("100", false),
            ("a.b", false),
        ] {
            assert_eq!(is_float(text), float, "{text}");
        }
    }

    #[test]
    fn what_a_place_holds_is_no_number_that_moved() {
        let changed = |old: &str, new: &str| [(vec![old.to_owned()], vec![new.to_owned()])];
        let lines = changed(
            "f(v1 + 8, g_1 /* differs, holds 0x6, 0x9 */);",
            "f(v1 + 16, g_1 /* differs, holds 0x1a, 0x8 */);",
        );
        assert_eq!(moved_numbers(&lines), BTreeSet::from([(8, 16)]));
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
        let compared = align::compare(&Default::default(), &Default::default());
        let grounds = Grounds::default();
        diff_reply(
            &mut reply,
            &old,
            &new,
            &compared,
            Vec::new(),
            grounds,
            false,
            0,
            8,
        );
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
