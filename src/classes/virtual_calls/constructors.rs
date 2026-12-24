//! What a function does to the virtual table pointer of an object: one it
//! builds itself, or one it is passed a pointer to.
//!
//! The class model lists every function that writes the address of a table as
//! a constructor of the table's class, which it need not be: it may build an
//! object in its own frame or on the heap (a constructor the compiler inlined
//! there), or a member of the object it is given. And an object may be built
//! by a function that writes no table itself, or in the room of another
//! object, through any pointer to it.
//!
//! So there are three answers ([`State`]): an object of a class was built
//! there last on every path, nothing was built there on any path, or it is
//! not known. The last one is the answer wherever the code does not show one
//! of the others: a table written through a pointer read from memory, a call
//! that gets the object's address and is not read, paths that disagree. A
//! class is named only where every step from the building of the object to
//! its use is known.
//!
//! A pointer further on in the object may be one to a base, and the callee
//! gets back from there to the whole object with a cast. So it counts like
//! one to the object, unless no table is stored where it points: a base with
//! virtual functions has one. A member without a table, or a base without
//! one, may lead back as well: a cast goes from any base to the class, and
//! from the address after an array to its last element. Few functions do
//! that, so an unread callee that gets such an address, or one after the
//! object, does not take the class away, but the class is then not proven:
//! [`Effort::rests`] says so, and what is printed says `(unless rebuilt)`.
//!
//! What a callee does is read from its SSA values, built from the image when
//! a caller is asked about. A callee that kept the address of the object may
//! build there in a later call that does not get the address; where the code
//! that keeps it was read, the class rests on that call in the same way.
//! Nothing is said about a constructor known by its symbol, which is not
//! read.

use std::collections::{HashMap, HashSet};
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
/// Stores and calls looked at in one function.
const MAX_WALK: usize = 4096;
/// What a look at what was there before a call costs of these steps. Each is
/// a walk inside the last, and in a loop the call comes before itself.
const BEFORE_CALL_STEPS: usize = 64;
/// Calls inside calls looked into.
const MAX_DEPTH: u32 = 4;
/// Classes derived from one looked at.
const MAX_DERIVED: usize = 256;
/// Images whose answers one process keeps.
const MAX_IMAGES: usize = 4;

/// What the code up to some point has done at the place of an object's
/// virtual table pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum State {
    /// This was built there last, on every path.
    Built(Found),
    /// No table's address was written there on any path.
    Untouched,
    /// A value that is no table's address was written there last. No class
    /// comes from it; it shows that the place is no base with virtual
    /// functions.
    Plain,
    Unknown,
}

/// How much a look at the place takes into account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Look {
    /// Writes and calls that are given the object itself, where the function
    /// is known to write tables. It finds what shows; it proves nothing.
    Near,
    /// Also writes through pointers that may be to the object.
    First,
    /// Every call counts unless its code shows that it leaves the object
    /// alone.
    Sure,
}

/// The steps a look has left, and what its answer rests on.
#[derive(Debug, Clone, Copy)]
pub(super) struct Effort {
    steps: usize,
    seen: Marks,
}

/// What was passed by on the way without proof that it left the object
/// alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Marks {
    /// A callee not proven harmless got an address in the object or after
    /// it, at which no table is stored.
    unproven: bool,
    /// A callee that got the address of the object stored it outside its
    /// frame.
    kept: bool,
    /// A call that got no address of the object, and was not read.
    called: bool,
}

impl Marks {
    fn add(&mut self, other: Marks) {
        self.unproven |= other.unproven;
        self.kept |= other.kept;
        self.called |= other.called;
    }

    fn rests(self) -> bool {
        self.unproven || self.kept && self.called
    }
}

impl Effort {
    pub fn new(steps: usize) -> Self {
        Self {
            steps,
            seen: Marks::default(),
        }
    }

    /// Whether the answer holds only if the calls passed by did not build
    /// another object there.
    pub fn rests(&self) -> bool {
        self.seen.rests()
    }

    /// Takes `steps`; `None` when fewer are left.
    fn take(&mut self, steps: usize) -> Option<()> {
        self.steps = self.steps.checked_sub(steps)?;
        Some(())
    }
}

/// The place of a virtual table pointer, seen from one function.
#[derive(Debug, Clone, Copy)]
pub(super) struct Thing {
    pub root: Root,
    /// The offset from `root`; `None` stands for all of them, for a pointer
    /// that may be one to the object.
    pub offset: Option<i64>,
    /// It lies in the frame of a caller.
    pub framed: bool,
}

/// A question about a function: what it does to the object an argument
/// points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Asked {
    function: u64,
    /// The position of its argument register.
    argument: usize,
    offset: Option<i64>,
    framed: bool,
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
    /// By question and the depth still allowed: an answer that looked less
    /// deep must not stand for one that may look deeper, or answers would
    /// depend on what was asked before.
    states: Mutex<HashMap<(Asked, u32), (State, Marks)>>,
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
            states: Mutex::default(),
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

    /// Whether the function is known to write a table's address.
    fn writes(&self, function: u64) -> bool {
        self.memo.kinds.contains_key(&function)
    }

    fn state(&self, model: &ClassModel, asked: Asked, effort: &mut Effort) -> State {
        let (state, marks) = self.answer(model, asked);
        effort.seen.add(marks);
        state
    }

    fn answer(&self, model: &ClassModel, asked: Asked) -> (State, Marks) {
        const UNKNOWN: (State, Marks) = (
            State::Unknown,
            Marks {
                unproven: false,
                kept: false,
                called: false,
            },
        );
        if let (Some(&Kind::Named(class)), 0, Some(offset)) = (
            self.memo.kinds.get(&asked.function),
            asked.argument,
            asked.offset,
        ) {
            let mut tables = model.classes[class]
                .vtables
                .iter()
                .copied()
                .filter(|&table| model.vtables[table].offset == offset);
            let table = tables.next();
            if table.is_some() || offset == 0 {
                let built = State::Built(Found {
                    class,
                    offset,
                    table: table.filter(|_| tables.next().is_none()),
                });
                return (built, Marks::default());
            }
        }
        let (Some(image), Some(depth)) = (self.image, self.depth.checked_sub(1)) else {
            return UNKNOWN;
        };
        let states = || {
            self.memo
                .states
                .lock()
                .unwrap_or_else(|error| error.into_inner())
        };
        let known = states().get(&(asked, depth)).copied();
        if let Some(known) = known {
            return known;
        }
        let inner = Self { depth, ..*self };
        let found = read(image, model, asked, &inner).unwrap_or(UNKNOWN);
        // A failed read of the image may have shown an unreadable function
        // as a shorter one.
        if image.capture_failure().is_none() {
            states().insert((asked, depth), found);
        }
        found
    }
}

fn read(
    image: &Image,
    model: &ClassModel,
    asked: Asked,
    inner: &Constructors<'_>,
) -> Option<(State, Marks)> {
    let graph = analysis::analyze_function(image, asked.function, LIMITS).ok()?;
    if pipeline::has_unaccounted_gaps(&graph) || catches(&graph) {
        return None;
    }
    let (values, convention) = pipeline::values_of(&graph)?;
    drop(graph);
    Walk::new(&values, convention, model).left_behind(asked, inner)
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

impl Walk<'_> {
    /// What this function has done to the object an argument points to when
    /// it returns; `None` when it does not return in a way that is
    /// understood.
    fn left_behind(&self, asked: Asked, ctors: &Constructors<'_>) -> Option<(State, Marks)> {
        let var = *self.args.get(asked.argument)?;
        // An argument the function never reads still points somewhere.
        let root = var
            .and_then(|var| {
                let op = Op::LiveIn(var);
                self.f.values.iter().position(|value| value.op == op)
            })
            .map_or(ValueId::MAX, |id| id as ValueId);
        let thing = Thing {
            root: Root::Value(root),
            offset: asked.offset,
            framed: asked.framed,
        };
        let mut left: Option<State> = None;
        let mut effort = Effort::new(MAX_WALK);
        for block in &self.f.blocks {
            let (memory, last) = match &block.term {
                hir::Terminator::Return { values, .. } => {
                    let memory = values.iter().find_map(|&(loc, value)| {
                        matches!(loc, hir::RetLoc::Memory(_)).then_some(value)
                    });
                    // Without one the function changes no memory.
                    if memory.is_none() && !self.changes_memory() {
                        if *left.get_or_insert(State::Untouched) != State::Untouched {
                            return None;
                        }
                        continue;
                    }
                    (memory?, None)
                }
                hir::Terminator::TailCall { site, .. } => (site.mem, Some(&**site)),
                hir::Terminator::IndirectJump { targets, .. } if targets.is_empty() => return None,
                hir::Terminator::Unrecovered { .. } => return None,
                _ => continue,
            };
            let state = last
                .and_then(|site| self.through_call(site, &thing, ctors, Look::Sure, &mut effort))
                .unwrap_or_else(|| self.state(&thing, memory, ctors, Look::Sure, &mut effort));
            if state == State::Unknown || *left.get_or_insert(state) != state {
                return None;
            }
        }
        let state = left.filter(|&state| !self.is_undone(state, &thing))?;
        let mut marks = effort.seen;
        // One kept in the object itself is found only through the object.
        marks.kept |= self.kept_addresses().iter().any(|&(held, _, to, _)| {
            self.is_same(held, thing.root) && to != Root::Sp && !self.is_same(to, thing.root)
        });
        marks.unproven = marks.rests();
        Some((state, marks))
    }

    fn changes_memory(&self) -> bool {
        self.f.values.iter().any(|value| {
            matches!(
                value.op,
                Op::Store { .. } | Op::Call(_) | Op::Intrinsic { .. }
            )
        })
    }

    /// Whether the function ends the life of the object: a destructor puts
    /// back the tables of the bases, which are written after the table of a
    /// class derived from them. A constructor writes them in the other order.
    fn is_undone(&self, state: State, thing: &Thing) -> bool {
        let State::Built(found) = state else {
            return false;
        };
        self.f.values.iter().any(|value| {
            let Op::Store { addr, v, .. } = &value.op else {
                return false;
            };
            let Some(derived) = self
                .constant(*v, 4)
                .and_then(|value| self.model.by_address.get(&value))
                .and_then(|&table| self.model.vtables[table].class)
            else {
                return false;
            };
            let (root, at) = self.object(*addr);
            derived != found.class
                && self.is_same(root, thing.root)
                && Some(at) == thing.offset
                && self
                    .model
                    .descendants(found.class, MAX_DERIVED)
                    .contains(&derived)
        })
    }

    /// What was done at the place up to memory state `mem`, on every path.
    pub(super) fn state(
        &self,
        thing: &Thing,
        mem: hir::MemId,
        ctors: &Constructors<'_>,
        look: Look,
        effort: &mut Effort,
    ) -> State {
        let mut found: Option<State> = None;
        let mut work = vec![mem];
        // A state already looked at adds nothing: what reaches it was
        // counted then, and a loop hands on what entered it.
        let mut seen = HashSet::new();
        while let Some(mut mem) = work.pop() {
            let end = loop {
                if !seen.insert(mem) {
                    break None;
                }
                if effort.take(1).is_none() {
                    return State::Unknown;
                }
                match self.op(mem) {
                    Some(Op::LiveIn(_)) => break Some(State::Untouched),
                    Some(Op::Store { mem_in, addr, v }) => {
                        if let Some(end) = self.through_store(*addr, *v, thing, look) {
                            break Some(end);
                        }
                        mem = *mem_in;
                    }
                    Some(Op::Phi { inputs, .. }) => {
                        work.extend(inputs.iter().map(|&(_, input)| input));
                        break None;
                    }
                    Some(Op::CallResult {
                        call,
                        loc: hir::RetLoc::Memory(_),
                    }) => {
                        let Some(Op::Call(site)) = self.op(*call) else {
                            return State::Unknown;
                        };
                        if let Some(end) = self.through_call(site, thing, ctors, look, effort) {
                            break Some(end);
                        }
                        mem = site.mem;
                    }
                    // An atomic operation or a copy.
                    Some(Op::Result { of, .. }) if look == Look::Near => {
                        let Some(before) = self.memory_before(*of) else {
                            return State::Unknown;
                        };
                        mem = before;
                    }
                    _ => return State::Unknown,
                }
            };
            if let Some(end) = end
                && (end == State::Unknown || *found.get_or_insert(end) != end)
            {
                return State::Unknown;
            }
        }
        found.unwrap_or(State::Unknown)
    }

    fn memory_before(&self, intrinsic: ValueId) -> Option<hir::MemId> {
        let Some(Op::Intrinsic { args, .. }) = self.op(intrinsic) else {
            return None;
        };
        args.iter()
            .copied()
            .find(|&arg| self.f.value(arg).class == hir::Class::Mem)
    }

    /// What a store does at the place; `None` when nothing.
    fn through_store(&self, addr: ValueId, v: ValueId, thing: &Thing, look: Look) -> Option<State> {
        let (root, at) = self.object(addr);
        if self.is_same(root, thing.root)
            && let Some(offset) = thing.offset
        {
            let width = i64::from(self.bits(v).div_ceil(8)).max(1);
            if at.saturating_add(width) <= offset || at >= offset.saturating_add(8) {
                return None;
            }
            let table = (at == offset && self.bits(v) == 64)
                .then(|| self.constant(v, 4))
                .flatten()
                .and_then(|value| self.model.by_address.get(&value))
                .and_then(|&table| self.found(table));
            return Some(match table {
                Some(found) => State::Built(found),
                None if self.may_hold_table(v, true) => State::Unknown,
                None => State::Plain,
            });
        }
        // Any other value written where the pointer may be would leave no
        // object there.
        (look != Look::Near
            && self.may_hold_table(v, false)
            && !self.is_apart(root, thing, &mut HashSet::new()))
        .then_some(State::Unknown)
    }

    /// Whether a table's address may be `value` or a part of it, by the
    /// constants it is made from. A pointer read from memory is taken for
    /// none: only an object's own table pointer is written so, in a
    /// constructor that is passed its tables; `loaded` counts it.
    fn may_hold_table(&self, value: ValueId, loaded: bool) -> bool {
        let mut seen = HashSet::from([value]);
        let mut work = vec![value];
        while let Some(id) = work.pop() {
            if self
                .constant(id, 4)
                .is_some_and(|value| self.model.by_address.contains_key(&value))
                || seen.len() > 64
            {
                return true;
            }
            match self.op(id) {
                Some(Op::Load { addr, .. }) => {
                    // Two of them, kept in read-only data.
                    if self.bits(id) > 64 && self.constant(*addr, 4).is_some()
                        || loaded && self.bits(id) >= 64
                    {
                        return true;
                    }
                }
                Some(Op::CallResult { .. }) | None => {}
                Some(op) => op.for_each_operand(|input| {
                    if seen.insert(input) {
                        work.push(input);
                    }
                }),
            }
        }
        false
    }

    /// Whether both are the same pointer.
    fn is_same(&self, a: Root, b: Root) -> bool {
        a == b
            || self
                .param_of(a)
                .is_some_and(|a| Some(a) == self.param_of(b))
    }

    /// Whether no pointer made from `root` points into the object: one is
    /// to this function's frame and the other older than it, or one is a
    /// fixed address and the other in a frame.
    fn is_apart(&self, root: Root, thing: &Thing, seen: &mut HashSet<ValueId>) -> bool {
        if self.is_same(root, thing.root) {
            return false;
        }
        let older = |root: Root| match root {
            Root::Sp => false,
            Root::Value(id) => {
                id == ValueId::MAX || matches!(self.op(id), Some(Op::LiveIn(_) | Op::Const(_)))
            }
        };
        let Root::Value(id) = root else {
            return older(thing.root);
        };
        match self.op(id) {
            Some(Op::Const(_)) => thing.root == Root::Sp || thing.framed,
            Some(Op::LiveIn(_)) => thing.root == Root::Sp,
            Some(Op::Phi { .. } | Op::Select { .. }) => {
                if !seen.insert(id) {
                    // Around a loop: what enters it decides.
                    return true;
                }
                let inputs: Vec<ValueId> = match self.op(id) {
                    Some(Op::Phi { inputs, .. }) => {
                        inputs.iter().map(|&(_, input)| input).collect()
                    }
                    Some(Op::Select { t, f, .. }) => vec![*t, *f],
                    _ => return false,
                };
                seen.len() <= 64
                    && inputs
                        .iter()
                        .all(|&input| self.is_apart(self.object(input).0, thing, seen))
            }
            _ => false,
        }
    }

    /// What a call does at the place; `None` when nothing.
    pub(super) fn through_call(
        &self,
        site: &hir::CallSite,
        thing: &Thing,
        ctors: &Constructors<'_>,
        look: Look,
        effort: &mut Effort,
    ) -> Option<State> {
        let function = match site.target {
            Target::Direct { address } => Some(address),
            Target::Indirect { .. } => None,
        };
        if look != Look::Sure && function.is_none_or(|function| !ctors.writes(function)) {
            return None;
        }
        // The arguments that point to the object or to what it is part of,
        // and those that may.
        let mut given: Option<(usize, i64)> = None;
        // Those that point further on: the argument, unless it is on the
        // stack, and where to.
        let mut behind: Vec<(Option<usize>, i64)> = Vec::new();
        let mut maybe = Vec::new();
        for (argument, var) in self.args.iter().enumerate() {
            let Some(arg) = var.and_then(|var| {
                site.args
                    .iter()
                    .find(|arg| arg.loc == hir::ArgLoc::Register(var))
            }) else {
                continue;
            };
            let (root, at) = self.object(arg.value);
            if self.is_same(root, thing.root) {
                match thing.offset {
                    Some(offset) if at > offset => behind.push((Some(argument), at)),
                    Some(_) if given.is_some_and(|(_, known)| known >= at) => {}
                    Some(_) => given = Some((argument, at)),
                    None => maybe.push(argument),
                }
            } else if self.may_be_pointer(arg.value)
                && !self.is_apart(root, thing, &mut HashSet::new())
            {
                maybe.push(argument);
            }
        }
        // A tail call's arguments on the stack are not asked about.
        if look == Look::Sure {
            for &value in &site.stack {
                let (root, at) = self.object(value);
                if self.is_same(root, thing.root) {
                    if thing.offset.is_none_or(|offset| at <= offset) {
                        return Some(State::Unknown);
                    }
                    behind.push((None, at));
                } else if self.may_be_pointer(value)
                    && !self.is_apart(root, thing, &mut HashSet::new())
                {
                    return Some(State::Unknown);
                }
            }
        }
        let ask = |argument, offset, effort: &mut Effort| {
            function.map_or(State::Unknown, |function| {
                let asked = Asked {
                    function,
                    argument,
                    offset,
                    framed: thing.framed || thing.root == Root::Sp,
                };
                ctors.state(self.model, asked, effort)
            })
        };
        let is_asked = given.is_some() || !behind.is_empty() || !maybe.is_empty();
        // The answer for one argument covers the others: the callee's
        // arguments may all point to the same object there.
        let first_behind = || {
            behind
                .iter()
                .find_map(|&(argument, at)| argument.map(|argument| (argument, at)))
        };
        if let (Some((argument, at)), Some(offset)) = (given.or_else(first_behind), thing.offset) {
            let state = if let Target::Indirect { value } = site.target {
                // A virtual function of the object itself or of its base
                // there, whose table is known.
                if effort.take(BEFORE_CALL_STEPS).is_none() {
                    return Some(State::Unknown);
                }
                let place = Thing {
                    offset: Some(at.max(offset)),
                    ..*thing
                };
                let before = self.state(&place, site.mem, ctors, look, effort);
                match self.virtual_target(value, &place, before, ctors, effort) {
                    None => State::Unknown,
                    Some(function) => {
                        let asked = Asked {
                            function,
                            argument,
                            offset: Some(offset - at),
                            framed: thing.framed || thing.root == Root::Sp,
                        };
                        ctors.state(self.model, asked, effort)
                    }
                }
            } else {
                ask(argument, Some(offset - at), effort)
            };
            match state {
                State::Untouched => return None,
                State::Unknown if given.is_none() => {}
                state => return Some(state),
            }
        }
        if behind
            .iter()
            .any(|&(_, at)| !self.is_plain(thing, at, site.mem, ctors, effort))
        {
            return Some(State::Unknown);
        }
        effort.seen.called |= !is_asked;
        if look != Look::Near
            && maybe
                .into_iter()
                .any(|argument| ask(argument, None, effort) != State::Untouched)
        {
            return Some(State::Unknown);
        }
        (look == Look::Sure && self.is_shared(thing, site, ctors, effort)).then_some(State::Unknown)
    }

    /// Whether the object at `thing`, which was seen being built, holds no
    /// table at offset `at` from the same root: what is there is no base
    /// with virtual functions. An answer that passes by a call for this is
    /// not proven ([`Effort::rests`]).
    fn is_plain(
        &self,
        thing: &Thing,
        at: i64,
        mem: hir::MemId,
        ctors: &Constructors<'_>,
        effort: &mut Effort,
    ) -> bool {
        if effort.take(BEFORE_CALL_STEPS).is_none() {
            return false;
        }
        let place = Thing {
            offset: Some(at),
            ..*thing
        };
        let is_plain = match self.state(&place, mem, ctors, Look::Sure, effort) {
            State::Plain => true,
            // A frame has no object in it when its function starts. Any
            // other place may: there the function has to build this one
            // itself.
            State::Untouched => {
                thing.root == Root::Sp
                    || matches!(
                        self.state(thing, mem, ctors, Look::Sure, effort),
                        State::Built(_)
                    )
            }
            State::Built(_) | State::Unknown => false,
        };
        effort.seen.unproven |= is_plain;
        is_plain
    }

    /// The function a virtual call with target `value` runs, where the call
    /// is one of the object at `thing`, in state `before` there.
    fn virtual_target(
        &self,
        value: ValueId,
        thing: &Thing,
        before: State,
        ctors: &Constructors<'_>,
        effort: &mut Effort,
    ) -> Option<u64> {
        let State::Built(Found {
            table: Some(table), ..
        }) = before
        else {
            return None;
        };
        let load = self.vtable_shape(value)?;
        if !self.is_same(load.root, thing.root)
            || Some(load.offset) != thing.offset
            || self.state(thing, load.mem, ctors, Look::Sure, effort) != before
        {
            return None;
        }
        match self.model.vtables[table].slots.get(load.slot)? {
            SlotTarget::Code(function) => Some(*function),
            _ => None,
        }
    }

    fn may_be_pointer(&self, value: ValueId) -> bool {
        self.bits(value) >= 64
            && match self.op(self.follow(value)) {
                Some(Op::Ext { v, .. }) => self.bits(*v) >= 64,
                Some(Op::Cmp { .. } | Op::Cond { .. } | Op::FlagBit { .. }) => false,
                _ => true,
            }
    }

    /// Whether the function itself keeps the object's address where a call
    /// that is not passed it in a register may find it: outside its frame,
    /// in a part of the frame the call gets a pointer to, or in a slot it
    /// never reads itself, as an argument on the stack.
    fn is_shared(
        &self,
        thing: &Thing,
        site: &hir::CallSite,
        ctors: &Constructors<'_>,
        effort: &mut Effort,
    ) -> bool {
        self.kept_addresses().iter().any(|&(held, at, to, slot)| {
            if !self.is_same(held, thing.root) {
                return false;
            }
            let frame = Thing {
                root: Root::Sp,
                offset: Some(slot),
                framed: false,
            };
            let is_found = to != Root::Sp
                || !self.reads_slot(slot)
                || site.args.iter().any(|arg| {
                    let (root, at) = self.object(arg.value);
                    root == Root::Sp
                        && (at <= slot || !self.is_plain(&frame, at, site.mem, ctors, effort))
                });
            is_found
                && (thing.offset.is_none_or(|offset| at <= offset)
                    || !self.is_plain(thing, at, site.mem, ctors, effort))
        })
    }

    fn reads_slot(&self, slot: i64) -> bool {
        self.f.values.iter().any(|value| {
            matches!(&value.op, Op::Load { addr, .. } if self.parts(*addr) == (Root::Sp, slot))
        })
    }

    /// The pointers the function stores: root and offset of the pointer, and
    /// of where it is stored.
    fn kept_addresses(&self) -> &[(Root, i64, Root, i64)] {
        self.kept.get_or_init(|| {
            let mut kept = Vec::new();
            for value in &self.f.values {
                let Op::Store { addr, v, .. } = &value.op else {
                    continue;
                };
                if self.bits(*v) < 64 {
                    continue;
                }
                let (to, slot) = self.object(*addr);
                // Two pointers may be put together in one wide store.
                let mut seen = HashSet::from([*v]);
                let mut work = vec![*v];
                while let Some(id) = work.pop() {
                    let (held, at) = self.object(id);
                    let is_pointer = self.bits(id) == 64;
                    if is_pointer {
                        kept.push((held, at, to, slot));
                    }
                    let joins = matches!(self.op(id), Some(Op::Phi { .. } | Op::Select { .. }));
                    if (!is_pointer || joins)
                        && !matches!(self.op(id), Some(Op::Load { .. } | Op::CallResult { .. }))
                        && let Some(op) = self.op(id)
                    {
                        op.for_each_operand(|input| {
                            if seen.len() <= 64 && seen.insert(input) {
                                work.push(input);
                            }
                        });
                    }
                }
            }
            kept
        })
    }
}
