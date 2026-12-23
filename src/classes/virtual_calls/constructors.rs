//! What a function leaves in the object its first argument points to, for the
//! functions that write the address of a virtual table.
//!
//! The class model lists such a function as a constructor of the table's
//! class, which it need not be: it may build an object in its own frame or
//! on the heap (a constructor the compiler inlined there), or build a member
//! of the object it is given. A call to it says something about an object
//! the caller passes only when
//!
//! - the function's symbol names it a constructor, or
//! - its own code leaves a table's address at a constant offset from its
//!   first argument on every path it returns on ([`Written`]).
//!
//! The second is read from the function's SSA values, built from the image
//! when a caller is asked about, once per function.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use super::{Found, Op, Root, Target, ValueId, Walk};
use crate::analysis::{self, FunctionGraph, Limits};
use crate::classes::{ClassModel, SlotTarget, Source};
use crate::decompile::{hir, pipeline};
use crate::image::Image;

/// Bounds of the analysis of one function; a larger one says nothing.
const LIMITS: Limits = Limits {
    max_instructions: 8192,
    max_blocks: 1024,
};
/// Stores and calls looked at per place of one function.
const MAX_WALK: usize = 4096;
/// Places in one object.
const MAX_PLACES: usize = 64;
/// Constructors inside constructors looked into.
const MAX_DEPTH: u32 = 4;
/// Images whose answers one process keeps.
const MAX_IMAGES: usize = 4;

/// What a function leaves in the object its first argument points to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Written {
    /// The table whose address is at an offset from the argument on every
    /// return, by offset.
    pub tables: Vec<(i64, usize)>,
    /// It may write a table's address into the object elsewhere, or on some
    /// path only, or its code is not understood.
    pub maybe: bool,
}

impl Written {
    fn unknown() -> Self {
        Self {
            tables: Vec::new(),
            maybe: true,
        }
    }

    pub fn at(&self, offset: i64) -> Option<usize> {
        self.tables
            .iter()
            .find(|&&(at, _)| at == offset)
            .map(|&(_, table)| table)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A constructor of this one class by its symbol.
    Named(usize),
    /// Writes the address of some table.
    Writer,
}

/// The answers of one image and class model, kept by the process.
#[derive(Debug, Default)]
pub(crate) struct Memo {
    kinds: HashMap<u64, Kind>,
    /// By function and the depth still allowed: an answer that looked less
    /// deep must not stand for one that may look deeper, or answers would
    /// depend on what was asked before.
    written: Mutex<HashMap<(u64, u32), Arc<Written>>>,
}

impl Memo {
    pub fn new(model: &ClassModel) -> Self {
        let mut kinds: HashMap<u64, Kind> = HashMap::new();
        // Tables without a class: the classes list their own writers below. A
        // function its own table holds is a method or destructor.
        for table in model.vtables.iter().filter(|table| table.class.is_none()) {
            for &function in &table.stores {
                if !table.slots.contains(&SlotTarget::Code(function)) {
                    kinds.insert(function, Kind::Writer);
                }
            }
        }
        // A symbol says more than the tables the function writes, which for
        // a class with bases are also those of the bases.
        let mut named: HashMap<u64, Option<usize>> = HashMap::new();
        for (class, entry) in model.classes.iter().enumerate() {
            for &(function, source) in &entry.constructors {
                if source != Source::Symbol {
                    kinds.entry(function).or_insert(Kind::Writer);
                    continue;
                }
                named
                    .entry(function)
                    .and_modify(|known| {
                        if *known != Some(class) {
                            *known = None;
                        }
                    })
                    .or_insert(Some(class));
            }
        }
        for (function, class) in named {
            kinds.insert(function, class.map_or(Kind::Writer, Kind::Named));
        }
        Self {
            kinds,
            written: Mutex::default(),
        }
    }

    /// The answers for `model`, the class model of `binary_id` made with the
    /// function index `index_id`.
    pub fn of(binary_id: &str, index_id: &str, model: &ClassModel) -> Arc<Self> {
        type Key = (String, String, bool);
        type Kept = Vec<(Key, Arc<Memo>)>;
        static KEPT: OnceLock<Mutex<Kept>> = OnceLock::new();
        let key = (binary_id.to_owned(), index_id.to_owned(), model.stores_read);
        let mut kept = KEPT
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some((_, memo)) = kept.iter().find(|(known, _)| *known == key) {
            return memo.clone();
        }
        let memo = Arc::new(Self::new(model));
        if kept.len() >= MAX_IMAGES {
            kept.remove(0);
        }
        kept.push((key, memo.clone()));
        memo
    }
}

/// What a direct call says about the object passed as its first argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Effect {
    /// The function writes no table's address that is known of.
    None,
    /// A constructor of the class.
    Constructs(usize),
    Writes(Arc<Written>),
}

/// The constructors of one image, as one resolution asks for them.
#[derive(Clone, Copy)]
pub(crate) struct Constructors<'a> {
    pub image: Option<&'a Image>,
    pub memo: &'a Memo,
    depth: u32,
}

impl<'a> Constructors<'a> {
    pub fn new(image: Option<&'a Image>, memo: &'a Memo) -> Self {
        Self {
            image,
            memo,
            depth: MAX_DEPTH,
        }
    }

    pub(super) fn effect(&self, model: &ClassModel, function: u64) -> Effect {
        match self.memo.kinds.get(&function) {
            None => Effect::None,
            Some(&Kind::Named(class)) => Effect::Constructs(class),
            Some(Kind::Writer) => Effect::Writes(self.written(model, function)),
        }
    }

    fn written(&self, model: &ClassModel, function: u64) -> Arc<Written> {
        let (Some(image), Some(depth)) = (self.image, self.depth.checked_sub(1)) else {
            return Arc::new(Written::unknown());
        };
        let key = (function, depth);
        let known = |key| {
            self.memo
                .written
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .get(&key)
                .cloned()
        };
        if let Some(known) = known(key) {
            return known;
        }
        let inner = Self { depth, ..*self };
        let found = Arc::new(read(image, model, function, &inner).unwrap_or_else(Written::unknown));
        // A failed read of the image may have shown an unreadable function
        // as a shorter one.
        if image.capture_failure().is_none() {
            self.memo
                .written
                .lock()
                .unwrap_or_else(|error| error.into_inner())
                .insert(key, found.clone());
        }
        found
    }
}

fn read(
    image: &Image,
    model: &ClassModel,
    function: u64,
    inner: &Constructors<'_>,
) -> Option<Written> {
    let graph = analysis::analyze_function(image, function, LIMITS).ok()?;
    if pipeline::has_unaccounted_gaps(&graph) || catches(&graph) {
        return None;
    }
    let (values, convention) = pipeline::values_of(&graph)?;
    drop(graph);
    Walk::new(&values, convention, model).written(inner)
}

/// Whether a handler of the function may catch an exception: the function may
/// then return on a path its graph has only as a detached entry.
fn catches(graph: &FunctionGraph) -> bool {
    graph.exception_cleanup.as_ref().is_some_and(|cleanup| {
        cleanup
            .evidence
            .call_sites
            .iter()
            .filter(|row| row.landing_pad.is_some())
            .any(|row| {
                row.action.is_some()
                    && (row.clauses.is_empty()
                        || row.clauses.iter().any(|clause| clause.filter > 0))
            })
    })
}

/// Where a write of a table's address goes, as seen from the object the
/// first argument points to.
pub(super) enum Place {
    /// At this offset from it.
    Inside(i64),
    /// To the function's frame, a fixed address, a fresh object or what a
    /// pointer read from memory points to: not that object, whose class no
    /// such write changes.
    Elsewhere,
    Unknown,
}

impl Walk<'_> {
    /// [`Written`] of this function; `None` when it does not return in a way
    /// that is understood.
    fn written(&self, ctors: &Constructors<'_>) -> Option<Written> {
        let mut places = BTreeSet::new();
        let mut maybe = false;
        let mut object = None;
        for value in &self.f.values {
            let Op::Store { addr, v, .. } = &value.op else {
                continue;
            };
            let Some(sure) = self.stores_table(*v) else {
                continue;
            };
            let (root, offset) = self.object(*addr);
            match self.place(root, offset) {
                Place::Inside(offset) => {
                    maybe |= !sure || object.is_some_and(|known| known != root);
                    object = Some(root);
                    places.insert(offset);
                }
                Place::Elsewhere => {}
                Place::Unknown => maybe = true,
            }
        }
        let mut ends = Vec::new();
        for block in &self.f.blocks {
            match &block.term {
                hir::Terminator::Return { values, .. } => {
                    let memory = values.iter().find_map(|&(loc, value)| {
                        matches!(loc, hir::RetLoc::Memory(_)).then_some(value)
                    });
                    ends.push((memory?, None));
                }
                hir::Terminator::TailCall { site, .. } => ends.push((site.mem, Some(&**site))),
                hir::Terminator::IndirectJump { targets, .. } if targets.is_empty() => return None,
                hir::Terminator::Unrecovered { .. } => return None,
                _ => {}
            }
        }
        let mut tables = Vec::new();
        if let Some(root) = object
            && !ends.is_empty()
        {
            if places.len() > MAX_PLACES {
                return None;
            }
            for offset in places {
                let mut budget = MAX_WALK;
                let mut found = None;
                let same = ends.iter().all(|&(memory, last)| {
                    let table = self
                        .object_table_at_end(root, offset, memory, last, ctors, &mut budget)
                        .and_then(|found| found.table);
                    table.is_some() && *found.get_or_insert(table) == table
                });
                match found.flatten().filter(|_| same) {
                    Some(table) => tables.push((offset, table)),
                    None => maybe = true,
                }
            }
        }
        Some(Written { tables, maybe })
    }

    fn object_table_at_end(
        &self,
        root: Root,
        offset: i64,
        memory: ValueId,
        last: Option<&hir::CallSite>,
        ctors: &Constructors<'_>,
        budget: &mut usize,
    ) -> Option<Found> {
        if let Some(site) = last
            && let Some(step) = self.through_call(site, root, offset, ctors)
        {
            return step;
        }
        self.object_class(root, offset, memory, ctors, budget)
    }

    /// Whether `value` is a table's address, for certain or on some path;
    /// `None` when it is none.
    fn stores_table(&self, value: ValueId) -> Option<bool> {
        let table = |id| {
            self.constant(id, 4)
                .is_some_and(|value| self.model.by_address.contains_key(&value))
        };
        if table(value) {
            return Some(true);
        }
        let mut seen = HashSet::from([value]);
        let mut work = vec![value];
        while let Some(id) = work.pop() {
            let inputs: Vec<ValueId> = match self.op(id) {
                Some(Op::Phi { inputs, .. }) => inputs.iter().map(|&(_, input)| input).collect(),
                Some(Op::Select { t, f, .. }) => vec![*t, *f],
                _ => continue,
            };
            for input in inputs {
                if table(input) || seen.len() > 64 {
                    return Some(false);
                }
                if seen.insert(input) {
                    work.push(input);
                }
            }
        }
        None
    }

    pub(super) fn place(&self, root: Root, offset: i64) -> Place {
        let Root::Value(id) = root else {
            return Place::Elsewhere;
        };
        match self.op(id) {
            Some(Op::Const(_)) => Place::Elsewhere,
            Some(Op::LiveIn(_)) => match self.param_of(root) {
                Some(1) => Place::Inside(offset),
                Some(_) => Place::Elsewhere,
                None => Place::Unknown,
            },
            // A pointer kept in the frame may be the argument itself.
            Some(Op::Load { addr, .. }) => match self.parts(*addr) {
                (Root::Sp, _) => Place::Unknown,
                _ => Place::Elsewhere,
            },
            // A callee may hand back the pointer it was given, as an MSVC
            // constructor does.
            Some(Op::CallResult {
                call,
                loc: hir::RetLoc::Integer(_),
            }) => {
                let Some(Op::Call(site)) = self.op(*call) else {
                    return Place::Unknown;
                };
                let given = matches!(site.target, Target::Indirect { .. })
                    || site.args.iter().any(|arg| {
                        let (root, _) = self.object(arg.value);
                        !matches!(self.place(root, 0), Place::Elsewhere)
                    });
                if given {
                    Place::Unknown
                } else {
                    Place::Elsewhere
                }
            }
            _ => Place::Unknown,
        }
    }
}
