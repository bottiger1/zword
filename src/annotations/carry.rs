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
//! time it had. A [`REVIEW`] entry marks what needs a check, and an
//! [`ORIGIN`] entry records the build the revision came from.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result, ensure};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

use super::{
    ADDRESS_COMMENT, AnnotationSet, Applied, Edit, Entry, FUNCTION_COMMENT, FUNCTION_NAME,
    GLOBAL_NAME, NOTE, Source, TAG, VARIABLE_NAME, VTABLE_SIZE, WriteOptions, address_key, load,
    parse_address_key, tools,
};
use crate::{
    bindiff::carry::{Carrier, Counterpart},
    image::Image,
    interop,
    onecall::{Session, hex},
    patch,
    types::store as types,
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

pub const DEFAULT_LIMIT: usize = 64;
pub const MAX_LIMIT: usize = 256;
/// Bytes of an old value a review entry repeats; a longer one is given by
/// its digest and stays in the old build's set.
const MAX_REVIEWED_VALUE: usize = 48 * 1024;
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
    /// The value the new build has instead (a conflict).
    kept: Option<Value>,
    /// Whether an earlier carry left a [`REVIEW`] entry of it.
    reviewed: bool,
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
            kept: None,
            reviewed: false,
        }
    }

    fn leave(&mut self, reason: &str) {
        self.outcome = Outcome::NotCarried;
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
        self.reason = reason.to_owned();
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
        self.describe(&mut row);
        row
    }

    fn describe(&self, row: &mut Value) {
        if let Some(address) = self.address() {
            row["old_address"] = json!(hex(address));
        }
        if let Some(key) = &self.new_key {
            row["new_key"] = json!(key);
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
        if let Some(kept) = &self.kept {
            row["kept_value"] = kept.clone();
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

fn review_value(old: &str, item: &Item<'_>) -> Value {
    let mut out = json!({
        "state": "open",
        "reason": item.reason,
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

    /// Place a name or type of a variable: only in a function that is the
    /// same instructions in both builds, where the new pseudocode prints the
    /// variable in every place the old one does. `Err` is the reply of a
    /// decompilation that is not ready.
    fn place_variable(&mut self, item: &mut Item<'_>) -> Result<std::result::Result<(), Value>> {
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
        let Some(pin) = item.entry.value.get("pin").and_then(Value::as_str) else {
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
        if old_text.artifact != pin {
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
    /// at `address`: by an annotation, or by its own symbols.
    fn used_elsewhere(&self, set: &AnnotationSet, name: &str, address: u64) -> Option<u64> {
        if let Some((other, function)) = set.named(name)
            && (other != address || !function)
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
    let unchecked: std::collections::HashSet<(&str, &str)> = old_set
        .kind(REVIEW)
        .filter(|(_, entry)| entry.value["state"] == "open" && entry.value["carried"] == true)
        .filter_map(|(_, entry)| {
            let text = |name: &str| entry.value.get(name).and_then(Value::as_str);
            Some((text("kind")?, text("new_key")?))
        })
        .collect();
    for (kind, key, entry) in old_set.iter() {
        if matches!(kind, REVIEW | ORIGIN) {
            continue;
        }
        let mut item = Item::new(kind, key, entry);
        let from_debug_file = kind.starts_with("type.")
            && (matches!(kind, types::PUBLIC | types::ENUM_PART)
                || types::unpack(&entry.value)["source"] == types::DEBUG_INFO);
        match (kind, parse_address_key(key)) {
            _ if from_debug_file => item.leave("from_debug_file"),
            (
                FUNCTION_NAME | FUNCTION_COMMENT | types::SIGNATURE | interop::PROTOTYPE,
                Some(address),
            ) => builds.place_function(&mut item, address),
            (ADDRESS_COMMENT, Some(address)) => builds.place_instruction(&mut item, address),
            (VARIABLE_NAME | types::VARIABLE, _) => {
                if let Err(reply) = builds.place_variable(&mut item)? {
                    return Ok(Err(reply));
                }
            }
            (GLOBAL_NAME | VTABLE_SIZE | types::GLOBAL | interop::DATA_TYPE, _) => {
                item.leave("global");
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
        if item.outcome == Outcome::Carried {
            if unchecked.contains(&(kind, key)) {
                item.outcome = Outcome::Check;
                "not_checked_in_the_old_build".clone_into(&mut item.reason);
            } else if matches!(kind, FUNCTION_COMMENT | ADDRESS_COMMENT | NOTE)
                && let Some(text) = entry.value.as_str()
                && names_address(text, builds.images[0])
            {
                item.outcome = Outcome::Check;
                "text_names_an_old_address".clone_into(&mut item.reason);
            }
        }
        items.push(item);
    }
    Ok(Ok(items))
}

/// Compare what is to be carried with what the new build has: that is kept.
fn settle(builds: &Builds<'_, '_>, items: &mut [Item<'_>], new_set: &AnnotationSet) {
    let old = builds.old.binary_id;
    for item in items {
        if let Some(review) = new_set.get(REVIEW, &review_key(old, item.kind, item.key))
            && is_review_of(&review.value, &item.entry.value)
        {
            // An earlier carry settled it, and what was done about it since
            // stays.
            item.reviewed = true;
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
        if let Some(known) = new_set.get(item.kind, &key) {
            if same_value(item.kind, &known.value, value) {
                item.outcome = Outcome::AlreadyThere;
                item.reason.clear();
            } else {
                item.kept = Some(known.value.clone());
                item.leave("conflict");
            }
        } else if item.kind == FUNCTION_NAME
            && let (Some(name), Some(address)) = (value.as_str(), parse_address_key(&key))
            && let Some(other) = builds.used_elsewhere(new_set, name, address)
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
    settle(&builds, &mut items, &new_set);
    let edits = edits(old.binary_id, &old_set, &items);
    let mut reply = if request.dry_run {
        json!({ "status": "dry_run", "revision": new_set.revision() })
    } else {
        let author = format!("carry:{}", &old.binary_id[..16]);
        let options = WriteOptions {
            by: Source::Agent,
            author: Some(&author),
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
        check_written(new, old.binary_id, &items)?;
    }
    report(&mut reply, &builds, &old_set, &items, request)?;
    Ok(reply)
}

/// The edits that carry `items`, none where all of it is in place.
fn edits(old: &str, old_set: &AnnotationSet, items: &[Item<'_>]) -> Vec<Edit> {
    let mut edits = Vec::new();
    for item in items.iter().filter(|item| !item.reviewed) {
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
        if item.outcome == Outcome::Check {
            edits.push(Edit::set(
                REVIEW,
                review_key(old, item.kind, item.key),
                review_value(old, item),
            ));
        }
    }
    if !edits.is_empty() {
        edits.push(Edit::set(
            ORIGIN,
            old,
            json!({ "old_revision": old_set.revision() }),
        ));
    }
    edits
}

/// Read the new set back: what the reply says was carried is there.
fn check_written(new: &Session<'_>, old: &str, items: &[Item<'_>]) -> Result<()> {
    let set = load(new.root, new.binary_id)?;
    for item in items {
        let review = || set.get(REVIEW, &review_key(old, item.kind, item.key));
        let carried = || {
            let value = item.new_value.as_ref().unwrap_or(&item.entry.value);
            let there = item
                .new_key
                .as_ref()
                .and_then(|key| set.get(item.kind, key));
            there.is_some_and(|there| same_value(item.kind, &there.value, value))
        };
        let holds = match item.outcome {
            _ if item.reviewed => review().is_some(),
            Outcome::Carried | Outcome::AlreadyThere => carried(),
            Outcome::Check => carried() && review().is_some(),
            Outcome::NotCarried => true,
        };
        ensure!(
            holds,
            "the new build's annotations do not hold what the carry wrote for {} {}: another writer changed them, or the carry is wrong. Look at the last revision before you rely on it",
            item.kind,
            item.key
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
    for item in items {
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
        .filter(|(reason, _)| items.iter().any(|item| item.reason == *reason))
        .map(|(reason, text)| ((*reason).to_owned(), json!(text)))
        .collect();
    if !present.is_empty() {
        reply["reason_texts"] = Value::Object(present);
    }
    Ok(())
}

/// What each reason says.
const REASONS: &[(&str, &str)] = &[
    (
        "function_changed",
        "the function's code differs in the new build",
    ),
    (
        "same_code_unproven",
        "the function's instructions are the same; some of what they refer to is not proven the same",
    ),
    (
        "code_not_unique",
        "several functions have this code, and only the order in the image tells which is which",
    ),
    (
        "other_callers",
        "the code is the same, but no caller of the old function is matched with a caller of the new one",
    ),
    (
        "only_numbers_differ",
        "another function may be the same code but for its numbers (a member's offset, a size, a constant), and an inserted member makes one the other",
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
    ("global", "data addresses are not matched between builds"),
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
        "not_checked_in_the_old_build",
        "an earlier carry left the entry for a check in the old build, and that check is still open",
    ),
    (
        "text_names_an_old_address",
        "the text names an address of the old image",
    ),
];
