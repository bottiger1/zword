//! The class of a parameter from what every caller passes in it.
//!
//! A function whose address the image never takes is entered only by the
//! direct calls and jumps the image holds (`return_uses::CallerIndex`).
//! When each of them passes, in the same argument register, a pointer to
//! an object whose class is known there, the parameter points to an
//! object of the most derived class all of those are (a static type: the
//! object may be of a class derived from it).
//!
//! At a call site the argument's class is known when it is:
//! - the caller's own parameter, whose class is found the same way (or
//!   from the vtables that hold the caller, for its first parameter), with
//!   a constant offset added;
//! - an object whose vtable pointer the caller stored, or on which it
//!   called a constructor, before the call on every path.
//!
//! The functions reached that way are solved together (a least fixed
//! point: a cycle of functions passing the object round adds nothing), and
//! any caller that passes something else, or that cannot be read, leaves
//! the parameter without a class. Everything here is inferred.
//!
//! An answer reads at most [`MAX_SUMMARIES`] functions' summaries, counted
//! the same whether this process has them already or not, so that it does
//! not depend on what ran before. It is a function of the image, the class
//! model and the graphs a finished sweep has of the functions it read (what
//! single decompilations left in the store is not read): [`Answer::inputs`]
//! lists those, and a record kept beyond the process is checked against
//! them before it is used again.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use super::ClassModel;
use crate::decompile::return_uses::CallerIndex;
use crate::function_index::{Containing, FunctionIndex};
use crate::onecall::Session;

/// Direct calls (and, apart, jumps) to one function read; more leave its
/// parameters without a class.
pub const MAX_SITES: usize = 32;
/// Functions whose parameters one answer may depend on.
const MAX_NODES: usize = 32;
/// Functions whose summaries one answer may read.
const MAX_SUMMARIES: usize = 64;
/// Classes a parameter may be found to point to before it has none.
const MAX_CANDIDATES: usize = 8;
/// Arguments described per call site.
pub const MAX_ARGUMENTS: usize = 4;
const MAX_CACHED_SUMMARIES: usize = 4096;
const MAX_CACHED_ANSWERS: usize = 65_536;

/// What a call site passes in one argument register.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArgFact {
    Unknown,
    /// The caller's own parameter `index` (1-based) plus `offset`.
    Param {
        index: u32,
        offset: i64,
        /// See [`super::virtual_calls::VirtualCall::unless_rebuilt`].
        unless_rebuilt: bool,
    },
    /// A pointer to the subobject at `offset` of an object of `class`.
    Object {
        class: usize,
        offset: i64,
        unless_rebuilt: bool,
    },
}

impl ArgFact {
    /// Both facts as one; `None` when they differ.
    pub(super) fn joined(mut self, mut other: Self) -> Option<Self> {
        let rests = self.rests() | other.rests();
        for fact in [&mut self, &mut other] {
            if let Self::Param { unless_rebuilt, .. } | Self::Object { unless_rebuilt, .. } = fact {
                *unless_rebuilt = rests;
            }
        }
        (self == other).then_some(self)
    }

    fn rests(self) -> bool {
        matches!(
            self,
            Self::Param {
                unless_rebuilt: true,
                ..
            } | Self::Object {
                unless_rebuilt: true,
                ..
            }
        )
    }
}

/// The direct calls one function makes and what it passes in each.
#[derive(Debug, Clone, Default)]
pub struct Summary {
    /// `(call or jump instruction, arguments 1..)`, by instruction.
    pub sites: Vec<(u64, Vec<ArgFact>)>,
    /// `(address, size)` of every decoded instruction, by address.
    pub insns: Vec<(u64, u32)>,
}

enum Lookup<'a> {
    Site(&'a [ArgFact]),
    /// The bytes only look like a call: they lie inside another
    /// instruction the function decodes.
    Inside,
    Missing,
}

impl Summary {
    fn at(&self, site: u64) -> Lookup<'_> {
        if let Ok(found) = self.sites.binary_search_by_key(&site, |(at, _)| *at) {
            return Lookup::Site(&self.sites[found].1);
        }
        let after = self.insns.partition_point(|&(start, _)| start <= site);
        match after.checked_sub(1).map(|position| self.insns[position]) {
            Some((start, size)) if start < site && site < start + u64::from(size) => Lookup::Inside,
            _ => Lookup::Missing,
        }
    }
}

/// The class a parameter points into, from its callers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParamClass {
    pub class: usize,
    /// The subobject offset inside `class` the parameter points at.
    pub offset: i64,
    /// Direct calls and jumps it rests on.
    pub sites: usize,
    /// Some caller's object may have been rebuilt before the call
    /// ([`super::virtual_calls::VirtualCall::unless_rebuilt`]).
    pub unless_rebuilt: bool,
}

/// A function whose summary an answer read, and the stored graph it was
/// read from (`None`: no finished sweep had one).
pub type Input = (u64, Option<String>);

/// The class of a parameter from its callers, and what it was read from.
#[derive(Debug, Clone, Default)]
pub struct Answer {
    pub class: Option<ParamClass>,
    pub inputs: Arc<BTreeSet<Input>>,
}

type SummaryKey = (String, String, u64);
type AnswerKey = (String, String, u64, u32);
/// A summary and the graph it was read from.
type Read = (String, Option<Arc<Summary>>);

fn summaries() -> &'static Mutex<HashMap<SummaryKey, Read>> {
    static CACHE: OnceLock<Mutex<HashMap<SummaryKey, Read>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn answers() -> &'static Mutex<HashMap<AnswerKey, Answer>> {
    static CACHE: OnceLock<Mutex<HashMap<AnswerKey, Answer>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The image's caller index, built once per binary and process.
pub(crate) fn caller_index(session: &Session<'_>) -> Option<Arc<CallerIndex>> {
    type Built = Vec<(String, Option<Arc<CallerIndex>>)>;
    static BUILT: OnceLock<Mutex<Built>> = OnceLock::new();
    let built = BUILT.get_or_init(Default::default);
    let mut built = built.lock().unwrap_or_else(|error| error.into_inner());
    if let Some((_, index)) = built.iter().find(|(id, _)| id == session.binary_id) {
        return index.clone();
    }
    let image = match session.image() {
        Ok(Ok((_, image))) => image.clone(),
        _ => return None,
    };
    let index = CallerIndex::build(&image).map(Arc::new);
    if image.capture_failure().is_some() {
        return None;
    }
    if built.len() >= 4 {
        built.remove(0);
    }
    built.push((session.binary_id.to_owned(), index.clone()));
    index
}

/// Keep the summary of a function the caller computed anyway, from its
/// stored graph `graph`.
pub(crate) fn remember(
    session: &Session<'_>,
    index: &FunctionIndex,
    entry: u64,
    graph: &str,
    summary: Summary,
) {
    let key = (
        session.binary_id.to_owned(),
        index.index_id().to_owned(),
        entry,
    );
    let mut cache = summaries()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if cache.len() >= MAX_CACHED_SUMMARIES {
        cache.clear();
    }
    cache.insert(key, (graph.to_owned(), Some(Arc::new(summary))));
}

/// What one parameter of a function rests on while the answer is solved.
struct Node {
    function: u64,
    param: u32,
    /// `None`: some caller passes something unknown.
    known: Option<BTreeSet<(usize, i64)>>,
    /// The parameter of another node, plus an offset, each caller passes.
    edges: Vec<(usize, i64)>,
    sites: usize,
    unless_rebuilt: bool,
}

/// The class parameter `param` (1-based) of the function at `entry`
/// points into, from its callers (see the module documentation).
pub fn param_class(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &ClassModel,
    entry: u64,
    param: u32,
) -> Answer {
    let key = (
        session.binary_id.to_owned(),
        index.index_id().to_owned(),
        entry,
        param,
    );
    if let Some(known) = answers()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
        && known
            .inputs
            .iter()
            .all(|(function, graph)| graph_of(session, *function) == *graph)
    {
        return known.clone();
    }
    let mut reads = Reads::default();
    let class = solve(session, index, model, entry, param, &mut reads);
    let found = Answer {
        class,
        inputs: Arc::new(reads.inputs),
    };
    // A function no finished sweep has a graph of may get one later in this
    // process: an answer that read none is computed again.
    if found.inputs.iter().all(|(_, graph)| graph.is_some()) {
        let mut cache = answers().lock().unwrap_or_else(|error| error.into_inner());
        if cache.len() >= MAX_CACHED_ANSWERS {
            cache.clear();
        }
        cache.insert(key, found.clone());
    }
    found
}

/// The summaries one answer read, by function.
#[derive(Default)]
struct Reads {
    seen: HashMap<u64, Option<Arc<Summary>>>,
    inputs: BTreeSet<Input>,
}

impl Reads {
    /// The summary of the function at `entry`: one already read, or else
    /// one `read` gives with the graph it read (`None`: no graph), while
    /// fewer than [`MAX_SUMMARIES`] are read. Where `read` finds it (this
    /// process's caches or the store) does not change the count.
    fn summary(
        &mut self,
        entry: u64,
        read: impl FnOnce() -> (Option<String>, Option<Arc<Summary>>),
    ) -> Option<Arc<Summary>> {
        if let Some(known) = self.seen.get(&entry) {
            return known.clone();
        }
        if self.seen.len() >= MAX_SUMMARIES {
            return None;
        }
        let (graph, summary) = read();
        self.inputs.insert((entry, graph));
        self.seen.insert(entry, summary.clone());
        summary
    }
}

fn solve(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &ClassModel,
    entry: u64,
    param: u32,
    reads: &mut Reads,
) -> Option<ParamClass> {
    let callers = caller_index(session)?;
    let mut nodes: Vec<Node> = Vec::new();
    let mut by_key: HashMap<(u64, u32), usize> = HashMap::new();
    by_key.insert((entry, param), 0);
    nodes.push(Node {
        function: entry,
        param,
        known: Some(BTreeSet::new()),
        edges: Vec::new(),
        sites: 0,
        unless_rebuilt: false,
    });
    let mut next = 0;
    while next < nodes.len() {
        let (function, param) = (nodes[next].function, nodes[next].param);
        let node = next;
        next += 1;
        // The first parameter of a function a vtable holds: the class of
        // that vtable. A caller of the function itself adds nothing.
        if param == 1
            && let Some(found) = super::virtual_calls::method_class(model, index, function)
        {
            nodes[node].known = Some(BTreeSet::from([found]));
            continue;
        }
        let Some((calls, jumps)) = (!callers.may_be_taken(function))
            .then(|| callers.sites_of(function, MAX_SITES))
            .flatten()
        else {
            nodes[node].known = None;
            continue;
        };
        // A jump to the entry from the function's own body is a loop.
        let own = |site: u64| match index.containing(site) {
            Containing::Inside(holder) => holder.address == function,
            _ => false,
        };
        let sites: Vec<u64> = calls
            .into_iter()
            .chain(jumps.into_iter().filter(|&jump| !own(jump)))
            .collect();
        if sites.is_empty() {
            nodes[node].known = None;
            continue;
        }
        let mut counted = 0usize;
        let mut unknown = false;
        for site in sites {
            let Containing::Inside(holder) = index.containing(site) else {
                unknown = true;
                break;
            };
            let Some(summary) = reads.summary(holder.address, || {
                summary_of(session, index, model, holder.address)
            }) else {
                unknown = true;
                break;
            };
            let fact = match summary.at(site) {
                Lookup::Site(facts) => facts
                    .get(param as usize - 1)
                    .copied()
                    .unwrap_or(ArgFact::Unknown),
                Lookup::Inside => continue,
                Lookup::Missing => ArgFact::Unknown,
            };
            counted += 1;
            nodes[node].unless_rebuilt |= fact.rests();
            match fact {
                ArgFact::Unknown => {
                    unknown = true;
                    break;
                }
                ArgFact::Object { class, offset, .. } => {
                    if let Some(known) = &mut nodes[node].known {
                        known.insert((class, offset));
                    }
                }
                ArgFact::Param {
                    index: from,
                    offset,
                    ..
                } => {
                    let source = (holder.address, from);
                    let source = match by_key.get(&source) {
                        Some(&known) => known,
                        None if nodes.len() < MAX_NODES => {
                            by_key.insert(source, nodes.len());
                            nodes.push(Node {
                                function: source.0,
                                param: source.1,
                                known: Some(BTreeSet::new()),
                                edges: Vec::new(),
                                sites: 0,
                                unless_rebuilt: false,
                            });
                            nodes.len() - 1
                        }
                        None => {
                            unknown = true;
                            break;
                        }
                    };
                    nodes[node].edges.push((source, offset));
                }
            }
        }
        nodes[node].sites = counted;
        if unknown || counted == 0 {
            nodes[node].known = None;
        }
    }
    // The least fixed point over the edges; an unknown source makes its
    // targets unknown.
    loop {
        let mut changed = false;
        for node in 0..nodes.len() {
            let Some(mut known) = nodes[node].known.clone() else {
                continue;
            };
            let before = (known.len(), nodes[node].unless_rebuilt);
            let mut rests = before.1;
            let mut unknown = false;
            for &(source, offset) in &nodes[node].edges {
                match &nodes[source].known {
                    None => {
                        unknown = true;
                        break;
                    }
                    Some(classes) => {
                        rests |= nodes[source].unless_rebuilt;
                        known.extend(classes.iter().map(|&(class, at)| (class, at + offset)));
                    }
                }
            }
            if unknown || known.len() > MAX_CANDIDATES {
                nodes[node].known = None;
                changed = true;
            } else if (known.len(), rests) != before {
                nodes[node].known = Some(known);
                nodes[node].unless_rebuilt = rests;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let root = &nodes[0];
    let known = root.known.as_ref()?;
    let (class, offset) = common_class(model, known)?;
    Some(ParamClass {
        class,
        offset,
        sites: root.sites,
        unless_rebuilt: root.unless_rebuilt,
    })
}

/// The summary of the function at `entry` and the stored graph it is
/// read from: from this process's cache, what a sweep worker of this
/// process kept, or computed from the stored graph.
fn summary_of(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &ClassModel,
    entry: u64,
) -> (Option<String>, Option<Arc<Summary>>) {
    let Some(graph) = graph_of(session, entry) else {
        return (None, None);
    };
    let key = (
        session.binary_id.to_owned(),
        index.index_id().to_owned(),
        entry,
    );
    if let Some((of, known)) = summaries()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
        && *of == graph
    {
        return (Some(graph), known.clone());
    }
    if let Some(classes) = super::sweep_time::active(session.binary_id)
        && classes.same_inputs(model, index)
        && let Some((of, summary)) = classes.summary(entry)
        && of == graph
    {
        return (Some(graph), Some(summary));
    }
    let Ok(found) = super::virtual_calls::summary_of(session, index, model, entry, &graph) else {
        return (None, None);
    };
    let found = found.map(Arc::new);
    let mut cache = summaries()
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if cache.len() >= MAX_CACHED_SUMMARIES {
        cache.clear();
    }
    cache.insert(key, (graph.clone(), found.clone()));
    (Some(graph), found)
}

/// The graph an answer reads the function at `entry` from: the one the
/// newest finished sweep (or the exported one) recorded. Without a finished
/// sweep no other function is read ([`super::fields::sweep_texts`]).
pub(crate) fn graph_of(session: &Session<'_>, entry: u64) -> Option<String> {
    super::fields::sweep_texts(session)?
        .pin(entry)
        .map(|(_, graph)| graph.clone())
}

/// The classes whose subobject starts at offset 0 of `class`: itself and
/// its non-virtual bases placed there, directly or not.
pub(crate) fn at_zero(model: &ClassModel, class: usize) -> Vec<usize> {
    let mut out = vec![class];
    let mut work = vec![class];
    while let Some(next) = work.pop() {
        for base in &model.classes[next].bases {
            if base.direct
                && !base.virtual_base
                && base.offset == 0
                && let Some(found) = base.class
                && !out.contains(&found)
                && out.len() < 256
            {
                out.push(found);
                work.push(found);
            }
        }
    }
    out
}

/// The non-virtual bases of `class` at `offset`, directly or not.
fn bases_at(model: &ClassModel, class: usize, offset: i64) -> Vec<usize> {
    let mut out = Vec::new();
    let mut work = vec![(class, 0i64)];
    let mut steps = 0;
    while let Some((next, at)) = work.pop() {
        steps += 1;
        if steps > 1024 {
            return Vec::new();
        }
        for base in &model.classes[next].bases {
            if !base.direct || base.virtual_base {
                continue;
            }
            let Some(found) = base.class else {
                continue;
            };
            let Some(place) = at.checked_add(base.offset) else {
                continue;
            };
            if place == offset && !out.contains(&found) {
                out.push(found);
            }
            work.push((found, place));
        }
    }
    out
}

/// The most derived of `candidates`: the one every other one is placed at
/// offset 0 of.
fn most_derived(model: &ClassModel, candidates: &[usize]) -> Option<usize> {
    let mut found = candidates.iter().copied().filter(|&candidate| {
        let zero = at_zero(model, candidate);
        candidates.iter().all(|other| zero.contains(other))
    });
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// One class (and subobject offset) every pointer of `known` points into.
pub(crate) fn common_class(
    model: &ClassModel,
    known: &BTreeSet<(usize, i64)>,
) -> Option<(usize, i64)> {
    if known.len() == 1 {
        return known.iter().next().copied();
    }
    // Each pointer as one to the start of the most derived class placed
    // where it points.
    let mut starts = Vec::new();
    for &(class, offset) in known {
        let start = if offset == 0 {
            class
        } else {
            most_derived(model, &bases_at(model, class, offset))?
        };
        if !starts.contains(&start) {
            starts.push(start);
        }
    }
    let (first, rest) = starts.split_first()?;
    let shared: Vec<usize> = at_zero(model, *first)
        .into_iter()
        .filter(|candidate| {
            rest.iter()
                .all(|&other| at_zero(model, other).contains(candidate))
        })
        .collect();
    // The most derived shared class: the one every other shared class is
    // placed at offset 0 of.
    let mut found = shared.iter().copied().filter(|&candidate| {
        let zero = at_zero(model, candidate);
        shared.iter().all(|other| zero.contains(other))
    });
    let class = found.next()?;
    found.next().is_none().then_some((class, 0))
}
