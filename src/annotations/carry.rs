//! Carrying the saved annotations of one build to the next build of the same
//! program, through the function matches of `diff` ([`crate::bindiff`]).
//!
//! A name on the wrong function is worse than none. So each entry of the old
//! build is carried only where the match says which function it belongs to
//! ([`crate::bindiff::carry`]): as it was, or marked as needing a check where
//! the function changed or its match is not proven. What has no place in the
//! new build is not carried, and the reply says why. An entry the new build
//! has is never replaced.
//!
//! The entries are written as one revision, each with the source, author and
//! time it had. Whatever was not carried as it was has a [`REVIEW`] entry
//! (see [`super::review`]), so that nothing of the old build is lost, and an
//! [`ORIGIN`] entry records the build the revision came from.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{
    ADDRESS_COMMENT, AnnotationSet, Applied, CALL_TARGET, Edit, Entry, FUNCTION_COMMENT,
    FUNCTION_NAME, GLOBAL_NAME, NOTE, Source, TAG, VARIABLE_NAME, VTABLE_SIZE, WriteOptions,
    address_key, load, parse_address_key, tools,
};
use crate::{
    bindiff::carry::{
        CLASS_PROVES_IT, Carrier, Counterpart, LIKELY_REASONS, MARKED_PROVE_IT, MovedMember,
        NAME_WITHOUT_USE, ONLY_NAMES_AGREE, SIZE_NOT_SHOWN, STRUCTURE_PROVES_IT, USES_PROVE_IT,
    },
    image::Image,
    interop,
    onecall::{Session, hex},
    patch,
    types::{
        model::{DefKind, Ty, TypeDef},
        store as types,
    },
};

/// What needs a look after a carry. Key `<old binary, 16 digits>/<kind>/<old
/// key>`; the value holds the reason, the entry as the old build has it and,
/// where it was carried, its new key.
///
/// This is a kind of its own, and not a [`TAG`] or a [`NOTE`]: a tag is a
/// label of the whole binary without a value, and a note is one text under a
/// key of 64 letters, which neither holds an entry nor can be filtered.
pub const REVIEW: &str = "carry.review";
/// The build a carry read, keyed by its binary ID.
pub const ORIGIN: &str = "carry.origin";

/// The level of a [`REVIEW`] entry that was carried and needs a check for
/// nothing but that its match is proven by structure, not by a name. A second
/// reason to look makes it a [`CHECK`].
pub const LIKELY: &str = "likely";
/// The level of every other one, and of those that state none.
pub const CHECK: &str = "check";
/// What each level says.
pub(super) const LEVELS: [(&str, &str); 2] = [
    (
        LIKELY,
        "carried, and the code is the same; what the function refers to, its callers or its place tell it from all others, or both builds give it the same name but one another function can have, so it can be wrong: functions that differ only by numbers can be mistaken when a size or a count changes, and lambdas and static functions of one name when one is added or goes. Measured: none of 7,915 names wrong in 8 pairs of real builds, about 1 in 60,000 in generated programs. All of one carry can be closed in one call",
    ),
    (
        CHECK,
        "something is known to be missing, changed or not proven: to be looked at one by one",
    ),
];

pub const DEFAULT_LIMIT: usize = 64;
pub const MAX_LIMIT: usize = 256;
/// Bytes of an old value a review entry repeats; a longer one is given by
/// its digest and stays in the old build's set.
const MAX_REVIEWED_VALUE: usize = 48 * 1024;
/// Rows of moved members a review entry holds, and functions of each.
const MAX_SHIFTS: usize = 32;
const MAX_EXAMPLES: usize = 4;
const NOT_CHECKED: &str = "not_checked_in_the_old_build";
/// The field of an entry that was closed with all others of level likely.
pub(super) const TOGETHER: &str = "closed_as_likely";
/// The field of an entry that a carry closed because the old build's was.
pub(super) const THROUGH: &str = "closed_through";
const FROM_DEBUG_FILE: &str = "from_debug_file";
/// Numbers below this are not read as addresses in a text.
const MIN_TEXT_ADDRESS: u64 = 0x1000;

/// What [`carry`] does and lists.
#[derive(Debug, Clone)]
pub struct Request {
    /// Say what would be done and write nothing.
    pub dry_run: bool,
    /// Match by the names both builds observe too, as `diff` does.
    pub use_names: bool,
    /// Which list to page: carried, check, not_carried or already_there.
    pub list: Option<Outcome>,
    /// Only the rows with this reason, or of this kind.
    pub reason: Option<String>,
    pub kind: Option<String>,
    pub offset: usize,
    pub limit: usize,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            dry_run: false,
            use_names: true,
            list: None,
            reason: None,
            kind: None,
            offset: 0,
            limit: DEFAULT_LIMIT,
        }
    }
}

/// What became of one entry of the old build.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Outcome {
    Carried,
    /// Carried, and marked as needing a check.
    Check,
    NotCarried,
    /// The new build has the entry with the same value.
    AlreadyThere,
}

impl Outcome {
    const ALL: [Self; 4] = [
        Self::Carried,
        Self::Check,
        Self::NotCarried,
        Self::AlreadyThere,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Carried => "carried",
            Self::Check => "check",
            Self::NotCarried => "not_carried",
            Self::AlreadyThere => "already_there",
        }
    }
}

impl std::str::FromStr for Outcome {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        Self::ALL
            .into_iter()
            .find(|outcome| outcome.as_str() == text)
            .context("list is carried, check, not_carried or already_there")
    }
}

/// One entry of the old build and what becomes of it.
struct Item<'a> {
    kind: &'a str,
    key: &'a str,
    entry: &'a Entry,
    outcome: Outcome,
    reason: String,
    /// The key it has in the new build, where it is carried or was looked up.
    new_key: Option<String>,
    /// The value it has there, where that differs from the old one.
    new_value: Option<Value>,
    candidates: Vec<u64>,
    /// What the match rests on, as the diff names it.
    matched: Option<Counterpart>,
    /// Of a place of the data: how many functions say where it is.
    uses: Option<Value>,
    /// Of a call: the function it goes to.
    target: Option<Value>,
    /// The value the new build has instead (a conflict).
    kept: Option<Value>,
    /// Whether an earlier carry left a [`REVIEW`] entry of it.
    reviewed: bool,
    /// The revision of the old build's open [`REVIEW`] entry about it.
    unchecked: Option<u64>,
    /// The review entry of an earlier carry as it is to be now.
    rewritten: Option<Value>,
    /// Of one to check: whether its level is [`LIKELY`].
    likely: bool,
    /// What else makes it need a check.
    also: Option<&'static str>,
    /// The types it uses that make it need a check.
    types: Vec<String>,
    /// The members of a type that moved.
    shifts: Option<Value>,
}

impl<'a> Item<'a> {
    fn new(kind: &'a str, key: &'a str, entry: &'a Entry) -> Self {
        Self {
            kind,
            key,
            entry,
            outcome: Outcome::NotCarried,
            reason: String::new(),
            new_key: None,
            new_value: None,
            candidates: Vec::new(),
            matched: None,
            uses: None,
            target: None,
            kept: None,
            reviewed: false,
            unchecked: None,
            rewritten: None,
            likely: false,
            also: None,
            types: Vec::new(),
            shifts: None,
        }
    }

    fn leave(&mut self, reason: &str) {
        self.outcome = Outcome::NotCarried;
        self.likely = false;
        self.also = None;
        self.reason = reason.to_owned();
    }

    /// Carry the entry to `key`, for a check where `reason` says why.
    fn carry(&mut self, key: String, reason: &str) {
        self.new_key = Some(key);
        self.outcome = if reason.is_empty() {
            Outcome::Carried
        } else {
            Outcome::Check
        };
        self.likely = LIKELY_REASONS.contains(&reason);
        self.reason = reason.to_owned();
    }

    /// Whether nothing asks for a look but, at most, that the match is only
    /// likely, and this carry says so.
    fn undoubted(&self) -> bool {
        self.outcome == Outcome::Carried
            || self.outcome == Outcome::Check && self.likely && !self.reviewed
    }

    /// Have an [undoubted](Self::undoubted) entry looked at for `reason`.
    fn doubt(&mut self, reason: &'static str) {
        if self.outcome == Outcome::Carried {
            self.outcome = Outcome::Check;
            reason.clone_into(&mut self.reason);
        } else {
            self.likely = false;
            self.also = Some(reason);
        }
    }

    fn level(&self) -> &'static str {
        if self.likely { LIKELY } else { CHECK }
    }

    /// The old address the entry is about.
    fn address(&self) -> Option<u64> {
        parse_address_key(self.key.split('/').next()?)
    }

    fn row(&self) -> Value {
        let mut row = json!({ "kind": self.kind, "key": self.key });
        let value = serde_json::to_string(&self.entry.value).unwrap_or_default();
        row["value"] = if value.len() > 256 {
            json!("(long value: see the old build's annotations)")
        } else {
            self.entry.value.clone()
        };
        if !self.reason.is_empty() {
            row["reason"] = json!(self.reason);
        }
        if self.outcome == Outcome::Check {
            row["level"] = json!(self.level());
        }
        self.describe(&mut row);
        row
    }

    fn describe(&self, row: &mut Value) {
        if let Some(also) = self.also {
            row["also"] = json!(also);
        }
        if let Some(address) = self.address() {
            row["old_address"] = json!(hex(address));
        }
        if let Some(key) = &self.new_key {
            row["new_key"] = json!(key);
        }
        // A pin is no part of what is said, and no name for a reader.
        if self.kind == CALL_TARGET
            && self.new_key.is_some()
            && let Some(value) = &self.new_value
        {
            row["new_value"] = value.clone();
        }
        if let Some(address) = self.matched.as_ref().and_then(|matched| matched.address) {
            row["new_function"] = json!(hex(address));
        }
        if !self.candidates.is_empty() {
            let candidates: Vec<String> = self.candidates.iter().copied().map(hex).collect();
            row["candidates"] = json!(candidates);
        }
        if let Some(matched) = &self.matched
            && let (Some(class), Some(basis)) = (matched.class, matched.basis)
        {
            row["match"] = json!({
                "class": class,
                "basis": basis,
                "similarity": matched.similarity,
            });
            if !matched.evidence.is_empty() {
                row["match"]["evidence"] = json!(matched.evidence);
            }
        }
        if let Some(uses) = &self.uses {
            row["uses"] = uses.clone();
        }
        if let Some(target) = &self.target {
            row["target"] = target.clone();
        }
        if let Some(kept) = &self.kept {
            row["kept_value"] = kept.clone();
        }
        if !self.types.is_empty() {
            row["types"] = json!(self.types);
        }
        if let Some(shifts) = &self.shifts {
            row["shifts"] = shifts.clone();
        }
    }
}

/// The key of the [`REVIEW`] entry of an entry of the build `old`.
fn review_key(old: &str, kind: &str, key: &str) -> String {
    let whole = format!("{}/{kind}/{key}", &old[..16]);
    if whole.len() <= super::MAX_KEY_BYTES {
        return whole;
    }
    let digest = format!("{:x}", Sha256::digest(key.as_bytes()));
    format!("{}/{kind}/sha256:{digest}", &old[..16])
}

fn value_digest(value: &Value) -> String {
    let text = serde_json::to_vec(value).unwrap_or_default();
    format!("{:x}", Sha256::digest(text))
}

/// Whether the review entry `review` is of `value` (the old build may have
/// changed the entry since).
fn is_review_of(review: &Value, value: &Value) -> bool {
    match review.get("value") {
        Some(known) => known == value,
        None => review["value_sha256"] == value_digest(value),
    }
}

/// Whether a review entry says that the old build's own of `revision` was
/// open.
fn says_unchecked(review: &Value, revision: u64) -> bool {
    match review["unchecked_revision"].as_u64() {
        Some(known) => known == revision,
        // Written by a version that did not note it.
        None => review["reason"] == NOT_CHECKED || review["also"] == NOT_CHECKED,
    }
}

/// The level of a review entry.
pub(super) fn level(review: &Value) -> &'static str {
    match review["level"].as_str() {
        Some(LIKELY) => LIKELY,
        _ => CHECK,
    }
}

/// Whether two reviews are of the same value.
fn same_review(left: &Value, right: &Value) -> bool {
    ["value", "value_sha256", "entries"]
        .iter()
        .all(|name| left.get(*name) == right.get(*name))
}

fn review_value(old: &str, item: &Item<'_>) -> Value {
    let mut out = json!({
        "state": "open",
        "reason": item.reason,
        "level": item.level(),
        "carried": item.outcome == Outcome::Check,
        "old_binary": old,
        "kind": item.kind,
        "key": item.key,
        "by": item.entry.by,
        "time_ms": item.entry.time_ms,
    });
    if let Some(author) = &item.entry.author {
        out["author"] = json!(author);
    }
    if let Some(revision) = item.unchecked {
        out["unchecked_revision"] = json!(revision);
    }
    item.describe(&mut out);
    let long = |value: &Value| {
        serde_json::to_vec(value).map_or(usize::MAX, |text| text.len()) > MAX_REVIEWED_VALUE
    };
    if long(&item.entry.value) {
        out["value_sha256"] = json!(value_digest(&item.entry.value));
    } else {
        out["value"] = item.entry.value.clone();
    }
    if long(&out) {
        out["kept_value"] = json!("(long value: see this build's annotations)");
    }
    out
}

/// Whether a text names an address of the old image, which is another place
/// in the new one: `0x` or `sub_` and a number the image maps.
fn names_address(text: &str, image: &Image) -> bool {
    ["0x", "0X", "sub_"].iter().any(|prefix| {
        text.match_indices(prefix).any(|(at, _)| {
            let digits: String = text[at + prefix.len()..]
                .chars()
                .take_while(char::is_ascii_hexdigit)
                .collect();
            u64::from_str_radix(&digits, 16).is_ok_and(|address| {
                address >= MIN_TEXT_ADDRESS
                    && image
                        .read_mapped_prefix(address, 1)
                        .is_ok_and(|read| !read.bytes.is_empty())
            })
        })
    })
}

/// The [`REVIEW`] key that stands for all entries of one debug file, which
/// has too many for one each, where the item is one of them.
fn debug_file_key(old: &str, item: &Item<'_>) -> Option<String> {
    (item.reason == FROM_DEBUG_FILE).then(|| {
        let value = types::unpack(&item.entry.value);
        let file = &value["debug_file"];
        let file = file
            .as_str()
            .map_or_else(|| file.to_string(), str::to_owned);
        review_key(old, FROM_DEBUG_FILE, &file)
    })
}

/// How many entries of the old build each debug file gave, by review key.
fn debug_files(old: &str, items: &[Item<'_>]) -> BTreeMap<String, usize> {
    let mut files = BTreeMap::new();
    for key in items.iter().filter_map(|item| debug_file_key(old, item)) {
        *files.entry(key).or_default() += 1;
    }
    files
}

/// The types a type names, by value alone or behind pointers too.
fn named_types(ty: &Ty, pointers: bool, out: &mut Vec<(DefKind, String)>) {
    match ty {
        Ty::Named { kind, name } => out.push((*kind, name.clone())),
        Ty::Pointer { to, .. } if pointers => named_types(to, pointers, out),
        Ty::Array { of, .. } => named_types(of, pointers, out),
        Ty::Qualified { ty, .. } => named_types(ty, pointers, out),
        Ty::Function(signature) if pointers => {
            named_types(&signature.ret(), pointers, out);
            for (_, ty) in &signature.params {
                named_types(ty, pointers, out);
            }
        }
        _ => {}
    }
}

fn def_kind(kind: &str) -> Option<DefKind> {
    match kind {
        types::STRUCT => Some(DefKind::Struct),
        types::UNION => Some(DefKind::Union),
        types::ENUM => Some(DefKind::Enum),
        types::TYPEDEF => Some(DefKind::Typedef),
        _ => None,
    }
}

/// The types an entry names: those a signature or a variable is made of, and
/// those that lie in a structure or that a typedef stands for.
fn types_of(item: &Item<'_>) -> Vec<(DefKind, String)> {
    let mut out = Vec::new();
    let value = &item.entry.value;
    match item.kind {
        types::SIGNATURE => {
            if let Ok(signature) = types::signature_from_json(value) {
                named_types(&Ty::Function(Box::new(signature)), true, &mut out);
            }
        }
        types::VARIABLE | types::GLOBAL => {
            if let Ok(ty) = types::ty_from_json(&types::unpack(value)["type"]) {
                named_types(&ty, true, &mut out);
            }
        }
        _ => {
            if let Some(def) = definition(item) {
                for field in &def.fields {
                    named_types(&field.ty, false, &mut out);
                }
                if let Some(target) = &def.target {
                    named_types(target, true, &mut out);
                }
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

fn definition(item: &Item<'_>) -> Option<TypeDef> {
    types::def_from_json(def_kind(item.kind)?, item.key, &item.entry.value).ok()
}

/// The members that moved, each with where it is seen.
fn shift_rows<'a>(moved: impl Iterator<Item = (&'a MovedMember, &'a Vec<u64>)>) -> Value {
    let rows = moved.take(MAX_SHIFTS).map(|(member, places)| {
        let places = places.iter().take(MAX_EXAMPLES).copied();
        let (offset, new_offset) = member.offsets();
        let mut row = json!({ "offset": offset, "new_offset": new_offset });
        if places.len() != 0 {
            row["seen_in"] = json!(places.map(hex).collect::<Vec<_>>());
        }
        row
    });
    json!(rows.collect::<Vec<_>>())
}

/// Mark what rests on a type whose members moved, and on one the new build
/// defines another way. A type is never changed here: which member was added
/// is for the reader to say.
fn mark_types(builds: &Builds<'_, '_>, items: &mut [Item<'_>]) {
    let uses: Vec<Vec<(DefKind, String)>> = items.iter().map(types_of).collect();
    // What the typedefs stand for, and what lies in each structure.
    let mut within: HashMap<(DefKind, String), Vec<(DefKind, String)>> = HashMap::new();
    for (item, uses) in items.iter().zip(&uses) {
        if let Some(kind) = def_kind(item.kind) {
            within.insert((kind, item.key.to_owned()), uses.clone());
        }
    }
    let reached = |uses: &[(DefKind, String)]| {
        let mut all = BTreeSet::new();
        let mut ahead = uses.to_vec();
        while let Some(one) = ahead.pop() {
            if let Some(more) = within.get(&one)
                && !all.contains(&one)
            {
                ahead.extend(more.iter().cloned());
            }
            all.insert(one);
        }
        all
    };
    // The members that moved in the functions that use a type.
    let mut moved: HashMap<(DefKind, String), BTreeMap<MovedMember, Vec<u64>>> = HashMap::new();
    let mut known: HashMap<u64, Vec<MovedMember>> = HashMap::new();
    let mut in_place: Vec<(usize, Vec<MovedMember>)> = Vec::new();
    for (at, (item, uses)) in items.iter().zip(&uses).enumerate() {
        let Some(address) = item.address() else {
            continue;
        };
        let members = match item.kind {
            types::SIGNATURE | types::VARIABLE if !uses.is_empty() => known
                .entry(address)
                .or_insert_with(|| builds.carrier.moved_members(address, builds.images)),
            types::GLOBAL => {
                let size = types::unpack(&item.entry.value)["size"].as_u64();
                let new = item.new_key.as_deref().and_then(parse_address_key);
                let Some((size, new)) = size.zip(new) else {
                    continue;
                };
                let moved = builds
                    .carrier
                    .moved_in_place(address, size, new, builds.images);
                in_place.push((at, moved));
                &in_place[in_place.len() - 1].1
            }
            _ => continue,
        };
        for one in reached(uses) {
            let functions = moved.entry(one).or_default();
            for member in members.iter() {
                let list = functions.entry(*member).or_default();
                if !list.contains(&address) {
                    list.push(address);
                }
            }
        }
    }
    for (at, moved) in &in_place {
        if !moved.is_empty() && items[*at].undoubted() {
            items[*at].doubt("shifted_members");
            let function = Vec::new();
            let moved = moved.iter().map(|member| (member, &function));
            items[*at].shifts = Some(shift_rows(moved));
        }
    }
    let mut marked: HashMap<(DefKind, String), &'static str> = HashMap::new();
    for item in items.iter_mut() {
        let Some(kind) = def_kind(item.kind) else {
            continue;
        };
        let one = (kind, item.key.to_owned());
        if item.outcome == Outcome::NotCarried && item.reason == "conflict" {
            marked.insert(one, "uses_conflicting_type");
            continue;
        }
        let Some(size) = definition(item).and_then(|def| def.size) else {
            continue;
        };
        let inside: Vec<_> = moved
            .get(&one)
            .into_iter()
            .flatten()
            .filter(|(member, _)| u64::try_from(member.offset).is_ok_and(|at| at < size))
            .collect();
        if inside.is_empty() {
            continue;
        }
        marked.insert(one, "uses_shifted_type");
        if item.undoubted() {
            item.doubt("shifted_members");
            item.shifts = Some(shift_rows(inside.into_iter()));
        }
    }
    for (item, uses) in items.iter_mut().zip(&uses) {
        if !item.undoubted() {
            continue;
        }
        let found: Vec<(&'static str, String)> = reached(uses)
            .into_iter()
            .filter_map(|one| Some((*marked.get(&one)?, one.1)))
            .collect();
        if let Some((reason, _)) = found.first() {
            item.doubt(reason);
            item.types = found.into_iter().map(|(_, name)| name).collect();
        }
    }
}

/// The builds of one carry and what was asked of them so far.
struct Builds<'a, 's> {
    old: &'a Session<'s>,
    new: &'a Session<'s>,
    carrier: Carrier,
    images: [&'a Image; 2],
    /// What stands for the old functions asked for, by entry.
    functions: HashMap<u64, Counterpart>,
    /// Both pseudocodes of the old functions asked for; `None` where one
    /// side has none.
    texts: HashMap<u64, Option<[tools::Pseudocode; 2]>>,
}

impl Builds<'_, '_> {
    fn counterpart(&mut self, address: u64) -> Counterpart {
        if let Some(known) = self.functions.get(&address) {
            return known.clone();
        }
        let found = self.carrier.counterpart(address);
        self.functions.insert(address, found.clone());
        found
    }

    /// Place an entry keyed by the function that starts at `address`.
    fn place_function(&mut self, item: &mut Item<'_>, address: u64) {
        let matched = self.counterpart(address);
        match matched.address {
            Some(new) => item.carry(address_key(new), matched.reason),
            None => item.leave(matched.reason),
        }
        item.candidates.clone_from(&matched.candidates);
        item.matched = Some(matched);
    }

    /// Place a comment on the instruction at `address`: only in a function
    /// that is the same instructions in both builds.
    fn place_instruction(&mut self, item: &mut Item<'_>, address: u64) {
        let Some(function) = self.carrier.function_at(address) else {
            return item.leave("not_in_a_function");
        };
        let matched = self.counterpart(function);
        item.candidates.clone_from(&matched.candidates);
        if matched.address.is_none() || !matched.same_instructions() {
            item.leave(matched.reason);
        } else if let Some(new) = self.carrier.instruction(function, address, self.images) {
            item.carry(address_key(new), matched.reason);
        } else {
            item.leave("instruction_not_found");
        }
        item.matched = Some(matched);
    }

    /// Place what is stated of the call at `address`: the instruction and the
    /// function it goes to must both have their place, and the doubt about
    /// the weaker of the two is that of the entry.
    fn place_call(&mut self, item: &mut Item<'_>, address: u64) {
        let Some(old) = item.entry.value.as_str().and_then(parse_address_key) else {
            return item.leave("unknown_key");
        };
        self.place_instruction(item, address);
        let matched = self.counterpart(old);
        let mut target = json!({ "old_function": hex(old) });
        if !matched.reason.is_empty() {
            target["reason"] = json!(matched.reason);
        }
        if let Some(new) = matched.address {
            target["new_function"] = json!(hex(new));
        }
        if !matched.candidates.is_empty() {
            let candidates: Vec<String> = matched.candidates.iter().copied().map(hex).collect();
            target["candidates"] = json!(candidates);
        }
        item.target = Some(target);
        let Some(key) = item.new_key.clone() else {
            return;
        };
        let Some(new) = matched.address else {
            item.new_key = None;
            return item.leave("call_target_not_carried");
        };
        item.new_value = Some(json!(address_key(new)));
        let weaker = item.outcome == Outcome::Carried
            || item.likely && !LIKELY_REASONS.contains(&matched.reason);
        if weaker && !matched.reason.is_empty() {
            item.carry(key, matched.reason);
        }
        if item.undoubted() && !self.carrier.same_slots(old, new, self.images) {
            item.doubt("call_target_moved_in_table");
        }
    }

    /// Place an entry about the data at `address`.
    fn place_data(&mut self, item: &mut Item<'_>, address: u64) {
        if self.carrier.is_function(address) {
            return self.place_function(item, address);
        }
        let place = if item.kind == VTABLE_SIZE {
            let size = item.entry.value["size"].as_u64().unwrap_or_default();
            self.carrier.table_group(address, size, self.images)
        } else {
            self.carrier.place(address, self.images)
        };
        // A type says how large the object is, and only the files can tell
        // whether it still is.
        let typed = matches!(item.kind, types::GLOBAL | interop::DATA_TYPE);
        let reason = match place.reason {
            "" if typed && !place.sized => SIZE_NOT_SHOWN,
            reason => reason,
        };
        match place.address {
            Some(new) => item.carry(address_key(new), reason),
            None => item.leave(place.reason),
        }
        item.candidates = place.candidates;
        item.uses = place.uses;
    }

    /// Place a name or type of a variable: only in a function that is the
    /// same instructions in both builds, where the new pseudocode prints the
    /// variable in every place the old one does. `Err` is the reply of a
    /// decompilation that is not ready.
    fn place_variable(
        &mut self,
        old_set: &AnnotationSet,
        item: &mut Item<'_>,
    ) -> Result<std::result::Result<(), Value>> {
        let Some((address, variable)) = item.key.split_once('/') else {
            item.leave("unknown_key");
            return Ok(Ok(()));
        };
        let Some(address) = parse_address_key(address) else {
            item.leave("unknown_key");
            return Ok(Ok(()));
        };
        let matched = self.counterpart(address);
        item.candidates.clone_from(&matched.candidates);
        let same = matched.same_instructions();
        let (new, reason) = (matched.address, matched.reason);
        item.matched = Some(matched);
        let Some(new) = new.filter(|_| same) else {
            item.leave(reason);
            return Ok(Ok(()));
        };
        // A stack slot is a place of the frame, which the same instructions
        // lay out alike.
        let Some(pin) = item.entry.value.get("pin").filter(|pin| pin.is_string()) else {
            if item.kind == types::VARIABLE {
                item.carry(types::variable_key(new, variable), reason);
            } else {
                // A name set without a check against any pseudocode.
                item.leave("variable_not_pinned");
            }
            return Ok(Ok(()));
        };
        if !self.texts.contains_key(&address) {
            let mut texts = Vec::new();
            for (session, entry) in [(self.old, address), (self.new, new)] {
                match tools::pseudocode(session, entry)? {
                    Ok(text) => texts.push(text),
                    Err(reply) if reply["status"] == "preparing" => return Ok(Err(reply)),
                    Err(_) => break,
                }
            }
            self.texts.insert(address, texts.try_into().ok());
        }
        let Some([old_text, new_text]) = self.texts[&address].as_ref() else {
            item.leave("no_pseudocode");
            return Ok(Ok(()));
        };
        let places = |text: &tools::Pseudocode| text.identifiers.get(variable).cloned();
        if !old_set.pin_holds(address, pin, &old_text.artifact) {
            // It names a variable of a text this zword does not print.
            item.leave("variable_of_another_text");
        } else if !old_text.whole
            || !new_text.whole
            || new_text.entry != new
            || old_text.lines != new_text.lines
            || places(old_text).is_none()
            || places(old_text) != places(new_text)
        {
            item.leave("variable_not_found");
        } else {
            let mut value = item.entry.value.clone();
            value["pin"] = json!(new_text.artifact);
            item.new_value = Some(value);
            item.carry(types::variable_key(new, variable), reason);
        }
        Ok(Ok(()))
    }

    /// Where the new build uses `name` for something other than the function
    /// (or data) at `address`: by an annotation, or by its own symbols.
    fn used_elsewhere(
        &self,
        set: &AnnotationSet,
        name: &str,
        address: u64,
        of_function: bool,
    ) -> Option<u64> {
        if let Some((other, function)) = set.named(name)
            && (other != address || function != of_function)
        {
            return Some(other);
        }
        let index = self.carrier.new_index();
        let mut observed: Vec<u64> = index
            .names_exact(name)
            .map(|ordinal| index.name(ordinal))
            .filter(|name| name.inferred_from.is_none())
            .map(|name| name.address)
            .collect();
        observed.sort_unstable();
        match observed.first() {
            Some(first) if !observed.contains(&address) => Some(*first),
            _ => None,
        }
    }
}

/// Whether entries of `kind` are about an address of the data.
fn is_of_data(kind: Option<&str>) -> bool {
    matches!(
        kind,
        Some(GLOBAL_NAME | VTABLE_SIZE | types::GLOBAL | interop::DATA_TYPE)
    )
}

/// Whether two entries of `kind` say the same: what a variable's name is
/// pinned to is not part of it.
fn same_value(kind: &str, left: &Value, right: &Value) -> bool {
    if !matches!(kind, VARIABLE_NAME | types::VARIABLE) {
        return left == right;
    }
    let plain = |value: &Value| {
        let mut value = value.clone();
        if let Some(object) = value.as_object_mut() {
            object.remove("pin");
        }
        value
    };
    plain(left) == plain(right)
}

/// Where each entry of `old_set` goes. `Err` is the reply of a decompilation
/// that is not ready.
fn place<'a>(
    builds: &mut Builds<'_, '_>,
    old_set: &'a AnnotationSet,
) -> Result<std::result::Result<Vec<Item<'a>>, Value>> {
    let mut items = Vec::with_capacity(old_set.len());
    // What an earlier carry into the old build left to check there.
    let mut unchecked: HashMap<(&str, &str), u64> = HashMap::new();
    for (_, entry) in old_set.kind(REVIEW) {
        let text = |name: &str| entry.value.get(name).and_then(Value::as_str);
        if entry.value["state"] == "open"
            && entry.value["carried"] == true
            && let Some(about) = text("kind").zip(text("new_key"))
        {
            let revision = unchecked.entry(about).or_default();
            *revision = entry.revision.max(*revision);
        }
    }
    for (kind, key, entry) in old_set.iter() {
        if matches!(kind, REVIEW | ORIGIN) {
            continue;
        }
        let mut item = Item::new(kind, key, entry);
        let from_debug_file = kind.starts_with("type.")
            && (matches!(kind, types::PUBLIC | types::ENUM_PART)
                || types::unpack(&entry.value)["source"] == types::DEBUG_INFO);
        match (kind, parse_address_key(key)) {
            _ if from_debug_file => item.leave(FROM_DEBUG_FILE),
            (
                FUNCTION_NAME | FUNCTION_COMMENT | types::SIGNATURE | interop::PROTOTYPE,
                Some(address),
            ) => builds.place_function(&mut item, address),
            (ADDRESS_COMMENT, Some(address)) => builds.place_instruction(&mut item, address),
            (VARIABLE_NAME | types::VARIABLE, _) => {
                if let Err(reply) = builds.place_variable(old_set, &mut item)? {
                    return Ok(Err(reply));
                }
            }
            (CALL_TARGET, Some(address)) => builds.place_call(&mut item, address),
            (GLOBAL_NAME | VTABLE_SIZE | types::GLOBAL | interop::DATA_TYPE, Some(address)) => {
                builds.place_data(&mut item, address);
            }
            (
                types::STRUCT
                | types::UNION
                | types::ENUM
                | types::TYPEDEF
                | types::CONFIG
                | interop::STRUCT
                | NOTE
                | TAG,
                _,
            ) => item.carry(key.to_owned(), ""),
            (types::DEBUG_FILE | interop::ORIGIN | interop::FUNCTION, _) => {
                item.leave("about_the_old_binary");
            }
            (patch::KIND, _) => item.leave("patch"),
            _ => item.leave("unknown_kind"),
        }
        item.unchecked = unchecked.get(&(kind, key)).copied();
        if item.unchecked.is_some() && matches!(item.outcome, Outcome::Carried | Outcome::Check) {
            item.doubt(NOT_CHECKED);
        } else if item.undoubted()
            && matches!(kind, FUNCTION_COMMENT | ADDRESS_COMMENT | NOTE)
            && let Some(text) = entry.value.as_str()
            && names_address(text, builds.images[0])
        {
            item.doubt("text_names_an_old_address");
        }
        items.push(item);
    }
    Ok(Ok(items))
}

/// The kind and new place of an entry about data that has one.
fn placed<'a>(item: &Item<'a>) -> Option<(&'a str, String)> {
    let carried = item.outcome != Outcome::NotCarried && is_of_data(Some(item.kind));
    Some((item.kind, item.new_key.clone().filter(|_| carried)?))
}

/// Leave what is said of several places of the old build's data that would
/// come to one of the new build: at most one of them is right.
fn leave_joined<'a>(items: &mut [Item<'a>]) {
    let mut places: HashMap<(&'a str, String), usize> = HashMap::new();
    for item in items.iter() {
        if let Some(place) = placed(item) {
            *places.entry(place).or_default() += 1;
        }
    }
    let joined: Vec<bool> = items
        .iter()
        .map(|item| placed(item).is_some_and(|place| places[&place] > 1))
        .collect();
    for (item, joined) in items.iter_mut().zip(joined) {
        if joined && let Some(key) = item.new_key.take() {
            item.candidates = parse_address_key(&key).into_iter().collect();
            item.leave("uses_disagree");
        }
    }
}

/// Compare what is to be carried with what the new build has: that is kept.
fn settle(builds: &Builds<'_, '_>, items: &mut [Item<'_>], new_set: &AnnotationSet) {
    let old = builds.old.binary_id;
    let files = debug_files(old, items);
    for item in items {
        if let Some(key) = debug_file_key(old, item) {
            item.reviewed = new_set
                .get(REVIEW, &key)
                .is_some_and(|review| review.value["entries"] == files[&key]);
            continue;
        }
        if let Some(review) = new_set.get(REVIEW, &review_key(old, item.kind, item.key))
            && is_review_of(&review.value, &item.entry.value)
        {
            // An earlier carry settled it, and what was done about it since
            // stays, unless the old build's entry is to be looked at again.
            item.reviewed = true;
            item.likely = level(&review.value) == LIKELY;
            item.also = review.value["also"]
                .as_str()
                .and_then(|also| REASONS.iter().find(|(reason, _)| *reason == also))
                .map(|(reason, _)| *reason);
            if let Some(revision) = item.unchecked
                && review.value["carried"] == true
                && !says_unchecked(&review.value, revision)
            {
                let mut value = review.value.clone();
                value["state"] = json!("open");
                value["level"] = json!(CHECK);
                value["unchecked_revision"] = json!(revision);
                if value["reason"] != NOT_CHECKED {
                    value["also"] = json!(NOT_CHECKED);
                    item.also = Some(NOT_CHECKED);
                }
                if let Some(value) = value.as_object_mut() {
                    value.remove(TOGETHER);
                }
                item.likely = false;
                item.rewritten = Some(value);
            }
            item.outcome = if review.value["carried"] == true {
                Outcome::Check
            } else {
                Outcome::NotCarried
            };
            item.reason = review.value["reason"]
                .as_str()
                .unwrap_or_default()
                .to_owned();
            continue;
        }
        if item.outcome == Outcome::NotCarried {
            continue;
        }
        let Some(key) = item.new_key.clone() else {
            continue;
        };
        let value = item.new_value.as_ref().unwrap_or(&item.entry.value);
        // C has one name for a structure, a union and an enumeration.
        let tags = [types::STRUCT, types::UNION, types::ENUM];
        let other = tags.iter().filter(|kind| **kind != item.kind);
        let other = other
            .filter(|_| tags.contains(&item.kind))
            .find_map(|kind| new_set.get(kind, &key));
        if let Some(other) = other {
            item.kept = Some(other.value.clone());
            item.leave("conflict");
        } else if let Some(known) = new_set.get(item.kind, &key) {
            let (left, right) = (known, item.entry);
            if item.unchecked.is_some()
                && same_value(item.kind, &known.value, value)
                && (left.by, &left.author, left.time_ms) == (right.by, &right.author, right.time_ms)
            {
                // An earlier carry brought it, and it is to be looked at
                // again since. An entry the new build got otherwise is none
                // of the old one's.
                NOT_CHECKED.clone_into(&mut item.reason);
                item.outcome = Outcome::Check;
                item.likely = false;
                item.also = None;
            } else if same_value(item.kind, &known.value, value) {
                item.outcome = Outcome::AlreadyThere;
                item.reason.clear();
                item.likely = false;
                item.also = None;
            } else {
                item.kept = Some(known.value.clone());
                item.leave("conflict");
            }
        } else if matches!(item.kind, FUNCTION_NAME | GLOBAL_NAME)
            && let (Some(name), Some(address)) = (value.as_str(), parse_address_key(&key))
            && let Some(other) =
                builds.used_elsewhere(new_set, name, address, item.kind == FUNCTION_NAME)
        {
            item.candidates = vec![other];
            item.leave("name_used_elsewhere");
        }
    }
}

/// Bring the saved annotations of `old` to `new`.
pub fn carry(old: &Session<'_>, new: &Session<'_>, request: &Request) -> Result<Value> {
    ensure!(
        (1..=MAX_LIMIT).contains(&request.limit),
        "limit must be 1..={MAX_LIMIT}"
    );
    if old.binary_id.eq_ignore_ascii_case(new.binary_id) {
        return Ok(json!({
            "status": "rejected",
            "message": "old and new are the same binary: there is nothing to carry",
        }));
    }
    let old_set = load(old.root, old.binary_id)?;
    let new_set = load(new.root, new.binary_id)?;
    let carrier = match Carrier::new(old, new, request.use_names)? {
        Ok(carrier) => carrier,
        Err(reply) => return Ok(reply),
    };
    let images = match (old.image()?, new.image()?) {
        (Ok((_, old)), Ok((_, new))) => [&**old, &**new],
        (Err(message), _) | (_, Err(message)) => {
            return Ok(json!({ "status": "unsupported", "message": message }));
        }
    };
    let mut builds = Builds {
        old,
        new,
        carrier,
        images,
        functions: HashMap::new(),
        texts: HashMap::new(),
    };
    let mut items = match place(&mut builds, &old_set)? {
        Ok(items) => items,
        Err(reply) => return Ok(reply),
    };
    leave_joined(&mut items);
    settle(&builds, &mut items, &new_set);
    mark_types(&builds, &mut items);
    let forwarded = forwarded(&mut builds, &old_set, &new_set);
    let answered = answered(old.binary_id, &old_set, &new_set);
    let edits = edits(
        old.binary_id,
        &old_set,
        &new_set,
        &items,
        &forwarded,
        &answered,
    );
    let mut reply = if request.dry_run {
        json!({ "status": "dry_run", "revision": new_set.revision() })
    } else {
        let options = WriteOptions {
            by: Source::Agent,
            // An entry without an author stays without one.
            author: None,
            expected_revision: Some(new_set.revision()),
        };
        match super::apply(new.root, new.binary_id, &edits, &options)? {
            Applied::Applied { revision, .. } => {
                json!({ "status": "applied", "revision": revision })
            }
            Applied::Unchanged { revision, .. } => {
                json!({ "status": "unchanged", "revision": revision })
            }
            Applied::Rejected { revision, errors } => {
                return Ok(json!({
                    "status": "rejected",
                    "revision": revision,
                    "errors": errors.iter().take(16).map(|error| json!({
                        "kind": edits[error.index].kind(),
                        "key": edits[error.index].key(),
                        "message": error.message,
                    })).collect::<Vec<_>>(),
                    "message": "Nothing was carried: all of it is written or none.",
                }));
            }
            Applied::Conflict { revision, .. } => {
                return Ok(json!({
                    "status": "conflict",
                    "revision": revision,
                    "message": "The new build's annotations changed during the call. Nothing was carried; run the call again.",
                }));
            }
        }
    };
    if !request.dry_run {
        check_written(new, old.binary_id, &items, &forwarded)?;
    }
    report(&mut reply, &builds, &old_set, &items, request)?;
    if !forwarded.is_empty() {
        reply["open_entries_taken_along"] = json!(forwarded.len());
    }
    if !answered.is_empty() {
        reply["entries_answered_in_the_old_build"] = json!(answered.len());
    }
    Ok(reply)
}

/// The open reviews an earlier carry took along from the build `old` which
/// are answered there since: closed, or their entry has its place. Each with
/// the value it gets, `None` where it goes.
fn answered(
    old: &str,
    old_set: &AnnotationSet,
    new_set: &AnnotationSet,
) -> Vec<(String, Option<Value>)> {
    let mut out = Vec::new();
    for (key, entry) in new_set.kind(REVIEW) {
        let value = &entry.value;
        // One that was closed this way and opened again stays open.
        if value["state"] != "open" || value["through"] != old || value[THROUGH] == true {
            continue;
        }
        let there = old_set.get(REVIEW, key).map(|there| &there.value);
        match there {
            Some(there) if there["state"] == "open" && !goes_along(old_set, there) => {}
            Some(there) if there["state"] == "closed" && same_review(there, value) => {
                let mut value = value.clone();
                value["state"] = json!("closed");
                value[THROUGH] = json!(true);
                out.push((key.to_owned(), Some(value)));
            }
            _ => out.push((key.to_owned(), None)),
        }
    }
    out
}

/// Whether a review of the build with `set` is of an entry that was carried
/// into it and is there: the two are carried together.
fn goes_along(set: &AnnotationSet, review: &Value) -> bool {
    let text = |name: &str| review.get(name).and_then(Value::as_str);
    review["carried"] == true
        && text("kind")
            .zip(text("new_key"))
            .is_some_and(|(kind, key)| set.get(kind, key).is_some())
}

/// The open reviews of the old build whose entries it does not have either,
/// for the new build: what an earlier carry could not place is still to be
/// placed. Their addresses go through the matches too.
fn forwarded(
    builds: &mut Builds<'_, '_>,
    old_set: &AnnotationSet,
    new_set: &AnnotationSet,
) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    for (key, entry) in old_set.kind(REVIEW) {
        if entry.value["state"] != "open"
            || goes_along(old_set, &entry.value)
            || new_set.get(REVIEW, key).is_some_and(|known| {
                // One this way closed is open again there.
                let again = known.value["state"] == "closed" && known.value[THROUGH] == true;
                same_review(&known.value, &entry.value) && !again
            })
        {
            continue;
        }
        let mut value = entry.value.clone();
        let mut candidates = Vec::new();
        for name in ["new_function", "candidates"] {
            let Some(places) = value.as_object_mut().and_then(|value| value.remove(name)) else {
                continue;
            };
            let places = match places {
                Value::Array(places) => places,
                one => vec![one],
            };
            let data = name == "candidates" && is_of_data(entry.value["kind"].as_str());
            for place in places.iter().filter_map(Value::as_str) {
                let Some(address) = parse_address_key(place) else {
                    continue;
                };
                if data && !builds.carrier.is_function(address) {
                    let found = builds.carrier.place(address, builds.images);
                    candidates.extend(found.address);
                    candidates.extend(&found.candidates);
                } else {
                    let found = builds.counterpart(address);
                    candidates.extend(found.address);
                    candidates.extend(&found.candidates);
                }
            }
        }
        if let Some(value) = value.as_object_mut() {
            // These are addresses of the build between.
            for name in ["new_key", "new_value", "target", "uses"] {
                value.remove(name);
            }
            value.insert("carried".to_owned(), json!(false));
            value.insert("level".to_owned(), json!(CHECK));
        }
        candidates.sort_unstable();
        candidates.dedup();
        if !candidates.is_empty() {
            value["candidates"] = json!(candidates.into_iter().map(hex).collect::<Vec<_>>());
        }
        value["through"] = json!(builds.old.binary_id);
        out.push((key.to_owned(), value));
    }
    out
}

/// The edits that carry `items`, none where all of it is in place.
fn edits(
    old: &str,
    old_set: &AnnotationSet,
    new_set: &AnnotationSet,
    items: &[Item<'_>],
    forwarded: &[(String, Value)],
    answered: &[(String, Option<Value>)],
) -> Vec<Edit> {
    let author = format!("carry:{}", &old[..16]);
    // What the carry itself writes.
    let own = |kind: &str, key: &str, value: Value| Edit::Restore {
        kind: kind.to_owned(),
        key: key.to_owned(),
        value,
        by: Some(Source::Agent),
        author: Some(author.clone()),
        time_ms: None,
    };
    let mut edits = Vec::new();
    let mut files: BTreeMap<String, &Item<'_>> = BTreeMap::new();
    for item in items.iter().filter(|item| !item.reviewed) {
        if let Some(key) = debug_file_key(old, item) {
            files.entry(key).or_insert(item);
            continue;
        }
        if matches!(item.outcome, Outcome::Carried | Outcome::Check)
            && let Some(key) = &item.new_key
        {
            edits.push(Edit::Restore {
                kind: item.kind.to_owned(),
                key: key.clone(),
                value: item
                    .new_value
                    .clone()
                    .unwrap_or_else(|| item.entry.value.clone()),
                by: Some(item.entry.by),
                author: item.entry.author.clone(),
                time_ms: Some(item.entry.time_ms),
            });
        }
        let key = review_key(old, item.kind, item.key);
        if matches!(item.outcome, Outcome::Check | Outcome::NotCarried) {
            edits.push(own(REVIEW, &key, review_value(old, item)));
        } else if new_set
            .get(REVIEW, &key)
            .is_some_and(|review| review.value["state"] == "open")
        {
            // It was of another value, and this one has its place.
            edits.push(Edit::remove(REVIEW, key));
        }
    }
    for item in items {
        if let Some(value) = &item.rewritten {
            let key = review_key(old, item.kind, item.key);
            edits.push(own(REVIEW, &key, value.clone()));
        }
    }
    let counts = debug_files(old, items);
    for (key, item) in files {
        let value = json!({
            "state": "open",
            "reason": FROM_DEBUG_FILE,
            "level": CHECK,
            "carried": false,
            "old_binary": old,
            "kind": FROM_DEBUG_FILE,
            "key": types::unpack(&item.entry.value)["debug_file"],
            "entries": counts[&key],
        });
        edits.push(own(REVIEW, &key, value));
    }
    for (key, value) in forwarded {
        edits.push(own(REVIEW, key, value.clone()));
    }
    for (key, value) in answered {
        edits.push(match value {
            Some(value) => own(REVIEW, key, value.clone()),
            None => Edit::remove(REVIEW, key.clone()),
        });
    }
    if !edits.is_empty() {
        edits.push(own(
            ORIGIN,
            old,
            json!({ "old_revision": old_set.revision() }),
        ));
    }
    edits
}

/// Read the new set back: every entry of the old build is there, or has a
/// review entry.
fn check_written(
    new: &Session<'_>,
    old: &str,
    items: &[Item<'_>],
    forwarded: &[(String, Value)],
) -> Result<()> {
    let set = load(new.root, new.binary_id)?;
    let files = debug_files(old, items);
    for item in items {
        let review = || match debug_file_key(old, item) {
            Some(key) => set
                .get(REVIEW, &key)
                .is_some_and(|review| review.value["entries"] == files[&key]),
            None => set
                .get(REVIEW, &review_key(old, item.kind, item.key))
                .is_some_and(|review| is_review_of(&review.value, &item.entry.value)),
        };
        let carried = || {
            let value = item.new_value.as_ref().unwrap_or(&item.entry.value);
            let there = item
                .new_key
                .as_ref()
                .and_then(|key| set.get(item.kind, key));
            there.is_some_and(|there| same_value(item.kind, &there.value, value))
        };
        let holds = match item.outcome {
            // The new build's own entry may have changed since.
            _ if item.reviewed => review(),
            Outcome::Carried | Outcome::AlreadyThere => carried(),
            Outcome::Check => carried() && review(),
            Outcome::NotCarried => review(),
        };
        ensure!(
            holds,
            "the new build's annotations do not hold what the carry wrote for {} {}: another writer changed them, or the carry is wrong. Look at the last revision before you rely on it",
            item.kind,
            item.key
        );
    }
    for (key, value) in forwarded {
        ensure!(
            set.get(REVIEW, key)
                .is_some_and(|review| same_review(&review.value, value)),
            "the new build's annotations lack the review entry {key} of the old build's"
        );
    }
    Ok(())
}

fn report(
    reply: &mut Value,
    builds: &Builds<'_, '_>,
    old_set: &AnnotationSet,
    items: &[Item<'_>],
    request: &Request,
) -> Result<()> {
    let mut kinds: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut total: BTreeMap<&str, usize> = Outcome::ALL
        .into_iter()
        .map(|outcome| (outcome.as_str(), 0))
        .collect();
    let mut reasons: BTreeMap<&str, BTreeMap<&str, usize>> = BTreeMap::new();
    let mut levels = BTreeMap::from([(LIKELY, 0), (CHECK, 0)]);
    for item in items {
        if item.outcome == Outcome::Check {
            *levels.entry(item.level()).or_default() += 1;
        }
        let outcome = item.outcome.as_str();
        *total.entry(outcome).or_default() += 1;
        *kinds
            .entry(item.kind)
            .or_default()
            .entry(outcome)
            .or_default() += 1;
        if !item.reason.is_empty() {
            *reasons
                .entry(outcome)
                .or_default()
                .entry(&item.reason)
                .or_default() += 1;
        }
    }
    let records = old_set
        .kinds()
        .filter(|(kind, _)| matches!(*kind, REVIEW | ORIGIN))
        .map(|(_, count)| count)
        .sum::<usize>();
    let accounted = total.values().sum::<usize>() + records;
    ensure!(
        accounted == old_set.len(),
        "the carry accounts for {accounted} of the old build's {} annotations",
        old_set.len()
    );
    reply["old"] = json!({ "binary_id": builds.old.binary_id, "revision": old_set.revision() });
    reply["new"] = json!({ "binary_id": builds.new.binary_id });
    reply["diff_id"] = json!(builds.carrier.diff_id());
    let mut counts = json!(total);
    counts["old_entries"] = json!(old_set.len());
    if records != 0 {
        counts["records_of_earlier_carries"] = json!(records);
    }
    reply["counts"] = counts;
    reply["check_levels"] = json!(levels);
    if levels[LIKELY] != 0 {
        reply["level_texts"] = json!(BTreeMap::from(LEVELS));
    }
    reply["by_kind"] = json!(kinds);
    reply["reasons"] = json!(reasons);
    if !builds.carrier.causes().is_empty() {
        reply["diff_partial"] = json!(builds.carrier.causes());
    }
    let rows: Vec<&Item<'_>> = items
        .iter()
        .filter(|item| match request.list {
            Some(list) => item.outcome == list,
            None => matches!(item.outcome, Outcome::Check | Outcome::NotCarried),
        })
        .filter(|item| {
            let is = |wanted: &Option<String>, given: &str| {
                wanted.as_deref().is_none_or(|wanted| wanted == given)
            };
            is(&request.reason, &item.reason) && is(&request.kind, item.kind)
        })
        .collect();
    reply["list"] = json!(
        request
            .list
            .map_or("check_and_not_carried", Outcome::as_str)
    );
    reply["total"] = json!(rows.len());
    reply["offset"] = json!(request.offset);
    let page: Vec<Value> = rows
        .iter()
        .skip(request.offset)
        .take(request.limit)
        .map(|item| {
            let mut row = item.row();
            if request.list.is_none() {
                row["outcome"] = json!(item.outcome.as_str());
            }
            row
        })
        .collect();
    let next = request.offset + page.len();
    reply["rows"] = json!(page);
    reply["next_offset"] = if next < rows.len() && !page.is_empty() {
        json!(next)
    } else {
        Value::Null
    };
    let present: Map<String, Value> = REASONS
        .iter()
        .filter(|(reason, _)| {
            let is = |item: &Item<'_>| item.reason == *reason || item.also == Some(*reason);
            items.iter().any(is)
        })
        .map(|(reason, text)| ((*reason).to_owned(), json!(text)))
        .collect();
    if !present.is_empty() {
        reply["reason_texts"] = Value::Object(present);
    }
    Ok(())
}

/// What each reason says.
pub(super) const REASONS: &[(&str, &str)] = &[
    (
        "function_changed",
        "the function's code differs in the new build",
    ),
    (
        "same_code_unproven",
        "the function's instructions are the same; some of what they refer to is not proven the same",
    ),
    (
        STRUCTURE_PROVES_IT,
        "the function's code is the same, and what it refers to, its callers or its place tell it from every other function, but it has no name of its own in both builds",
    ),
    (
        ONLY_NAMES_AGREE,
        "the function's code is the same and both builds give it the same name, but one that another function can get: that of a static function, or one the compiler numbers (a lambda, a type without a name, a copy), or one that holds more than names and types, such as a value or a length (an enumerator is written as its number)",
    ),
    (
        MARKED_PROVE_IT,
        "the function's code and what it refers to are the same and tell it from every other function, but some of what proves this are functions that are marked themselves",
    ),
    (
        "code_not_unique",
        "several functions have this code, and only the order in the image tells which is which",
    ),
    (
        "other_callers",
        "the code is the same, but the callers do not show it to be the same function: none that is told from all others calls both, or some call or take the address of one of them alone",
    ),
    (
        "only_numbers_differ",
        "the code is the same and no other function has it, but that is no proof: where a member, a size or a constant moved, one function gets the code another one had, and nothing the function refers to, no caller and no place tells it from those",
    ),
    (
        "enters_changed_code",
        "the function enters code of another function, which changed",
    ),
    (
        "part_of_function",
        "the address is a part of another function (a cold block)",
    ),
    (
        "weak_match",
        "only the place in the image, a caller or likeness suggests the new function",
    ),
    (
        "ambiguous_match",
        "several new functions match equally well",
    ),
    ("no_match", "no new function matches: it may be gone"),
    (
        "no_function",
        "no function of the old build starts at the address",
    ),
    (
        "not_in_a_function",
        "the address is in no function of the old build",
    ),
    (
        "instruction_not_found",
        "the instruction at the address has no place in the new function that is proven the same",
    ),
    (
        "variable_not_found",
        "the new pseudocode does not print the variable in the same places",
    ),
    (
        "variable_not_pinned",
        "the entry does not say which pseudocode it names a variable of",
    ),
    (
        "variable_of_another_text",
        "the entry names a variable of pseudocode this zword does not print",
    ),
    (
        "no_pseudocode",
        "one of the two functions has no pseudocode",
    ),
    (
        "shifted_members",
        "functions that use the type read its members at other offsets in the new build",
    ),
    (
        "uses_shifted_type",
        "it uses a type whose members seem to have moved (types)",
    ),
    (
        "uses_conflicting_type",
        "it uses a type the new build defines another way (types)",
    ),
    (
        USES_PROVE_IT,
        "the functions with the same instructions in both builds that read or write the address, or go through it, all say that it is there, and no matched function that changed uses another place instead (uses.changed_functions; not_readable counts those that do not show it); but it has no name of its own in both builds",
    ),
    (
        NAME_WITHOUT_USE,
        "both builds give the object there the same name of its own, but no function that is matched reads or writes it there",
    ),
    (
        SIZE_NOT_SHOWN,
        "both builds give the object there the same name of its own, but the files do not say how large it is, so the type may be of another size now",
    ),
    (
        CLASS_PROVES_IT,
        "it is the only virtual table of the class of the same name in both builds, with as many slots, and no function in a slot is matched to one that is not in that slot",
    ),
    (
        "uses_disagree",
        "the functions matched in both builds do not agree where it is, or use one place for this one and another (candidates), or one that changed uses another place (uses.changed_functions.elsewhere): it may have been split, joined or exchanged",
    ),
    (
        "order_changed",
        "the functions that use it agree, but it changed places with the one beside it: two functions may have exchanged their variables",
    ),
    (
        "used_by_marked_functions",
        "only functions that need a look themselves (changed or not proven) read or write it there",
    ),
    (
        "only_address_taken",
        "the matched functions take the address or add an index to it, and none reads or writes there: it may be the end of the object before it",
    ),
    (
        "global_changed",
        "the object there has another size, was constant and is not or the other way round, or is another text",
    ),
    (
        "class_table_changed",
        "the virtual tables of the class differ in bases or slots, it has several or none in one build, a function in a slot is matched to one that is not in that slot, or the name of the class does not tell it from others",
    ),
    (
        "no_use",
        "no function that is matched in both builds with the same instructions uses the address",
    ),
    (
        "call_target_not_carried",
        "the call has its place, but the function it goes to has none in the new build (target)",
    ),
    (
        "call_target_moved_in_table",
        "the function the call goes to stands in other slots of the virtual tables in the new build, and the call may go through its slot",
    ),
    // Written by an earlier version.
    ("global", "data addresses were not matched between builds"),
    (
        "from_debug_file",
        "read from the old build's debug file: load the new build's own",
    ),
    (
        "about_the_old_binary",
        "a record about the old binary's own files",
    ),
    (
        "patch",
        "a patch holds addresses and bytes of the old binary",
    ),
    (
        "unknown_kind",
        "zword does not know what the entry's key refers to",
    ),
    ("unknown_key", "the entry's key is not one zword writes"),
    (
        "conflict",
        "the new build has another value there, which is kept",
    ),
    (
        "name_used_elsewhere",
        "the new build has this name at another address",
    ),
    (
        NOT_CHECKED,
        "an earlier carry left the entry for a check in the old build, and that check is still open",
    ),
    (
        "text_names_an_old_address",
        "the text names an address of the old image",
    ),
];
