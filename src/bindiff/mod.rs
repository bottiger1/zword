//! Comparing two builds of one binary (patch diffing).
//!
//! One call names two binaries, old and new, of one format and
//! architecture. The call prepares what is missing within its budget: the
//! two function indexes, the position-independent features of every
//! function ([`features`]), and the match ([`matcher`]), which is saved as
//! one durable result ([`result`]). Later calls and other clients only read
//! that result, page through it, and ask for the detail of one pair
//! ([`detail`]).
//!
//! Observed: the bytes of both bodies, names from symbol, export and import
//! tables, string bytes. Inferred: function starts and extents, every
//! match, similarity and classification, and the pseudocode.

mod address_reads;
mod align;
pub(crate) mod carry;
mod class_tables;
mod contents;
pub(crate) mod detail;
mod edits;
mod exceptions;
pub(crate) use exceptions::type_name;
mod facts;
mod features;
mod globals;
mod index_bounds;
mod listed_name;
mod matcher;
mod one_sided;
mod operands;
mod own_name;
mod places;
mod proof;
mod result;
mod runtime;
mod shifts;
mod slots;
mod source_pointers;
mod texts;
mod weak;

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Result, ensure};
use serde_json::{Value, json};

use crate::{
    function_index::{FunctionIndex, IndexStatus, NameQuery},
    image::Image,
    onecall::{self, Session, Subject, hex},
};

use features::{BuildOutcome, Features, Isa, Stored};
use matcher::{Pair, basis, change, observed_name, source, unproven};
use result::{Diff, SideHeader};

pub const DEFAULT_LIMIT: usize = 32;
pub const MAX_LIMIT: usize = 256;
pub const DEFAULT_LINE_LIMIT: usize = 64;
const SUMMARY_ROWS: usize = 10;
const MAX_NAME_BYTES: usize = 256;
const MAX_FILTER_BYTES: usize = 512;
/// Names one except_names filter may hold.
const MAX_EXCEPT_NAMES: usize = 1_000_000;

/// What a diff call answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum View {
    #[default]
    Summary,
    Changed,
    SameCode,
    Identical,
    Added,
    Removed,
    Unmatched,
    Pair,
    Shifts,
    Edits,
}

impl std::str::FromStr for View {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        Ok(match text {
            "summary" => Self::Summary,
            "changed" => Self::Changed,
            "same_code" => Self::SameCode,
            "identical" => Self::Identical,
            "added" => Self::Added,
            "removed" => Self::Removed,
            "unmatched" => Self::Unmatched,
            "pair" => Self::Pair,
            "shifts" => Self::Shifts,
            "edits" => Self::Edits,
            _ => anyhow::bail!(
                "view must be summary, changed, same_code, identical, added, removed, unmatched, pair, shifts or edits"
            ),
        })
    }
}

impl View {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Summary => "summary",
            Self::Changed => "changed",
            Self::SameCode => "same_code",
            Self::Identical => "identical",
            Self::Added => "added",
            Self::Removed => "removed",
            Self::Unmatched => "unmatched",
            Self::Pair => "pair",
            Self::Shifts => "shifts",
            Self::Edits => "edits",
        }
    }
}

/// Which build an address or a function name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Which {
    #[default]
    Old,
    New,
}

impl std::str::FromStr for Which {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        match text {
            "old" => Ok(Self::Old),
            "new" => Ok(Self::New),
            _ => anyhow::bail!("side must be old or new"),
        }
    }
}

/// One diff call.
#[derive(Debug, Clone)]
pub struct Request {
    pub view: View,
    /// For `pair`: a function of the build `side` names.
    pub function: Option<Subject>,
    /// The build `function`, `from` and `to` refer to. Defaults to old,
    /// and to new for the `added` view.
    pub side: Option<Which>,
    /// Keep rows whose name on either side contains this text, ignoring
    /// case.
    pub name_contains: Option<String>,
    /// Keep rows whose address on `side` is at or above this.
    pub from: Option<u64>,
    /// Keep rows whose address on `side` is below this.
    pub to: Option<u64>,
    pub offset: usize,
    pub limit: Option<usize>,
    /// In the pair view, diff the pseudocode line by line, unaligned.
    pub raw_lines: bool,
    /// False to match without names, as for stripped builds.
    pub use_names: bool,
    pub detail: onecall::Detail,
    /// Keep only rows whose function also differs in this other diff (by
    /// its diff_id): changed, added, removed or unmatched there. The two
    /// diffs must share a build.
    pub also_changed_in: Option<String>,
    /// Leave out rows whose function differs in this other diff (by its
    /// diff_id), for example a recorded residue: our rebuild against the
    /// shipped build. The two diffs must share a build.
    pub except_changed_in: Option<String>,
    /// With `except_changed_in`: leave a row out only when its function
    /// changed the same way there, its counterpart in that diff's other
    /// build having the same code as its counterpart here (see
    /// [`matcher::CodeKeys::key`]). A change shown different, or not shown the
    /// same, stays.
    pub except_same_change: bool,
    /// With `except_same_change`: leave out the changed pairs whose change
    /// that diff's other build has already (see [`facts`]).
    pub except_already_there: bool,
    /// For the changed view: only the pairs that use named data which holds
    /// something else in the new build's file.
    pub changed_data: bool,
    /// Leave out the changed pairs of which nothing differs but how names of
    /// the C++ runtime are bound (`runtime_binding`).
    pub except_runtime_binding: bool,
    /// List the functions of the C++ runtime and the import thunks of the
    /// added and removed views, which are only counted otherwise.
    pub show_runtime: bool,
    /// Leave out the changed pairs that would be of `runtime_binding` but
    /// for something of them that is not proven the same
    /// (`runtime_binding_unproven`).
    pub except_runtime_binding_unproven: bool,
    /// Leave out rows whose name on either side is one of these, for
    /// example names recorded from an earlier diff with `names`. `None`
    /// is no name filter; a list, even an empty one, is a filter the
    /// reply states.
    pub except_names: Option<Vec<String>>,
    /// Lines of the names file that are notes (`#`), which name nothing.
    pub except_names_notes: usize,
    /// Add `names`: the names of every row of the view (all pages), to
    /// record them.
    pub names: bool,
    /// Give each function of a row its name demangled, beside the name,
    /// where it demangles.
    pub demangle: bool,
}

impl Default for Request {
    fn default() -> Self {
        Self {
            view: View::Summary,
            function: None,
            side: None,
            name_contains: None,
            from: None,
            to: None,
            offset: 0,
            limit: None,
            use_names: true,
            raw_lines: false,
            detail: onecall::Detail::Brief,
            also_changed_in: None,
            except_changed_in: None,
            except_same_change: false,
            except_already_there: false,
            changed_data: false,
            except_runtime_binding: false,
            show_runtime: false,
            except_runtime_binding_unproven: false,
            except_names: None,
            except_names_notes: 0,
            names: false,
            demangle: false,
        }
    }
}

/// The functions of one build that differ in another diff that shares
/// that build: by ordinal in this diff's `side`.
struct Differs {
    side: Which,
    /// The side of the other diff that is this diff's `side`.
    other_side: Which,
    ordinals: HashSet<u32>,
    /// The assumptions some function is in the set as changed the same
    /// way only on, as key qualifiers (see [`matcher::assumptions`]).
    assumes: u8,
}

impl Differs {
    /// The functions of `this` diff's builds that differ in `other`, which
    /// shares one of its builds (the same function index); `None` when it
    /// shares none.
    fn of(this: &Diff, other: &Diff) -> Option<Self> {
        let sides = [
            (Which::New, &this.header.new),
            (Which::Old, &this.header.old),
        ];
        let others = [
            (Which::New, &other.header.new),
            (Which::Old, &other.header.old),
        ];
        for (side, header) in sides {
            for (other_side, other_header) in others {
                if header.function_index_id != other_header.function_index_id
                    || header.binary_id != other_header.binary_id
                {
                    continue;
                }
                let on = |pair: &Pair| match other_side {
                    Which::Old => pair.old,
                    Which::New => pair.new,
                };
                let mut ordinals: HashSet<u32> = other
                    .pairs
                    .iter()
                    .filter(|pair| !pair.identical && !pair.same_code)
                    .map(on)
                    .collect();
                ordinals.extend(match other_side {
                    Which::Old => &other.removed,
                    Which::New => &other.added,
                });
                for (olds, news) in &other.groups {
                    ordinals.extend(match other_side {
                        Which::Old => olds,
                        Which::New => news,
                    });
                }
                return Some(Self {
                    side,
                    other_side,
                    ordinals,
                    assumes: 0,
                });
            }
        }
        None
    }

    /// Keep only the functions that differ the same way in both diffs: the
    /// function of the shared build is paired in each, and its two
    /// counterparts (`here` resolves this diff's other build, `there` the
    /// other diff's) have the same code by [`matcher::CodeKeys::key`]. A change
    /// that cannot be shown the same is not in the set.
    fn same_change(
        mut self,
        this: &Diff,
        other: &Diff,
        here: &matcher::Resolver<'_>,
        there: &matcher::Resolver<'_>,
    ) -> Self {
        let side_of = |pair: &Pair, side: Which| match side {
            Which::Old => (pair.old, pair.new),
            Which::New => (pair.new, pair.old),
        };
        let counterpart: HashMap<u32, u32> = other
            .pairs
            .iter()
            .filter(|pair| !pair.identical && !pair.same_code)
            .map(|pair| side_of(pair, self.other_side))
            .collect();
        let (here, there) = (matcher::CodeKeys::new(here), matcher::CodeKeys::new(there));
        let mut same = HashSet::new();
        for pair in &this.pairs {
            let (shared, mine) = side_of(pair, self.side);
            if let Some(theirs) = counterpart.get(&shared)
                && self.ordinals.contains(&shared)
                && let Some(key) = here.key(mine)
                && there.key(*theirs) == Some(key)
            {
                same.insert(shared);
                self.assumes |= here.assumed() | there.assumed();
            }
        }
        self.ordinals = same;
        self
    }

    /// Whether the function at `ordinal` of this diff's `side` differs.
    fn contains(&self, side: Which, ordinal: u32) -> Option<bool> {
        (side == self.side).then(|| self.ordinals.contains(&ordinal))
    }
}

/// The third build of a request with `except_same_change`: the one that
/// other diff compares the shared build with.
struct Third {
    header: SideHeader,
    /// The side of this diff the two share.
    shared: Which,
    /// The third build's function by the shared build's.
    counterpart: HashMap<u32, u32>,
    index: Arc<FunctionIndex>,
    features: Features,
}

/// The function of `other`'s other build that each of its `side` is paired
/// with, parts aside.
fn counterparts(other: &Diff, side: Which) -> HashMap<u32, u32> {
    other
        .pairs
        .iter()
        .filter(|pair| !pair.part)
        .map(|pair| match side {
            Which::Old => (pair.old, pair.new),
            Which::New => (pair.new, pair.old),
        })
        .collect()
}

/// Which functions of the third build are proven to have the code of the
/// build with the changes: what the diff of these two, if it was run, says.
struct Proof<'a> {
    diff: Option<Diff>,
    /// The side of that diff the third build is.
    third: Which,
    /// The pair of each function of the third build, parts too.
    pairs: HashMap<u32, usize>,
    third_index: &'a FunctionIndex,
    features: [&'a Features; 2],
}

impl<'a> Proof<'a> {
    fn new(
        root: &std::path::Path,
        third: (&SideHeader, &'a FunctionIndex, &'a Features),
        changed: (&SideHeader, &'a Features),
    ) -> Result<Self> {
        let mut found = None;
        for side in [Which::Old, Which::New] {
            for use_names in [true, false] {
                let id = match side {
                    Which::Old => result::diff_id(third.0, changed.0, use_names),
                    Which::New => result::diff_id(changed.0, third.0, use_names),
                };
                if found.is_none() {
                    found = result::load(root, &id)?.map(|diff| (diff, side));
                }
            }
        }
        let (diff, side) = match found {
            Some((diff, side)) => (Some(diff), side),
            None => (None, Which::Old),
        };
        let pairs = diff.iter().flat_map(|diff| diff.pairs.iter().enumerate());
        let pairs = pairs
            .map(|(at, pair)| match side {
                Which::Old => (pair.old, at),
                Which::New => (pair.new, at),
            })
            .collect();
        Ok(Self {
            diff,
            third: side,
            pairs,
            third_index: third.1,
            features: [third.2, changed.1],
        })
    }

    /// Whether the third build's function is proven to be `changed`: that
    /// pair, and those of the parts split off it and of the handlers its
    /// exception table names, are identical on no assumption. `Err` says
    /// what is missing.
    fn holds(&self, third: u32, changed: u32) -> Result<(), String> {
        const MAX_PIECES: usize = 256;
        let Some(diff) = &self.diff else {
            return Err(
                "the third build was not compared with the build that has the change: run the diff of the two, then this one again".to_owned(),
            );
        };
        let unproven = |why: &str, piece: usize| {
            let of = if piece == 0 {
                "in the diff of the third build and the build with the change, the function"
            } else {
                "in the diff of the third build and the build with the change, a part or an exception handler of the function"
            };
            Err(format!("{of} {why}"))
        };
        let mut pieces = vec![(third, changed)];
        let mut at = 0;
        while let Some(&(one, other)) = pieces.get(at) {
            let pair = self.pairs.get(&one).map(|pair| &diff.pairs[*pair]);
            let theirs = |pair: &Pair| match self.third {
                Which::Old => pair.new,
                Which::New => pair.old,
            };
            let Some(pair) = pair.filter(|pair| theirs(pair) == other) else {
                return unproven("is not paired with it", at);
            };
            if pair.same_code {
                let kinds = unproven::names(pair.unproven).join(", ");
                return unproven(
                    &format!("has the same instructions, and not proven the same: {kinds}"),
                    at,
                );
            }
            if !pair.identical {
                let kinds = pair.kinds().join(", ");
                return unproven(&format!("differs: {kinds}"), at);
            }
            if pair.enters_changed {
                return unproven("may enter code of another function that differs", at);
            }
            // That data may be written ([`matcher::WRITABLE`]) is none: the
            // code that writes it is compared on its own.
            if pair.assumes & matcher::ASSUMPTIONS != 0 {
                let on = matcher::assumptions(pair.assumes).join(", ");
                return unproven(&format!("is the same on an assumption only: {on}"), at);
            }
            let ordinals = [one, other];
            let tables = [0, 1].map(|side| self.features[side].exceptions_of(ordinals[side]));
            let named = [0, 1].map(|side| self.features[side].exception_targets_of(ordinals[side]));
            let compared =
                |features: &&Features| features.header.coverage.exception_tables_compared;
            if tables.iter().any(|table| table.unread)
                || !self.features.iter().all(compared)
                || named[0].len() != named[1].len()
            {
                return unproven("has an exception table that was not compared", at);
            }
            let mut more: Vec<(u32, u32)> = named[0]
                .iter()
                .copied()
                .zip(named[1].iter().copied())
                .collect();
            let function = &self.features[0].functions[one as usize];
            for reference in self.features[0].references_of(function) {
                let part = self
                    .third_index
                    .at_entry(reference.target)
                    .map(|function| function.ordinal as u32)
                    .and_then(|ordinal| Some((ordinal, &diff.pairs[*self.pairs.get(&ordinal)?])))
                    .filter(|(_, pair)| pair.part);
                more.extend(part.map(|(ordinal, pair)| (ordinal, theirs(pair))));
            }
            for piece in more {
                if !pieces.contains(&piece) {
                    pieces.push(piece);
                }
            }
            if pieces.len() > MAX_PIECES {
                return unproven("has more pieces than are followed", at);
            }
            at += 1;
        }
        Ok(())
    }
}

/// One build of this diff: its session, index and features.
type Here<'a, 's> = (&'a Session<'s>, &'a FunctionIndex, &'a Features);

/// `side` as [`facts`] reads it, compared with `other`; `None` where its
/// image cannot be read for it.
fn build_of<'a>(
    side: Here<'a, '_>,
    other: (&Features, &FunctionIndex),
) -> Result<Option<facts::Build<'a>>> {
    let Ok((snapshot, image)) = side.0.image()? else {
        return Ok(None);
    };
    let data = crate::tables::Data::new(side.0.root, snapshot, image, side.1);
    Ok(data.map(|data| facts::Build::new(side.1, side.2, image.clone(), data, other)))
}

/// Both builds as [`facts`] reads them, compared with each other.
fn builds_of<'a>(sides: [Here<'a, '_>; 2]) -> Result<Option<[facts::Build<'a>; 2]>> {
    let [old, new] = sides;
    let both = (
        build_of(old, (new.2, new.1))?,
        build_of(new, (old.2, old.1))?,
    );
    Ok(match both {
        (Some(old), Some(new)) => Some([old, new]),
        _ => None,
    })
}

impl Third {
    /// The three builds as [`facts`] reads them; `None` where one of the
    /// images cannot be read for it.
    fn there<'a>(
        &'a self,
        diff: &Diff,
        old: Here<'a, '_>,
        new: Here<'a, '_>,
    ) -> Result<Option<There<'a>>> {
        let (shared, changed) = match self.shared {
            Which::Old => (old, new),
            Which::New => (new, old),
        };
        let own = |side| build_of(side, (&self.features, &*self.index));
        let Ok(snapshot) = crate::store::open_snapshot(old.0.root, &self.header.binary_id) else {
            return Ok(None);
        };
        let Ok(crate::lookup::OpenedImage::Image(image)) =
            crate::lookup::open_image_in_store(old.0.root, &self.header.binary_id)
        else {
            return Ok(None);
        };
        let image: Arc<Image> = Arc::from(image);
        let Some(data) = crate::tables::Data::new(old.0.root, &snapshot, &image, &self.index)
        else {
            return Ok(None);
        };
        let other = (changed.2, changed.1);
        let third = facts::Build::new(&self.index, &self.features, image, data, other);
        let header = match self.shared {
            Which::Old => &diff.header.new,
            Which::New => &diff.header.old,
        };
        let proof = Proof::new(
            old.0.root,
            (&self.header, &self.index, &self.features),
            (header, changed.2),
        )?;
        let (Some(base), Some(changed)) = (own(shared)?, own(changed)?) else {
            return Ok(None);
        };
        Ok(Some(There {
            shared: self.shared,
            counterpart: &self.counterpart,
            base,
            changed,
            third,
            proof,
            told: Default::default(),
        }))
    }
}

/// Tells of a changed pair whether the third build has the change.
struct There<'a> {
    shared: Which,
    counterpart: &'a HashMap<u32, u32>,
    base: facts::Build<'a>,
    changed: facts::Build<'a>,
    third: facts::Build<'a>,
    proof: Proof<'a>,
    /// What was told, by the shared build's function.
    told: std::cell::RefCell<HashMap<u32, (facts::Status, Value)>>,
}

impl There<'_> {
    fn tell(&self, pair: &Pair, weak: bool) -> (facts::Status, Value) {
        let (shared, changed) = match self.shared {
            Which::Old => (pair.old, pair.new),
            Which::New => (pair.new, pair.old),
        };
        if let Some(known) = self.told.borrow().get(&shared) {
            return known.clone();
        }
        let not_known = |why: &str| {
            let status = facts::Status::NotKnown;
            (status, json!({ "status": status.name(), "why": why }))
        };
        let told = match self.counterpart.get(&shared) {
            None => not_known("the function has no counterpart in the third build"),
            Some(_) if weak => {
                not_known("the names do not say that the two builds' functions are one")
            }
            Some(third) => {
                if self.base.name(shared) != self.third.name(*third) {
                    not_known("its counterpart in the third build has another name")
                } else {
                    let builds = [&self.base, &self.changed, &self.third];
                    let facts = [
                        self.base.facts(shared),
                        self.changed.facts(changed),
                        self.third.facts(*third),
                    ];
                    let side = |at: usize| facts::Side {
                        build: builds[at],
                        facts: &facts[at],
                    };
                    let (status, mut told) = facts::compare(
                        [side(0), side(1), side(2)],
                        &self.proof.holds(*third, changed),
                    );
                    told["function"] = function_ref(self.third.index, *third, false);
                    (status, told)
                }
            }
        };
        self.told.borrow_mut().insert(shared, told.clone());
        told
    }
}

/// The filters that relate a diff to other diffs and recorded names.
#[derive(Default)]
struct Against {
    also: Option<Differs>,
    except: Option<Differs>,
    names: HashSet<String>,
    /// Leave out the pairs that differ in a runtime binding alone.
    runtime: bool,
    runtime_unproven: bool,
}

const INFERRED: [&str; 4] = [
    "function starts and extents (from each build's function index)",
    "every match, its basis, confidence and similarity",
    "the identical, changed, added, removed and ambiguous classification",
    "pseudocode",
];

const OBSERVED: &str = "The code bytes of both builds, names from their symbol, export and \
                        import tables, and string bytes. Everything else is inferred.";

fn preparing(session: &Session<'_>, stage: &str, which: Which, fraction: f64, ms: u64) -> Value {
    json!({
        "status": "preparing",
        "retryable": true,
        "preparing": {
            "stage": stage,
            "side": match which { Which::Old => "old", Which::New => "new" },
            "stage_progress": (fraction * 1000.0).round() / 1000.0,
            "budget_ms": ms,
        },
        "retry": session.retry,
        "message": "The diff is not ready within this call's budget. What was prepared is \
                    saved. Repeat the same call to continue; it finishes in a bounded number \
                    of calls. Pass a larger budget_ms to wait longer in one call. This is not \
                    an empty result.",
    })
}

fn unsupported(message: String) -> Value {
    json!({ "status": "unsupported", "message": message })
}

/// The functions the image's unwind tables and jumps tie together: a part
/// with its owner by a PE image's chained unwind records, or as a cold part
/// of an x86-64 ELF image (a row whose rules start in a frame entered
/// elsewhere, entered by one other row only, and a row entered only by one
/// function's direct jumps: see [`crate::elf_cold_parts::Owners`]); and the
/// x86-64 ELF functions only conditional jumps enter (see
/// [`crate::elf_cold_parts::Owners::branched`]), with what the symbols say
/// of them. None for other formats or an image that does not open.
fn tied(session: &Session<'_>, index: &FunctionIndex) -> Result<matcher::Tied> {
    if index.header.format != "pe" && index.header.format != "elf" {
        return Ok(matcher::Tied::default());
    }
    Ok(match session.image()? {
        Ok((snapshot, image)) if index.header.format == "pe" => matcher::Tied {
            chained: crate::quick_refs::pe_chained_parents(snapshot, image, index),
            ..matcher::Tied::default()
        },
        Ok((_, image)) if image.info.architecture == "x86_64" => {
            let mut chained: Vec<(u32, u32)> = image
                .elf_x64_jump_owners()
                .iter()
                .filter_map(|(&part, owner)| {
                    let part = index.at_entry(part)?.ordinal as u32;
                    let owner = index.at_entry(owner.owner)?.ordinal as u32;
                    (part != owner).then_some((part, owner))
                })
                .collect();
            chained.sort_unstable();
            let branched = image
                .elf_x64_branched()
                .iter()
                .filter_map(|&start| Some(index.at_entry(start)?.ordinal as u32))
                .collect();
            matcher::Tied {
                chained,
                branched,
                split: matcher::split_names(index),
                branches: true,
                objects: image.data_objects(features::MAX_RELATIVE_RELOCATIONS),
            }
        }
        Ok((_, image)) => matcher::Tied {
            objects: image.data_objects(features::MAX_RELATIVE_RELOCATIONS),
            ..matcher::Tied::default()
        },
        Err(_) => matcher::Tied::default(),
    })
}

/// The reply when a filter's other diff names a build whose function
/// index or features are no longer in the store.
fn missing_build(label: &str) -> Value {
    json!({
        "status": "unsupported",
        "message": format!(
            "{label} with except_same_change compares code with that diff's other build, whose function index or features are not in the store. Run that diff again."
        ),
    })
}

/// The image of a session, or the unsupported reply.
fn image_of(session: &Session<'_>) -> Result<std::result::Result<Arc<Image>, Value>> {
    Ok(match session.image()? {
        Ok((_, image)) => Ok(image.clone()),
        Err(message) => Err(unsupported(message.clone())),
    })
}

/// The addresses of the functions the image exports; none where that is not
/// read.
fn exported_functions(session: &Session<'_>) -> HashSet<u64> {
    const MAX_EXPORTS: usize = 1 << 20;
    let Ok(Ok(image)) = image_of(session) else {
        return HashSet::new();
    };
    let read = match image.info.format.as_str() {
        "elf" => image.elf_exported_functions(MAX_EXPORTS),
        "pe" => image.pe_export_addresses(MAX_EXPORTS),
        _ => return HashSet::new(),
    };
    read.map(|(addresses, _)| addresses.into_iter().collect())
        .unwrap_or_default()
}

/// The pairs of `diff` that no name supports (see [`weak`]), by their place
/// in it.
fn weak_pairs(
    diff: &Diff,
    sessions: [&Session<'_>; 2],
    sides: [&FunctionIndex; 2],
) -> HashSet<u32> {
    let pairs = |takes: fn(&Pair, &FunctionIndex, &FunctionIndex) -> bool| {
        let pairs = diff.pairs.iter().enumerate();
        pairs
            .filter(|(_, pair)| {
                !pair.part && pair.basis != basis::NAME && takes(pair, sides[0], sides[1])
            })
            .map(|(at, _)| at as u32)
            .collect::<HashSet<u32>>()
    };
    let mut found = pairs(weak::is_weak);
    let once = pairs(weak::is_named_once);
    if !once.is_empty() {
        let exported = sessions.map(exported_functions);
        let names = sides.map(|index| {
            (0..index.name_count())
                .map(|ordinal| index.name(ordinal))
                .filter(|name| name.inferred_from.is_none())
                .map(|name| name.name)
                .collect::<HashSet<&str>>()
        });
        found.extend(once.into_iter().filter(|at| {
            weak::is_export_of_one(
                &diff.pairs[*at as usize],
                sides,
                [&exported[0], &exported[1]],
                [&names[0], &names[1]],
            )
        }));
    }
    found
}

/// The features of one build: stored, or built within the deadline.
fn features_of(
    session: &Session<'_>,
    index: &FunctionIndex,
    which: Which,
    deadline: Instant,
    ms: u64,
) -> Result<std::result::Result<Features, Value>> {
    if let Stored::Ready(features) =
        features::load(session.root, session.binary_id, index.index_id())?
    {
        return Ok(Ok(*features));
    }
    let image = match image_of(session)? {
        Ok(image) => image,
        Err(reply) => return Ok(Err(reply)),
    };
    match features::build(
        session.root,
        session.binary_id,
        &image,
        index,
        Some(deadline),
    )? {
        BuildOutcome::Ready(features) => Ok(Ok(*features)),
        BuildOutcome::Preparing(fraction) => Ok(Err(preparing(
            session,
            "diff_features",
            which,
            fraction,
            ms,
        ))),
    }
}

fn side_header(session: &Session<'_>, index: &FunctionIndex, features: &Features) -> SideHeader {
    SideHeader {
        binary_id: session.binary_id.to_owned(),
        function_index_id: index.index_id().to_owned(),
        features_id: features.id.clone(),
        format: index.header.format.clone(),
        architecture: index.header.architecture.clone(),
        functions: index.len(),
        function_index_status: if index.header.status == IndexStatus::Complete {
            "complete"
        } else {
            "partial"
        }
        .to_owned(),
        coverage: features.header.coverage.clone(),
        undecoded_executable_bytes: index.header.unexplored_bytes,
        executable_bytes: index
            .header
            .extent_coverage
            .map(|coverage| coverage.file_backed_executable_bytes),
        loader_executable_bytes: features.header.loader_executable_bytes,
    }
}

/// A warning for each build whose undecoded executable bytes, past those
/// the loader's own structures account for (headers, symbol, string, hash,
/// relocation and version tables, notes, unwind tables), are at least as
/// many as the bytes it decoded: changes in code there are in no list, so
/// few rows do not mean few changes.
fn undecoded_warnings(old: &SideHeader, new: &SideHeader) -> Vec<String> {
    let mut warnings = Vec::new();
    for (label, side) in [("old", old), ("new", new)] {
        let Some(total) = side.executable_bytes else {
            continue;
        };
        let undecoded = side.undecoded_executable_bytes.min(total);
        let decoded = total - undecoded;
        let unaccounted = undecoded.saturating_sub(side.loader_executable_bytes);
        if unaccounted != 0 && unaccounted >= decoded {
            warnings.push(format!(
                "{label}: {unaccounted} executable bytes that no loader table accounts for were \
                 not decoded as any function, against {decoded} decoded; they may be data mapped \
                 executable or code discovery did not reach, and changes in code there are in no \
                 row, so the counts can understate what changed"
            ));
        }
    }
    warnings
}

fn causes(old: &SideHeader, new: &SideHeader, work_bound: bool) -> Vec<String> {
    let mut causes = Vec::new();
    for (label, side) in [("old", old), ("new", new)] {
        if side.function_index_status != "complete" {
            causes.push(format!(
                "{label}_function_index_partial: discovery did not decode every executable byte or reached a bound; functions it missed are in neither list"
            ));
            if side.undecoded_executable_bytes != 0 {
                let of = side
                    .executable_bytes
                    .map_or_else(String::new, |total| format!(" of {total}"));
                causes.push(format!(
                    "{label}_undecoded_executable_bytes: {}{of}",
                    side.undecoded_executable_bytes
                ));
            }
        }
        let coverage = &side.coverage;
        for (count, what) in [
            (coverage.unreadable_functions, "unreadable_functions"),
            (coverage.truncated_functions, "truncated_functions"),
            (coverage.skipped_functions, "skipped_functions"),
        ] {
            if count != 0 {
                causes.push(format!("{label}_{what}: {count}"));
            }
        }
    }
    if work_bound {
        causes.push(
            "work_bound_reached: the structural matcher stopped at its round or score bound; some unmatched functions may have counterparts"
                .to_owned(),
        );
    }
    causes
}

/// A diff with what it was made from.
struct Prepared {
    old_index: Arc<FunctionIndex>,
    new_index: Arc<FunctionIndex>,
    old_features: Features,
    new_features: Features,
    isa: Isa,
    diff: Diff,
}

/// The diff of two builds, from the store or made within the budget the two
/// sessions share; the reply to give instead where it is not ready or the
/// builds are not compared.
fn prepare(
    old: &Session<'_>,
    new: &Session<'_>,
    use_names: bool,
) -> Result<std::result::Result<Box<Prepared>, Value>> {
    let started = Instant::now();
    let ms = old.budget.ms.unwrap_or(onecall::MAX_BUDGET_MS);
    let deadline = started + Duration::from_millis(ms);
    macro_rules! stage {
        ($expression:expr) => {
            match $expression? {
                Ok(value) => value,
                Err(reply) => return Ok(Err(reply)),
            }
        };
    }
    let old_index = stage!(old.functions(0, 2));
    let new_index = stage!(new.functions(1, 2));
    let (format, architecture) = (&old_index.header.format, &old_index.header.architecture);
    if format != &new_index.header.format || architecture != &new_index.header.architecture {
        return Ok(Err(unsupported(format!(
            "the two builds differ in format or architecture: old is {format} {architecture}, new is {} {}",
            new_index.header.format, new_index.header.architecture
        ))));
    }
    let Some(isa) = Isa::for_format(format, architecture) else {
        return Ok(Err(unsupported(format!(
            "the diff decodes x86-64, i386 and AArch64 code; these builds are {format} {architecture}"
        ))));
    };
    let old_features = stage!(features_of(old, &old_index, Which::Old, deadline, ms));
    if Instant::now() >= deadline
        && features::load(new.root, new.binary_id, new_index.index_id())?.is_absent()
    {
        return Ok(Err(preparing(new, "diff_features", Which::New, 0.0, ms)));
    }
    let new_features = stage!(features_of(new, &new_index, Which::New, deadline, ms));
    let old_header = side_header(old, &old_index, &old_features);
    let new_header = side_header(new, &new_index, &new_features);
    let id = result::diff_id(&old_header, &new_header, use_names);
    let diff = match result::load(old.root, &id)? {
        Some(diff) => diff,
        None => {
            let matching = Instant::now();
            let old_side = matcher::Side::new(
                &old_features,
                &old_index,
                &tied(old, &old_index)?,
                &new_features,
                &new_index,
            );
            let new_side = matcher::Side::new(
                &new_features,
                &new_index,
                &tied(new, &new_index)?,
                &old_features,
                &old_index,
            );
            let outcome = matcher::run(&old_side, &new_side, use_names);
            let header = result::Header {
                profile: result::DIFF_PROFILE.to_owned(),
                causes: causes(&old_header, &new_header, outcome.work_bound_reached),
                old: old_header,
                new: new_header,
                use_names,
                counts: result::counts(&outcome),
                rounds: outcome.rounds,
                scores: outcome.scores,
                match_ms: matching.elapsed().as_millis() as u64,
            };
            result::write(old.root, &id, header, outcome)?
        }
    };
    Ok(Ok(Box::new(Prepared {
        old_index,
        new_index,
        old_features,
        new_features,
        isa,
        diff,
    })))
}

/// Compare two builds. `old` and `new` are sessions on the two binaries;
/// their budgets are shared: the call stops preparing at the first
/// deadline.
pub fn diff(old: &Session<'_>, new: &Session<'_>, request: &Request) -> Result<Value> {
    let limit = request.limit.unwrap_or(if request.view == View::Pair {
        DEFAULT_LINE_LIMIT
    } else {
        DEFAULT_LIMIT
    });
    ensure!(
        (1..=MAX_LIMIT).contains(&limit),
        "limit must be 1..={MAX_LIMIT}"
    );
    ensure!(
        request.except_names.as_ref().map_or(0, Vec::len) <= MAX_EXCEPT_NAMES
            && request
                .except_names
                .iter()
                .flatten()
                .all(|name| !name.is_empty() && name.len() <= 4096),
        "except_names holds at most {MAX_EXCEPT_NAMES} names of 1 to 4096 bytes"
    );
    if let Some(text) = &request.name_contains {
        ensure!(
            !text.is_empty() && text.len() <= MAX_FILTER_BYTES,
            "name_contains must be 1..={MAX_FILTER_BYTES} bytes"
        );
    }
    ensure!(
        !request.except_same_change || request.except_changed_in.is_some(),
        "except_same_change refines except_changed_in, which it needs"
    );
    ensure!(
        !request.except_already_there || request.except_same_change,
        "except_already_there compares with the other build of except_changed_in, under except_same_change, which it needs"
    );
    ensure!(
        !request.changed_data || request.view == View::Changed,
        "changed_data is only used by the changed view"
    );
    ensure!(
        request.view == View::Pair || request.function.is_none(),
        "function is only used by the pair view"
    );
    ensure!(
        request.view != View::Pair || request.function.is_some(),
        "the pair view needs a function of the old or new build"
    );
    let Prepared {
        old_index,
        new_index,
        old_features,
        new_features,
        isa,
        diff,
    } = match prepare(old, new, request.use_names)? {
        Ok(prepared) => *prepared,
        Err(reply) => return Ok(reply),
    };
    let mut against = Against {
        runtime: request.except_runtime_binding,
        runtime_unproven: request.except_runtime_binding_unproven,
        names: request.except_names.iter().flatten().cloned().collect(),
        ..Against::default()
    };
    // The build `except_changed_in` compares with, and which of its functions
    // stands for each of the shared build's.
    let mut third = None;
    for (id, slot, label) in [
        (
            &request.also_changed_in,
            &mut against.also,
            "also_changed_in",
        ),
        (
            &request.except_changed_in,
            &mut against.except,
            "except_changed_in",
        ),
    ] {
        let Some(id) = id else { continue };
        if !(id.len() == 64
            && id
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f')))
        {
            return Ok(json!({
                "status": "error",
                "message": format!("{label}: a diff_id is 64 lowercase hexadecimal digits, as diff replies give it"),
            }));
        }
        let Some(other) = result::load(old.root, id)? else {
            return Ok(json!({
                "status": "not_found",
                "message": format!(
                    "{label}: no diff with this diff_id is in the store. Run that diff first; its replies give its diff_id."
                ),
            }));
        };
        let Some(differs) = Differs::of(&diff, &other) else {
            return Ok(json!({
                "status": "unsupported",
                "message": format!(
                    "{label}: that diff shares no build with this one, so its functions cannot be told apart here. Record its names (view changed with names) and pass them as except_names."
                ),
            }));
        };
        let differs = if label == "except_changed_in" && request.except_same_change {
            let flip = |side: Which| match side {
                Which::Old => Which::New,
                Which::New => Which::Old,
            };
            let theirs = match flip(differs.other_side) {
                Which::Old => &other.header.old,
                Which::New => &other.header.new,
            };
            let index = match crate::function_index::load(old.root, &theirs.binary_id)? {
                crate::function_index::Stored::Ready(index)
                    if index.index_id() == theirs.function_index_id =>
                {
                    index
                }
                _ => return Ok(missing_build(label)),
            };
            let Stored::Ready(features) =
                features::load(old.root, &theirs.binary_id, &theirs.function_index_id)?
            else {
                return Ok(missing_build(label));
            };
            let (here_features, here_index) = match flip(differs.side) {
                Which::Old => (&old_features, &old_index),
                Which::New => (&new_features, &new_index),
            };
            let there = matcher::Resolver::new(&features, &index, here_features, here_index);
            let here = matcher::Resolver::new(here_features, here_index, &features, &index);
            let (shared, other_side) = (differs.side, differs.other_side);
            let differs = differs.same_change(&diff, &other, &here, &there);
            if matches!(request.view, View::Changed | View::Pair) || request.except_already_there {
                third = Some(Third {
                    header: theirs.clone(),
                    shared,
                    counterpart: counterparts(&other, other_side),
                    index: Arc::new(index),
                    features: *features,
                });
            }
            differs
        } else {
            differs
        };
        *slot = Some(differs);
    }
    let sides = [
        (old, &*old_index, &old_features),
        (new, &*new_index, &new_features),
    ];
    let there = match &third {
        Some(third) => third.there(&diff, sides[0], sides[1])?,
        None => None,
    };
    let builds = std::cell::OnceCell::new();
    if request.view == View::Edits || request.changed_data && there.is_none() {
        let both = builds_of(sides)?;
        if both.is_none() {
            return Ok(unsupported(
                "changed_data and the edits view read x86-64 ELF and PE images that open"
                    .to_owned(),
            ));
        }
        _ = builds.set(both);
    }
    let context = Context {
        there,
        builds,
        diff: &diff,
        old_index: &old_index,
        new_index: &new_index,
        request,
        limit,
        against,
        shared: Default::default(),
        names_left_out: Default::default(),
        names_kept: Default::default(),
        weak: Default::default(),
        sessions: [old, new],
        features: [&old_features, &new_features],
        isa,
        slots: Default::default(),
        parts: Default::default(),
        data_not_compared: Default::default(),
        contents: Default::default(),
        bodies: [
            &old_features.header.runtime_bodies,
            &new_features.header.runtime_bodies,
        ],
    };
    let mut reply = match request.view {
        View::Edits => context.edits()?,
        View::Pair => {
            let pair = PairRequest {
                old,
                new,
                old_features: &old_features,
                new_features: &new_features,
                isa,
            };
            context.pair(&pair)?
        }
        View::Shifts => {
            let pair = PairRequest {
                old,
                new,
                old_features: &old_features,
                new_features: &new_features,
                isa,
            };
            context.shifts(&pair)?
        }
        _ => context.listing(),
    };
    finish_names(&mut reply, request.demangle);
    if request.view == View::Summary
        && let Some(libraries) =
            libraries_json(&old_features.header.needed, &new_features.header.needed)
    {
        reply["libraries"] = libraries;
    }
    if request.view == View::Summary
        && let Some(versions) = one_sided_versions_json(&old_features.header, &new_features.header)
    {
        reply["import_versions"] = versions;
    }
    reply["view"] = json!(request.view.as_str());
    reply["diff_id"] = json!(diff.id);
    reply["old"] = json!({ "binary_id": old.binary_id });
    reply["new"] = json!({ "binary_id": new.binary_id });
    if !diff.header.causes.is_empty() && reply["status"] == "complete" {
        reply["status"] = json!("partial");
    }
    if !diff.header.causes.is_empty() {
        reply["partial"] = json!(diff.header.causes);
    }
    let warnings = undecoded_warnings(&diff.header.old, &diff.header.new);
    if !warnings.is_empty() {
        reply["warnings"] = json!(warnings);
    }
    reply["observed"] = json!(OBSERVED);
    reply["inferred"] = json!(INFERRED);
    if request.detail == onecall::Detail::Full {
        reply["diff"] = json!({
            "old": diff.header.old,
            "new": diff.header.new,
            "use_names": diff.header.use_names,
            "rounds": diff.header.rounds,
            "scores": diff.header.scores,
            "match_ms": diff.header.match_ms,
        });
    } else if !request.use_names {
        reply["use_names"] = json!(false);
    }
    Ok(reply)
}

/// A token of a function printed by name (`[start, len, kind, origin,
/// basis, flags, entity kind, entity]`, kind `function`, the entity an
/// address): its start, length and the function's address.
fn function_token(token: &Value) -> Option<(usize, usize, u64)> {
    const FUNCTION: u64 = 4;
    const FLAG_ENTITY: u64 = 2;
    const ADDRESS_ENTITY: u64 = 2;
    if token.get(2)?.as_u64()? != FUNCTION
        || token.get(5)?.as_u64()? & FLAG_ENTITY == 0
        || token.get(6)?.as_u64()? != ADDRESS_ENTITY
    {
        return None;
    }
    let address = match token.get(7)? {
        Value::String(text) => u64::from_str_radix(text.strip_prefix("0x")?, 16).ok()?,
        value => value.as_u64()?,
    };
    Some((
        token.get(0)?.as_u64()? as usize,
        token.get(1)?.as_u64()? as usize,
        address,
    ))
}

/// The lines of a decompile reply with evidence, each token with the
/// addresses of the instructions it was printed from; `None` when the
/// reply has no lines.
/// Why a decompile reply's text ends before its function does: the
/// decompiler's output limit, or the byte bound of the reply.
fn text_cut(reply: &Value) -> Option<&'static str> {
    let marked = reply["lines"].as_array().is_some_and(|lines| {
        lines.iter().any(|line| {
            line["text"].as_str().is_some_and(|text| {
                text.starts_with("// partial: pseudocode output limit reached")
                    || text.trim() == "/* output limit reached */"
            })
        })
    });
    if reply["decompilation"]["coverage"]["output_limited"] == true || marked {
        Some("pseudocode output limit reached")
    } else if reply["complete_text"] != true {
        Some("decompile byte bound reached")
    } else {
        None
    }
}

fn source_text(
    session: &Session<'_>,
    index: &FunctionIndex,
    ordinal: u32,
    reply: &Value,
) -> Option<Vec<detail::SourceText>> {
    const MAX_PROVENANCE_BYTES: u64 = 2 * 1024 * 1024;
    let lines = reply["lines"].as_array()?;
    let entry = index.function(ordinal as usize).address;
    // Without the saved provenance every token is of unknown origin.
    let provenance = reply["decompilation"]["artifact_id"]
        .as_str()
        .and_then(|artifact| {
            crate::decomp_store::read_provenance_for_evidence(
                session.root,
                session.binary_id,
                entry,
                artifact,
                MAX_PROVENANCE_BYTES,
            )
            .ok()
            .flatten()
        });
    let instructions = |origin: u64| -> Option<Vec<u64>> {
        let provenance = provenance.as_ref()?;
        let origin = u32::try_from(origin).ok()?;
        if origin == 0 || provenance.truncated_origins.contains(&origin) {
            return None;
        }
        provenance
            .members(origin)
            .iter()
            .map(|at| provenance.instructions.get(*at as usize).map(|row| row.0))
            .collect()
    };
    Some(
        lines
            .iter()
            .map(|line| detail::SourceText {
                text: line["text"].as_str().unwrap_or_default().to_owned(),
                // Each token: [start, length, kind, origin, basis, ...].
                tokens: line["tokens"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|token| {
                        let start = token.get(0)?.as_u64()? as usize;
                        let len = token.get(1)?.as_u64()? as usize;
                        let origin = token.get(3)?.as_u64()?;
                        Some((start, len, instructions(origin)))
                    })
                    .collect(),
                functions: line["tokens"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(function_token)
                    .collect(),
            })
            .collect(),
    )
}

/// Pairs that must share a move for the pair view to point to it.
const MIN_SHARED_SHIFT: u64 = 3;

struct PairRequest<'a, 's> {
    old: &'a Session<'s>,
    new: &'a Session<'s>,
    old_features: &'a Features,
    new_features: &'a Features,
    isa: Isa,
}

/// Where `--function` points in one build.
enum Located {
    Found(u32),
    /// Several functions carry the name: (address, name) of each.
    Ambiguous(Vec<(u64, String)>),
    Missing,
}

/// Candidates listed for an ambiguous `--function`.
const MAX_LOCATE_CANDIDATES: usize = 32;

/// Pairs named for one reason why data was not compared.
const MAX_EXAMPLES: usize = 3;

struct Context<'a> {
    there: Option<There<'a>>,
    /// The two builds as [`facts`] reads them, where `there` has them not.
    builds: std::cell::OnceCell<Option<[facts::Build<'a>; 2]>>,
    /// What the files hold in data of both.
    contents: contents::Known,
    diff: &'a Diff,
    old_index: &'a FunctionIndex,
    new_index: &'a FunctionIndex,
    request: &'a Request,
    limit: usize,
    against: Against,
    /// Names several functions of the old, then the new build carry, as
    /// rows print them.
    shared: [std::cell::OnceCell<HashSet<String>>; 2],
    /// Functions a listed name left out, and functions a listed name did
    /// not leave out because several functions of their build carry it.
    names_left_out: std::cell::RefCell<std::collections::BTreeSet<(Which, u32)>>,
    names_kept: std::cell::RefCell<std::collections::BTreeSet<(Which, u32)>>,
    /// The pairs that no name supports (see [`weak`]), by index.
    weak: std::cell::OnceCell<HashSet<u32>>,
    sessions: [&'a Session<'a>; 2],
    features: [&'a Features; 2],
    isa: Isa,
    /// The virtual functions the new build's classes have more.
    slots: std::cell::OnceCell<Option<slots::Slots<'a>>>,
    /// The pairs of parts, by the old one.
    parts: std::cell::OnceCell<HashMap<u32, &'a Pair>>,
    /// The pairs that `changed_data` left out though not all of their data was
    /// compared, by the old function.
    data_not_compared: std::cell::RefCell<contents::NotCompared>,
    /// Of the old, then the new build (see [`runtime::known_bodies`]).
    bodies: [&'a [u64]; 2],
}

fn clip(text: &str) -> String {
    clip_to(text, MAX_NAME_BYTES)
}

fn clip_to(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.to_owned();
    }
    let mut end = limit;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

/// How the libraries two ELF builds name as needed differ, once for the
/// whole diff: those only one build names, and whether the order differs
/// (the loader binds a symbol from the first library that defines it).
/// None when the lists are the same.
fn libraries_json(old: &[String], new: &[String]) -> Option<Value> {
    if old == new {
        return None;
    }
    let added: Vec<&String> = new.iter().filter(|name| !old.contains(name)).collect();
    let removed: Vec<&String> = old.iter().filter(|name| !new.contains(name)).collect();
    let common_old: Vec<&String> = old.iter().filter(|name| new.contains(name)).collect();
    let common_new: Vec<&String> = new.iter().filter(|name| old.contains(name)).collect();
    Some(json!({
        "old": old,
        "new": new,
        "added": added,
        "removed": removed,
        "reordered": common_old != common_new,
        "note": "The libraries each build names as needed (DT_NEEDED) differ. An import is keyed by its name and version, not by the library that supplies it, so a change of library is shown here once, not on each row.",
    }))
}

/// Most imports [`one_sided_versions_json`] lists.
const MAX_ONE_SIDED_VERSIONS: usize = 64;

/// The imports some of whose entries are keyed by name alone although
/// another asks for a version: a name one entry of either build asks for
/// with no version and another with one. An import with no version binds
/// to the version the library makes the default, which neither image
/// states, so the rows cannot show whether such an entry binds to the
/// same definition as a versioned one: each such name is listed here once,
/// with the versions each build asks for (empty for none). None when there
/// is none.
fn one_sided_versions_json(
    old: &features::FeaturesHeader,
    new: &features::FeaturesHeader,
) -> Option<Value> {
    use std::collections::{BTreeMap, BTreeSet};
    let mut versions: BTreeMap<&str, [BTreeSet<&str>; 2]> = BTreeMap::new();
    for (side, header) in [old, new].into_iter().enumerate() {
        let slots = header.import_versions.iter().map(|row| (&row.1, &row.2));
        let copies = header.copied_imports.iter().map(|row| (&row.2, &row.3));
        for (name, version) in slots.chain(copies) {
            versions.entry(name.as_str()).or_default()[side].insert(version.as_str());
        }
    }
    let listed: Vec<Value> = versions
        .iter()
        .filter(|(_, sides)| {
            let all = || sides.iter().flatten();
            all().any(|version| version.is_empty()) && all().any(|version| !version.is_empty())
        })
        .map(|(name, [old, new])| json!({ "name": name, "old": old, "new": new }))
        .collect();
    if listed.is_empty() {
        return None;
    }
    Some(json!({
        "count": listed.len(),
        "imports": listed.iter().take(MAX_ONE_SIDED_VERSIONS).collect::<Vec<_>>(),
        "note": "Some entries of these imports ask for a symbol version and some for none (an empty version), in one build or across the two. An import with no version binds to the library's default version, which neither image states, so their entries with no version are keyed by name alone (all their entries, where one build asks for the name at no version only). Where one build asks for the name at a version and the other at none only, a function that uses it is the same code at best, never identical: nothing shows whether both builds bind to the same definition.",
    }))
}

/// The key under which a row keeps a name longer than [`MAX_NAME_BYTES`]
/// in full until [`finish_names`] takes it out.
const FULL_NAME: &str = "name_full";

/// Longest demangled text a row gives; a longer one is cut like a name.
const MAX_DEMANGLED_BYTES: usize = 1024;

/// Beside each function's name in a reply (an object with an address and
/// a name), when `demangle` is set, the name demangled from the name in
/// full where it demangles (see [`crate::demangle_display`]), its text cut
/// to [`MAX_DEMANGLED_BYTES`]. Display only: rows are still keyed, paired
/// and filtered by the name. The full names kept for this leave the reply
/// either way.
fn finish_names(value: &mut Value, demangle: bool) {
    match value {
        Value::Object(object) => {
            let full = object.remove(FULL_NAME);
            if demangle
                && object.contains_key("address")
                && let Some(text) = full
                    .as_ref()
                    .or_else(|| object.get("name"))
                    .and_then(Value::as_str)
                    .and_then(crate::demangle_display::demangle)
            {
                let text = clip_to(&text, MAX_DEMANGLED_BYTES);
                object.insert("demangled".to_owned(), json!(text));
            }
            for (_, field) in object.iter_mut() {
                finish_names(field, demangle);
            }
        }
        Value::Array(items) => items
            .iter_mut()
            .for_each(|item| finish_names(item, demangle)),
        _ => {}
    }
}

/// What [`assumed_counts`] calls the rows whose `writable_data` is
/// `same_object_same_initial_content`.
const WRITABLE_COUNT: &str = "writable data is the same object with the same initial content";

/// Of the identical and same-code rows, how many rest on each stated
/// assumption (their `assumes`): `{assumption: {"identical": n,
/// "same_code": m}}`, with only the assumptions some row rests on. A
/// part's pair is folded into its owner's row and counted under `parts`,
/// so it is left out here too.
fn assumed_counts(diff: &Diff) -> Value {
    let mut counts = serde_json::Map::new();
    for pair in &diff.pairs {
        if pair.part || pair.assumes == 0 || !(pair.identical || pair.same_code) {
            continue;
        }
        let class = if pair.identical {
            "identical"
        } else {
            "same_code"
        };
        let writable = (pair.assumes & matcher::WRITABLE != 0).then_some(WRITABLE_COUNT);
        let assumptions = matcher::assumptions(pair.assumes);
        for assumption in assumptions.into_iter().chain(writable) {
            let tally = counts
                .entry(assumption)
                .or_insert_with(|| json!({"identical": 0, "same_code": 0}));
            tally[class] = json!(tally[class].as_u64().unwrap_or(0) + 1);
        }
    }
    Value::Object(counts)
}

/// What the comparison of a pair's code found that the pseudocode need not
/// show, as grounds against calling the texts equal.
fn classed(pair: &Pair) -> Vec<String> {
    let mut out: Vec<String> = pair
        .kinds()
        .into_iter()
        .filter(|name| !matches!(*name, "instructions" | "operands" | "size"))
        .map(|name| format!("the comparison of the code lists {name} under changes"))
        .collect();
    if pair.enters_changed {
        out.push("the code may enter a part of another function that changed".to_owned());
    }
    if pair.same_code || pair.unproven != 0 {
        out.extend(
            unproven::names(pair.unproven)
                .into_iter()
                .map(|name| format!("the comparison of the code leaves {name} unproven")),
        );
    }
    out
}

/// A function of one build as a row: address and, when known, its name and
/// whether the name is inferred.
fn function_ref(index: &FunctionIndex, ordinal: u32, full: bool) -> Value {
    let function = index.function(ordinal as usize);
    let mut row = json!({ "address": hex(function.address) });
    if let Some(name) = index.function_name(&function) {
        row["name"] = json!(clip(name.name));
        if name.name.len() > MAX_NAME_BYTES {
            row[FULL_NAME] = json!(name.name);
        }
        if observed_name(index, ordinal as usize).is_none()
            && name.kind != crate::function_index::NameKind::ImportThunk
        {
            row["name_inferred"] = json!(true);
        }
        if name.kind == crate::function_index::NameKind::ImportThunk {
            row["import_thunk"] = json!(true);
        }
    }
    if full {
        row["size"] = json!(function.end.saturating_sub(function.address));
        row["extent"] = json!(function.extent_kind());
    }
    row
}

impl<'a> Context<'a> {
    fn full(&self) -> bool {
        self.request.detail == onecall::Detail::Full
    }

    /// What the operand changes of the changed pairs (kept by the
    /// filters) have in common, one row per shift: kind, amount, how many
    /// pairs it explains, and example pairs.
    /// The numbers the changed lines of a pair move by an amount that view
    /// shifts finds in several changed pairs, for a value in the range it
    /// moved there: a member or a virtual function added elsewhere, rather
    /// than a change of this function. A hint beside the changed lines,
    /// which stay listed.
    fn shared_shifts(
        &self,
        changed: &[(Vec<String>, Vec<String>)],
        request: &PairRequest<'_, '_>,
        old_image: &Image,
        new_image: &Image,
    ) -> Vec<Value> {
        let moved = detail::moved_numbers(changed);
        if moved.is_empty() {
            return Vec::new();
        }
        let pairs: Vec<(u32, &Pair)> = self
            .diff
            .changed
            .iter()
            .map(|at| (*at, &self.diff.pairs[*at as usize]))
            .collect();
        let Some(found) = shifts::shifts(
            request.isa,
            &pairs,
            (old_image, request.old_features),
            (new_image, request.new_features),
        ) else {
            return Vec::new();
        };
        let number = |value: &Value| -> Option<i64> {
            i64::from_str_radix(value.as_str()?.strip_prefix("0x")?, 16).ok()
        };
        let mut out = Vec::new();
        for (old, new) in moved {
            for kind in ["call_slot", "member_offset"] {
                let row = found.rows.iter().map(|(row, _)| row).find(|row| {
                    row["kind"] == kind
                        && row["pairs"]
                            .as_u64()
                            .is_some_and(|pairs| pairs >= MIN_SHARED_SHIFT)
                        && row["delta"] == json!(shifts::hex(new - old))
                        && number(&row["old_from"]).is_some_and(|from| from <= old)
                        && number(&row["old_to"]).is_some_and(|to| old <= to)
                });
                if let Some(row) = row {
                    let added = (kind == "call_slot")
                        .then(|| self.slots()?.of_move(old, new))
                        .flatten();
                    out.push(json!({
                        "old": shifts::hex(old),
                        "new": shifts::hex(new),
                        "kind": kind,
                        "delta": row["delta"],
                        "pairs": row["pairs"],
                        "note": "view shifts has this move",
                    }));
                    if let (Some(added), Some(last)) = (added, out.last_mut()) {
                        last["added_virtual_functions"] = added;
                    }
                }
            }
        }
        out
    }

    /// The changed pairs (within the filters) by what they lost and gained.
    fn edits(mut self) -> Result<Value> {
        let Some(Some(builds)) = self.builds.get_mut() else {
            unreachable!("the builds were read before the view")
        };
        for (at, pair) in self.diff.pairs.iter().enumerate() {
            let [old, new] = [(self.old_index, pair.old), (self.new_index, pair.new)];
            let nameless = |(index, ordinal): (&FunctionIndex, u32)| {
                matcher::observed_name(index, ordinal as usize).is_none()
            };
            if nameless(old) && nameless(new) {
                let address = |(index, ordinal): (&FunctionIndex, u32)| {
                    index.function(ordinal as usize).address
                };
                let label = (at, address(old), address(new));
                builds[0].nameless.insert(pair.old, label);
                builds[1].nameless.insert(pair.new, label);
            }
        }
        let pairs: Vec<&Pair> = self
            .diff
            .changed
            .iter()
            .map(|at| &self.diff.pairs[*at as usize])
            .filter(|pair| self.keep_pair(pair))
            .collect();
        let Some([old, new]) = self.both() else {
            unreachable!("the builds were read before the view")
        };
        let found = edits::groups(&pairs, old, new);
        let mut reply = self.page(found.rows, &[]);
        reply["status"] = json!("complete");
        reply["changed_pairs"] = json!(pairs.len());
        reply["common_edits"] = json!(found.common);
        reply["pairs_alone_in_their_edit"] = json!(found.single);
        reply["pairs_without_edit"] = json!(found.without);
        reply["pairs_not_read"] = json!(found.unread);
        reply["pairs_with_unsure_names"] = json!(found.unsure);
        reply["pairs_with_unsure_names_alone"] = json!(found.unsure_alone);
        reply["note"] = json!(edits::NOTE);
        if self.filtered() {
            reply["filters"] = self.filters_json(None);
            reply["filters"]["changed_pairs_before_filters"] = json!(self.total_before_filters());
        }
        Ok(reply)
    }

    fn shifts(&self, request: &PairRequest<'_, '_>) -> Result<Value> {
        let images = (image_of(request.old)?, image_of(request.new)?);
        let (old_image, new_image) = match images {
            (Ok(old), Ok(new)) => (old, new),
            (Err(reply), _) | (_, Err(reply)) => return Ok(reply),
        };
        let diff = self.diff;
        let mut pairs: Vec<(u32, &Pair)> = diff
            .changed
            .iter()
            .map(|at| (*at, &diff.pairs[*at as usize]))
            .filter(|(_, pair)| self.keep_pair(pair))
            .collect();
        let changed = pairs.len();
        // The parts of the owners' code are read as their own pairs: a
        // member offset or an immediate that moved in a cold part or a
        // chained fragment is the same shift as in the owner's own code.
        pairs.extend(
            diff.pairs
                .iter()
                .enumerate()
                .filter(|(_, pair)| {
                    pair.part && !pair.identical && !pair.same_code && self.keep_function_pair(pair)
                })
                .map(|(at, pair)| (at as u32, pair)),
        );
        let operands = pairs
            .iter()
            .filter(|(_, pair)| pair.changes & change::OPERANDS != 0)
            .count();
        let Some(shifts::Found {
            rows,
            read,
            unexplained,
            partly_explained,
        }) = shifts::shifts(
            request.isa,
            &pairs,
            (&old_image, request.old_features),
            (&new_image, request.new_features),
        )
        else {
            return Ok(unsupported(
                "view shifts reads x86 and x86-64 instructions; this instruction set is not read"
                    .to_owned(),
            ));
        };
        let examples = |pairs: &[u32]| -> Value {
            pairs
                .iter()
                .map(|at| {
                    let pair = &diff.pairs[*at as usize];
                    json!({
                        "old": function_ref(self.old_index, pair.old, false),
                        "new": function_ref(self.new_index, pair.new, false),
                    })
                })
                .collect()
        };
        let mut rows: Vec<Value> = rows
            .into_iter()
            .map(|(mut row, pairs)| {
                row["examples"] = examples(&pairs);
                let number = |key: &str| shifts::number(row[key].as_str()?);
                if row["kind"] == "call_slot"
                    && let (Some(delta), Some(from), Some(to)) =
                        (number("delta"), number("old_from"), number("old_to"))
                    && let Some(added) = self
                        .slots()
                        .and_then(|slots| slots.of_shift(delta, from, to))
                {
                    row["added_virtual_functions"] = added;
                }
                row
            })
            .collect();
        let one_sided = self.one_sided();
        let counts = match &one_sided {
            Some(found) => json!({
                "pairs_read": found.read,
                "pairs_that_differ": found.differ,
                "moved": found.moved,
                "inlined": found.by_callees,
                "unexplained": found.unexplained,
                "pairs_not_read": found.not_read,
                "pairs_with_unproven_addresses": found.unproven,
            }),
            None => json!("not read: x86-64 ELF and PE images are"),
        };
        if let Some(mut found) = one_sided {
            for row in &mut rows {
                let key = |name: &str| row[name].as_str().unwrap_or_default();
                let of_row = |kind: &str, delta: &str| key("kind") == kind && key("delta") == delta;
                // What moved by the amount of a row is in that row.
                found.moves.retain(|(kind, delta), _| !of_row(kind, delta));
            }
            let with_examples = |(mut row, pairs): (Value, Vec<u32>)| {
                row["examples"] = examples(&pairs);
                row
            };
            let open = found.open.into_iter().map(with_examples);
            rows = open.chain(rows).collect();
            rows.extend(found.as_far.into_iter().map(with_examples));
            rows.extend(found.moves.into_values().map(with_examples));
            rows.extend(found.inlined.into_iter().map(with_examples));
        }
        let mut reply = self.page(rows, &[]);
        reply["status"] = json!("complete");
        reply["one_sided"] = counts;
        reply["changed_pairs"] = json!(changed);
        reply["changed_part_pairs"] = json!(pairs.len() - changed);
        reply["operand_pairs"] = json!(operands);
        reply["operand_pairs_read"] = json!(read);
        reply["operand_pairs_unexplained"] = json!(unexplained.len());
        if !unexplained.is_empty() {
            reply["unexplained_examples"] = examples(&unexplained[..unexplained.len().min(5)]);
        }
        reply["operand_pairs_partly_explained"] = json!(partly_explained.len());
        if !partly_explained.is_empty() {
            reply["partly_explained_examples"] =
                examples(&partly_explained[..partly_explained.len().min(5)]);
        }
        if self.filtered() {
            reply["filters"] = self.filters_json(None);
            reply["filters"]["changed_pairs_before_filters"] = json!(self.total_before_filters());
        }
        reply["note"] = json!(
            "The rows of kind one_sided name the slots of calls through a table (call_slots), the member offsets (member_offsets) and the offsets of members whose address is formed (addresses) that the old functions of a pair use and the new ones do not (old_only), and the other way round (new_only), read from the whole code of both with their parts, however many instructions they have. Registers, order and how often a number is used do not count, and neither do numbers from the frame or from the base of the image, and an offset is used where something wider covers it or its address is taken. Pairs with the same sets are one row. Those with nothing that would explain them come first, the ones with a slot before the others: a change of what is called or read is one of these, but so is code of another inlined function. as_far_as_moves_elsewhere (behind the rows of operands that moved): each number lies as far from one of the other build as others moved, but fewer than three pairs with the same instructions make this very move; read these rows too, a member added and a use of another member look the same. likely moved: each number lies delta from one of the other build, and at least three pairs with the same instructions make the same move, or the tables of a class do; such a pair has no row of its own where a row of that kind and delta stands below. likely inlined (at the end of the list): a function in callees is called, or its address taken, more often in one build and uses the numbers that only the other has, in itself or in what it calls. Both are likely and not proven. one_sided counts the changed pairs that were read for this, those whose sets differ and how many of them are moved, inlined and unexplained. An address is listed only where the value it is formed from is accessed through in the function or in one it is passed to, and never one in static data; pairs_with_unproven_addresses counts the pairs in which only one function adds some number to a value not known to be a pointer, or steps a pointer through a loop, listed or not. A number that both functions use is not listed, in whatever object each uses it; a slot called through the guard of a PE image reads as a member offset. The other rows: each row is one change of an operand among changed pairs whose instructions are the same in kind and order (changes operands): a displacement from a register (member_offset, which includes an addend lea computes), the slot of a call or jump through memory (call_slot), a stack displacement (stack_offset) or an immediate (read as a signed value of its operand's width, whichever encoding gives it), moved by delta (an immediate's at that width). Every row is listed, most pairs first, paged by offset and limit. pairs counts the pairs with at least one such change; a pair can be in several rows. A member_offset or call_slot row with many pairs is usually one change to a structure or class; old_from and old_to bound the old values that moved. added_virtual_functions of a call_slot row names functions the new build's classes have in slots the old build's lack, whose addition moves slots by delta there; which class a call goes to is not proven. Pairs whose instruction counts differ are not read. The parts of a function's own code (a .cold or .part. piece, a chained unwind fragment), which the changed list shows in their owner's row, are read as their own pairs (changed_part_pairs counts them); a function whose own code is the same is not read. operand_pairs_unexplained counts the pairs read that are in no row (unexplained_examples names some): what differs in them is a register, an operand's kind or width, a memory operand's base, index, scale, size or segment, or a branch distance, which no row describes. operand_pairs_partly_explained counts the pairs in a row that also differ in a register, an operand's kind or width or a memory operand's base, index, scale, size or segment, RIP-relative and absolute ones included (the displacement of those is a data address, not compared) (partly_explained_examples names some). A pair whose only change is a call target or the data an address reaches is classed call_targets or data, not operands, and this view does not read it."
        );
        Ok(reply)
    }

    /// The slots and member offsets that one function of a changed pair has
    /// and the other has not; `None` where the builds cannot be read for it.
    fn one_sided(&self) -> Option<one_sided::Found> {
        if !matches!(self.isa, Isa::X86 { bits: 64 }) {
            return None;
        }
        let pairs: Vec<(u32, &Pair)> = self
            .diff
            .changed
            .iter()
            .map(|at| (*at, &self.diff.pairs[*at as usize]))
            .filter(|(_, pair)| !pair.part)
            .collect();
        let parts = self.diff.pairs.iter().filter(|pair| pair.part);
        let parts: (HashSet<u32>, HashSet<u32>) = parts.map(|pair| (pair.old, pair.new)).unzip();
        let windows = self.old_index.header.format == "pe";
        let [old, new] = self.both()?;
        let old = one_sided::Side::new(old, parts.0, windows);
        let new = one_sided::Side::new(new, parts.1, windows);
        let slots = self.slots().filter(|slots| !slots.is_empty());
        let moved = |from, to| slots.is_some_and(|slots| slots.is_move(from, to));
        Some(one_sided::found(
            &pairs,
            &|pair| self.keep_pair(pair),
            &self.diff.pairs,
            [&old, &new],
            slots.is_some().then_some(&moved),
        ))
    }

    /// The virtual functions added to classes of the new build; `None` for
    /// an instruction set their calls are not read in.
    fn slots(&self) -> Option<&slots::Slots<'a>> {
        let Isa::X86 { bits } = self.isa else {
            return None;
        };
        self.slots
            .get_or_init(|| {
                let [old, new] = self.features;
                let side = |index, features| slots::Side { index, features };
                Some(slots::Slots::new(
                    self.diff,
                    side(self.old_index, old),
                    side(self.new_index, new),
                    i64::from(bits / 8),
                ))
            })
            .as_ref()
    }

    /// Both builds as [`facts`] reads them, read when they are first needed.
    fn both(&self) -> Option<[&facts::Build<'a>; 2]> {
        if let Some(there) = &self.there {
            return Some(match there.shared {
                Which::Old => [&there.base, &there.changed],
                Which::New => [&there.changed, &there.base],
            });
        }
        let builds = self.builds.get_or_init(|| {
            let [old, new] = self.features;
            builds_of([
                (self.sessions[0], self.old_index, old),
                (self.sessions[1], self.new_index, new),
            ])
            .ok()
            .flatten()
        });
        builds.as_ref().map(|[old, new]| [old, new])
    }

    fn contents(&self) -> Option<contents::Contents<'_, 'a>> {
        Some(contents::Contents {
            sides: self.both()?,
            pairs: &self.diff.pairs,
            known: &self.contents,
        })
    }

    /// The virtual functions whose addition explains what differs in the
    /// instructions of a changed pair, and what it does not explain.
    fn moved_slots(&self, pair: &Pair) -> Option<Value> {
        if !matches!(self.isa, Isa::X86 { bits: 64 }) || !slots::Slots::may_explain(pair) {
            return None;
        }
        let slots = self.slots()?;
        if slots.is_empty() {
            return None;
        }
        slots.explains(pair, &self.contents()?)
    }

    /// Add to the row of a changed pair what is read for the rows shown alone.
    fn explain(&self, pair: &Pair, row: &mut Value) {
        if let Some(moved) = self.moved_slots(pair) {
            row["explained_by"] = moved;
        }
        if self.request.changed_data
            && let Some(data) = self.changed_data(pair)
        {
            row["changed_data"] = json!(data.rows);
            if !data.unread.is_empty() {
                row["data_not_compared"] = json!(data.unread);
            }
        }
        if pair.changes & change::PART != 0 {
            let all = self.parts.get_or_init(|| {
                let parts = self.diff.pairs.iter().filter(|pair| pair.part);
                parts.map(|pair| (pair.old, pair)).collect()
            });
            let parts: Vec<Value> =
                edits::changed_parts(pair, all, self.old_index, self.features[0])
                    .into_iter()
                    .map(|part| {
                        json!({
                            "old": function_ref(self.old_index, part.old, false),
                            "new": function_ref(self.new_index, part.new, false),
                            "changes": part.kinds(),
                        })
                    })
                    .collect();
            if !parts.is_empty() {
                row["changed_parts"] = json!(parts);
                let functions = (
                    self.features[0].functions.get(pair.old as usize),
                    self.features[1].functions.get(pair.new as usize),
                );
                if let (Some(old), Some(new)) = functions
                    && self.features[0].strict_of(old) == self.features[1].strict_of(new)
                {
                    row["own_code"] = json!("same_instructions");
                }
            }
        }
        if let Some((_, told)) = self.told(pair) {
            row["in_third_build"] = told;
        }
    }

    fn pair_json(&self, pair: &Pair) -> Value {
        let mut row = json!({
            "old": function_ref(self.old_index, pair.old, self.full()),
            "new": function_ref(self.new_index, pair.new, self.full()),
            "class": if pair.identical {
                "identical"
            } else if pair.same_code {
                "same_code"
            } else {
                "changed"
            },
            "similarity": pair.similarity,
            "basis": basis::name(pair.basis),
            "confidence": pair.confidence,
        });
        let mut changes = pair.kinds();
        if pair.enters_changed {
            changes.push("may_enter_changed_part");
        }
        if !changes.is_empty() {
            row["changes"] = json!(changes);
        }
        let binding = pair.is_runtime_binding() || pair.is_symbol_binding();
        for (bits, field) in [
            (change::RUNTIME, "runtime_binding"),
            (change::SYMBOL, "symbol_binding"),
        ] {
            if pair.changes & bits != 0 {
                row[field] = json!(change::binding_reasons(pair.changes));
            }
        }
        if pair.same_code || pair.unproven != 0 {
            row["unproven"] = json!(unproven::names(pair.unproven));
        }
        if pair.identical || pair.same_code || binding {
            if pair.assumes & matcher::ASSUMPTIONS != 0 {
                row["assumes"] = json!(matcher::assumptions(pair.assumes));
            }
            if pair.assumes & matcher::WRITABLE != 0 {
                row["writable_data"] = json!(matcher::WRITABLE_STATE);
            }
        }
        if self.is_weak(pair) {
            row["weak_match"] = json!(true);
        }
        if pair.open {
            row["pair_unproven"] = json!("twins");
        }

        if pair.basis == basis::STRUCTURE {
            row["evidence"] = json!(source::names(pair.sources));
        }
        row
    }

    /// The pairs that no name supports; none when names are not used.
    fn weak(&self) -> &HashSet<u32> {
        self.weak.get_or_init(|| {
            if !self.request.use_names {
                return HashSet::new();
            }
            weak_pairs(self.diff, self.sessions, [self.old_index, self.new_index])
        })
    }

    fn is_weak(&self, pair: &Pair) -> bool {
        let at = self.diff.pairs.binary_search_by_key(&pair.old, |p| p.old);
        at.is_ok_and(|at| self.weak().contains(&(at as u32)))
    }

    /// The rows of the added or removed view: the functions with no
    /// counterpart and, marked, those whose counterpart has the name of
    /// another function, by address. The import thunks and the functions of
    /// the C++ runtime among them are counted beside the rows, unless the
    /// request asks for them.
    fn unpaired(&self) -> Value {
        let added = self.request.view == View::Added;
        let (list, side, index, bodies) = if added {
            (&self.diff.added, Which::New, self.new_index, self.bodies[1])
        } else {
            (
                &self.diff.removed,
                Which::Old,
                self.old_index,
                self.bodies[0],
            )
        };
        let mut found: Vec<(u32, Option<&Pair>)> = list
            .iter()
            .filter(|ordinal| self.kept_against(&[(side, **ordinal)]))
            .map(|ordinal| (*ordinal, None))
            .collect();
        found.extend(self.weak().iter().filter_map(|at| {
            let pair = &self.diff.pairs[*at as usize];
            let functions = [(Which::Old, pair.old), (Which::New, pair.new)];
            let own = if added { pair.new } else { pair.old };
            self.kept_against(&functions).then_some((own, Some(pair)))
        }));
        found.retain(|(ordinal, _)| {
            self.in_range(index, *ordinal) && self.name_matches(index, *ordinal)
        });
        found.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        let weak = found.iter().filter(|(_, pair)| pair.is_some()).count();
        let own = runtime::Own::new(index, bodies);
        let (mut thunks, mut library) = (0_usize, 0_usize);
        let (mut rows, mut folded) = (Vec::new(), Vec::new());
        for (ordinal, pair) in found {
            let function = index.function(ordinal as usize);
            let named = index.function_name(&function);
            let is_thunk = named.as_ref().is_some_and(|name| {
                name.kind == crate::function_index::NameKind::ImportThunk
                    || name.name.ends_with("@plt")
            });
            let is_library = !is_thunk
                && observed_name(index, ordinal as usize)
                    .is_some_and(|name| own.has(name, function.address));
            let mut row = function_ref(index, ordinal, self.full());
            if let Some(pair) = pair {
                let (label, other, theirs) = if added {
                    ("old", self.old_index, pair.old)
                } else {
                    ("new", self.new_index, pair.new)
                };
                row["weak_match"] = json!({
                    label: function_ref(other, theirs, false),
                    "basis": basis::name(pair.basis),
                    "confidence": pair.confidence,
                    "similarity": pair.similarity,
                });
            } else if is_thunk || is_library {
                thunks += usize::from(is_thunk);
                library += usize::from(is_library);
                if !self.request.show_runtime {
                    folded.push(row);
                    continue;
                }
            }
            rows.push(row);
        }
        let mut reply = self.page(rows, &folded);
        reply["weak_matches"] = json!(weak);
        if weak != 0 {
            reply["weak_matches_note"] = json!(
                "A row with weak_match is also a row of the other views: it is paired by code or structure alone with a function of another name, or that has none although this one is exported, shown there. It may be a renamed function, or this one may be new (or gone) and the pair wrong; compare the two before you rely on the pair."
            );
        }
        reply["runtime_and_thunks"] = json!({
            "runtime_functions": library,
            "import_thunks": thunks,
            "listed": self.request.show_runtime,
            "note": "Functions of the C++ runtime and the standard library (those a program cannot define itself: members of the library's classes, reserved names, or code that lies among the runtime's own) and import thunks. Where listed is false they are only counted here and total leaves them out: pass show_runtime to list them.",
        });
        let grouped = self
            .diff
            .groups
            .iter()
            .map(|(olds, news)| if added { news.len() } else { olds.len() })
            .sum::<usize>();
        if grouped != 0 {
            reply["in_unmatched_groups"] = json!({
                "functions": grouped,
                "note": "Functions of this build with several equally good candidates in the other: some may have no counterpart. View unmatched lists them; they are not rows here.",
            });
        }
        reply
    }

    fn name_matches(&self, index: &FunctionIndex, ordinal: u32) -> bool {
        let Some(needle) = &self.request.name_contains else {
            return true;
        };
        let needle = needle.to_lowercase();
        let function = index.function(ordinal as usize);
        index.function_name(&function).is_some_and(|name| {
            name.name.to_lowercase().contains(&needle)
                || name
                    .detail
                    .is_some_and(|detail| detail.to_lowercase().contains(&needle))
        })
    }

    fn in_range(&self, index: &FunctionIndex, ordinal: u32) -> bool {
        let address = index.function(ordinal as usize).address;
        self.request.from.is_none_or(|from| address >= from)
            && self.request.to.is_none_or(|to| address < to)
    }

    fn keep_pair(&self, pair: &Pair) -> bool {
        !pair.part && self.keep_function_pair(pair)
    }

    /// [`Self::keep_pair`] for a pair of parts too (see [`Pair::part`]).
    fn keep_function_pair(&self, pair: &Pair) -> bool {
        let range = match self.request.side.unwrap_or(Which::Old) {
            Which::Old => self.in_range(self.old_index, pair.old),
            Which::New => self.in_range(self.new_index, pair.new),
        };
        range
            && (self.name_matches(self.old_index, pair.old)
                || self.name_matches(self.new_index, pair.new))
            && !(self.against.runtime && pair.is_runtime_binding())
            && !(self.against.runtime_unproven
                && pair.binding_unproven() == Some("runtime_binding_unproven"))
            && self.kept_against(&[(Which::Old, pair.old), (Which::New, pair.new)])
            && !(self.request.except_already_there
                && !pair.identical
                && !pair.same_code
                && !pair.part
                && self
                    .told(pair)
                    .is_some_and(|told| told.0 == facts::Status::AlreadyThere))
            && !(self.request.changed_data
                && !pair.identical
                && !pair.same_code
                && !pair.part
                && !self.changes_data(pair))
    }

    /// The named data the two functions use that holds something else; `None`
    /// where the builds cannot be read for it.
    fn changed_data(&self, pair: &Pair) -> Option<facts::ChangedData> {
        let contents = self.contents()?;
        let [old, new] = contents.sides;
        let (left, right) = (old.uses(pair.old), new.uses(pair.new));
        let side = |build, facts| facts::Side { build, facts };
        Some(facts::changed_data(
            side(old, &left),
            side(new, &right),
            &contents,
            pair,
        ))
    }

    /// Whether [`Self::changed_data`] has a row for the pair; where it has
    /// none and data was not compared, the pair is counted.
    fn changes_data(&self, pair: &Pair) -> bool {
        let Some(data) = self.changed_data(pair) else {
            return true;
        };
        if data.rows.is_empty() {
            let mut left_out = self.data_not_compared.borrow_mut();
            left_out.add(pair.old, &data.unread);
        }
        !data.rows.is_empty()
    }

    /// Whether the third build has this changed pair's change.
    fn told(&self, pair: &Pair) -> Option<(facts::Status, Value)> {
        Some(self.there.as_ref()?.tell(pair, self.is_weak(pair)))
    }

    /// The other diffs and recorded names leave this function in: each
    /// joins through the build it shares with this diff. A function of
    /// the build a filter does not share is kept (nothing is known of it).
    fn kept_against(&self, functions: &[(Which, u32)]) -> bool {
        let differs = |filter: &Differs| {
            functions
                .iter()
                .find_map(|(side, ordinal)| filter.contains(*side, *ordinal))
        };
        if let Some(filter) = &self.against.also
            && differs(filter) == Some(false)
        {
            return false;
        }
        if let Some(filter) = &self.against.except
            && differs(filter) == Some(true)
        {
            return false;
        }
        if !self.against.names.is_empty() {
            for (side, ordinal) in functions {
                let index = self.index_of(*side);
                let function = index.function(*ordinal as usize);
                let Some(name) = index.function_name(&function) else {
                    continue;
                };
                let printed = clip(name.name);
                if !self.against.names.contains(name.name) && !self.against.names.contains(&printed)
                {
                    continue;
                }
                // A name several functions of the build carry does not
                // say which of them was recorded: none is left out.
                if self.shared(*side).contains(&printed) {
                    self.names_kept.borrow_mut().insert((*side, *ordinal));
                    continue;
                }
                self.names_left_out.borrow_mut().insert((*side, *ordinal));
                return false;
            }
        }
        true
    }

    fn index_of(&self, side: Which) -> &FunctionIndex {
        match side {
            Which::Old => self.old_index,
            Which::New => self.new_index,
        }
    }

    /// The names (as rows print them) several functions of one build carry.
    fn shared(&self, side: Which) -> &HashSet<String> {
        let at = usize::from(side == Which::New);
        self.shared[at].get_or_init(|| {
            let index = self.index_of(side);
            let mut seen: HashSet<String> = HashSet::new();
            let mut shared = HashSet::new();
            for ordinal in 0..index.len() {
                let function = index.function(ordinal);
                if let Some(name) = index.function_name(&function) {
                    let printed = clip(name.name);
                    if !seen.insert(printed.clone()) {
                        shared.insert(printed);
                    }
                }
            }
            shared
        })
    }

    /// An unmatched group is kept when, for each filter, one of its
    /// functions on the build the filter joins through is kept (a filter
    /// that joins through neither of its builds keeps it), and not every
    /// function of it is left out by name.
    fn kept_group(&self, olds: &[u32], news: &[u32]) -> bool {
        let functions: Vec<(Which, u32)> = olds
            .iter()
            .map(|ordinal| (Which::Old, *ordinal))
            .chain(news.iter().map(|ordinal| (Which::New, *ordinal)))
            .collect();
        for (filter, keep_differing) in [(&self.against.also, true), (&self.against.except, false)]
        {
            let Some(filter) = filter else { continue };
            let differing: Vec<bool> = functions
                .iter()
                .filter_map(|(side, ordinal)| filter.contains(*side, *ordinal))
                .collect();
            if !differing.is_empty() && !differing.iter().any(|differs| *differs == keep_differing)
            {
                return false;
            }
        }
        if self.against.names.is_empty() {
            return true;
        }
        let names_only = Against {
            names: self.against.names.clone(),
            ..Against::default()
        };
        let context = Context {
            against: names_only,
            shared: Default::default(),
            names_left_out: Default::default(),
            names_kept: Default::default(),
            weak: Default::default(),
            slots: Default::default(),
            parts: Default::default(),
            data_not_compared: Default::default(),
            there: None,
            // Nothing is read of what is counted before the filters.
            builds: None.into(),
            contents: Default::default(),
            ..*self
        };
        let kept = functions
            .iter()
            .any(|function| context.kept_against(&[*function]));
        self.names_left_out
            .borrow_mut()
            .extend(context.names_left_out.take());
        self.names_kept
            .borrow_mut()
            .extend(context.names_kept.take());
        kept
    }

    fn filtered(&self) -> bool {
        self.against.also.is_some()
            || self.against.except.is_some()
            || self.against.runtime
            || self.request.changed_data
            || self.against.runtime_unproven
            || self.request.except_names.is_some()
    }

    /// The filters a reply applied, and what the name filter did.
    fn filters_json(&self, total_before: Option<usize>) -> Value {
        let mut filters = json!({});
        if let Some(id) = &self.request.also_changed_in {
            filters["also_changed_in"] = json!(id);
        }
        if let Some(id) = &self.request.except_changed_in {
            filters["except_changed_in"] = json!(id);
            if self.request.except_same_change {
                filters["except_same_change"] = json!(true);
                if self.request.except_already_there {
                    filters["except_already_there"] = json!(true);
                }
                let assumes = self
                    .against
                    .except
                    .as_ref()
                    .map_or(0, |differs| differs.assumes);
                if assumes != 0 {
                    filters["assumes"] = json!(matcher::assumptions(assumes));
                }
            }
        }
        if self.against.runtime {
            filters["except_runtime_binding"] = json!(true);
        }
        if self.request.changed_data {
            filters["changed_data"] = json!(true);
            filters["changed_data_note"] = json!(
                "Listed are the changed pairs whose two functions both use data of one name that holds something else in the new build's file; the row names it in changed_data. With reached_from the functions use the table of that name, and a pointer in it goes to the data. pairs_with_data_not_compared counts the pairs that are left out though some of what they use was not compared, and data_not_compared says why, with the pairs of each reason and some of them (a pair may have several): their data may have changed too. pairs_without_changed_data counts the rest, whose data was compared and is the same (a number inside an instruction and an exception table are no data here; of a text without a name in a file without symbols, only what lies before the next place that the program refers to is known); the rows and the two counts are all the pairs that the other filters leave. A text or a constant without a name and the table of a switch are no named data: a pair in which one is another counts with the first of the two. All of them are rows of the view without changed_data, and view pair compares the tables of one. data_not_compared in a row says the same of that row. A table that changed while its functions stayed identical is in no row, for this is a list of changed functions."
            );
            let left_out = self.data_not_compared.borrow();
            filters["pairs_with_data_not_compared"] = json!(left_out.pairs.len());
            filters["pairs_without_changed_data"] = json!(left_out.without.len());
            let mut why: Vec<_> = left_out.why.iter().collect();
            why.sort_by_key(|(_, pairs)| std::cmp::Reverse(pairs.len()));
            let why: Vec<Value> = why
                .into_iter()
                .map(|(why, pairs)| {
                    let some = pairs.iter().take(MAX_EXAMPLES).filter_map(|old| {
                        let pairs = &self.diff.pairs;
                        let at = pairs.binary_search_by_key(old, |pair| pair.old).ok()?;
                        Some(json!({
                            "old": function_ref(self.old_index, pairs[at].old, false),
                            "new": function_ref(self.new_index, pairs[at].new, false),
                        }))
                    });
                    let some: Vec<Value> = some.collect();
                    json!({ "why": why, "pairs": pairs.len(), "examples": some })
                })
                .collect();
            filters["data_not_compared"] = json!(why);
        }
        if self.against.runtime_unproven {
            filters["except_runtime_binding_unproven"] = json!(true);
        }
        if let Some(total) = total_before {
            filters["total_before_filters"] = json!(total);
        }
        if self.request.except_names.is_some() && self.against.names.is_empty() {
            filters["except_names"] = json!(0);
            filters["except_names_notes"] = json!(self.request.except_names_notes);
            filters["note"] = json!(
                "The names list holds no names, so no row is left out by name. Lines starting with # (except_names_notes) are notes and name nothing: a name several functions of a build carry is written as a note, not as a name."
            );
        } else if self.request.except_names.is_some() {
            filters["except_names"] = json!(self.against.names.len());
            filters["except_names_notes"] = json!(self.request.except_names_notes);
            let kept = self.names_kept.borrow();
            filters["names_left_out"] = json!(self.names_left_out.borrow().len());
            filters["names_not_left_out"] = json!(kept.len());
            filters["names_not_left_out_examples"] = kept
                .iter()
                .take(SUMMARY_ROWS)
                .map(|(side, ordinal)| {
                    let mut row = function_ref(self.index_of(*side), *ordinal, false);
                    row["side"] = json!(if *side == Which::Old { "old" } else { "new" });
                    row
                })
                .collect();
            filters["note"] = json!(
                "A listed name that several functions of a build carry leaves none of them out: it does not say which one was recorded. names_not_left_out counts them; give their addresses to tell them apart."
            );
        }
        filters
    }

    /// One page of `rows`. The names a request records are also those of
    /// `folded`, which are no rows.
    fn page(&self, rows: Vec<Value>, folded: &[Value]) -> Value {
        let total = rows.len();
        let offset = self.request.offset.min(total);
        let end = offset.saturating_add(self.limit).min(total);
        let mut page = json!({
            "total": total,
            "offset": offset,
            "rows": rows[offset..end],
            "next_offset": (end < total).then_some(end),
        });
        if self.request.names {
            // Every row's names, both sides, for except_names later; a name
            // several functions of its build carry is listed apart, since
            // it would leave out functions that were not recorded.
            let side_of_name = if self.request.view == View::Removed {
                Which::Old
            } else {
                Which::New
            };
            let mut named: Vec<(&str, Which, &Value)> = Vec::new();
            for row in rows.iter().chain(folded) {
                for (field, side) in [("old", Which::Old), ("new", Which::New)] {
                    match &row[field] {
                        Value::Array(functions) => named.extend(
                            functions
                                .iter()
                                .filter_map(|f| Some((f["name"].as_str()?, side, &f["address"]))),
                        ),
                        function => named.extend(
                            function["name"]
                                .as_str()
                                .map(|name| (name, side, &function["address"])),
                        ),
                    }
                }
                if let Some(name) = row["name"].as_str() {
                    named.push((name, side_of_name, &row["address"]));
                }
            }
            let shared: Vec<(&str, Which, &Value)> = named
                .iter()
                .filter(|(name, side, _)| self.shared(*side).contains(*name))
                .copied()
                .collect();
            let shared_names: HashSet<&str> = shared.iter().map(|(name, _, _)| *name).collect();
            let mut names: Vec<&str> = named
                .iter()
                .map(|(name, _, _)| *name)
                .filter(|name| !shared_names.contains(name))
                .collect();
            names.sort_unstable();
            names.dedup();
            page["names"] = json!(names);
            page["shared_names"] = shared
                .iter()
                .map(|(name, side, address)| {
                    json!({
                        "name": name,
                        "side": if *side == Which::Old { "old" } else { "new" },
                        "address": address,
                    })
                })
                .collect();
        }
        page
    }

    fn listing(&self) -> Value {
        let diff = self.diff;
        let mut reply = match self.request.view {
            View::Summary => {
                let top: Vec<Value> = diff
                    .changed
                    .iter()
                    .map(|at| &diff.pairs[*at as usize])
                    .filter(|pair| self.keep_pair(pair))
                    .take(SUMMARY_ROWS)
                    .map(|pair| self.pair_json(pair))
                    .collect();
                let mut summary = json!({
                    "counts": diff.header.counts,
                    "assumed_counts": assumed_counts(diff),
                    "weak_matches": self.weak().len(),
                    "most_changed": top,
                    "next": "view changed pages every changed pair, those that differ only in how a name is bound last, and least similar first; view same_code pages pairs whose code is the same but whose references (calls or data) are not proven to correspond, so each needs a look; view pair with a function gives the blocks, calls, strings, constants, data and pseudocode lines that differ",
                });
                if self.filtered() {
                    let pairs = |keep: &dyn Fn(&Pair) -> bool| {
                        diff.pairs
                            .iter()
                            .filter(|pair| keep(pair) && self.keep_pair(pair))
                            .count()
                    };
                    let unpaired = |list: &[u32], side: Which| {
                        list.iter()
                            .filter(|ordinal| self.kept_against(&[(side, **ordinal)]))
                            .count()
                    };
                    summary["filtered_counts"] = json!({
                        "changed": pairs(&|pair| !pair.identical && !pair.same_code),
                        "same_code": pairs(&|pair| pair.same_code),
                        "identical": pairs(&|pair| pair.identical),
                        "added": unpaired(&diff.added, Which::New),
                        "removed": unpaired(&diff.removed, Which::Old),
                    });
                }
                summary
            }
            View::Changed => {
                let kept: Vec<&Pair> = diff
                    .changed
                    .iter()
                    .map(|at| &diff.pairs[*at as usize])
                    .filter(|pair| self.keep_pair(pair))
                    .collect();
                let rows = kept.iter().map(|pair| self.pair_json(pair)).collect();
                let mut reply = self.page(rows, &[]);
                let shown = kept.iter().skip(self.request.offset);
                let mut moved = false;
                for (row, pair) in reply["rows"].as_array_mut().into_iter().flatten().zip(shown) {
                    self.explain(pair, row);
                    moved |= !row["explained_by"].is_null();
                }
                if moved {
                    reply["explained_by_note"] = json!(slots::NOTE);
                }
                reply
            }
            View::SameCode => self.page(
                diff.pairs
                    .iter()
                    .filter(|pair| pair.same_code && self.keep_pair(pair))
                    .map(|pair| self.pair_json(pair))
                    .collect(),
                &[],
            ),
            View::Identical => self.page(
                diff.pairs
                    .iter()
                    .filter(|pair| pair.identical && self.keep_pair(pair))
                    .map(|pair| self.pair_json(pair))
                    .collect(),
                &[],
            ),
            View::Added | View::Removed => self.unpaired(),
            View::Unmatched => self.page(
                diff.groups
                    .iter()
                    .filter(|(olds, news)| {
                        (olds.iter().any(|o| self.name_matches(self.old_index, *o))
                            || news.iter().any(|n| self.name_matches(self.new_index, *n)))
                            && self.kept_group(olds, news)
                    })
                    .map(|(olds, news)| {
                        json!({
                            "old": olds.iter().map(|o| function_ref(self.old_index, *o, false)).collect::<Vec<_>>(),
                            "new": news.iter().map(|n| function_ref(self.new_index, *n, false)).collect::<Vec<_>>(),
                            "note": "These functions have several equally good candidates; none is paired.",
                        })
                    })
                    .collect(),
                &[],
            ),
            View::Pair | View::Shifts | View::Edits => {
                unreachable!("the pair, shifts and edits views have their own answer")
            }
        };
        reply["status"] = json!("complete");
        if self.request.view != View::Summary {
            reply["counts"] = json!(diff.header.counts);
            reply["assumed_counts"] = assumed_counts(diff);
        }
        if self.filtered() {
            let total = (self.request.view != View::Summary).then(|| self.total_before_filters());
            reply["filters"] = self.filters_json(total);
        }
        reply
    }

    /// Rows of the view with the range and name_contains filters only; for
    /// the shifts view, the changed pairs it would read.
    fn total_before_filters(&self) -> usize {
        let unfiltered = Context {
            against: Against::default(),
            shared: Default::default(),
            names_left_out: Default::default(),
            names_kept: Default::default(),
            weak: Default::default(),
            slots: Default::default(),
            parts: Default::default(),
            data_not_compared: Default::default(),
            there: None,
            // Nothing is read of what is counted before the filters.
            builds: None.into(),
            contents: Default::default(),
            ..*self
        };
        let diff = self.diff;
        match self.request.view {
            View::Changed | View::Shifts | View::Edits => diff
                .changed
                .iter()
                .filter(|at| unfiltered.keep_pair(&diff.pairs[**at as usize]))
                .count(),
            View::SameCode => diff
                .pairs
                .iter()
                .filter(|pair| pair.same_code && unfiltered.keep_pair(pair))
                .count(),
            View::Identical => diff
                .pairs
                .iter()
                .filter(|pair| pair.identical && unfiltered.keep_pair(pair))
                .count(),
            View::Added | View::Removed => {
                unfiltered.unpaired()["total"].as_u64().unwrap_or(0) as usize
            }
            View::Unmatched => diff
                .groups
                .iter()
                .filter(|(olds, news)| {
                    olds.iter()
                        .any(|o| unfiltered.name_matches(self.old_index, *o))
                        || news
                            .iter()
                            .any(|n| unfiltered.name_matches(self.new_index, *n))
                })
                .count(),
            View::Summary | View::Pair => 0,
        }
    }

    /// The ordinal a function argument names in one build: by address, by a
    /// name of the image, else by an annotated name of that build (typed,
    /// or imported from another tool), when exactly one address has it.
    fn locate(&self, session: &Session<'_>, index: &FunctionIndex, subject: &Subject) -> Located {
        let containing = |address: u64| match index.containing(address) {
            crate::function_index::Containing::Inside(function) => Some(function.ordinal as u32),
            _ => None,
        };
        let text = match subject {
            Subject::Address(address) => {
                return containing(*address).map_or(Located::Missing, Located::Found);
            }
            Subject::Name(text) => text,
        };
        // The image's own names: several functions of one name (overloads
        // printed alike, local symbols of several files) are an ambiguity.
        // As decompile resolves a name: a function's own name before the
        // thunk or import slot of the same name.
        let names: Vec<(u32, String, bool)> = index
            .search(&NameQuery {
                text: text.clone(),
                contains: false,
                ignore_case: false,
            })
            .into_iter()
            .filter_map(|ordinal| {
                let name = index.name(ordinal);
                Some((
                    name.function? as u32,
                    name.name.to_owned(),
                    name.kind == crate::function_index::NameKind::Function,
                ))
            })
            .collect();
        let own = names.iter().any(|(_, _, own)| *own);
        let mut functions: Vec<(u32, String)> = names
            .into_iter()
            .filter(|(_, _, is_own)| *is_own || !own)
            .map(|(ordinal, name, _)| (ordinal, name))
            .collect();
        functions.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        functions.dedup_by_key(|(ordinal, _)| *ordinal);
        let candidates = |found: Vec<(u32, String)>| {
            Located::Ambiguous(
                found
                    .into_iter()
                    .map(|(ordinal, name)| (index.function(ordinal as usize).address, name))
                    .collect(),
            )
        };
        match functions.len() {
            1 => return Located::Found(functions[0].0),
            0 => {}
            _ => return candidates(functions),
        }
        // Annotated names: the stored name, one told apart by address, or
        // a stored name as pseudocode prints it.
        let Ok(set) = crate::annotations::load(session.root, session.binary_id) else {
            return Located::Missing;
        };
        let mut found = set.addresses_named(text);
        if found.is_empty() {
            found = set.function_names_shown_as(text, |stored| {
                crate::decompile::callees::display_name(stored, &index.header.format)
            });
        }
        let mut functions: Vec<(u32, String)> = found
            .into_iter()
            .filter_map(|(address, name)| Some((containing(address)?, name)))
            .collect();
        functions.sort_unstable_by_key(|(ordinal, _)| *ordinal);
        functions.dedup_by_key(|(ordinal, _)| *ordinal);
        if functions.is_empty() {
            // The name pseudocode prints for a function of the image.
            functions = crate::onecall::names_spelled(index, text)
                .into_iter()
                .filter_map(|ordinal| {
                    let name = index.name(ordinal);
                    Some((name.function? as u32, name.name.to_owned()))
                })
                .collect();
            functions.sort_unstable_by_key(|(ordinal, _)| *ordinal);
            functions.dedup_by_key(|(ordinal, _)| *ordinal);
        }
        match functions.len() {
            0 => Located::Missing,
            1 => Located::Found(functions[0].0),
            _ => candidates(functions),
        }
    }

    /// Whether a pointer to `old` in the old build and one to `new` in the
    /// new build go to the same function: matched with each other, by the
    /// name the file gives or with equal code.
    fn same_function(
        &self,
        pairs: &detail::PairMap,
        old: u32,
        new: u32,
    ) -> crate::tables::compare::Functions {
        use crate::tables::compare::Functions;
        let names = (
            observed_name(self.old_index, old as usize),
            observed_name(self.new_index, new as usize),
        );
        let found = (pairs.of(false, old), pairs.of(true, new));
        let equal_code =
            |at: Option<u32>| at.is_some_and(|at| self.diff.pairs[at as usize].identical);
        if found.0.is_some() && found.0 == found.1 {
            return if equal_code(found.0) || names.0.is_some() && names.0 == names.1 {
                Functions::Paired
            } else {
                Functions::Unknown
            };
        }
        match names {
            (Some(old), Some(new)) if old != new => Functions::Different,
            (None, _) | (_, None) if equal_code(found.0) && equal_code(found.1) => {
                Functions::Different
            }
            _ => Functions::Unknown,
        }
    }

    fn pair(&self, request: &PairRequest<'_, '_>) -> Result<Value> {
        let diff = self.diff;
        let which = self.request.side.unwrap_or(Which::Old);
        let subject = self.request.function.as_ref().expect("checked above");
        let index = match which {
            Which::Old => self.old_index,
            Which::New => self.new_index,
        };
        let session = match which {
            Which::Old => request.old,
            Which::New => request.new,
        };
        let ordinal = match self.locate(session, index, subject) {
            Located::Found(ordinal) => ordinal,
            Located::Missing => {
                return Ok(json!({
                    "status": "not_found",
                    "message": format!(
                        "No function of the {} build has that name or contains that address. Use find_function on that build, or pass side.",
                        if which == Which::Old { "old" } else { "new" }
                    ),
                }));
            }
            Located::Ambiguous(found) => {
                return Ok(json!({
                    "status": "ambiguous",
                    "side": if which == Which::Old { "old" } else { "new" },
                    "candidates": found
                        .iter()
                        .take(MAX_LOCATE_CANDIDATES)
                        .map(|(address, name)| json!({"address": hex(*address), "name": name}))
                        .collect::<Vec<_>>(),
                    "total": found.len(),
                    "message": format!(
                        "Several functions of the {} build have that name. Repeat the call with the address of the one you mean.",
                        if which == Which::Old { "old" } else { "new" }
                    ),
                }));
            }
        };
        let pairs = detail::PairMap::new(diff);
        let found = match which {
            Which::Old => diff
                .pairs
                .binary_search_by_key(&ordinal, |pair| pair.old)
                .ok(),
            Which::New => diff.pairs.iter().position(|pair| pair.new == ordinal),
        };
        let Some(at) = found else {
            let (list, label) = match which {
                Which::Old => (&diff.removed, "removed"),
                Which::New => (&diff.added, "added"),
            };
            let place = if list.contains(&ordinal) {
                label
            } else {
                "ambiguous"
            };
            return Ok(json!({
                "status": if place == "ambiguous" { "ambiguous" } else { "not_found" },
                "function": function_ref(index, ordinal, true),
                "where": place,
                "message": if place == "ambiguous" {
                    "The function has several equally good candidates in the other build and is not paired. View unmatched lists the group."
                } else if place == "removed" {
                    "The function has no counterpart in the new build: it is listed as removed."
                } else {
                    "The function has no counterpart in the old build: it is listed as added."
                },
            }));
        };
        let pair = diff.pairs[at];
        let images = (image_of(request.old)?, image_of(request.new)?);
        let (old_image, new_image) = match images {
            (Ok(old), Ok(new)) => (old, new),
            (Err(reply), _) | (_, Err(reply)) => return Ok(reply),
        };
        let old_annotated = crate::annotations::load(request.old.root, request.old.binary_id).ok();
        let new_annotated = crate::annotations::load(request.new.root, request.new.binary_id).ok();
        let old_side = detail::PairSide {
            index: self.old_index,
            features: request.old_features,
            image: &old_image,
            ordinal: pair.old,
            annotated: old_annotated.as_deref(),
        };
        let new_side = detail::PairSide {
            index: self.new_index,
            features: request.new_features,
            image: &new_image,
            ordinal: pair.new,
            annotated: new_annotated.as_deref(),
        };
        let (code, places) = detail::code(diff, &pairs, &old_side, &new_side, request.isa);
        // With each line's tokens, so a number is read as an address
        // only where the instructions it was printed from use it as one.
        let options = onecall::DecompileOptions {
            max_bytes: onecall::MAX_DECOMPILE_BYTES,
            with_evidence: true,
            ..onecall::DecompileOptions::default()
        };
        // Evidence takes more of the byte bound than text: a function it
        // cuts is read again as text alone, whose numbers are then judged
        // by the whole function's instructions.
        let decompile = |session: &Session<'_>, ordinal: u32, index: &FunctionIndex| {
            let address = index.function(ordinal as usize).address;
            let reply = onecall::decompile(session, &Subject::Address(address), options)?;
            if reply["complete_text"] == true || reply["lines"].as_array().is_none() {
                return Ok::<_, anyhow::Error>(reply);
            }
            let mut reply = onecall::decompile(
                session,
                &Subject::Address(address),
                onecall::DecompileOptions {
                    with_evidence: false,
                    ..options
                },
            )?;
            if let Some(text) = reply["pseudocode"].as_str() {
                let lines: Vec<Value> = text.lines().map(|line| json!({ "text": line })).collect();
                reply["lines"] = json!(lines);
            }
            Ok(reply)
        };
        let old_text = decompile(request.old, pair.old, self.old_index)?;
        let new_text = decompile(request.new, pair.new, self.new_index)?;
        let status_of = |reply: &Value| {
            let mut status = json!({
                "status": reply["status"],
                "complete_text": reply["complete_text"],
            });
            // A return type the text does not claim (`/*?*/`): inferred
            // from the callers of that build, or unknown. A difference in
            // it is no difference in the code.
            let return_type = &reply["decompilation"]["return_type"];
            if return_type.is_object() && return_type["status"] != "proven" {
                status["return_type"] = return_type.clone();
            }
            status
        };
        let lines = match (
            source_text(request.old, self.old_index, pair.old, &old_text),
            source_text(request.new, self.new_index, pair.new, &new_text),
        ) {
            (Some(left), Some(right)) => {
                let (old_cut, new_cut) = (text_cut(&old_text), text_cut(&new_text));
                let (mut lines, changed) = detail::pseudocode(
                    diff,
                    &pairs,
                    &old_side,
                    &new_side,
                    request.isa,
                    &left,
                    &right,
                    &places,
                    [old_cut, new_cut],
                    classed(&pair),
                    self.request.raw_lines,
                    self.request.offset,
                    self.limit,
                );
                let known = self.shared_shifts(&changed, request, &old_image, &new_image);
                if !known.is_empty() {
                    lines["shared_shifts"] = json!(known);
                }
                if old_cut.is_some() || new_cut.is_some() {
                    lines["status"] = json!("partial");
                    lines["texts_cut"] = json!({ "old": old_cut, "new": new_cut });
                    lines["cut_note"] = json!(
                        "The text of the side texts_cut names ends before the function does, so no line past the cut is compared: a difference there is not shown, and equal is null instead of true. That text ends with the line `// cut: <reason>`, so a cut on one side only shows as a changed line."
                    );
                }
                lines
            }
            _ => json!({
                "status": "failed",
                "message": "No pseudocode text for at least one side; see old_decompile and new_decompile.",
                "old_decompile": old_text.get("message").cloned().unwrap_or(old_text["status"].clone()),
                "new_decompile": new_text.get("message").cloned().unwrap_or(new_text["status"].clone()),
            }),
        };
        let mut row = self.pair_json(&pair);
        if !pair.identical && !pair.same_code {
            self.explain(&pair, &mut row);
            if !row["explained_by"].is_null() {
                row["explained_by"]["note"] = json!(slots::NOTE);
            }
        }
        let mut reply = json!({
            "status": "complete",
            "pair": row,
            "code": code,
            "pseudocode_diff": lines,
            "decompilation": { "old": status_of(&old_text), "new": status_of(&new_text) },
            "normalised": "In pseudocode lines, a matched function reads as its name (old build first) or fn_<pair>, a string address as its quoted text, an address inside the function as L<n>, and an address the function's instructions use as data_<n> when both builds are proven to have the place (off_<n>: an offset from a name that makes such an address), as data_u<n> when nothing proves which place of the other build it is, and as decompile prints it, marked differs, when the other body names nothing like it; any other number stays as decompile prints it. The lines are compared under one one-to-one mapping of variables, labels, structures, frame offsets (all moved by one amount) and data_u places for the whole function, and shown with the old side's names; a name ending in _new has no counterpart in the old text. Indentation, the order of declarations and the place of a block that is entered and left only by jumps say nothing and are not compared; a variable's type is, once per variable. lines_equal_by_use counts equal lines whose place or callee only its use matches (listed in matched_by_use; never a place the rest of the code puts elsewhere), lines_equal_with_unknown those with a value decompile does not know (?). equal is false when a line or a place differs, true only when everything the lines name is proven to correspond, and null otherwise: summary.not_proven lists what is not (text whose end nothing gives, a match by use, a frame that moved as a whole). raw_lines gives the line by line diff with each side's own names; its equal follows the same rule.",
        });
        if let Some(tables) = crate::tables::compare::tables(
            (request.old, pair.old),
            (request.new, pair.new),
            &|old, new| self.same_function(&pairs, old, new),
        ) {
            reply["tables"] = tables;
        }
        if reply["pseudocode_diff"]["status"] != "complete" {
            reply["status"] = json!("partial");
        }
        Ok(reply)
    }
}
