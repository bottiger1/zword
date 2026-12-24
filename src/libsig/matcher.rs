//! Match signature sets against the function starts of a binary.
//!
//! The lookup key of a signature is its first [`KEY_BYTES`] bytes under its
//! own mask. Signatures are grouped by that mask, so a candidate start costs
//! one masked hash lookup per distinct mask, then a full comparison of the
//! prefix and of the whole masked body for each signature the key selects.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap, HashSet},
    sync::Arc,
};

use iced_x86::{Decoder, DecoderOptions, Instruction, OpKind};
use serde::{Deserialize, Serialize};

use super::format::{Arch, MAX_FUNCTION_BYTES, RefKind, SigSet, Signature, masked_hash};

/// Bytes of the lookup key.
pub const KEY_BYTES: usize = 16;
/// Signatures with fewer solid (unmasked) bytes are not matched at all.
pub const MIN_SOLID_BYTES: u32 = 6;
/// A match with fewer solid bytes is low confidence whatever its
/// references: a stub that only calls `abort` is not one library function.
pub const MIN_NAMED_SOLID_BYTES: u32 = 12;
/// Score at or above which a unique match has high confidence.
pub const HIGH_SCORE: u32 = 32;
/// Score at or above which a unique match has medium confidence.
pub const MEDIUM_SCORE: u32 = 16;
/// Score a confirmed reference adds.
pub const REFERENCE_SCORE: u32 = 8;
/// Names of an ambiguous match listed.
pub const MAX_CANDIDATES: usize = 16;
/// Names sharing one matched body from which a short body is an idiom.
const CROWD: usize = 3;
/// Matching passes: names established by one pass check the next.
const PASSES: usize = 3;
/// Learned names kept per target address.
const MAX_LEARNED: usize = 8;
/// Hits kept at one start.
const MAX_HITS: usize = 256;
/// Bytes read at a start before any signature asks for more.
const WINDOW: usize = 64;

/// A set with its identity: the SHA-256 of its file.
#[derive(Debug, Clone)]
pub struct LoadedSet {
    pub id: String,
    pub set: SigSet,
}

/// The binary's bytes, as the matcher reads them.
/// An image's static thread-local block.
#[derive(Debug, Clone, Copy)]
pub struct TlsBlock {
    /// Address of the block's initialisation image.
    pub start: u64,
    /// Bytes of the initialisation image; zeros follow.
    pub init: u64,
    /// Bytes of the block.
    pub size: u64,
    /// How far past the block's start the thread pointer is (ELF variant
    /// II: the block's size, aligned); offsets from it are negative.
    pub thread_pointer: u64,
}

pub trait Memory {
    /// Up to `len` bytes of code at `address` (fewer where executable
    /// file-backed memory ends), or `None` when `address` is not code.
    fn code(&self, address: u64, len: usize) -> Option<Vec<u8>>;
    /// Up to `max` mapped bytes at `address`, or `None`.
    fn bytes(&self, address: u64, max: usize) -> Option<Vec<u8>>;
    /// The import a table of the image binds to the pointer slot at
    /// `address`.
    fn import_slot(&self, _address: u64) -> Option<String> {
        None
    }
    /// The address the image's RVAs are relative to.
    fn image_base(&self) -> u64 {
        0
    }
    /// The image's static thread-local block.
    fn tls_block(&self) -> Option<TlsBlock> {
        None
    }
}

struct Group {
    key_len: usize,
    mask: [u8; KEY_BYTES],
    map: HashMap<[u8; KEY_BYTES], Vec<u32>>,
}

/// Signatures of the sets that fit one binary, ready to match.
pub struct Index {
    sets: Vec<Arc<LoadedSet>>,
    entries: Vec<(u16, u32)>,
    groups: Vec<Group>,
    /// Name (and alias) to a canonical name: names of one function are equal.
    canonical: HashMap<String, String>,
    /// The sets' data records by name (`None`: two sets disagree).
    data: HashMap<String, Option<super::format::Content>>,
    /// Name (and alias) to the set and object file of each signature
    /// defining it.
    definers: HashMap<String, Vec<(u16, String)>>,
    /// Entries of signatures too short to index, by canonical name, and
    /// those whose masked body and fields another name's signature shares.
    tiny: HashMap<String, Vec<u32>>,
    rivalled: HashSet<u32>,
    pub signatures: usize,
    pub too_short: usize,
}

/// A name without its ELF symbol version (`name@VER`, `name@@VER`). An
/// MSVC decorated name (`?name@scope@@...`) keeps every `@`: they separate
/// its scopes, template arguments and type, which tell overloads and
/// template instances apart.
fn normalize(name: &str) -> &str {
    if name.starts_with(['?', '@']) {
        return name;
    }
    name.split('@').next().unwrap_or(name)
}

impl Index {
    pub fn new(sets: Vec<Arc<LoadedSet>>, arch: Arch) -> Self {
        let mut index = Index {
            sets: Vec::new(),
            entries: Vec::new(),
            groups: Vec::new(),
            canonical: HashMap::new(),
            data: HashMap::new(),
            definers: HashMap::new(),
            tiny: HashMap::new(),
            rivalled: HashSet::new(),
            signatures: 0,
            too_short: 0,
        };
        // Tiny bodies by masked bytes: two names with one body that address
        // the same places are one function, else rivals.
        let mut bodies: HashMap<(u32, u64, Vec<super::format::Mask>), Vec<u32>> = HashMap::new();
        let mut by_mask: HashMap<(usize, [u8; KEY_BYTES]), usize> = HashMap::new();
        for loaded in sets {
            if loaded.set.header.arch != Some(arch) || index.sets.len() >= u16::MAX as usize {
                continue;
            }
            let set_index = index.sets.len() as u16;
            for (name, content) in &loaded.set.data {
                match index.data.get_mut(name) {
                    Some(known) => {
                        if known.as_ref() != Some(content) {
                            *known = None;
                        }
                    }
                    None => {
                        index.data.insert(name.clone(), Some(content.clone()));
                    }
                }
            }
            for (number, signature) in loaded.set.signatures.iter().enumerate() {
                index.signatures += 1;
                let canonical = normalize(&signature.name).to_owned();
                for name in std::iter::once(&signature.name).chain(&signature.aliases) {
                    index
                        .canonical
                        .entry(normalize(name).to_owned())
                        .or_insert_with(|| canonical.clone());
                    let definers = index
                        .definers
                        .entry(normalize(name).to_owned())
                        .or_default();
                    let definer = (set_index, signature.member.clone());
                    if !definers.contains(&definer) {
                        definers.push(definer);
                    }
                }
                if signature.solid_bytes() < MIN_SOLID_BYTES {
                    index.too_short += 1;
                    let entry = index.entries.len() as u32;
                    index.entries.push((set_index, number as u32));
                    index.tiny.entry(canonical).or_default().push(entry);
                    bodies
                        .entry((signature.len, signature.hash, signature.masks.clone()))
                        .or_default()
                        .push(entry);
                    continue;
                }
                let key_len = (signature.len as usize).min(KEY_BYTES);
                let mut mask = [0u8; KEY_BYTES];
                mask[..key_len].copy_from_slice(&signature.prefix_mask(key_len));
                let mut key = [0u8; KEY_BYTES];
                key[..key_len].copy_from_slice(&signature.prefix[..key_len]);
                let group = *by_mask.entry((key_len, mask)).or_insert_with(|| {
                    index.groups.push(Group {
                        key_len,
                        mask,
                        map: HashMap::new(),
                    });
                    index.groups.len() - 1
                });
                let entry = index.entries.len() as u32;
                index.entries.push((set_index, number as u32));
                index.groups[group].map.entry(key).or_default().push(entry);
            }
            index.sets.push(loaded);
        }
        for entries in bodies.values() {
            let described: Vec<(&str, String)> = entries
                .iter()
                .map(|&entry| {
                    let (_, signature) = index.signature(entry);
                    (
                        index.canonical_name(&signature.name),
                        format!("{:?}", signature.fields),
                    )
                })
                .collect();
            let mut rivalled = Vec::new();
            for (number, (name, fields)) in described.iter().enumerate() {
                if described
                    .iter()
                    .any(|(other, others)| other != name && others != fields)
                {
                    rivalled.push(entries[number]);
                }
            }
            index.rivalled.extend(rivalled);
        }
        // Common masks first: most starts are decided by them.
        index
            .groups
            .sort_by_key(|group| std::cmp::Reverse(group.map.len()));
        index
    }

    pub fn sets(&self) -> &[Arc<LoadedSet>] {
        &self.sets
    }

    pub fn mask_groups(&self) -> usize {
        self.groups.len()
    }

    fn signature(&self, entry: u32) -> (&LoadedSet, &Signature) {
        let (set, number) = self.entries[entry as usize];
        let loaded = &self.sets[set as usize];
        (loaded, &loaded.set.signatures[number as usize])
    }

    fn canonical_name<'n>(&'n self, name: &'n str) -> &'n str {
        let name = normalize(name);
        self.canonical.get(name).map_or(name, String::as_str)
    }

    fn same_name(&self, left: &str, right: &str) -> bool {
        let (left, right) = (normalize(left), normalize(right));
        left == right
            || matches!(
                (self.canonical.get(left), self.canonical.get(right)),
                (Some(a), Some(b)) if a == b
            )
    }

    /// The signatures whose whole masked body matches the bytes at `address`.
    fn hits(&self, memory: &dyn Memory, address: u64) -> Vec<(u32, Vec<u8>)> {
        let Some(window) = memory.code(address, WINDOW) else {
            return Vec::new();
        };
        let mut body: Option<Vec<u8>> = None;
        let mut hits = Vec::new();
        for group in &self.groups {
            if window.len() < group.key_len {
                continue;
            }
            let mut key = [0u8; KEY_BYTES];
            for index in 0..group.key_len {
                key[index] = window[index] & group.mask[index];
            }
            let Some(entries) = group.map.get(&key) else {
                continue;
            };
            for &entry in entries {
                let (_, signature) = self.signature(entry);
                let len = signature.len as usize;
                let prefix_len = signature.prefix.len();
                if window.len() >= prefix_len {
                    let mask = signature.prefix_mask(prefix_len);
                    if window[..prefix_len]
                        .iter()
                        .zip(&mask)
                        .zip(&signature.prefix)
                        .any(|((byte, bits), want)| byte & bits != *want)
                    {
                        continue;
                    }
                }
                let bytes: &[u8] = if len <= window.len() {
                    &window[..len]
                } else {
                    if body.as_ref().is_none_or(|body| body.len() < len) {
                        body = memory.code(address, len);
                    }
                    match &body {
                        Some(body) if body.len() >= len => &body[..len],
                        _ => continue,
                    }
                };
                if masked_hash(bytes, &signature.masks) == signature.hash {
                    hits.push((entry, bytes.to_vec()));
                    if hits.len() >= MAX_HITS {
                        return hits;
                    }
                }
            }
        }
        hits
    }
}

/// The outcome at one start, as stored and listed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MatchRow {
    #[serde(with = "hex_address")]
    pub address: u64,
    /// `matched`, `ambiguous`, or `rejected` (every signature whose code
    /// matched has a reference the binary contradicts).
    pub status: String,
    /// The name of a `matched` row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// `high`, `medium` or `low`.
    pub confidence: String,
    pub score: u32,
    pub solid_bytes: u32,
    pub length: u32,
    pub references: References,
    /// Set name and version of the match (of the first hit when ambiguous).
    pub set: String,
    pub version: String,
    pub set_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<String>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub candidate_count: usize,
    /// Names whose bodies matched but whose references the binary
    /// contradicts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<String>,
    /// x86-64: code follows the matched bytes, so the function is longer
    /// than the library function (the match is low confidence).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub continues: bool,
    /// The name the image's own tables give this start, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table_name: Option<String>,
    /// Whether other answers show this name.
    pub shown: bool,
    /// Every relocated field of the matched code was checked and holds
    /// what the library code addresses: callees whose code is the expected
    /// function's, confirmed the same way (or that the image's tables or
    /// import slots name so), places with the expected bytes; and every other signature whose code matched
    /// here has a field the binary contradicts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exact: bool,
    /// The name the matched code suggests without the proof an exact match
    /// has: shown only as evidence, and named in the readable view.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tentative: bool,
    /// Every signature of the matched name has a field the binary
    /// contradicts (code that addresses another table, say): the name is
    /// not even suggested.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub refuted: bool,
}

fn is_zero(value: &usize) -> bool {
    *value == 0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct References {
    pub recorded: u32,
    pub confirmed: u32,
    pub unknown: u32,
}

mod hex_address {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(address: &u64, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&format!("0x{address:x}"))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u64, D::Error> {
        let text = String::deserialize(deserializer)?;
        let digits = text
            .strip_prefix("0x")
            .ok_or_else(|| D::Error::custom("an address without 0x"))?;
        u64::from_str_radix(digits, 16).map_err(D::Error::custom)
    }
}

/// Counts of one matching run.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Counts {
    pub candidates: usize,
    pub unreadable: usize,
    pub with_hits: usize,
    pub matched_high: usize,
    pub matched_medium: usize,
    pub matched_low: usize,
    pub ambiguous: usize,
    pub rejected_by_reference: usize,
    pub already_named: usize,
    pub shown: usize,
    #[serde(default)]
    pub exact: usize,
    #[serde(default)]
    pub tentative: usize,
}

enum Check {
    Confirmed,
    Contradicted,
    Unknown,
}

struct Hit {
    entry: u32,
    bytes: Vec<u8>,
    /// x86-64: code (not padding, not another start) follows the
    /// signature's last byte, so the function is longer than the signature.
    continues: bool,
}

/// Whether a direct call or jump in x86-64 `body` leaves it through a
/// displacement that no 32-bit field describes.
fn escaping_branch(body: &[u8], fields: Option<&[super::format::Field]>) -> bool {
    let mut decoder = Decoder::with_ip(64, body, 0, DecoderOptions::NONE);
    let mut instruction = Instruction::default();
    while decoder.can_decode() {
        decoder.decode_out(&mut instruction);
        if instruction.op_count() == 0
            || instruction.op0_kind() != OpKind::NearBranch64
            || instruction.near_branch_target() < body.len() as u64
        {
            continue;
        }
        // A 32-bit displacement ends the instruction.
        let end = instruction.next_ip();
        let described = instruction.len() >= 5
            && fields.is_some_and(|fields| {
                fields
                    .iter()
                    .any(|field| field.form.width() == 4 && u64::from(field.offset) + 4 == end)
            });
        if !described {
            return true;
        }
    }
    false
}

/// Whether the bytes after a matched body begin padding or a function: int3,
/// nop forms, zero fill, `endbr64`, or the end of the code.
fn x86_boundary(after: Option<&[u8]>) -> bool {
    let Some(mut bytes) = after else {
        return true;
    };
    if bytes.is_empty() || matches!(bytes[0], 0xcc | 0x90 | 0x00) {
        return true;
    }
    if bytes.starts_with(&[0xf3, 0x0f, 0x1e, 0xfa]) {
        return true;
    }
    while bytes.first() == Some(&0x66) {
        bytes = &bytes[1..];
    }
    bytes.starts_with(&[0x0f, 0x1f])
        || bytes.starts_with(&[0x2e, 0x0f, 0x1f])
        || bytes.first() == Some(&0x90)
}

/// Match every candidate start. `table_names` gives the names the image's
/// own tables give an address.
/// `own_names` are the names of `table_names` that the image's tables
/// state (not inferred): only they confirm a field of an exact match.
pub fn run(
    index: &Index,
    memory: &dyn Memory,
    candidates: &[u64],
    table_names: &HashMap<u64, Vec<String>>,
    own_names: &HashMap<u64, Vec<String>>,
    mut keep_going: impl FnMut() -> bool,
) -> (Vec<MatchRow>, Counts, bool) {
    let mut counts = Counts::default();
    let mut found: Vec<(u64, Vec<Hit>)> = Vec::new();
    let mut starts = candidates.to_vec();
    starts.sort_unstable();
    let mut finished = true;
    for (number, &address) in candidates.iter().enumerate() {
        if number % 256 == 0 && !keep_going() {
            finished = false;
            break;
        }
        counts.candidates += 1;
        if memory.code(address, 1).is_none() {
            counts.unreadable += 1;
            continue;
        }
        let hits = index.hits(memory, address);
        if !hits.is_empty() {
            counts.with_hits += 1;
            found.push((
                address,
                hits.into_iter()
                    .map(|(entry, bytes)| {
                        let (loaded, signature) = index.signature(entry);
                        let end = address.saturating_add(u64::from(signature.len));
                        let continues = loaded.set.header.arch == Some(Arch::X86_64)
                            && starts.binary_search(&end).is_err()
                            && !x86_boundary(memory.code(end, 8).as_deref());
                        Hit {
                            entry,
                            bytes,
                            continues,
                        }
                    })
                    .collect(),
            ));
        }
    }
    // Pass 1 checks references against the image's tables only. Later
    // passes add the starts earlier passes named with at least medium
    // confidence (hard: they can contradict), and what those matches'
    // references say lives at their targets (learned: they only confirm).
    let mut hard: HashMap<u64, Vec<String>> = table_names.clone();
    let mut learned: HashMap<u64, Vec<String>> = HashMap::new();
    let mut rows = Vec::new();
    for pass in 0..PASSES {
        let decided: Vec<(MatchRow, Option<usize>)> = found
            .iter()
            .map(|(address, hits)| {
                decide(index, memory, *address, hits, &hard, &learned, table_names)
            })
            .collect();
        if pass + 1 < PASSES {
            for ((row, winner), (address, hits)) in decided.iter().zip(&found) {
                if row.status != "matched" || row.confidence == "low" {
                    continue;
                }
                if row.table_name.is_none() {
                    let mut all = vec![row.name.clone().unwrap_or_default()];
                    all.extend(row.aliases.iter().cloned());
                    hard.entry(row.address).or_insert(all);
                }
                let Some(hit) = winner.and_then(|number| hits.get(number)) else {
                    continue;
                };
                let (loaded, signature) = index.signature(hit.entry);
                let arch = loaded.set.header.arch.unwrap_or(Arch::X86_64);
                for reference in &signature.refs {
                    if reference.kind == RefKind::Str {
                        continue;
                    }
                    let (Some(target), Ok(name)) = (
                        target_of(arch, *address, &hit.bytes, reference),
                        std::str::from_utf8(&reference.target),
                    ) else {
                        continue;
                    };
                    let list = learned.entry(target).or_default();
                    if list.len() < MAX_LEARNED && !list.iter().any(|known| known == name) {
                        list.push(name.to_owned());
                    }
                }
            }
        }
        rows = decided.into_iter().map(|(row, _)| row).collect();
    }
    mark_exact(index, memory, &found, &mut rows, own_names);
    for row in &rows {
        match (row.status.as_str(), row.confidence.as_str()) {
            ("matched", "high") => counts.matched_high += 1,
            ("matched", "medium") => counts.matched_medium += 1,
            ("matched", _) => counts.matched_low += 1,
            ("ambiguous", _) => counts.ambiguous += 1,
            _ => {}
        }
        if !row.rejected.is_empty() {
            counts.rejected_by_reference += 1;
        }
        if row.table_name.is_some() {
            counts.already_named += 1;
        }
        if row.shown {
            counts.shown += 1;
        }
        if row.exact {
            counts.exact += 1;
        }
    }
    (rows, counts, finished)
}

/// Rounds of [`mark_exact`] at most; each drops at least one start.
const MAX_EXACT_ROUNDS: usize = 64;

/// Mark the matched rows whose every field holds (see [`MatchRow::exact`]).
///
/// Exactness is decided per hit (a signature's code at a start): every hit
/// that does not run on past its end is assumed to hold, and a hit with a
/// field that does not hold under the hits left is dropped, until none is.
/// A call field holds when the callee's start keeps a hit of the expected
/// function: its code is that function's code, itself confirmed, whether
/// or not other library functions share that code. Dropping a hit only
/// takes confirmations away (a hit never contradicts), so what stays holds
/// under what stays. Rounds past [`MAX_EXACT_ROUNDS`] leave nothing exact.
fn mark_exact(
    index: &Index,
    memory: &dyn Memory,
    found: &[(u64, Vec<Hit>)],
    rows: &mut [MatchRow],
    own_names: &HashMap<u64, Vec<String>>,
) {
    let mut holding: HashMap<u64, Vec<u32>> = found
        .iter()
        .map(|(address, hits)| {
            let kept = hits
                .iter()
                .filter(|hit| !hit.continues)
                .map(|hit| hit.entry)
                .collect();
            (*address, kept)
        })
        .collect();
    let mut rounds = 0;
    loop {
        let mut dropped: Vec<(u64, u32)> = Vec::new();
        for (address, hits) in found {
            for hit in hits {
                if holding[address].contains(&hit.entry)
                    && verdict(index, memory, *address, hit, &holding, own_names) != Verdict::Holds
                {
                    dropped.push((*address, hit.entry));
                }
            }
        }
        if dropped.is_empty() {
            // One library object is one place: the exact matches that hold
            // only because writable or zero-filled data has the expected
            // initial bytes must agree on where each such object is. Where
            // they do not, at most one is right, so none holds.
            let mut places: HashMap<String, Vec<(u64, u64, u32)>> = HashMap::new();
            for (number, (address, hits)) in found.iter().enumerate() {
                let Some(hits) = exact_hits(
                    index,
                    memory,
                    &rows[number],
                    *address,
                    hits,
                    &holding,
                    own_names,
                ) else {
                    continue;
                };
                for hit in hits {
                    for (key, place) in
                        state_places(index, memory, *address, hit, &holding, own_names)
                    {
                        places
                            .entry(key)
                            .or_default()
                            .push((place, *address, hit.entry));
                    }
                }
            }
            for users in places.values() {
                if users.iter().any(|user| user.0 != users[0].0) {
                    dropped.extend(users.iter().map(|user| (user.1, user.2)));
                }
            }
            if dropped.is_empty() {
                break;
            }
        }
        rounds += 1;
        if rounds >= MAX_EXACT_ROUNDS {
            holding.clear();
            break;
        }
        for (address, entry) in dropped {
            if let Some(list) = holding.get_mut(&address) {
                list.retain(|kept| *kept != entry);
            }
        }
    }
    for (number, (address, hits)) in found.iter().enumerate() {
        let row = &rows[number];
        if row.status != "matched" || row.name.is_none() {
            continue;
        }
        let exact = exact_hits(index, memory, row, *address, hits, &holding, own_names).is_some();
        let own_contradicted = hits
            .iter()
            .filter(|hit| own_hit(index, row, hit))
            .all(|hit| {
                verdict(index, memory, *address, hit, &holding, own_names) == Verdict::Contradicted
            });
        rows[number].exact = exact;
        rows[number].refuted = !exact && own_contradicted;
    }
}

/// Whether a hit is of the row's name.
fn own_hit(index: &Index, row: &MatchRow, hit: &Hit) -> bool {
    let (_, signature) = index.signature(hit.entry);
    row.name.as_deref().is_some_and(|name| {
        std::iter::once(&signature.name)
            .chain(&signature.aliases)
            .any(|own| index.same_name(own, name))
    })
}

/// The row's hits that hold, when the row is exact: matched, medium or
/// high, a hit of its name holds, and every hit of another name is
/// contradicted.
fn exact_hits<'h>(
    index: &Index,
    memory: &dyn Memory,
    row: &MatchRow,
    address: u64,
    hits: &'h [Hit],
    holding: &HashMap<u64, Vec<u32>>,
    own_names: &HashMap<u64, Vec<String>>,
) -> Option<Vec<&'h Hit>> {
    if row.status != "matched" || row.name.is_none() || row.confidence == "low" {
        return None;
    }
    let kept = holding.get(&address).map_or(&[][..], Vec::as_slice);
    let mut held = Vec::new();
    for hit in hits {
        if own_hit(index, row, hit) {
            if kept.contains(&hit.entry) {
                held.push(hit);
            }
        } else if verdict(index, memory, address, hit, holding, own_names) != Verdict::Contradicted
        {
            return None;
        }
    }
    (!held.is_empty()).then_some(held)
}

#[derive(PartialEq)]
enum Verdict {
    Holds,
    Contradicted,
    Unknown,
}

/// Recursion through tiny callees and pointers in data, at most: enough
/// for an MSVC vtable's RTTI (locator, hierarchy, base classes, type
/// descriptor, `type_info`'s own vtable and its functions).
const MAX_DEPTH: u32 = 8;

/// What checks a hit's fields against the image: the hits that hold and
/// the names the image's tables give.
struct Checker<'a> {
    index: &'a Index,
    memory: &'a dyn Memory,
    holding: &'a HashMap<u64, Vec<u32>>,
    own_names: &'a HashMap<u64, Vec<String>>,
    /// Where set, the writable or zero-filled places confirmed by their
    /// initial bytes alone, with a key naming the library object.
    places: Option<&'a RefCell<Vec<(String, u64)>>>,
    /// The data places (and names) pointers lead through, being checked.
    visiting: RefCell<Vec<(u64, String)>>,
}

/// [`Checker::fields`] of one hit at `address`.
fn verdict(
    index: &Index,
    memory: &dyn Memory,
    address: u64,
    hit: &Hit,
    holding: &HashMap<u64, Vec<u32>>,
    own_names: &HashMap<u64, Vec<String>>,
) -> Verdict {
    let (loaded, _) = index.signature(hit.entry);
    if loaded.set.header.arch.unwrap_or(Arch::X86_64) != Arch::X86_64 {
        return Verdict::Unknown;
    }
    Checker {
        index,
        memory,
        holding,
        own_names,
        places: None,
        visiting: RefCell::default(),
    }
    .fields(address, &hit.bytes, hit.entry, 0)
}

impl Checker<'_> {
    /// Whether every field of `signature`, matched by `bytes` at `address`,
    /// addresses what the signature expects.
    fn fields(&self, address: u64, bytes: &[u8], entry: u32, depth: u32) -> Verdict {
        let (loaded, signature) = self.index.signature(entry);
        let Some(fields) = &signature.fields else {
            return Verdict::Unknown;
        };
        if !fields_cover_masks(signature, fields) {
            return Verdict::Unknown;
        }
        // A call the assembler resolved that no field describes: the bytes
        // do not say what the code calls.
        let mut verdict = if escaping_branch(bytes, Some(fields)) {
            Verdict::Unknown
        } else {
            Verdict::Holds
        };
        for (number, field) in fields.iter().enumerate() {
            // The library object a field addresses: an external symbol,
            // a symbol of the signature's object file, or this field.
            let key = || match field.target.as_deref() {
                Some(name) if self.index.data.contains_key(name) => {
                    format!("d\t{}", normalize(name))
                }
                Some(name) => format!("s\t{}\t{}\t{name}", loaded.id, signature.member),
                None => format!("f\t{entry}\t{number}"),
            };
            let found = match field_target(self.memory, address, bytes, field) {
                None => Verdict::Unknown,
                Some(Place::At(target)) => self.field(target, field, entry, depth, &key),
                // A GOT slot: the place is the address the slot holds, or
                // the symbol the image binds the slot to. What a slot holds
                // in the file may be left to the loader, so a slot that does
                // not confirm contradicts nothing.
                Some(Place::Slot(slot)) => {
                    let bound = || {
                        self.memory.import_slot(slot).is_some_and(|name| {
                            field.target.as_deref().is_some_and(|expected| {
                                self.index.same_name(&name, expected)
                                    || import_name(expected) == name
                            })
                        })
                    };
                    if bound() {
                        Verdict::Holds
                    } else {
                        read_word(self.memory, slot, 8)
                            .map(|target| self.field(target, field, entry, depth, &key))
                            .filter(|verdict| *verdict == Verdict::Holds)
                            .unwrap_or(Verdict::Unknown)
                    }
                }
                Some(Place::Tls(offset)) => match self.memory.tls_block() {
                    Some(block) => self.tls(&block, offset, field, &key),
                    None => Verdict::Unknown,
                },
            };
            match found {
                Verdict::Holds => {}
                Verdict::Contradicted => return Verdict::Contradicted,
                Verdict::Unknown => verdict = Verdict::Unknown,
            }
        }
        verdict
    }

    /// Whether a field's place is what the signature expects. A name the
    /// image's tables or an import slot give confirms or contradicts; a
    /// hit that holds at the place, or a tiny function's bytes, only
    /// confirm.
    fn field(
        &self,
        target: u64,
        field: &super::format::Field,
        entry: u32,
        depth: u32,
        key: &dyn Fn() -> String,
    ) -> Verdict {
        // A named place without recorded bytes: those a set's data record
        // gives under that name. Bytes the field records are of its own
        // object file, whose local symbols their pointers may name.
        let (set, _) = self.index.entries[entry as usize];
        let (_, signature) = self.index.signature(entry);
        let origin = field
            .content
            .is_some()
            .then_some((set, signature.member.as_str()));
        let content = field
            .content
            .as_ref()
            .or_else(|| self.data(field.target.as_deref()?));
        if let Some(expected) = field.target.as_deref() {
            // The linker's symbol for the image's own base.
            let base = self.memory.image_base();
            if expected == "__ImageBase" && base != 0 && target == base {
                return Verdict::Holds;
            }
            match self.named(target, expected, Some(entry), None) {
                Verdict::Holds => return Verdict::Holds,
                Verdict::Contradicted if content.is_none() => return Verdict::Contradicted,
                _ => {}
            }
            if content.is_none() {
                return self.tiny(target, expected, depth, None);
            }
        }
        match content {
            Some(content) => self.content(target, content, depth, key, origin),
            None => Verdict::Unknown,
        }
    }

    fn data(&self, name: &str) -> Option<&super::format::Content> {
        self.index.data.get(name).and_then(Option::as_ref)
    }

    /// Whether `target` is called `expected`: by a hit that holds there
    /// (which only confirms) or by the names the image's tables or an
    /// import slot give it. A function the object file of signature `from`
    /// defines (a static one too, which other objects may name alike) is
    /// that object's.
    ///
    /// `only` (a set and object file) admits only that object's function
    /// of the name: a local symbol a pointer in its data names, which the
    /// image's names do not tell apart from other objects' symbols.
    fn named(
        &self,
        target: u64,
        expected: &str,
        from: Option<u32>,
        only: Option<(u16, &str)>,
    ) -> Verdict {
        let index = self.index;
        let mut have: Vec<&str> = self
            .own_names
            .get(&target)
            .into_iter()
            .flatten()
            .map(String::as_str)
            .collect();
        let slot = self.memory.import_slot(target);
        if let Some(slot) = &slot {
            have.push(slot);
        }
        let named = |name: &str| {
            index.same_name(name, expected)
                || (slot.as_deref() == Some(name) && import_name(expected) == name)
        };
        let own = only.or_else(|| {
            let from = from?;
            let (set, _) = index.entries[from as usize];
            let (_, signature) = index.signature(from);
            index
                .definers
                .get(normalize(expected))?
                .iter()
                .any(|(defining, member)| *defining == set && *member == signature.member)
                .then_some((set, signature.member.as_str()))
        });
        if only.is_some() {
            have.clear();
        }
        let confirmed = self.holding.get(&target).is_some_and(|entries| {
            entries.iter().any(|&entry| {
                let (_, signature) = index.signature(entry);
                own.is_none_or(|(set, member)| {
                    index.entries[entry as usize].0 == set && signature.member == member
                }) && std::iter::once(&signature.name)
                    .chain(&signature.aliases)
                    .any(|name| index.same_name(name, expected))
            })
        });
        if confirmed || have.iter().any(|name| named(name)) {
            Verdict::Holds
        } else if have.is_empty() {
            Verdict::Unknown
        } else {
            Verdict::Contradicted
        }
    }

    /// Whether a function too short to index, `expected`, is at `target`:
    /// its whole masked body is there, ends at padding or another function,
    /// every field of it holds, and no signature of another name has the
    /// same body addressing other places (one with the same fields too is
    /// the same function: a caller of either behaves alike, and a caller
    /// of another name with the same code is a rival hit the caller's own
    /// exactness already rules on). Only confirms: such a function is
    /// never named.
    fn tiny(&self, target: u64, expected: &str, depth: u32, only: Option<(u16, &str)>) -> Verdict {
        if depth >= MAX_DEPTH {
            return Verdict::Unknown;
        }
        let index = self.index;
        let Some(entries) = index.tiny.get(index.canonical_name(expected)) else {
            return Verdict::Unknown;
        };
        for &entry in entries {
            if index.rivalled.contains(&entry) {
                continue;
            }
            if let Some((set, member)) = only
                && (index.entries[entry as usize].0 != set
                    || index.signature(entry).1.member != member)
            {
                continue;
            }
            let (_, signature) = index.signature(entry);
            let len = signature.len as usize;
            let Some(bytes) = self.memory.code(target, len + 16) else {
                continue;
            };
            if bytes.len() < len
                || masked_hash(&bytes[..len], &signature.masks) != signature.hash
                || !x86_boundary(bytes.get(len..))
            {
                continue;
            }
            let mark = self.mark();
            if self.fields(target, &bytes[..len], entry, depth + 1) == Verdict::Holds {
                return Verdict::Holds;
            }
            self.rewind(mark);
        }
        Verdict::Unknown
    }

    /// Whether the content at `target` is what a set recorded: its known
    /// bytes, and the places its pointers address. A pointer only
    /// confirms; content without a known byte holds only when pointers
    /// account for every byte and each confirms.
    fn content(
        &self,
        target: u64,
        content: &super::format::Content,
        depth: u32,
        key: &dyn Fn() -> String,
        origin: Option<(u16, &str)>,
    ) -> Verdict {
        let mark = self.mark();
        let found = self.content_bytes(target, content, depth, origin);
        if found != Verdict::Holds {
            self.rewind(mark);
        } else if !matches!(
            content,
            super::format::Content::Bytes {
                writable: false,
                ..
            }
        ) {
            self.record(key(), target);
        }
        found
    }

    fn mark(&self) -> usize {
        self.places.map_or(0, |places| places.borrow().len())
    }

    fn rewind(&self, mark: usize) {
        if let Some(places) = self.places {
            places.borrow_mut().truncate(mark);
        }
    }

    fn record(&self, key: String, place: u64) {
        if let Some(places) = self.places {
            places.borrow_mut().push((key, place));
        }
    }

    /// `origin`: the set and object file whose data `content` is, when
    /// known.
    fn content_bytes(
        &self,
        target: u64,
        content: &super::format::Content,
        depth: u32,
        origin: Option<(u16, &str)>,
    ) -> Verdict {
        use super::format::Content;
        let (bytes, size, pointers) = match content {
            Content::Zero(count) => return zero_verdict(self.memory, target, *count),
            Content::Bytes {
                bytes,
                size,
                pointers,
                ..
            } => (bytes, size, pointers),
        };
        let len = bytes.len();
        let expected = |at: usize| bytes[at];
        let Some(read) = self.memory.bytes(target, len) else {
            return Verdict::Unknown;
        };
        if read.len() < len {
            return Verdict::Unknown;
        }
        if (0..len).any(|at| expected(at).is_some_and(|byte| read[at] != byte)) {
            return Verdict::Contradicted;
        }
        // The bytes of a larger place past what the set recorded are not
        // compared.
        if *size != Some(len as u32) {
            return Verdict::Unknown;
        }
        if (0..len).all(|at| expected(at).is_some()) && pointers.is_empty() {
            return Verdict::Holds;
        }
        // Bytes a relocation of the data sets (pointers) are not compared,
        // and the other bytes say nothing of them: each must address what
        // the set recorded. So must the slot before the place that the set
        // recorded (an MSVC vtable's complete object locator).
        if depth >= MAX_DEPTH || pointers.is_empty() {
            return Verdict::Unknown;
        }
        let mut covered = vec![false; len];
        for pointer in pointers {
            let width = pointer.form.width();
            let Some(at) = target.checked_add_signed(i64::from(pointer.offset)) else {
                return Verdict::Unknown;
            };
            let word = match usize::try_from(pointer.offset) {
                Ok(from) => read.get(from..from + width).map(<[u8]>::to_vec),
                Err(_) => self
                    .memory
                    .bytes(at, width)
                    .filter(|word| word.len() >= width),
            };
            let Some(word) = word else {
                return Verdict::Unknown;
            };
            let Some(place) = pointer_place(self.memory, at, &word[..width], pointer) else {
                return Verdict::Unknown;
            };
            if self.pointer(place, pointer, depth + 1, origin) != Verdict::Holds {
                return Verdict::Unknown;
            }
            if let Ok(from) = usize::try_from(pointer.offset) {
                covered[from..from + width].fill(true);
            }
        }
        if (0..len).all(|at| covered[at] || expected(at).is_some()) {
            Verdict::Holds
        } else {
            Verdict::Unknown
        }
    }

    /// Whether a pointer in data addresses `expected`: a function that
    /// holds or that the image names so, a tiny function, or data whose
    /// own content holds. Only confirms.
    ///
    /// A local symbol (a static function) is the one of the data's own
    /// object file: data whose object is not known confirms none.
    fn pointer(
        &self,
        place: u64,
        pointer: &super::format::Pointer,
        depth: u32,
        origin: Option<(u16, &str)>,
    ) -> Verdict {
        let expected = pointer.target.as_str();
        let only = match (pointer.local, origin) {
            (false, _) => None,
            (true, Some(origin)) => Some(origin),
            (true, None) => return Verdict::Unknown,
        };
        if self.named(place, expected, None, only) == Verdict::Holds {
            return Verdict::Holds;
        }
        // Data that points back to data being checked (a complete object
        // locator addresses itself): holds as far as the rest of it does,
        // as code calling itself does.
        if self
            .visiting
            .borrow()
            .iter()
            .any(|(at, name)| *at == place && name == expected)
        {
            return Verdict::Holds;
        }
        self.visiting
            .borrow_mut()
            .push((place, expected.to_owned()));
        let found = self.pointer_data(place, expected, depth, only);
        self.visiting.borrow_mut().pop();
        found
    }

    fn pointer_data(
        &self,
        place: u64,
        expected: &str,
        depth: u32,
        only: Option<(u16, &str)>,
    ) -> Verdict {
        // Data records are of external symbols, whose object they do not
        // say.
        let found = match self.data(expected).filter(|_| only.is_none()) {
            Some(content) => {
                let key = || format!("d\t{}", normalize(expected));
                self.content(place, content, depth, &key, None)
            }
            None => self.tiny(place, expected, depth, only),
        };
        if found == Verdict::Holds {
            Verdict::Holds
        } else {
            Verdict::Unknown
        }
    }

    /// Whether a thread-local field's place, `offset` bytes into the
    /// image's thread-local block, holds what the set recorded: its
    /// initialisation image, then zeros, within the block.
    fn tls(
        &self,
        block: &TlsBlock,
        offset: i64,
        field: &super::format::Field,
        key: &dyn Fn() -> String,
    ) -> Verdict {
        use super::format::Content;
        let content = field
            .content
            .as_ref()
            .or_else(|| self.data(field.target.as_deref()?));
        let Some(content) = content else {
            return Verdict::Unknown;
        };
        // The bytes compared, and the place's whole size.
        let (len, whole) = match content {
            Content::Zero(count) => (u64::from(*count), Some(u64::from(*count))),
            Content::Bytes { bytes, size, .. } => (bytes.len() as u64, size.map(u64::from)),
        };
        let Ok(offset) = u64::try_from(offset) else {
            return Verdict::Contradicted;
        };
        if offset
            .checked_add(whole.unwrap_or(len))
            .is_none_or(|end| end > block.size)
        {
            return Verdict::Contradicted;
        }
        if len > MAX_ZERO_READ {
            return Verdict::Unknown;
        }
        let mut read = Vec::with_capacity(len as usize);
        if offset < block.init {
            let backed = (block.init - offset).min(len) as usize;
            match self.memory.bytes(block.start + offset, backed) {
                Some(bytes) if bytes.len() >= backed => read.extend_from_slice(&bytes[..backed]),
                _ => return Verdict::Unknown,
            }
        }
        read.resize(len as usize, 0);
        let expected = |at: usize| match content {
            Content::Zero(_) => Some(0),
            Content::Bytes { bytes, .. } => bytes[at],
        };
        if (0..read.len()).any(|at| expected(at).is_some_and(|byte| read[at] != byte)) {
            Verdict::Contradicted
        } else if whole == Some(len) && (0..read.len()).all(|at| expected(at).is_some()) {
            // Thread-local data is per-thread state: one place, as
            // writable data is.
            self.record(key(), block.start.wrapping_add(offset));
            Verdict::Holds
        } else {
            // Bytes a relocation sets, or past what the set recorded.
            Verdict::Unknown
        }
    }
}

/// Bytes of zero fill read to confirm it; a larger place is not known.
const MAX_ZERO_READ: u64 = 1 << 20;
/// Bytes one read of zero fill asks for.
const ZERO_CHUNK: u64 = 4096;

/// Whether `count` bytes at `target` are zero fill, read a chunk at a time.
fn zero_verdict(memory: &dyn Memory, target: u64, count: u32) -> Verdict {
    let count = u64::from(count);
    let mut at = 0;
    while at < count.min(MAX_ZERO_READ) {
        let want = (count.min(MAX_ZERO_READ) - at).min(ZERO_CHUNK) as usize;
        let read = target
            .checked_add(at)
            .and_then(|address| memory.bytes(address, want));
        match read {
            Some(read) if read.len() >= want => {
                if read[..want].iter().any(|byte| *byte != 0) {
                    return Verdict::Contradicted;
                }
            }
            _ => return Verdict::Unknown,
        }
        at += want as u64;
    }
    if count <= MAX_ZERO_READ {
        Verdict::Holds
    } else {
        Verdict::Unknown
    }
}

/// The writable, zero-filled or thread-local places a hit's fields
/// confirm by their initial bytes alone (no name the image's tables give
/// says what they are), through tiny callees and pointers too, each with a
/// key naming the library object.
fn state_places(
    index: &Index,
    memory: &dyn Memory,
    address: u64,
    hit: &Hit,
    holding: &HashMap<u64, Vec<u32>>,
    own_names: &HashMap<u64, Vec<String>>,
) -> Vec<(String, u64)> {
    let places = RefCell::new(Vec::new());
    Checker {
        index,
        memory,
        holding,
        own_names,
        places: Some(&places),
        visiting: RefCell::default(),
    }
    .fields(address, &hit.bytes, hit.entry, 0);
    places.into_inner()
}

/// Whether every byte the signature masks belongs to a recorded field (or
/// to the up to four bytes before one, which a relaxed GOT access may
/// rewrite): fields that miss a masked byte do not describe the function.
fn fields_cover_masks(signature: &Signature, fields: &[super::format::Field]) -> bool {
    signature.masks.iter().all(|mask| {
        mask.bits.iter().enumerate().all(|(index, bits)| {
            let at = u64::from(mask.offset) + index as u64;
            *bits == 0xff
                || fields.iter().any(|field| {
                    let start = u64::from(field.offset);
                    at + 4 >= start && at < start + field.form.width() as u64
                })
        })
    })
}

enum Place {
    At(u64),
    Slot(u64),
    /// Bytes into the image's thread-local block.
    Tls(i64),
}

/// A field's value as its form stores it.
fn field_value(form: super::format::FieldForm, word: &[u8]) -> Option<i64> {
    use super::format::FieldForm;
    Some(match form {
        FieldForm::Abs64 => i64::from_le_bytes(word.try_into().ok()?),
        FieldForm::Abs32 | FieldForm::Rva32 => i64::from(u32::from_le_bytes(word.try_into().ok()?)),
        _ => i64::from(i32::from_le_bytes(word.try_into().ok()?)),
    })
}

/// The little-endian word of `width` bytes at `address`.
fn read_word(memory: &dyn Memory, address: u64, width: usize) -> Option<u64> {
    let bytes = memory.bytes(address, width)?;
    let word = bytes.get(..width)?;
    Some(match width {
        8 => u64::from_le_bytes(word.try_into().ok()?),
        _ => u64::from(u32::from_le_bytes(word.try_into().ok()?)),
    })
}

/// The place a field designates in the matched bytes at `address`.
fn field_target(
    memory: &dyn Memory,
    address: u64,
    bytes: &[u8],
    field: &super::format::Field,
) -> Option<Place> {
    use super::format::FieldForm;
    let at = field.offset as usize;
    let word = bytes.get(at..at.checked_add(field.form.width())?)?;
    let here = (address as i64).wrapping_add(at as i64);
    let value = field_value(field.form, word)?;
    let place = |base: i64| base.wrapping_add(value).wrapping_add(field.adjust) as u64;
    Some(match field.form {
        FieldForm::Pc32 => Place::At(place(here)),
        FieldForm::Abs32Signed | FieldForm::Abs32 | FieldForm::Abs64 => Place::At(place(0)),
        FieldForm::Rva32 => Place::At(place(memory.image_base() as i64)),
        FieldForm::TpOff32 => {
            let block = memory.tls_block()?;
            Place::Tls(
                value
                    .wrapping_add(field.adjust)
                    .wrapping_add(block.thread_pointer as i64),
            )
        }
        FieldForm::SecRel32 => Place::Tls(value.wrapping_add(field.adjust)),
        FieldForm::Got => {
            // The opcode two bytes before the field: `lea` (a relaxed
            // `mov`) and `addr32 call` (a relaxed `call *`) address the
            // place itself, `mov` and `call *`/`jmp *` read it from the
            // slot. Other relaxed forms move the field.
            let opcode = bytes.get(at.checked_sub(2)?..at)?;
            match opcode {
                [0x8d, _] | [0x67, 0xe8] => Place::At(place(here)),
                [0x8b, _] | [0xff, 0x15 | 0x25] => Place::Slot(place(here)),
                _ => return None,
            }
        }
    })
}

/// The place a pointer stored at `address` (as `word`) addresses.
fn pointer_place(
    memory: &dyn Memory,
    address: u64,
    word: &[u8],
    pointer: &super::format::Pointer,
) -> Option<u64> {
    use super::format::FieldForm;
    let value = field_value(pointer.form, word)?;
    let base = match pointer.form {
        FieldForm::Abs64 | FieldForm::Abs32 => 0,
        FieldForm::Rva32 => memory.image_base() as i64,
        FieldForm::Pc32 => address as i64,
        _ => return None,
    };
    Some(base.wrapping_add(value).wrapping_add(pointer.adjust) as u64)
}

/// An import's name without the `__imp_` prefix its pointer slot's symbol
/// has in object files.
fn import_name(name: &str) -> &str {
    name.strip_prefix("__imp_").unwrap_or(name)
}

/// The address a reference designates in the matched bytes at `address`.
fn target_of(
    arch: Arch,
    address: u64,
    bytes: &[u8],
    reference: &super::format::Reference,
) -> Option<u64> {
    let at = reference.offset as usize;
    let word = bytes.get(at..at.checked_add(4)?)?;
    let raw = u32::from_le_bytes(word.try_into().ok()?);
    let value: i64 = match (arch, reference.kind) {
        (Arch::Aarch64, RefKind::Call) => (i64::from((raw << 6) as i32) >> 6) * 4,
        _ => i64::from(raw as i32),
    };
    Some(
        (address as i64)
            .wrapping_add(at as i64)
            .wrapping_add(value)
            .wrapping_add(reference.adjust) as u64,
    )
}

#[allow(clippy::too_many_arguments)]
fn check(
    index: &Index,
    memory: &dyn Memory,
    arch: Arch,
    address: u64,
    bytes: &[u8],
    reference: &super::format::Reference,
    hard: &HashMap<u64, Vec<String>>,
    learned: &HashMap<u64, Vec<String>>,
) -> Check {
    let Some(target) = target_of(arch, address, bytes, reference) else {
        return Check::Unknown;
    };
    match reference.kind {
        RefKind::Call | RefKind::Data => {
            let Ok(expected) = std::str::from_utf8(&reference.target) else {
                return Check::Unknown;
            };
            // An object file calls an import through its pointer slot, which
            // it names `__imp_X`; the image's tables say the slot holds X.
            if let Some(import) = expected.strip_prefix("__imp_")
                && memory
                    .import_slot(target)
                    .is_some_and(|bound| bound == import)
            {
                return Check::Confirmed;
            }
            match hard.get(&target) {
                Some(actual) if !actual.is_empty() => {
                    if actual.iter().any(|name| index.same_name(name, expected)) {
                        Check::Confirmed
                    } else {
                        Check::Contradicted
                    }
                }
                _ => {
                    if learned.get(&target).is_some_and(|names| {
                        names.iter().any(|name| index.same_name(name, expected))
                    }) {
                        Check::Confirmed
                    } else {
                        Check::Unknown
                    }
                }
            }
        }
        RefKind::Str => {
            let want = &reference.target;
            let Some(read) = memory.bytes(target, want.len() + 1) else {
                return Check::Unknown;
            };
            if read.len() < want.len() || &read[..want.len()] != want.as_slice() {
                return Check::Contradicted;
            }
            // A string shorter than the recorded maximum ends where it did.
            if want.len() < super::format::MAX_STRING_REF
                && read.get(want.len()).is_some_and(|byte| *byte != 0)
            {
                return Check::Contradicted;
            }
            Check::Confirmed
        }
    }
}

fn confidence(score: u32) -> &'static str {
    if score >= HIGH_SCORE {
        "high"
    } else if score >= MEDIUM_SCORE {
        "medium"
    } else {
        "low"
    }
}

fn decide(
    index: &Index,
    memory: &dyn Memory,
    address: u64,
    hits: &[Hit],
    hard: &HashMap<u64, Vec<String>>,
    learned: &HashMap<u64, Vec<String>>,
    table_names: &HashMap<u64, Vec<String>>,
) -> (MatchRow, Option<usize>) {
    struct Scored<'a> {
        loaded: &'a LoadedSet,
        signature: &'a Signature,
        hit: usize,
        confirmed: u32,
        unknown: u32,
        continues: bool,
    }
    let mut kept: Vec<Scored<'_>> = Vec::new();
    let mut rejected: Vec<String> = Vec::new();
    for (number, hit) in hits.iter().enumerate() {
        let (loaded, signature) = index.signature(hit.entry);
        let arch = loaded.set.header.arch.unwrap_or(Arch::X86_64);
        let (mut confirmed, mut unknown, mut contradicted) = (0, 0, 0);
        for reference in &signature.refs {
            match check(
                index, memory, arch, address, &hit.bytes, reference, hard, learned,
            ) {
                Check::Confirmed => confirmed += 1,
                Check::Unknown => unknown += 1,
                Check::Contradicted => contradicted += 1,
            }
        }
        // A shown caller whose library code calls this start by one of the
        // signature's names confirms it, as a reference would.
        if learned.get(&address).is_some_and(|names| {
            names.iter().any(|name| {
                std::iter::once(&signature.name)
                    .chain(&signature.aliases)
                    .any(|own| index.same_name(name, own))
            })
        }) {
            confirmed += 1;
        }
        if contradicted > 0 {
            if !rejected.contains(&signature.name) {
                rejected.push(signature.name.clone());
            }
            continue;
        }
        kept.push(Scored {
            loaded,
            signature,
            hit: number,
            confirmed,
            unknown,
            continues: hit.continues,
        });
    }
    // Group the remaining hits by name: one name in several sets or
    // versions is one candidate.
    let mut by_name: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (number, scored) in kept.iter().enumerate() {
        let key = index
            .canonical
            .get(normalize(&scored.signature.name))
            .cloned()
            .unwrap_or_else(|| normalize(&scored.signature.name).to_owned());
        by_name.entry(key).or_default().push(number);
    }
    let best_of = |numbers: &[usize]| -> usize {
        *numbers
            .iter()
            .max_by_key(|&&number| {
                let scored = &kept[number];
                (
                    scored.confirmed,
                    scored.signature.solid_bytes(),
                    std::cmp::Reverse(number),
                )
            })
            .expect("a name has a hit")
    };
    let table_name = table_names
        .get(&address)
        .and_then(|names| names.first().cloned());
    let row = |scored: &Scored<'_>, status: &str, score: u32| MatchRow {
        address,
        status: status.to_owned(),
        name: (status == "matched").then(|| names_of(scored.signature).0),
        aliases: if status == "matched" {
            names_of(scored.signature).1
        } else {
            Vec::new()
        },
        confidence: if scored.signature.solid_bytes() < MIN_NAMED_SOLID_BYTES || scored.continues {
            "low".to_owned()
        } else {
            confidence(score).to_owned()
        },
        score,
        solid_bytes: scored.signature.solid_bytes(),
        length: scored.signature.len,
        references: References {
            recorded: scored.signature.refs.len() as u32,
            confirmed: scored.confirmed,
            unknown: scored.unknown,
        },
        set: scored.loaded.set.header.name.clone(),
        version: scored.loaded.set.header.version.clone(),
        set_id: scored.loaded.id.clone(),
        candidates: Vec::new(),
        candidate_count: 0,
        rejected: rejected.clone(),
        table_name: table_name.clone(),
        continues: scored.continues,
        shown: false,
        exact: false,
        tentative: false,
        refuted: false,
    };
    if kept.is_empty() {
        // Every hit was contradicted: report the rejection, name nothing.
        let (loaded, signature) = index.signature(hits[0].entry);
        let mut out = row(
            &Scored {
                loaded,
                signature,
                hit: 0,
                confirmed: 0,
                unknown: 0,
                continues: false,
            },
            "rejected",
            0,
        );
        out.confidence = "low".into();
        return (out, None);
    }
    let score_of =
        |scored: &Scored<'_>| scored.signature.solid_bytes() + REFERENCE_SCORE * scored.confirmed;
    let groups: Vec<(&String, usize)> = by_name
        .iter()
        .map(|(name, numbers)| (name, best_of(numbers)))
        .collect();
    let mut winner = None;
    if groups.len() == 1 {
        winner = Some(groups[0].1);
    } else {
        let most = groups
            .iter()
            .map(|(_, number)| kept[*number].confirmed)
            .max()
            .unwrap_or(0);
        let leaders: Vec<usize> = groups
            .iter()
            .filter(|(_, number)| kept[*number].confirmed == most)
            .map(|(_, number)| *number)
            .collect();
        if most > 0 && leaders.len() == 1 {
            winner = Some(leaders[0]);
        }
    }
    match winner {
        Some(number) => {
            let scored = &kept[number];
            let mut out = row(scored, "matched", score_of(scored));
            for (_, other) in &groups {
                if *other != number && !out.rejected.contains(&kept[*other].signature.name) {
                    out.rejected.push(kept[*other].signature.name.clone());
                }
            }
            // Code that several library functions share is an idiom (a
            // frame around one call), not one function: short ones name
            // nothing, whatever references decided among them.
            if out.rejected.len() + 1 >= CROWD && out.solid_bytes < HIGH_SCORE {
                out.confidence = "low".into();
            }
            // A compiler-split cold path (`f.cold`) is not a function, and
            // many share one shape (a call to abort): it names nothing.
            if scored.signature.name.contains(".cold") {
                out.confidence = "low".into();
            }
            out.shown = out.confidence != "low" && out.table_name.is_none();
            (out, Some(scored.hit))
        }
        None => {
            let first = &kept[groups[0].1];
            let score = groups
                .iter()
                .map(|(_, number)| score_of(&kept[*number]))
                .max()
                .unwrap_or(0);
            let mut out = row(first, "ambiguous", score);
            out.candidate_count = groups.len();
            out.candidates = groups
                .iter()
                .take(MAX_CANDIDATES)
                .map(|(_, number)| kept[*number].signature.name.clone())
                .collect();
            (out, None)
        }
    }
}

/// The name a match shows and the other names of its body. Run-time
/// libraries have one body for `memcpy` and `memmove`, which copies ranges
/// that overlap as `memmove` does: a call of it is shown as that one, since
/// `memcpy` of such ranges would mean nothing.
fn names_of(signature: &Signature) -> (String, Vec<String>) {
    let mut name = signature.name.clone();
    let mut aliases = signature.aliases.clone();
    for (copy, moves) in [("memcpy", "memmove"), ("wmemcpy", "wmemmove")] {
        if normalize(&name) == copy
            && let Some(alias) = (aliases.iter_mut()).find(|alias| normalize(alias) == moves)
        {
            std::mem::swap(&mut name, alias);
        }
    }
    (name, aliases)
}

/// Signatures longer than this are never read whole by [`Memory::code`].
pub const MAX_READ: usize = MAX_FUNCTION_BYTES as usize;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libsig::format::{Mask, Reference, SetHeader, Signature, apply_masks, masked_hash};

    struct Bytes {
        base: u64,
        data: Vec<u8>,
    }

    impl Memory for Bytes {
        fn code(&self, address: u64, len: usize) -> Option<Vec<u8>> {
            let start = usize::try_from(address.checked_sub(self.base)?).ok()?;
            if start >= self.data.len() {
                return None;
            }
            let end = (start + len).min(self.data.len());
            Some(self.data[start..end].to_vec())
        }
        fn bytes(&self, address: u64, max: usize) -> Option<Vec<u8>> {
            let start = usize::try_from(address.checked_sub(self.base)?).ok()?;
            let end = (start + max).min(self.data.len());
            self.data.get(start..end).map(<[u8]>::to_vec)
        }
    }

    fn signature(name: &str, body: &[u8], masks: Vec<Mask>, refs: Vec<Reference>) -> Signature {
        Signature {
            name: name.into(),
            aliases: Vec::new(),
            len: body.len() as u32,
            hash: masked_hash(body, &masks),
            prefix: apply_masks(&body[..body.len().min(32)], &masks),
            masks,
            refs,
            member: "t.o".into(),
            fields: None,
        }
    }

    fn set(signatures: Vec<Signature>) -> Arc<LoadedSet> {
        Arc::new(LoadedSet {
            id: "0".repeat(64),
            set: SigSet {
                data: Vec::new(),
                header: SetHeader {
                    name: "libt".into(),
                    version: "1".into(),
                    arch: Some(Arch::X86_64),
                    ..SetHeader::default()
                },
                signatures,
            },
        })
    }

    /// A function body: 40 distinct bytes with a `call rel32` at 10 and a
    /// `lea rdi, [rip+disp]` field at 20.
    /// 40 bytes of code, different for each tag: a call at 9 (its
    /// displacement at 10) and a 32-bit immediate at 20, no other branch
    /// out of the body.
    fn body(tag: u8) -> Vec<u8> {
        let mut body = Vec::new();
        let imm = |at: u8| at.wrapping_mul(7) ^ tag;
        body.extend([0xb8, imm(1), imm(2), imm(3), imm(4)]);
        body.extend([0xb0, imm(6), 0xb0, imm(8)]);
        // Calling its own start until a test writes the displacement.
        body.push(0xe8);
        body.extend((-14i32).to_le_bytes());
        body.extend([0xb0, imm(15), 0xb0, imm(17), 0x90]);
        body.extend([0xb8, imm(20), imm(21), imm(22), imm(23)]);
        for at in (24..38).step_by(2) {
            body.extend([0xb0, imm(at + 1)]);
        }
        body.extend([0x90, 0xc3]);
        body
    }

    /// One body for `memcpy` and `memmove` does what `memmove` does; a body of
    /// `memcpy` alone, or of other names, keeps its name.
    #[test]
    fn a_body_of_memcpy_and_memmove_is_shown_as_memmove() {
        let shown = |name: &str, aliases: &[&str]| {
            let mut signature = signature(name, &body(3), Vec::new(), Vec::new());
            signature.aliases = aliases.iter().map(|alias| (*alias).to_owned()).collect();
            let (name, aliases) = names_of(&signature);
            (name, aliases.join(","))
        };
        let pair = |name: &str, aliases: &str| (name.to_owned(), aliases.to_owned());
        assert_eq!(shown("memcpy", &["memmove"]), pair("memmove", "memcpy"));
        assert_eq!(shown("memmove", &["memcpy"]), pair("memmove", "memcpy"));
        assert_eq!(shown("memcpy", &[]), pair("memcpy", ""));
        assert_eq!(
            shown("memcpy", &["memcpy_fast"]),
            pair("memcpy", "memcpy_fast")
        );
    }

    #[test]
    fn template_instances_with_one_body_are_ambiguous() {
        // MSVC decorated names of two instances of one template: `@`
        // separates their parts, not a symbol version. ELF versions of one
        // name stay one function.
        let code = body(3);
        let index = Index::new(
            vec![set(vec![
                signature("??$f@H@@YAXXZ", &code, Vec::new(), Vec::new()),
                signature("??$f@M@@YAXXZ", &code, Vec::new(), Vec::new()),
            ])],
            Arch::X86_64,
        );
        assert!(!index.same_name("??$f@H@@YAXXZ", "??$f@M@@YAXXZ"));
        assert!(index.same_name("memcpy@GLIBC_2.14", "memcpy@@GLIBC_2.2.5"));
        let memory = Bytes {
            base: 0x1000,
            data: code.clone(),
        };
        let (rows, _, _) = run(
            &index,
            &memory,
            &[0x1000],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert_eq!(rows[0].status, "ambiguous", "{rows:?}");
        assert!(!rows[0].exact && !rows[0].shown);
    }

    #[test]
    fn a_relocated_copy_matches_and_collisions_are_sets() {
        let masks = vec![
            Mask {
                offset: 10,
                bits: vec![0; 4],
            },
            Mask {
                offset: 20,
                bits: vec![0; 4],
            },
        ];
        let a = body(1);
        let other = body(2);
        let index = Index::new(
            vec![set(vec![
                signature("alpha", &a, masks.clone(), Vec::new()),
                signature("beta", &other, masks.clone(), Vec::new()),
                // Identical code under another name: a collision.
                signature("beta_twin", &other, masks.clone(), Vec::new()),
                // Too short to name anything.
                signature("tiny", &[0x31, 0xc0, 0xc3], Vec::new(), Vec::new()),
            ])],
            Arch::X86_64,
        );
        assert_eq!(index.too_short, 1);
        // The binary holds alpha with other relocated values, then beta.
        let mut data = a.clone();
        data[10..14].copy_from_slice(&[9, 9, 9, 9]);
        data[20..24].copy_from_slice(&[8, 8, 8, 8]);
        data.extend_from_slice(&other);
        data.extend_from_slice(&[0x31, 0xc0, 0xc3]);
        let memory = Bytes { base: 0x1000, data };
        let (rows, counts, finished) = run(
            &index,
            &memory,
            &[0x1000, 0x1028, 0x1050, 0x2000],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert!(finished);
        assert_eq!(counts.unreadable, 1);
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert_eq!(rows[0].status, "matched");
        assert_eq!(rows[0].name.as_deref(), Some("alpha"));
        assert_eq!(rows[0].confidence, "high");
        assert!(rows[0].shown);
        assert_eq!(rows[1].status, "ambiguous");
        assert_eq!(rows[1].candidates, vec!["beta", "beta_twin"]);
        assert!(!rows[1].shown);
        // When code that is no start follows the matched bytes, the function
        // is longer than the signature: low confidence, not shown.
        let (rows, _, _) = run(
            &index,
            &memory,
            &[0x1000],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert!(rows[0].continues && rows[0].confidence == "low" && !rows[0].shown);
        assert!(x86_boundary(Some(&[0x66, 0x2e, 0x0f, 0x1f, 0x84])));
        assert!(x86_boundary(Some(&[0xf3, 0x0f, 0x1e, 0xfa])));
        assert!(x86_boundary(None));
        assert!(!x86_boundary(Some(&[0x55, 0x48])));
        // A changed unmasked byte matches nothing.
        let mut changed = a.clone();
        changed[30] ^= 1;
        let memory = Bytes {
            base: 0x1000,
            data: changed,
        };
        let (rows, _, _) = run(
            &index,
            &memory,
            &[0x1000],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert!(rows.is_empty());
    }

    #[test]
    fn references_decide_and_reject() {
        let masks = vec![Mask {
            offset: 10,
            bits: vec![0; 4],
        }];
        let a = body(3);
        let call = |name: &str| Reference {
            offset: 10,
            kind: RefKind::Call,
            adjust: 4,
            target: name.as_bytes().to_vec(),
        };
        let index = Index::new(
            vec![set(vec![
                signature("wrap_open", &a, masks.clone(), vec![call("open")]),
                signature("wrap_close", &a, masks.clone(), vec![call("close")]),
            ])],
            Arch::X86_64,
        );
        // call target = 0x1000 + 10 + value + 4 = 0x3000
        let mut data = a.clone();
        data[10..14].copy_from_slice(&(0x3000i32 - 0x1000 - 14).to_le_bytes());
        let memory = Bytes { base: 0x1000, data };
        let mut names = HashMap::new();
        names.insert(0x3000u64, vec!["close".to_owned()]);
        let (rows, _, _) = run(&index, &memory, &[0x1000], &names, &names, || true);
        assert_eq!(rows[0].status, "matched");
        assert_eq!(rows[0].name.as_deref(), Some("wrap_close"));
        assert_eq!(rows[0].references.confirmed, 1);
        assert_eq!(rows[0].rejected, vec!["wrap_open"]);
        // Without names the two stay a set.
        let (rows, _, _) = run(
            &index,
            &memory,
            &[0x1000],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert_eq!(rows[0].status, "ambiguous");
        assert_eq!(rows[0].candidate_count, 2);
        // A table name no candidate expects rejects them all.
        names.insert(0x3000u64, vec!["read".to_owned()]);
        let (rows, counts, _) = run(&index, &memory, &[0x1000], &names, &names, || true);
        assert_eq!(rows[0].status, "rejected");
        assert!(!rows[0].shown);
        assert_eq!((counts.ambiguous, counts.rejected_by_reference), (0, 1));
    }

    /// Object files name the pointer slot of an import `__imp_X`, the
    /// tables of an image name the import it holds X: the two agree. A slot
    /// of another import rejects the match, and so does a function named X
    /// where the slot should be.
    #[test]
    fn a_reference_to_an_import_slot_is_checked_by_the_import_it_holds() {
        struct Imports(Bytes, u64, &'static str);
        impl Memory for Imports {
            fn code(&self, address: u64, len: usize) -> Option<Vec<u8>> {
                self.0.code(address, len)
            }
            fn bytes(&self, address: u64, max: usize) -> Option<Vec<u8>> {
                self.0.bytes(address, max)
            }
            fn import_slot(&self, address: u64) -> Option<String> {
                (address == self.1).then(|| self.2.to_owned())
            }
        }
        let a = body(3);
        let index = Index::new(
            vec![set(vec![signature(
                "raise",
                &a,
                vec![Mask {
                    offset: 10,
                    bits: vec![0; 4],
                }],
                vec![Reference {
                    offset: 10,
                    kind: RefKind::Data,
                    adjust: 4,
                    target: b"__imp_RaiseException".to_vec(),
                }],
            )])],
            Arch::X86_64,
        );
        for (slot, bound, status, confirmed) in [
            (0x3000, "RaiseException", "matched", 1),
            (0x3000, "ExitProcess", "rejected", 0),
            // No slot is there, but a function named as the import.
            (0x4000, "RaiseException", "rejected", 0),
        ] {
            let mut data = a.clone();
            data[10..14].copy_from_slice(&(0x3000i32 - 0x1000 - 14).to_le_bytes());
            let memory = Imports(Bytes { base: 0x1000, data }, slot, bound);
            let names = HashMap::from([(0x3000u64, vec![bound.to_owned()])]);
            let (rows, _, _) = run(&index, &memory, &[0x1000], &names, &names, || true);
            assert_eq!(
                (rows[0].status.as_str(), rows[0].references.confirmed),
                (status, confirmed),
                "{slot:#x} {bound}"
            );
        }
    }

    /// A function whose every field holds is exact: `inner` addresses a
    /// table with the recorded bytes, `outer` calls `inner`. The code of
    /// `inner` addressing another table is refuted, and a caller of a
    /// start that is not exact is not exact either.
    #[test]
    fn a_call_the_assembler_resolved_is_checked_through_its_field() {
        use crate::libsig::format::{Field, FieldForm};
        // inner at 0x1000; outer at 0x1040 calls it with a displacement no
        // relocation set: a literal part of outer's signature.
        let mut inner_body = vec![0x90; 32];
        inner_body[..4].copy_from_slice(&[0x8d, 0x04, 0x3f, 0x48]);
        inner_body[31] = 0xc3;
        let mut outer_body = vec![0x90; 32];
        outer_body[9] = 0xe8;
        outer_body[10..14].copy_from_slice(&(0x1000i32 - 0x104e).to_le_bytes());
        outer_body[31] = 0xc3;
        let mut data = vec![0u8; 0x80];
        data[..32].copy_from_slice(&inner_body);
        data[0x40..0x60].copy_from_slice(&outer_body);
        let memory = Bytes { base: 0x1000, data };
        let call = Field {
            form: FieldForm::Pc32,
            offset: 10,
            adjust: 4,
            content: None,
            target: Some("inner".into()),
        };
        let outer_exact = |signatures: Vec<Signature>| {
            let index = Index::new(vec![set(signatures)], Arch::X86_64);
            let (rows, _, _) = run(
                &index,
                &memory,
                &[0x1000, 0x1040],
                &HashMap::new(),
                &HashMap::new(),
                || true,
            );
            let at = |address: u64| rows.iter().find(|row| row.address == address).unwrap();
            assert!(at(0x1000).exact, "{:?}", at(0x1000));
            at(0x1040).exact
        };
        let mut inner = signature("inner", &inner_body, Vec::new(), Vec::new());
        inner.fields = Some(Vec::new());
        let mut outer = signature("outer", &outer_body, Vec::new(), Vec::new());
        // A set written before such calls were recorded: no field.
        outer.fields = Some(Vec::new());
        assert!(!outer_exact(vec![inner.clone(), outer.clone()]));
        outer.fields = Some(vec![call]);
        assert!(outer_exact(vec![inner.clone(), outer.clone()]));
        // The callee is the one outer's object defines: another object's
        // function of that name at the place does not confirm it.
        let mut own = signature("inner", &[0xcc; 32], Vec::new(), Vec::new());
        own.fields = Some(Vec::new());
        inner.member = "u.o".into();
        assert!(!outer_exact(vec![inner, own, outer]));
    }

    #[test]
    fn exact_matches_check_every_field_and_callees_recursively() {
        use crate::libsig::format::{Content, Field, FieldForm};
        let table: Vec<u8> = (1..=16).collect();
        let inner_body = body(1);
        let outer_body = body(2);
        let masks = vec![Mask {
            offset: 20,
            bits: vec![0; 4],
        }];
        let call_masks = vec![Mask {
            offset: 10,
            bits: vec![0; 4],
        }];
        let mut inner = signature("inner", &inner_body, masks.clone(), Vec::new());
        inner.fields = Some(vec![Field {
            form: FieldForm::Abs32Signed,
            offset: 20,
            adjust: 0,
            content: Some(Content::Bytes {
                writable: false,
                bytes: table.iter().copied().map(Some).collect(),
                size: Some(table.len() as u32),
                pointers: Vec::new(),
            }),
            target: Some("inner_table".into()),
        }]);
        let mut outer = signature("outer", &outer_body, call_masks.clone(), Vec::new());
        outer.fields = Some(vec![Field {
            form: FieldForm::Pc32,
            offset: 10,
            adjust: 4,
            content: None,
            target: Some("inner".into()),
        }]);
        let index = Index::new(vec![set(vec![inner, outer])], Arch::X86_64);
        // 0x1000 inner, 0x1028 outer (calls 0x1000), 0x1050 inner's code
        // with another table, 0x1078 outer's code calling 0x1050; tables
        // at 0x1100 and 0x1110.
        let mut data = vec![0u8; 0x120];
        let mut put = |at: usize, bytes: &[u8]| data[at..at + bytes.len()].copy_from_slice(bytes);
        let mut copy = inner_body.clone();
        copy[20..24].copy_from_slice(&0x1100u32.to_le_bytes());
        put(0, &copy);
        copy[20..24].copy_from_slice(&0x1110u32.to_le_bytes());
        put(0x50, &copy);
        let call = |from: u64, to: u64| ((to as i64) - (from as i64 + 10) - 4) as i32;
        let mut caller = outer_body.clone();
        caller[10..14].copy_from_slice(&call(0x1028, 0x1000).to_le_bytes());
        put(0x28, &caller);
        caller[10..14].copy_from_slice(&call(0x1078, 0x1050).to_le_bytes());
        put(0x78, &caller);
        put(0x100, &table);
        put(0x110, &[9; 16]);
        let memory = Bytes { base: 0x1000, data };
        let (rows, counts, _) = run(
            &index,
            &memory,
            &[0x1000, 0x1028, 0x1050, 0x1078],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        let at = |address: u64| rows.iter().find(|row| row.address == address).unwrap();
        assert!(at(0x1000).exact, "{:?}", at(0x1000));
        assert!(at(0x1028).exact, "{:?}", at(0x1028));
        assert!(!at(0x1050).exact && at(0x1050).refuted, "{:?}", at(0x1050));
        assert!(!at(0x1078).exact && !at(0x1078).refuted, "{:?}", at(0x1078));
        assert_eq!(counts.exact, 2);
        // A set without fields proves nothing.
        let mut plain = index.sets[0].set.clone();
        for signature in &mut plain.signatures {
            signature.fields = None;
        }
        let plain = Index::new(
            vec![Arc::new(LoadedSet {
                id: "1".repeat(64),
                set: plain,
            })],
            Arch::X86_64,
        );
        let (rows, _, _) = run(
            &plain,
            &memory,
            &[0x1000, 0x1028],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert!(rows.iter().all(|row| !row.exact && !row.refuted));
        // The table's bytes recorded by another set's data record, not by
        // the field: the same verdicts.
        let mut referencing = index.sets[0].set.clone();
        for field in referencing
            .signatures
            .iter_mut()
            .flat_map(|s| s.fields.iter_mut().flatten())
        {
            if field.target.as_deref() == Some("inner_table") {
                field.content = None;
            }
        }
        let defining = SigSet {
            data: vec![(
                "inner_table".into(),
                Content::Bytes {
                    writable: false,
                    bytes: table.iter().copied().map(Some).collect(),
                    size: Some(table.len() as u32),
                    pointers: Vec::new(),
                },
            )],
            ..index.sets[0].set.clone()
        };
        let defining = SigSet {
            signatures: Vec::new(),
            ..defining
        };
        let split = Index::new(
            [referencing, defining]
                .into_iter()
                .enumerate()
                .map(|(number, set)| {
                    Arc::new(LoadedSet {
                        id: number.to_string().repeat(64),
                        set,
                    })
                })
                .collect(),
            Arch::X86_64,
        );
        let (rows, counts, _) = run(
            &split,
            &memory,
            &[0x1000, 0x1028, 0x1050, 0x1078],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        let at = |address: u64| rows.iter().find(|row| row.address == address).unwrap();
        assert!(at(0x1000).exact && at(0x1050).refuted, "{rows:?}");
        assert_eq!(counts.exact, 2);
    }

    /// [`Bytes`] with a thread-local block.
    struct WithTls(Bytes, TlsBlock);

    impl Memory for WithTls {
        fn code(&self, address: u64, len: usize) -> Option<Vec<u8>> {
            self.0.code(address, len)
        }
        fn bytes(&self, address: u64, max: usize) -> Option<Vec<u8>> {
            self.0.bytes(address, max)
        }
        fn tls_block(&self) -> Option<TlsBlock> {
            Some(self.1)
        }
    }

    #[test]
    fn tiny_callees_and_pointers_in_data_confirm_without_being_named() {
        use crate::libsig::format::{Content, Field, FieldForm, Pointer};
        let outer_body = body(2);
        let inner_body = body(1);
        let masks = vec![
            Mask {
                offset: 10,
                bits: vec![0; 4],
            },
            Mask {
                offset: 20,
                bits: vec![0; 4],
            },
        ];
        let mut outer = signature("outer", &outer_body, masks, Vec::new());
        outer.fields = Some(vec![
            Field {
                form: FieldForm::Pc32,
                offset: 10,
                adjust: 4,
                content: None,
                target: Some("tiny".into()),
            },
            Field {
                form: FieldForm::Abs32Signed,
                offset: 20,
                adjust: 0,
                content: None,
                target: Some("table".into()),
            },
        ]);
        let mut inner = signature("inner", &inner_body, Vec::new(), Vec::new());
        inner.fields = Some(Vec::new());
        // `jmp inner`, at 0x1100.
        let mut tiny_code = vec![0xe9];
        tiny_code.extend_from_slice(&((0x1028i64 - 0x1105) as i32).to_le_bytes());
        let jump = |target: &str| {
            let mut tiny = signature(
                "tiny",
                &tiny_code,
                vec![Mask {
                    offset: 1,
                    bits: vec![0; 4],
                }],
                Vec::new(),
            );
            tiny.fields = Some(vec![Field {
                form: FieldForm::Pc32,
                offset: 1,
                adjust: 4,
                content: None,
                target: Some(target.into()),
            }]);
            tiny
        };
        let tiny = jump("inner");
        let table = Content::Bytes {
            writable: false,
            bytes: vec![None; 8],
            size: Some(8),
            pointers: vec![Pointer {
                offset: 0,
                form: FieldForm::Abs64,
                adjust: 0,
                target: "inner".into(),
                local: false,
            }],
        };
        // 0x1000 outer (calls 0x1100, addresses the table at 0x1200),
        // 0x1028 inner, 0x1100 tiny; the table points at `to`.
        let image = |to: u64| {
            let mut data = vec![0xccu8; 0x210];
            let mut copy = outer_body.clone();
            let call = (0x1100i64 - (0x1000 + 10) - 4) as i32;
            copy[10..14].copy_from_slice(&call.to_le_bytes());
            copy[20..24].copy_from_slice(&0x1200u32.to_le_bytes());
            data[..40].copy_from_slice(&copy);
            data[0x28..0x50].copy_from_slice(&inner_body);
            data[0x100..0x105].copy_from_slice(&tiny_code);
            data[0x200..0x208].copy_from_slice(&to.to_le_bytes());
            Bytes { base: 0x1000, data }
        };
        let outcome = |signatures: Vec<Signature>, memory: &Bytes| {
            let mut loaded = set(signatures);
            Arc::get_mut(&mut loaded).unwrap().set.data = vec![("table".into(), table.clone())];
            let index = Index::new(vec![loaded], Arch::X86_64);
            let (rows, _, _) = run(
                &index,
                memory,
                &[0x1000, 0x1028, 0x1100],
                &HashMap::new(),
                &HashMap::new(),
                || true,
            );
            rows
        };
        let all = vec![outer.clone(), inner.clone(), tiny.clone()];
        let rows = outcome(all.clone(), &image(0x1028));
        let at = |rows: &[MatchRow], address: u64| {
            rows.iter().find(|row| row.address == address).cloned()
        };
        assert!(at(&rows, 0x1000).unwrap().exact, "{rows:?}");
        // The tiny function itself is never named.
        assert!(at(&rows, 0x1100).is_none_or(|row| !row.exact), "{rows:?}");
        // The table pointing elsewhere confirms nothing.
        let rows = outcome(all.clone(), &image(0x1040));
        assert!(!at(&rows, 0x1000).unwrap().exact, "{rows:?}");
        // A tiny function of another name with the same code addressing
        // another place: a rival. With the same place, the same function.
        let mut rival = jump("elsewhere");
        rival.name = "other".into();
        let mut twin = jump("inner");
        twin.name = "twin".into();
        let rows = outcome(
            vec![outer.clone(), inner.clone(), tiny.clone(), twin],
            &image(0x1028),
        );
        assert!(at(&rows, 0x1000).unwrap().exact, "{rows:?}");
        let rows = outcome(
            vec![outer.clone(), inner.clone(), tiny.clone(), rival],
            &image(0x1028),
        );
        assert!(!at(&rows, 0x1000).unwrap().exact, "{rows:?}");
    }

    /// [`Bytes`] of a PE image at `base`.
    struct Based(Bytes, u64);

    impl Memory for Based {
        fn code(&self, address: u64, len: usize) -> Option<Vec<u8>> {
            self.0.code(address, len)
        }
        fn bytes(&self, address: u64, max: usize) -> Option<Vec<u8>> {
            self.0.bytes(address, max)
        }
        fn image_base(&self) -> u64 {
            self.1
        }
    }

    #[test]
    fn image_relative_fields_are_checked_from_the_image_base() {
        use crate::libsig::format::{Content, Field, FieldForm};
        let code = body(6);
        let mut user = signature(
            "user",
            &code,
            vec![
                Mask {
                    offset: 10,
                    bits: vec![0; 4],
                },
                Mask {
                    offset: 20,
                    bits: vec![0; 4],
                },
            ],
            Vec::new(),
        );
        user.fields = Some(vec![
            // `lea rcx, [rip+__ImageBase]`
            Field {
                form: FieldForm::Pc32,
                offset: 10,
                adjust: 4,
                content: None,
                target: Some("__ImageBase".into()),
            },
            // An RVA of a read-only table.
            Field {
                form: FieldForm::Rva32,
                offset: 20,
                adjust: 0,
                content: Some(Content::Bytes {
                    writable: false,
                    bytes: vec![Some(7); 8],
                    size: Some(8),
                    pointers: Vec::new(),
                }),
                target: Some("table".into()),
            },
        ]);
        let index = Index::new(vec![set(vec![user])], Arch::X86_64);
        let image = |base_rel: i32, table: u8| {
            let mut data = vec![0xccu8; 0x110];
            let mut copy = code.clone();
            copy[10..14].copy_from_slice(&(base_rel - 0x1000 - 14).to_le_bytes());
            copy[20..24].copy_from_slice(&0x100u32.to_le_bytes());
            data[..40].copy_from_slice(&copy);
            data[0x100..0x108].fill(table);
            Based(Bytes { base: 0x1000, data }, 0x1000)
        };
        let row = |base_rel: i32, table: u8| {
            let memory = image(base_rel, table);
            run(
                &index,
                &memory,
                &[0x1000],
                &HashMap::new(),
                &HashMap::new(),
                || true,
            )
            .0[0]
                .clone()
        };
        assert!(row(0x1000, 7).exact);
        assert!(!row(0x1008, 7).exact);
        assert!(row(0x1000, 8).refuted);
    }

    #[test]
    fn thread_local_fields_are_checked_in_the_block_and_are_one_place() {
        use crate::libsig::format::{Content, Field, FieldForm};
        let code = body(5);
        let mut user = signature(
            "user",
            &code,
            vec![Mask {
                offset: 20,
                bits: vec![0; 4],
            }],
            Vec::new(),
        );
        user.fields = Some(vec![Field {
            form: FieldForm::TpOff32,
            offset: 20,
            adjust: 0,
            content: Some(Content::Zero(4)),
            target: Some("counter".into()),
        }]);
        let index = Index::new(vec![set(vec![user])], Arch::X86_64);
        // The block: 4 initialised bytes, then zeros to 16; the thread
        // pointer past its end.
        let block = TlsBlock {
            start: 0x1100,
            init: 4,
            size: 16,
            thread_pointer: 16,
        };
        let image = |offsets: &[i32]| {
            let mut data = vec![0xccu8; 0x110];
            for (number, offset) in offsets.iter().enumerate() {
                let mut copy = code.clone();
                copy[20..24].copy_from_slice(&(offset - 16).to_le_bytes());
                data[number * 0x40..number * 0x40 + 40].copy_from_slice(&copy);
            }
            data[0x100..0x104].copy_from_slice(&[1, 2, 3, 4]);
            WithTls(Bytes { base: 0x1000, data }, block)
        };
        let rows = |offsets: &[i32]| {
            let memory = image(offsets);
            let starts: Vec<u64> = (0..offsets.len() as u64)
                .map(|n| 0x1000 + n * 0x40)
                .collect();
            run(
                &index,
                &memory,
                &starts,
                &HashMap::new(),
                &HashMap::new(),
                || true,
            )
            .0
        };
        // Zeros past the initialised bytes hold; the initialised bytes or
        // a place past the block contradict.
        assert!(rows(&[8])[0].exact);
        assert!(rows(&[0])[0].refuted);
        assert!(rows(&[14])[0].refuted);
        // Two copies on two variables: at most one is the library's.
        let both = rows(&[8, 12]);
        assert!(
            both.iter().all(|row| !row.exact && !row.refuted),
            "{both:?}"
        );
        assert!(rows(&[8, 8]).iter().all(|row| row.exact));
    }

    #[test]
    fn names_learned_from_one_match_decide_another() {
        let masks = vec![Mask {
            offset: 20,
            bits: vec![0; 4],
        }];
        let data = |name: &str| Reference {
            offset: 20,
            kind: RefKind::Data,
            adjust: 4,
            target: name.as_bytes().to_vec(),
        };
        // Two throw helpers differ only in the type_info they address.
        let thrower = body(4);
        let user = body(5);
        let index = Index::new(
            vec![set(vec![
                signature("throw_a", &thrower, masks.clone(), vec![data("ti_a")]),
                signature("throw_b", &thrower, masks.clone(), vec![data("ti_b")]),
                signature("use_a", &user, masks.clone(), vec![data("ti_a")]),
            ])],
            Arch::X86_64,
        );
        let field = |at: u64| (0x5000i64 - (at as i64 + 20) - 4) as i32;
        let mut bytes = thrower.clone();
        bytes[20..24].copy_from_slice(&field(0x1000).to_le_bytes());
        let mut second = user.clone();
        second[20..24].copy_from_slice(&field(0x1028).to_le_bytes());
        bytes.extend_from_slice(&second);
        let memory = Bytes {
            base: 0x1000,
            data: bytes,
        };
        let (rows, _, _) = run(
            &index,
            &memory,
            &[0x1000, 0x1028],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert_eq!(rows[1].name.as_deref(), Some("use_a"));
        assert_eq!(rows[0].status, "matched", "{:?}", rows[0]);
        assert_eq!(rows[0].name.as_deref(), Some("throw_a"));
        assert_eq!(rows[0].rejected, vec!["throw_b"]);

        // Identical bodies under two names; a matched caller calls one.
        let call = |name: &str| Reference {
            offset: 20,
            kind: RefKind::Call,
            adjust: 4,
            target: name.as_bytes().to_vec(),
        };
        let index = Index::new(
            vec![set(vec![
                signature("twin_a", &thrower, masks.clone(), Vec::new()),
                signature("twin_b", &thrower, masks.clone(), Vec::new()),
                signature("caller", &user, masks.clone(), vec![call("twin_b")]),
            ])],
            Arch::X86_64,
        );
        let mut bytes = thrower.clone();
        let mut second = user.clone();
        second[20..24].copy_from_slice(&((0x1000i64 - (0x1028 + 20) - 4) as i32).to_le_bytes());
        bytes.extend_from_slice(&second);
        let memory = Bytes {
            base: 0x1000,
            data: bytes,
        };
        let (rows, _, _) = run(
            &index,
            &memory,
            &[0x1000, 0x1028],
            &HashMap::new(),
            &HashMap::new(),
            || true,
        );
        assert_eq!(rows[0].name.as_deref(), Some("twin_b"), "{:?}", rows[0]);
        assert_eq!(rows[0].references.confirmed, 1);
    }
}
