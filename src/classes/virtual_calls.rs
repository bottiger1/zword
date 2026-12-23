//! Virtual call resolution in one function.
//!
//! The decompiler's SSA values of the function are read (the same pipeline
//! the data-flow tools run, in memory; nothing is stored). An indirect call
//! is a virtual call when its target is `load(load(obj + o) + k)`: the
//! object's vtable pointer at subobject offset `o`, slot `k / 8`. Frame
//! slots are followed from a load to the store that wrote them (unoptimised
//! code keeps `this` on the stack), assuming, as the data-flow tools do,
//! that a frame slot whose address is never taken is written only by the
//! function itself.
//!
//! The object's class comes from, in order:
//! 1. `vtable_store`: a store of a known vtable address point reaches the
//!    vtable-pointer load, for example after an inlined constructor.
//! 2. `constructor`: the vtable-pointer load reads memory from a constructor
//!    called with the object as its first argument: one by its symbol, or a
//!    function whose own code leaves a table's address in the object its
//!    first argument points to ([`constructors`]).
//! 3. `this_of_method`: the object is the first parameter of a function that
//!    a class's vtable holds or whose symbol names it a const member (an
//!    unqualified member may be static): a static type.
//! 4. `parameter_type`: the object is a parameter whose type the function's
//!    mangled name states (`use(Animal const*)`): a static type. A member
//!    that may be static leaves the parameters' positions open, and so does
//!    a function that may return its result in memory.
//! 5. `applied_type`: a parameter type applied through the annotation layer
//!    (`type.function_signature` entries, read by their C spelling): a static
//!    type.
//! 6. `callers`: the object is a parameter every caller in the image passes
//!    an object of a known class in ([`propagate`](super::propagate)): a
//!    static type.
//! 7. `constructed`: a vtable pointer was stored into the object, or a
//!    constructor called on it, earlier on every path, with calls between
//!    (which may not change its vtable pointer, but cannot change its
//!    class): a static type.
//!
//! A class whose table ends before the slot is not named for the call.
//!
//! Everything here is inferred and says so.

use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use anyhow::{Result, bail};

use super::propagate::{self, ArgFact, ParamClass};
use super::{ClassModel, SlotTarget};
use crate::decompile::{
    callees,
    calls::{self, CalleeSource},
    condense_alias::Aliasing,
    hir::{self, ArgLoc, Op, RetLoc, Target, Terminator, ValueId, VarId},
    pipeline::{self, SsaDocument},
};
use crate::function_index::FunctionIndex;
use crate::ir::BinaryOp;
use crate::onecall::Session;
use crate::ssa::Variable;

mod constructors;
pub(crate) use constructors::{Constructors, Memo};
use constructors::{Effect, Place};

/// Virtual call sites read per function.
pub const MAX_SITES: usize = 4096;
/// Lines one call is placed on.
pub const MAX_COPIES: usize = 16;
/// Overriders listed per call.
pub const MAX_OVERRIDERS: usize = 16;
const MAX_GRAPH_INSTRUCTIONS: usize = 65_536;
const MAX_GRAPH_BLOCKS: usize = 4_096;
const MAX_FOLLOW: usize = 16;
const MAX_STORE_WALK: usize = 256;
const MAX_CACHED: usize = 64;

/// How the object's class was found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Basis {
    VtableStore {
        at: u64,
    },
    Constructor {
        call: u64,
        function: u64,
    },
    ThisOfMethod,
    ParameterType {
        index: u32,
        spelled: String,
    },
    AppliedType {
        index: u32,
        spelled: String,
    },
    /// Every direct call and jump to the function (`sites` of them) passes
    /// an object of the class in parameter `parameter`.
    Callers {
        parameter: u32,
        sites: usize,
        /// The subobject offset the parameter points at.
        offset: i64,
    },
    /// A vtable store or constructor call at an earlier point of the
    /// function reaches the call through other calls.
    Constructed,
}

impl VirtualCall {
    /// `Class::slot_N` for the call's slot.
    pub fn slot_name(&self, model: &ClassModel) -> String {
        match (self.table, self.class) {
            (Some(table), _) => model.slot_name(table, self.slot),
            (None, Some(class)) => format!("{}::slot_{}", model.classes[class].name, self.slot),
            (None, None) => format!("slot_{}", self.slot),
        }
    }
}

impl Basis {
    pub fn name(&self) -> &'static str {
        match self {
            Basis::VtableStore { .. } => "vtable_store",
            Basis::Constructor { .. } => "constructor",
            Basis::ThisOfMethod => "this_of_method",
            Basis::ParameterType { .. } => "parameter_type",
            Basis::AppliedType { .. } => "applied_type",
            Basis::Callers { .. } => "callers",
            Basis::Constructed => "constructed",
        }
    }

    /// The basis gives the object's dynamic class, not only a static type.
    pub fn dynamic(&self) -> bool {
        matches!(self, Basis::VtableStore { .. } | Basis::Constructor { .. })
    }
}

/// One resolved virtual call.
#[derive(Debug, Clone)]
pub struct VirtualCall {
    /// The call instruction.
    pub site: u64,
    /// The object's class; `None` for a table without RTTI.
    pub class: Option<usize>,
    /// The table read; `None` when the class has no table at that
    /// subobject offset in this image (only derived classes' tables exist).
    pub table: Option<usize>,
    pub slot: usize,
    /// Subobject offset of the vtable pointer used.
    pub offset: i64,
    pub target: Option<SlotTarget>,
    pub basis: Basis,
    /// Other functions the slot holds in classes derived from a static type.
    pub overriders: Vec<(usize, u64)>,
    /// Whether each of `overriders` is proven to override the static
    /// type's entry (see `Walk::overriders`).
    pub overriders_proven: bool,
    /// Some class derives from the static type other than through primary
    /// bases: what it holds for the slot, in another of its tables, is not
    /// followed, so `overriders` may leave out classes.
    pub overriders_elsewhere: bool,
    /// `overriders` stopped at [`MAX_OVERRIDERS`] (or the derived classes
    /// looked at at their bound) with more classes left: more may
    /// override.
    pub overriders_capped: bool,
}

/// The virtual calls of one function.
#[derive(Debug, Clone, Default)]
pub struct Resolution {
    pub entry: u64,
    pub calls: Vec<VirtualCall>,
    /// Indirect calls of the vtable shape whose class is not known.
    pub unresolved: Vec<(u64, usize)>,
    /// Indirect calls seen.
    pub indirect: usize,
    pub truncated: bool,
    /// The text the resolution's own decompilation printed, one line per
    /// entry, and the line of each indirect call instruction in it: a
    /// stored decompilation without call-site evidence (a sweep's) that
    /// prints the same text finds its calls' lines here.
    pub text: PrintedCalls,
    /// The functions whose summaries the parameter classes from callers
    /// were read from, with their stored graphs ([`propagate::Answer`]).
    pub inputs: BTreeSet<propagate::Input>,
}

/// Lines of a decompilation and where its indirect calls are printed.
#[derive(Debug, Clone, Default)]
pub struct PrintedCalls {
    /// SHA-256 of the lines' texts, each followed by a newline.
    pub digest: [u8; 32],
    pub lines: usize,
    /// `(call instruction, lines)`, by instruction: a block the text shows
    /// more than once prints its calls on each copy.
    pub calls: BTreeMap<u64, Vec<usize>>,
}

impl PrintedCalls {
    pub fn of(lines: &[crate::decompile::SourceLine]) -> Self {
        let mut calls = BTreeMap::new();
        for (position, line) in lines.iter().enumerate() {
            for site in line.call_sites.iter().filter(|site| site.indirect) {
                let lines: &mut Vec<usize> = calls.entry(site.source.address).or_default();
                if lines.len() < MAX_COPIES && !lines.contains(&position) {
                    lines.push(position);
                }
            }
        }
        Self {
            digest: text_digest(lines.iter().map(|line| line.text.as_str())),
            lines: lines.len(),
            calls,
        }
    }
}

/// SHA-256 of `lines`, each followed by a newline.
pub fn text_digest<'l>(lines: impl Iterator<Item = &'l str>) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    for line in lines {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().into()
}

type CacheKey = (String, String, u64, String, BTreeMap<u32, String>);

fn cache() -> &'static Mutex<Vec<(CacheKey, Arc<Resolution>)>> {
    static CACHE: OnceLock<Mutex<Vec<(CacheKey, Arc<Resolution>)>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// Resolve the virtual calls of the function at `entry` in its stored
/// graph `graph` (an artifact ID). `Ok(Err(reason))` when the function
/// cannot be analysed.
pub fn resolve(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &ClassModel,
    entry: u64,
    graph: &str,
) -> Result<std::result::Result<Arc<Resolution>, String>> {
    // Types applied to the parameters are an input: a later apply_type
    // gives another resolution.
    let applied = applied_parameter_types(session, entry);
    let key = (
        session.binary_id.to_owned(),
        index.index_id().to_owned(),
        entry,
        graph.to_owned(),
        applied.clone(),
    );
    if let Some((_, hit)) = cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .iter()
        .find(|(known, hit)| {
            *known == key
                && hit
                    .inputs
                    .iter()
                    .all(|(function, graph)| propagate::graph_of(session, *function) == *graph)
        })
    {
        return Ok(Ok(hit.clone()));
    }
    // What a sweep worker of this process kept for the function, unless a
    // parameter it asked about has a class from its callers.
    if applied.is_empty()
        && let Some(classes) = super::sweep_time::active(session.binary_id)
        && classes.same_inputs(model, index)
        && let Some((kept, asked)) = classes.resolution(entry, graph)
    {
        let mut inputs = BTreeSet::new();
        let mut none = true;
        for &param in &asked {
            let answer = propagate::param_class(session, index, model, entry, param);
            inputs.extend(answer.inputs.iter().cloned());
            none &= answer.class.is_none();
        }
        if none {
            let mut resolution = (*kept).clone();
            resolution.inputs = inputs;
            let resolution = Arc::new(resolution);
            remember_resolution(key, &resolution);
            return Ok(Ok(resolution));
        }
    }
    let function = match ssa_of(session, entry, Some(graph))? {
        Ok(function) => function,
        Err(reason) => return Ok(Err(reason)),
    };
    let symbol = own_symbol(index, entry, model.format == "macho");
    let (function, convention, callees, text) = function;
    let walk = Walk::new(&function, convention, model);
    let image = opened_image(session);
    let memo = Memo::of(session.binary_id, index.index_id(), model);
    let ctors = Constructors::new(image.as_deref(), &memo);
    // What this function passes its callees, for their parameters' classes.
    propagate::remember(session, index, entry, graph, walk.summary(&ctors));
    let inputs = std::cell::RefCell::new(BTreeSet::new());
    let from_callers = |param: u32| {
        let answer = propagate::param_class(session, index, model, entry, param);
        inputs.borrow_mut().extend(answer.inputs.iter().cloned());
        answer.class
    };
    let mut resolution = walk.resolve(
        entry,
        symbol.as_ref(),
        &applied,
        &*callees,
        &ctors,
        &from_callers,
    );
    resolution.text = text;
    resolution.inputs = inputs.into_inner();
    let resolution = Arc::new(resolution);
    remember_resolution(key, &resolution);
    Ok(Ok(resolution))
}

/// Keep a resolution for this process, unless it asked for a function no
/// finished sweep had a graph of: a later sweep may have one.
fn remember_resolution(key: CacheKey, resolution: &Arc<Resolution>) {
    if resolution.inputs.iter().any(|(_, graph)| graph.is_none()) {
        return;
    }
    let mut cache = cache().lock().unwrap_or_else(|error| error.into_inner());
    if cache.len() >= MAX_CACHED {
        cache.remove(0);
    }
    cache.push((key, resolution.clone()));
}

/// Keep what the export reads of the function at `entry` that a sweep
/// worker just decompiled from `graph` ([`super::sweep_time`]): its
/// summary, and its virtual calls resolved without parameter classes from
/// callers, with the parameters it asked about.
pub(crate) fn sweep_observe(
    classes: &super::sweep_time::SweepClasses,
    entry: u64,
    graph: &str,
    output: &pipeline::Output,
    callees: &dyn CalleeSource,
    image: &crate::image::Image,
) {
    let SsaDocument::Pruned(ssa) = &output.ssa else {
        return;
    };
    let convention = calls::function_convention(&output.ir, output.side.as_ref());
    let walk = Walk::new(&ssa.function, convention, &classes.model);
    let ctors = Constructors::new(Some(image), &classes.memo);
    let summary = walk.summary(&ctors);
    let symbol = own_symbol(&classes.index, entry, classes.model.format == "macho");
    let asked = std::cell::RefCell::new(BTreeSet::new());
    let mut resolution = walk.resolve(
        entry,
        symbol.as_ref(),
        &BTreeMap::new(),
        callees,
        &ctors,
        &|param| {
            asked.borrow_mut().insert(param);
            None
        },
    );
    resolution.text = PrintedCalls::of(&output.decompilation.lines);
    let kept = super::sweep_time::Kept {
        graph: graph.to_owned(),
        resolution: Arc::new(resolution),
        asked: asked.into_inner(),
    };
    classes.keep(entry, graph, summary, Some(kept));
}

/// The direct calls of the function at `entry` and what it passes in them
/// ([`propagate::Summary`]), from its stored graph `graph`; `None` when the
/// decompiler does not read the graph into SSA values.
pub(crate) fn summary_of(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &ClassModel,
    entry: u64,
    graph: &str,
) -> Result<Option<propagate::Summary>> {
    let Ok((function, convention, _, _)) = ssa_of(session, entry, Some(graph))? else {
        return Ok(None);
    };
    let walk = Walk::new(&function, convention, model);
    let image = opened_image(session);
    let memo = Memo::of(session.binary_id, index.index_id(), model);
    Ok(Some(
        walk.summary(&Constructors::new(image.as_deref(), &memo)),
    ))
}

fn opened_image(session: &Session<'_>) -> Option<Arc<crate::image::Image>> {
    match session.image() {
        Ok(Ok((_, image))) => Some(image.clone()),
        _ => None,
    }
}

/// The SSA function of the stored graph `graph` of the function at `entry`
/// (the best stored one when `None`), its calling convention's stack
/// pointer and argument registers, and where its decompilation prints its
/// calls.
#[allow(clippy::type_complexity)]
fn ssa_of(
    session: &Session<'_>,
    entry: u64,
    graph: Option<&str>,
) -> Result<
    std::result::Result<
        (
            hir::Function,
            Option<crate::ir::CallConvention>,
            Arc<callees::CalleeNames>,
            PrintedCalls,
        ),
        String,
    >,
> {
    let graph = match crate::store::load_function_graph(
        session.root,
        session.binary_id,
        entry,
        graph,
        MAX_GRAPH_INSTRUCTIONS,
        MAX_GRAPH_BLOCKS,
    ) {
        Ok((graph, _)) => graph,
        Err(error) => return Ok(Err(format!("{error:#}"))),
    };
    let image = match session.image()? {
        Ok((_, image)) => Some(image.clone()),
        Err(_) => None,
    };
    let names = callees::for_binary(session.root, session.binary_id, image.as_deref());
    let context = pipeline::Context::current();
    // Call sites are recorded whatever the profile stores, as a sweep
    // worker records them ([`sweep_observe`]): the lines a record places
    // calls on do not depend on which of the two resolved them.
    let output = crate::decompile::emit_text::with_call_sites(|| {
        pipeline::run_owned_with(graph, &context, names.as_ref())
    });
    if context.is_cancelled() {
        bail!("the analysis was cancelled before it finished");
    }
    let convention = calls::function_convention(&output.ir, output.side.as_ref());
    let text = PrintedCalls::of(&output.decompilation.lines);
    match output.ssa {
        SsaDocument::Pruned(ssa) => Ok(Ok((ssa.function, convention, names, text))),
        SsaDocument::Legacy(_) => Ok(Err(
            "the decompiler has no SSA value graph for this function".to_owned(),
        )),
    }
}

/// The function's own symbol, decoded.
fn own_symbol(
    index: &FunctionIndex,
    entry: u64,
    macho: bool,
) -> Option<super::demangle::ItaniumSymbol> {
    let function = index.at_entry(entry)?;
    let name = index.function_name(&function)?;
    let raw = if macho {
        name.name.strip_prefix('_').unwrap_or(name.name)
    } else {
        name.name
    };
    raw.starts_with("_Z")
        .then(|| super::demangle::itanium_symbol(raw))
        .flatten()
}

/// Parameter types applied to the function through the annotation layer,
/// by parameter number (1-based), as their C spelling.
pub(crate) fn applied_parameter_types(session: &Session<'_>, entry: u64) -> BTreeMap<u32, String> {
    let mut out = BTreeMap::new();
    let Ok(set) = crate::annotations::load(session.root, session.binary_id) else {
        return out;
    };
    let Some(signature) = set.get(
        "type.function_signature",
        &crate::annotations::address_key(entry),
    ) else {
        return out;
    };
    if let Some(params) = signature.value["params"].as_array() {
        for (position, param) in params.iter().take(32).enumerate() {
            let spelled = param["type"]["c"]
                .as_str()
                .or_else(|| param["c"].as_str())
                .or_else(|| param["type"].as_str());
            if let Some(spelled) = spelled {
                out.insert(position as u32 + 1, spelled.chars().take(256).collect());
            }
        }
    }
    out
}

/// The class a pointer or reference type spelling names: `Animal const*`,
/// `struct Animal *const`, `const ns::Foo &`.
pub fn pointee_class(spelled: &str, model: &ClassModel) -> Option<usize> {
    let text = spelled.trim();
    let object = if let Some((object, qualifiers)) = text.rsplit_once('*')
        && qualifiers
            .split_whitespace()
            .all(|word| matches!(word, "const" | "volatile" | "restrict"))
    {
        object
    } else {
        text.strip_suffix("&&").or_else(|| text.strip_suffix('&'))?
    };
    let mut words = object
        .split_whitespace()
        .filter(|word| !matches!(*word, "const" | "volatile" | "struct" | "class" | "union"));
    let name = words.next()?;
    if name.ends_with(['*', '&']) || words.next().is_some() {
        return None;
    }
    model.class(name)
}

/// A value as a root and a constant offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Root {
    Sp,
    Value(ValueId),
}

/// The class of an object, as a store of its vtable pointer or a call that
/// builds it says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Found {
    class: usize,
    /// The subobject offset inside `class`.
    offset: i64,
    /// The table whose address is there, when that is known.
    table: Option<usize>,
}

struct VptrLoad {
    root: Root,
    offset: i64,
    slot: usize,
    value: ValueId,
    mem: hir::MemId,
}

struct Walk<'a> {
    f: &'a hir::Function,
    model: &'a ClassModel,
    convention: Option<crate::ir::CallConvention>,
    aliasing: OnceCell<Aliasing>,
    sp: Option<VarId>,
    args: Vec<Option<VarId>>,
    /// x86-64 rax when it is not an argument register (CFG dispatch).
    rax: Option<VarId>,
}

fn register(function: &hir::Function, root: &str) -> Option<VarId> {
    function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root: name } if name == root))
        .map(|index| index as VarId)
}

impl<'a> Walk<'a> {
    fn new(
        f: &'a hir::Function,
        convention: Option<crate::ir::CallConvention>,
        model: &'a ClassModel,
    ) -> Self {
        let sp = convention
            .and_then(calls::stack_pointer)
            .and_then(|root| register(f, root));
        let args: Vec<Option<VarId>> = convention
            .map(calls::argument_registers)
            .unwrap_or_default()
            .iter()
            .map(|root| register(f, root))
            .collect();
        let rax = (!args
            .iter()
            .flatten()
            .any(|&var| Some(var) == register(f, "rax")))
        .then(|| register(f, "rax"))
        .flatten();
        Self {
            f,
            model,
            convention,
            aliasing: OnceCell::new(),
            sp,
            args,
            rax,
        }
    }

    fn op(&self, id: ValueId) -> Option<&'a Op> {
        self.f.values.get(id as usize).map(|value| &value.op)
    }

    fn bits(&self, id: ValueId) -> u16 {
        self.f.values.get(id as usize).map_or(0, |value| value.bits)
    }

    fn aliasing(&self) -> &Aliasing {
        self.aliasing
            .get_or_init(|| Aliasing::new(self.f, self.convention))
    }

    /// The first instruction a value was computed by.
    fn insn(&self, id: ValueId) -> Option<u32> {
        let value = self.f.values.get(id as usize)?;
        self.f.origins.members(value.origin).first().copied()
    }

    fn address(&self, id: ValueId) -> Option<u64> {
        self.f
            .insns
            .get(self.insn(id)? as usize)
            .map(|insn| insn.address)
    }

    fn constant(&self, id: ValueId, depth: u32) -> Option<u64> {
        let value = self.f.values.get(id as usize)?;
        match &value.op {
            Op::Const(constant) => Some(constant.get() as u64),
            _ if depth == 0 => None,
            Op::Bin(BinaryOp::Add, a, b) => Some(
                self.constant(*a, depth - 1)?
                    .wrapping_add(self.constant(*b, depth - 1)?),
            ),
            Op::Ext { signed: false, v } | Op::Extract { lo: 0, v } => self.constant(*v, depth - 1),
            _ => None,
        }
    }

    fn signed(&self, constant: u64, id: ValueId) -> i64 {
        match self.bits(id) {
            32 => i64::from(constant as u32 as i32),
            16 => i64::from(constant as u16 as i16),
            8 => i64::from(constant as u8 as i8),
            _ => constant as i64,
        }
    }

    /// `id` as a root and an offset, through additions of constants.
    fn parts(&self, mut id: ValueId) -> (Root, i64) {
        let mut offset = 0i64;
        for _ in 0..32 {
            match self.op(id) {
                Some(Op::LiveIn(var)) if Some(*var) == self.sp => return (Root::Sp, offset),
                Some(Op::Bin(BinaryOp::Add, a, b)) => {
                    if let Some(c) = self.constant(*b, 4) {
                        offset = offset.wrapping_add(self.signed(c, *b));
                        id = *a;
                    } else if let Some(c) = self.constant(*a, 4) {
                        offset = offset.wrapping_add(self.signed(c, *a));
                        id = *b;
                    } else {
                        break;
                    }
                }
                Some(Op::Bin(BinaryOp::Subtract, a, b)) => {
                    let Some(c) = self.constant(*b, 4) else {
                        break;
                    };
                    offset = offset.wrapping_sub(self.signed(c, *b));
                    id = *a;
                }
                Some(Op::Ext { v, .. } | Op::Extract { lo: 0, v }) if self.bits(*v) >= 32 => {
                    id = *v;
                }
                _ => break,
            }
        }
        (Root::Value(id), offset)
    }

    /// The value a frame slot load reads, following stores back.
    fn frame_value(&self, load: ValueId, mut mem: ValueId, offset: i64) -> Option<ValueId> {
        for _ in 0..MAX_STORE_WALK {
            match self.op(mem)? {
                Op::Store { mem_in, addr, v } => {
                    let (root, at) = self.parts(*addr);
                    if root == Root::Sp && at == offset && self.bits(*v) == self.bits(load) {
                        return Some(*v);
                    }
                    if !self.aliasing().store_misses_load(self.f, mem, load) {
                        return None;
                    }
                    mem = *mem_in;
                }
                Op::CallResult {
                    call,
                    loc: hir::RetLoc::Memory(_),
                } if self.aliasing().private_stack_access(self.f, load) => {
                    let Op::Call(site) = self.op(*call)? else {
                        return None;
                    };
                    mem = site.mem;
                }
                _ => return None,
            }
        }
        None
    }

    /// Follow loads of frame slots to the values stored there.
    fn follow(&self, mut id: ValueId) -> ValueId {
        for _ in 0..MAX_FOLLOW {
            match self.op(id) {
                Some(Op::Load { mem, addr }) => {
                    let (root, offset) = self.parts(*addr);
                    if root != Root::Sp {
                        break;
                    }
                    match self.frame_value(id, *mem, offset) {
                        Some(stored) => id = stored,
                        None => break,
                    }
                }
                Some(Op::Ext { v, .. } | Op::Extract { lo: 0, v }) if self.bits(*v) >= 32 => {
                    id = *v
                }
                Some(Op::Result { of, index }) => match self.authenticated(*of, *index) {
                    Some(pointer) => id = pointer,
                    None => break,
                },
                _ => break,
            }
        }
        id
    }

    /// The pointer operand of an AArch64 pointer authentication (`autda`,
    /// `autdza`, `xpacd`) whose result `index` is its destination register:
    /// authenticating a vtable pointer does not change what it points to.
    fn authenticated(&self, of: ValueId, index: u8) -> Option<ValueId> {
        let Op::Intrinsic { name, args } = self.op(of)? else {
            return None;
        };
        let hir::IntrinsicDef::Effect {
            effect,
            reads,
            writes,
            ..
        } = self.f.intrinsics.get(*name as usize)?
        else {
            return None;
        };
        let crate::ir::Effect::Aarch64PointerAuth {
            pointer: crate::ir::Value::Read { location },
            destination: Some(destination),
            ..
        } = effect.as_ref()
        else {
            return None;
        };
        let crate::ir::Location::Register { slice } = location.as_ref() else {
            return None;
        };
        let root = |var: VarId| match &self.f.vars.get(var as usize)?.variable {
            Variable::Register { root } => Some(root.as_str()),
            _ => None,
        };
        let written = *writes.get(usize::from(index))?;
        let written = root(written)?;
        if &*destination.root != written {
            return None;
        }
        let position = reads
            .iter()
            .position(|&var| root(var).is_some_and(|name| &*slice.root == name))?;
        args.get(position).copied()
    }

    /// A value's root object and offset, through frame slots.
    fn object(&self, id: ValueId) -> (Root, i64) {
        let (root, offset) = self.parts(self.follow(id));
        match root {
            Root::Value(base) => {
                let followed = self.follow(base);
                if followed != base {
                    let (inner, more) = self.parts(followed);
                    return (inner, offset.wrapping_add(more));
                }
                (root, offset)
            }
            Root::Sp => (root, offset),
        }
    }

    fn param_of(&self, root: Root) -> Option<u32> {
        let Root::Value(id) = root else {
            return None;
        };
        match self.op(id)? {
            Op::LiveIn(var) => self
                .args
                .iter()
                .position(|known| *known == Some(*var))
                .map(|position| position as u32 + 1),
            _ => None,
        }
    }

    /// The receiver, slot and memory of a call target `load(load(obj + o) + k)`.
    fn vtable_shape(&self, target: ValueId) -> Option<VptrLoad> {
        let target = self.follow(target);
        let Op::Load { addr, .. } = self.op(target)? else {
            return None;
        };
        let (Root::Value(table), slot) = self.parts(self.follow(*addr)) else {
            return None;
        };
        let table = self.follow(table);
        let Op::Load { addr, mem } = self.op(table)? else {
            return None;
        };
        if self.bits(table) != 64
            || slot < 0
            || slot % 8 != 0
            || slot >= 8 * super::MAX_SLOTS as i64
        {
            return None;
        }
        let (root, offset) = self.object(*addr);
        Some(VptrLoad {
            root,
            offset,
            slot: (slot / 8) as usize,
            value: table,
            mem: *mem,
        })
    }

    /// Every memory path must reach the same write or constructor. A write
    /// with an unknown address or value can clobber the vptr, and an unknown
    /// call can clobber it as well.
    fn reaching_table(
        &self,
        load: &VptrLoad,
        mut mem: hir::MemId,
        ctors: &Constructors<'_>,
        budget: &mut usize,
        depth: usize,
    ) -> Option<(usize, Basis)> {
        loop {
            *budget = budget.checked_sub(1)?;
            match self.op(mem)? {
                Op::Store { mem_in, addr, v } => {
                    let (root, offset) = self.object(*addr);
                    if root == load.root && offset == load.offset && self.bits(*v) == 64 {
                        let table = *self.model.by_address.get(&self.constant(*v, 4)?)?;
                        return Some((
                            table,
                            Basis::VtableStore {
                                at: self.address(mem)?,
                            },
                        ));
                    }
                    if !self.aliasing().store_misses_load(self.f, mem, load.value) {
                        return None;
                    }
                    mem = *mem_in;
                }
                Op::Phi { inputs, .. } => {
                    let depth = depth.checked_sub(1)?;
                    let ((_, first), rest) = inputs.split_first()?;
                    let evidence = self.reaching_table(load, *first, ctors, budget, depth)?;
                    return rest
                        .iter()
                        .all(|(_, input)| {
                            self.reaching_table(load, *input, ctors, budget, depth)
                                .as_ref()
                                == Some(&evidence)
                        })
                        .then_some(evidence);
                }
                Op::CallResult {
                    call,
                    loc: hir::RetLoc::Memory(_),
                } => {
                    return self.constructor_table(load, *call, ctors);
                }
                _ => return None,
            }
        }
    }

    fn constructor_table(
        &self,
        load: &VptrLoad,
        call: ValueId,
        ctors: &Constructors<'_>,
    ) -> Option<(usize, Basis)> {
        let Op::Call(site) = self.op(call)? else {
            return None;
        };
        let Target::Direct { address } = site.target else {
            return None;
        };
        let (root, offset) = self.first_argument(site)?;
        if root != load.root {
            return None;
        }
        let subobject = load.offset.checked_sub(offset)?;
        let table = match ctors.effect(self.model, address) {
            Effect::None => return None,
            Effect::Constructs(class) => {
                let mut tables = self.model.classes[class]
                    .vtables
                    .iter()
                    .copied()
                    .filter(|&table| self.model.vtables[table].offset == subobject);
                let table = tables.next()?;
                if tables.next().is_some() {
                    return None;
                }
                table
            }
            Effect::Writes(written) => written.at(subobject)?,
        };
        Some((
            table,
            Basis::Constructor {
                call: self.address(call)?,
                function: address,
            },
        ))
    }

    /// The object a call's first argument points to, and where in it.
    fn first_argument(&self, site: &hir::CallSite) -> Option<(Root, i64)> {
        let first = self.args.first().copied().flatten()?;
        let arg = site
            .args
            .iter()
            .find(|arg| arg.loc == hir::ArgLoc::Register(first))?;
        Some(self.object(arg.value))
    }

    fn resolve(
        &self,
        entry: u64,
        symbol: Option<&super::demangle::ItaniumSymbol>,
        applied: &BTreeMap<u32, String>,
        callees: &dyn CalleeSource,
        ctors: &Constructors<'_>,
        from_callers: &dyn Fn(u32) -> Option<ParamClass>,
    ) -> Resolution {
        let mut out = Resolution {
            entry,
            ..Default::default()
        };
        let mut sites = Vec::new();
        for (id, value) in self.f.values.iter().enumerate() {
            let id = id as ValueId;
            let Op::Call(site) = &value.op else {
                continue;
            };
            // A Control Flow Guard dispatch (`call [__guard_dispatch_icall_fptr]`)
            // takes the real target in rax.
            let target = self.guard_target(site, callees).or(match site.target {
                Target::Indirect { value } => Some(value),
                Target::Direct { .. } => None,
            });
            if let (Some(at), Some(target)) = (self.address(id), target) {
                sites.push((at, target));
            }
        }
        // Indirect tail calls and jumps out of the function.
        for block in &self.f.blocks {
            let target = match &block.term {
                hir::Terminator::TailCall { site, .. } => match site.target {
                    Target::Indirect { value } => value,
                    Target::Direct { .. } => continue,
                },
                hir::Terminator::IndirectJump {
                    target, targets, ..
                } if targets.is_empty() => *target,
                _ => continue,
            };
            let Some(last) = (block.first_insn + block.insn_count).checked_sub(1) else {
                continue;
            };
            if let Some(insn) = self.f.insns.get(last as usize) {
                sites.push((insn.address, target));
            }
        }
        out.indirect = sites.len();
        // `this` of a method: the classes whose tables hold this function,
        // or whose member the symbol names.
        let method_class = self.method_class(entry, symbol);
        let mut seen = HashSet::new();
        for (site, target) in sites {
            if out.calls.len() + out.unresolved.len() >= MAX_SITES {
                out.truncated = true;
                break;
            }
            if !seen.insert(site) {
                continue;
            }
            let Some(load) = self.vtable_shape(target) else {
                continue;
            };
            let VptrLoad {
                root,
                offset,
                slot,
                mem,
                ..
            } = load;
            // 1 and 2. A store or constructor that wrote the loaded vptr.
            let mut budget = MAX_STORE_WALK;
            if let Some((table, basis)) =
                self.reaching_table(&load, mem, ctors, &mut budget, MAX_FOLLOW)
            {
                if self.lacks_slot(table, slot) {
                    out.unresolved.push((site, slot));
                    continue;
                }
                let entry_table = &self.model.vtables[table];
                out.calls.push(VirtualCall {
                    site,
                    class: entry_table.class,
                    table: Some(table),
                    slot,
                    offset: entry_table.class.map_or(offset, |_| entry_table.offset),
                    target: entry_table.slots.get(slot).cloned(),
                    basis,
                    overriders: Vec::new(),
                    overriders_proven: true,
                    overriders_elsewhere: false,
                    overriders_capped: false,
                });
                continue;
            }
            let param = self.param_of(root);
            // 3. `this` of a method.
            let mut found = None;
            if param == Some(1)
                && let Some((class, this_offset)) = method_class
            {
                found = Some((class, this_offset + offset, Basis::ThisOfMethod));
            }
            // 3b. `this` of a function that only a table without RTTI holds:
            // the call reads that same table.
            if found.is_none()
                && param == Some(1)
                && offset == 0
                && method_class.is_none()
                && let Some(table) = self.anonymous_table(entry)
            {
                out.calls.push(VirtualCall {
                    site,
                    class: None,
                    table: Some(table),
                    slot,
                    offset,
                    target: self.model.vtables[table].slots.get(slot).cloned(),
                    basis: Basis::ThisOfMethod,
                    overriders: Vec::new(),
                    overriders_proven: true,
                    overriders_elsewhere: false,
                    overriders_capped: false,
                });
                continue;
            }
            // 4. The parameter's type in the mangled name.
            if found.is_none()
                && let (Some(index), Some(symbol)) = (param, symbol)
            {
                let position = self.declared_position(index, symbol, method_class.is_some());
                if let Some(spelled) = position.and_then(|p| symbol.params.get(p))
                    && let Some(class) = pointee_class(spelled, self.model)
                {
                    found = Some((
                        class,
                        offset,
                        Basis::ParameterType {
                            index,
                            spelled: spelled.clone(),
                        },
                    ));
                }
            }
            // 5. A type applied to the parameter.
            if found.is_none()
                && let Some(index) = param
                && let Some(spelled) = applied.get(&index)
                && let Some(class) = pointee_class(spelled, self.model)
            {
                found = Some((
                    class,
                    offset,
                    Basis::AppliedType {
                        index,
                        spelled: spelled.clone(),
                    },
                ));
            }
            // 6. What every caller passes in the parameter.
            if found.is_none()
                && let Some(index) = param
                && let Some(passed) = from_callers(index)
            {
                found = Some((
                    passed.class,
                    passed.offset + offset,
                    Basis::Callers {
                        parameter: index,
                        sites: passed.sites,
                        offset: passed.offset,
                    },
                ));
            }
            // 7. An earlier vtable store or constructor call, through calls.
            if found.is_none()
                && param.is_none()
                && let Some(object) =
                    self.object_class(root, offset, mem, ctors, &mut MAX_STORE_WALK.clone())
            {
                found = Some((object.class, object.offset, Basis::Constructed));
            }
            let Some((class, subobject, basis)) = found else {
                out.unresolved.push((site, slot));
                continue;
            };
            let table = self.model.classes[class]
                .vtables
                .iter()
                .copied()
                .find(|&table| self.model.vtables[table].offset == subobject);
            // The object is of a derived class the code knows of (it was
            // cast to it): the class has no such function to name.
            if table.is_some_and(|table| self.lacks_slot(table, slot)) {
                out.unresolved.push((site, slot));
                continue;
            }
            let target = table.and_then(|table| self.model.vtables[table].slots.get(slot).cloned());
            if table.is_none() && subobject != 0 {
                out.unresolved.push((site, slot));
                continue;
            }
            let (overriders, overriders_proven, overriders_elsewhere, overriders_capped) =
                self.overriders(class, subobject, slot);
            if table.is_none() && overriders.is_empty() {
                out.unresolved.push((site, slot));
                continue;
            }
            out.calls.push(VirtualCall {
                site,
                class: Some(class),
                table,
                slot,
                offset: subobject,
                target,
                basis,
                overriders,
                overriders_proven,
                overriders_elsewhere,
                overriders_capped,
            });
        }
        out
    }

    /// Whether `table` ends before `slot`.
    fn lacks_slot(&self, table: usize, slot: usize) -> bool {
        let table = &self.model.vtables[table];
        slot >= table.slots.len() && !matches!(table.end, "slot_bound" | "unreadable")
    }

    /// Whether every way out of the function may return its first argument,
    /// as one that returns a class in memory does (System V x86-64 ABI,
    /// 3.2.3). A compiler sets RAX from its own copy of that pointer, not
    /// from what a callee returned, so a call's result is none; a tail call
    /// that passes the pointer on may be one.
    fn hands_back_first(&self) -> bool {
        let Some(&Some(first)) = self.args.first() else {
            return true;
        };
        let is_rax = |loc: &RetLoc| {
            matches!(&self.f.vars[loc.var() as usize].variable,
                Variable::Register { root } if root == "rax")
        };
        let mut exits = 0;
        for block in &self.f.blocks {
            let back = match &block.term {
                Terminator::Return { values, .. } => values
                    .iter()
                    .find(|(loc, _)| is_rax(loc))
                    .is_none_or(|&(_, value)| self.may_be(value, first, &mut HashSet::new())),
                Terminator::TailCall { site, .. } => site
                    .args
                    .iter()
                    .find(|arg| arg.loc == ArgLoc::Register(first))
                    .is_none_or(|arg| self.may_be(arg.value, first, &mut HashSet::new())),
                _ => continue,
            };
            if !back {
                return false;
            }
            exits += 1;
        }
        exits > 0
    }

    /// Whether `id` may be the entry value of `var`; at a join, on every
    /// path into it.
    fn may_be(&self, id: ValueId, var: VarId, seen: &mut HashSet<ValueId>) -> bool {
        let id = self.follow(id);
        if !seen.insert(id) {
            return true;
        }
        match self.op(id) {
            Some(Op::LiveIn(of)) => *of == var,
            Some(Op::Phi { inputs, .. }) => inputs
                .iter()
                .all(|&(_, input)| self.may_be(input, var, seen)),
            // Saved in the frame, where the load is not followed.
            Some(Op::Load { addr, .. }) => matches!(self.object(*addr).0, Root::Sp),
            Some(Op::Const(_) | Op::CallResult { .. } | Op::Bin(..) | Op::Ext { .. }) => false,
            _ => self.bits(id) == 64,
        }
    }

    /// Which of the parameters its symbol lists the function takes in its
    /// argument register `index` (1-based); `None` where that is not known.
    ///
    /// A member of a class takes `this` before the listed ones unless it is
    /// static, which only a structor, a cv-qualifier or a vtable holding
    /// the function (`held`) rules out. A function that returns a class in
    /// memory takes a pointer to it first, which its symbol does not say, and a base-object structor of a class with a
    /// virtual base takes a VTT after `this`. Outside the Microsoft
    /// convention a floating-point parameter takes none of these registers
    /// and one passed by value any number of them.
    fn declared_position(
        &self,
        index: u32,
        symbol: &super::demangle::ItaniumSymbol,
        held: bool,
    ) -> Option<usize> {
        use super::demangle::Structor;
        use crate::ir::CallConvention;
        let class = symbol
            .scope
            .as_deref()
            .and_then(|scope| self.model.class(scope));
        let register = if symbol.structor.is_some() || symbol.is_const || held {
            index.checked_sub(2)?
        } else if class.is_none() {
            index.checked_sub(1)?
        } else {
            return None;
        } as usize;
        if self.convention == Some(CallConvention::MicrosoftX64) {
            return Some(register);
        }
        match symbol.structor {
            Some(Structor::Constructor(kind) | Structor::Destructor(kind)) => {
                let virtual_base = class.is_none_or(|class| {
                    let bases = &self.model.classes[class].bases;
                    bases.iter().any(|base| base.virtual_base)
                });
                if !matches!(kind, 0 | 1 | 3) && virtual_base {
                    return None;
                }
            }
            None => {
                if self.hands_back_first() {
                    return None;
                }
            }
        }
        let mut before = 0;
        for (position, spelled) in symbol.params.iter().enumerate() {
            match spelled.trim_end() {
                "float" | "double" => continue,
                "bool" | "char" | "signed char" | "unsigned char" | "wchar_t" | "char16_t"
                | "char32_t" | "short" | "unsigned short" | "int" | "unsigned int" | "long"
                | "unsigned long" | "long long" | "unsigned long long" => {}
                text if text.ends_with(['*', '&'])
                    || (text.contains("(*)") && !text.contains("::*)")) => {}
                _ => return None,
            }
            if before == register {
                return Some(position);
            }
            before += 1;
        }
        None
    }

    /// The direct calls and tail jumps of the function and what it passes
    /// in their first argument registers.
    fn summary(&self, ctors: &Constructors<'_>) -> propagate::Summary {
        let facts = |site: &hir::CallSite| -> Vec<ArgFact> {
            self.args
                .iter()
                .take(propagate::MAX_ARGUMENTS)
                .map(|var| {
                    let Some(var) = var else {
                        return ArgFact::Unknown;
                    };
                    site.args
                        .iter()
                        .find(|arg| arg.loc == hir::ArgLoc::Register(*var))
                        .map_or(ArgFact::Unknown, |arg| {
                            self.arg_fact(arg.value, site.mem, ctors)
                        })
                })
                .collect()
        };
        let mut sites = Vec::new();
        for (id, value) in self.f.values.iter().enumerate() {
            if let Op::Call(site) = &value.op
                && matches!(site.target, Target::Direct { .. })
                && let Some(at) = self.address(id as ValueId)
            {
                sites.push((at, facts(site)));
            }
        }
        for block in &self.f.blocks {
            if let hir::Terminator::TailCall { site, .. } = &block.term
                && matches!(site.target, Target::Direct { .. })
                && let Some(last) = (block.first_insn + block.insn_count).checked_sub(1)
                && let Some(insn) = self.f.insns.get(last as usize)
            {
                sites.push((insn.address, facts(site)));
            }
        }
        sites.sort_by_key(|(at, _)| *at);
        // One instruction is one site; two values of it are not told apart.
        let mut kept: Vec<(u64, Vec<ArgFact>)> = Vec::with_capacity(sites.len());
        for (at, facts) in sites {
            match kept.last_mut() {
                Some((last, known)) if *last == at => {
                    if *known != facts {
                        known.iter_mut().for_each(|fact| *fact = ArgFact::Unknown);
                    }
                }
                _ => kept.push((at, facts)),
            }
        }
        let mut insns: Vec<(u64, u32)> = self
            .f
            .insns
            .iter()
            .map(|insn| (insn.address, insn.size))
            .collect();
        insns.sort_unstable();
        insns.dedup();
        propagate::Summary { sites: kept, insns }
    }

    /// What a call passes in one argument (see [`propagate`]).
    fn arg_fact(&self, value: ValueId, mem: hir::MemId, ctors: &Constructors<'_>) -> ArgFact {
        let (root, offset) = self.object(value);
        if let Some(index) = self.param_of(root) {
            return ArgFact::Param { index, offset };
        }
        let mut budget = MAX_STORE_WALK;
        match self.object_class(root, offset, mem, ctors, &mut budget) {
            Some(found) => ArgFact::Object {
                class: found.class,
                offset: found.offset,
            },
            None => ArgFact::Unknown,
        }
    }

    /// The class of the object `root + offset` points into at memory state
    /// `mem`: from the last vtable pointer stored there, or the last
    /// constructor called on it, on every path. Calls, which do not change
    /// an object's class, and stores of anything but a vtable address are
    /// passed by; so are stores of one elsewhere in the same object, on
    /// the other side of the frame boundary, or into another object than
    /// the one the function's first argument points to.
    fn object_class(
        &self,
        root: Root,
        offset: i64,
        mem: hir::MemId,
        ctors: &Constructors<'_>,
        budget: &mut usize,
    ) -> Option<Found> {
        let mut found: Option<Found> = None;
        let mut work = vec![mem];
        // A state already looked at adds nothing: what reaches it was
        // counted then, and a loop hands on what entered it.
        let mut seen = HashSet::new();
        while let Some(mut mem) = work.pop() {
            let end = loop {
                if !seen.insert(mem) {
                    break None;
                }
                *budget = budget.checked_sub(1)?;
                match self.op(mem)? {
                    Op::Store { mem_in, addr, v } => {
                        if let Some(end) = self.through_store(*addr, *v, root, offset) {
                            break Some(end?);
                        }
                        mem = *mem_in;
                    }
                    Op::Phi { inputs, .. } => {
                        work.extend(inputs.iter().map(|&(_, input)| input));
                        break None;
                    }
                    Op::CallResult {
                        call,
                        loc: hir::RetLoc::Memory(_),
                    } => {
                        let Op::Call(site) = self.op(*call)? else {
                            return None;
                        };
                        if let Some(end) = self.through_call(site, root, offset, ctors) {
                            break Some(end?);
                        }
                        mem = site.mem;
                    }
                    _ => return None,
                }
            };
            if let Some(end) = end
                && *found.get_or_insert(end) != end
            {
                return None;
            }
        }
        found
    }

    /// What a store says about the class of the object `root + offset`
    /// points into: `None` when nothing, `Some(None)` when it may change it
    /// in a way that is not known.
    fn through_store(
        &self,
        addr: ValueId,
        v: ValueId,
        root: Root,
        offset: i64,
    ) -> Option<Option<Found>> {
        let (at_root, at) = self.object(addr);
        if at_root == root && at == offset {
            if self.bits(v) != 64 {
                return Some(None);
            }
            return Some(
                self.constant(v, 4)
                    .and_then(|value| self.model.by_address.get(&value))
                    .and_then(|&table| self.found(table)),
            );
        }
        // Only a vtable address stored where the object's vtable pointer
        // may be changes its class: any other value there would leave no
        // object.
        let table = self
            .constant(v, 4)
            .is_some_and(|value| self.model.by_address.contains_key(&value));
        if !table {
            return None;
        }
        let width = i64::from(self.bits(v).div_ceil(8)).max(1);
        let ends = |at: i64, size: i64| at.checked_add(size);
        let apart = at_root == root
            && (ends(at, width).is_some_and(|end| end <= offset)
                || ends(offset, 8).is_some_and(|end| at >= end));
        let other_side = (at_root == Root::Sp) != (root == Root::Sp);
        let other_object =
            self.param_of(root) == Some(1) && matches!(self.place(at_root, at), Place::Elsewhere);
        (!apart && !other_side && !other_object).then_some(None)
    }

    /// What a call says about the class of the object `root + offset`
    /// points into, as [`Self::through_store`].
    fn through_call(
        &self,
        site: &hir::CallSite,
        root: Root,
        offset: i64,
        ctors: &Constructors<'_>,
    ) -> Option<Option<Found>> {
        let Target::Direct { address } = site.target else {
            return None;
        };
        let (at_root, at) = self.first_argument(site)?;
        if at_root != root {
            return None;
        }
        // An object built further on in this one, a member, is another.
        let inside = offset.checked_sub(at).filter(|&inside| inside >= 0)?;
        match ctors.effect(self.model, address) {
            Effect::None => None,
            Effect::Constructs(class) => Some(Some(Found {
                class,
                offset: inside,
                table: None,
            })),
            Effect::Writes(written) => match written.at(inside) {
                Some(table) => Some(self.found(table)),
                None if written.maybe => Some(None),
                // An object of the class that starts where the argument
                // points.
                None => written
                    .at(0)
                    .and_then(|table| self.found(table))
                    .filter(|start| start.offset == 0)
                    .map(|start| {
                        Some(Found {
                            offset: inside,
                            table: None,
                            ..start
                        })
                    }),
            },
        }
    }

    /// The object whose vtable pointer holds the address of `table`; `None`
    /// for a table without a class.
    fn found(&self, table: usize) -> Option<Found> {
        let entry = &self.model.vtables[table];
        Some(Found {
            class: entry.class?,
            offset: entry.offset,
            table: Some(table),
        })
    }

    /// The classes derived from `class` whose entry in `slot` the call may
    /// run instead of `class`'s, whether each is proven to override it, and
    /// whether some derived class was not followed (it derives from `class`
    /// other than through primary bases, or the call reads a subobject
    /// other than the primary one). An entry is inherited, and left out,
    /// when it is the entry of the nearest class above on the primary path
    /// up to `class` whose table is in the image, or a member of `class`
    /// itself by its symbol. A member by symbol of a class between, whose
    /// own table is not in the image, overrides for that class (listed
    /// under it, once). An entry overrides when it differs from such a
    /// table's entry, or when its symbol names it a member of the derived
    /// class itself. Otherwise (no table above, `class`'s own not in the
    /// image, no symbol) whether it overrides is not known: it is listed,
    /// once per function, and the answer is not proven. The last result
    /// says the list stopped at [`MAX_OVERRIDERS`], or the derived classes
    /// at their bound, before every class was looked at.
    fn overriders(
        &self,
        class: usize,
        offset: i64,
        slot: usize,
    ) -> (Vec<(usize, u64)>, bool, bool, bool) {
        let mut out = Vec::new();
        let mut proven = true;
        // Only the primary path (offset 0 in derived classes too) is
        // followed: other subobject offsets depend on the derived layout.
        if offset != 0 {
            let derived = !self.model.descendants(class, 1).is_empty();
            return (out, proven, derived, false);
        }
        let mut elsewhere = false;
        let entry = |class: usize| match self.model.vtable_of(class, 0)?.slots.get(slot) {
            Some(SlotTarget::Code(function)) => Some(Some(*function)),
            // A table without that entry as code: not comparable.
            _ => Some(None),
        };
        let member = |class: usize, function: u64| {
            self.model.classes[class]
                .methods
                .iter()
                .any(|&(address, _)| address == function)
        };
        // Entries listed whose overriding is not known: one class each.
        let mut unknown = BTreeSet::new();
        const MAX_DESCENDANTS: usize = 256;
        let descendants = self.model.descendants(class, MAX_DESCENDANTS);
        // The classes past the bound are not looked at.
        let mut capped = descendants.len() >= MAX_DESCENDANTS;
        for derived in descendants {
            let Some(Some(function)) = entry(derived) else {
                continue;
            };
            // A class that derives from `class` other than through its
            // primary bases holds `class`'s slots in another table, which is
            // not followed.
            let path = self.primary_path(derived, class);
            if path.is_empty() {
                elsewhere = true;
                continue;
            }
            if member(class, function) {
                continue;
            }
            // The list is full: this class may override it as well.
            if out.len() == MAX_OVERRIDERS {
                capped = true;
                continue;
            }
            // A member of a class between: that class's own entry, which it
            // overrides `class`'s with. Listed under it when its table is not
            // in the image (otherwise it is listed as a derived class).
            if let Some(&above) = path.iter().find(|&&above| member(above, function)) {
                if entry(above).is_none() && !out.iter().any(|&(_, known)| known == function) {
                    out.push((above, function));
                }
                continue;
            }
            match self.inherited_entry(&path, &entry) {
                Some(Some(inherited)) if inherited == function => {}
                // Another function than the table above holds, or the
                // class above has the slot as something else (pure, an
                // import): the function is the derived class's own.
                Some(_) => out.push((derived, function)),
                None if member(derived, function) => out.push((derived, function)),
                None if unknown.insert(function) => {
                    proven = false;
                    out.push((derived, function));
                }
                None => {}
            }
        }
        (out, proven, elsewhere, capped)
    }

    /// The classes above `derived` on its primary path (the direct
    /// non-virtual base at offset 0), nearest first, up to and including
    /// `top`; empty when the path does not reach `top`.
    fn primary_path(&self, derived: usize, top: usize) -> Vec<usize> {
        const MAX_PATH: usize = 64;
        let mut path = Vec::new();
        let mut at = derived;
        while at != top {
            let Some(base) = self.model.classes[at]
                .bases
                .iter()
                .find(|base| base.direct && !base.virtual_base && base.offset == 0)
                .and_then(|base| base.class)
            else {
                return Vec::new();
            };
            if path.len() == MAX_PATH {
                return Vec::new();
            }
            path.push(base);
            at = base;
        }
        path
    }

    /// The entry a class inherits for a slot: that of the nearest class
    /// on its primary `path` whose table is in the image (`entry`). `None`
    /// when no class on the path has one.
    fn inherited_entry(
        &self,
        path: &[usize],
        entry: &impl Fn(usize) -> Option<Option<u64>>,
    ) -> Option<Option<u64>> {
        path.iter().find_map(|&above| entry(above))
    }

    /// The target a verified CFG dispatch call carries in rax.
    fn guard_target(&self, site: &hir::CallSite, callees: &dyn CalleeSource) -> Option<ValueId> {
        let rax = self.rax?;
        let value = site.args.iter().find_map(|arg| {
            let hir::ArgLoc::Register(var) = arg.loc;
            (var == rax).then_some(arg.value)
        })?;
        self.vtable_shape(value)?;
        let name = match site.target {
            Target::Direct { address } => callees.name(address),
            Target::Indirect { value } => {
                let Op::Load { addr, .. } = self.op(value)? else {
                    return None;
                };
                callees.slot_name(self.constant(*addr, 4)?)
            }
        };
        (name.as_deref() == Some("_guard_dispatch_icall")).then_some(value)
    }

    /// The one table without RTTI that holds `entry` (and no table with
    /// RTTI does).
    fn anonymous_table(&self, entry: u64) -> Option<usize> {
        let held = self.model.slot_functions.get(&entry)?;
        let mut tables = held.iter().map(|&(table, _)| table);
        let first = tables.next()?;
        (self.model.vtables[first].class.is_none() && tables.all(|table| table == first))
            .then_some(first)
    }

    /// The class a method's `this` points into, and the subobject offset it
    /// points at: from the vtables that hold the function (the defining
    /// class is the one every other holder derives from), else from its
    /// symbol's scope.
    fn method_class(
        &self,
        entry: u64,
        symbol: Option<&super::demangle::ItaniumSymbol>,
    ) -> Option<(usize, i64)> {
        method_class_of(self.model, entry, symbol)
    }
}

/// The class the first parameter of the function at `entry` points into
/// as a method, and the subobject offset (see [`Walk::method_class`]).
pub(crate) fn method_class(
    model: &ClassModel,
    index: &FunctionIndex,
    entry: u64,
) -> Option<(usize, i64)> {
    let symbol = own_symbol(index, entry, model.format == "macho");
    method_class_of(model, entry, symbol.as_ref())
}

pub(crate) fn method_class_of(
    model: &ClassModel,
    entry: u64,
    symbol: Option<&super::demangle::ItaniumSymbol>,
) -> Option<(usize, i64)> {
    // A member's symbol proves a `this` only when it is cv-qualified: a
    // static member mangles like a non-static one. A thunk's `this` points
    // to a subobject its symbol's scope does not place: the vtables that
    // hold it do.
    if let Some(symbol) = symbol
        && symbol.structor.is_none()
        && symbol.special.is_none()
        && symbol.is_const
        && let Some(scope) = &symbol.scope
        && let Some(class) = model.class(scope)
    {
        return Some((class, 0));
    }
    let held = model.slot_functions.get(&entry)?;
    let holders: Vec<(usize, i64)> = held
        .iter()
        .filter_map(|&(table, _)| {
            let table = &model.vtables[table];
            Some((table.class?, table.offset))
        })
        .collect();
    let classes: BTreeSet<usize> = holders.iter().map(|(class, _)| *class).collect();
    let defining = classes.iter().copied().find(|&candidate| {
        classes
            .iter()
            .all(|&other| other == candidate || model.descendants(candidate, 4096).contains(&other))
    });
    if let Some(defining) = defining {
        // Tables of one class at two offsets (a folded body) say nothing.
        let mut offsets = holders
            .iter()
            .filter(|(class, _)| *class == defining)
            .map(|&(_, offset)| offset);
        let offset = offsets.next()?;
        return offsets
            .all(|other| other == offset)
            .then_some((defining, offset));
    }
    shared_holder_base(model, &holders)
}

/// The class whose vtables, and those of classes that place it at offset
/// 0, are all the tables of the model holding the function at `entry`,
/// and the subobject offset every one of them serves: each call through
/// those tables passes a pointer to that subobject of an object of the
/// class or of a class derived from it. `None` when a table of no known
/// class holds the function, the tables serve different offsets, no
/// holder's class sits at offset 0 of every other one's, or the model may
/// list only some of the tables ([`super::MAX_HELD`]).
pub(crate) fn vtable_class(model: &ClassModel, entry: u64) -> Option<(usize, i64)> {
    let held = model.slot_functions.get(&entry)?;
    if held.len() >= super::MAX_HELD {
        return None;
    }
    let mut holders = BTreeSet::new();
    for &(table, _) in held {
        let table = &model.vtables[table];
        holders.insert((table.class?, table.offset));
    }
    let &(_, offset) = holders.first()?;
    if holders.iter().any(|&(_, other)| other != offset) {
        return None;
    }
    let placed: Vec<(usize, Vec<usize>)> = holders
        .iter()
        .map(|&(class, _)| (class, super::propagate::at_zero(model, class)))
        .collect();
    placed
        .iter()
        .map(|&(class, _)| class)
        .find(|class| placed.iter().all(|(_, zero)| zero.contains(class)))
        .map(|class| (class, offset))
}

/// [`vtable_class`] where nothing but those vtables enters or names the
/// function ([`ClassModel::entered_elsewhere`]): every call into it is one
/// through them, so `this` is proven to point there.
pub(crate) fn proven_vtable_class(model: &ClassModel, entry: u64) -> Option<(usize, i64)> {
    if model.entered_elsewhere.as_ref()?.contains(&entry) {
        return None;
    }
    vtable_class(model, entry)
}

/// The vtable group sizes saved as annotations ([`VTABLE_SIZE`]):
/// `(start, end, who stated it, whether it is a `_ZTV` group)`, by start.
///
/// [`VTABLE_SIZE`]: crate::annotations::VTABLE_SIZE
type VtableSizes = Vec<(u64, u64, String, bool)>;

fn vtable_sizes(set: &crate::annotations::AnnotationSet) -> std::sync::Arc<VtableSizes> {
    set.memo("classes.vtable_sizes", || {
        let mut sizes: VtableSizes = set
            .kind(crate::annotations::VTABLE_SIZE)
            .take(MAX_VTABLE_SIZES)
            .filter_map(|(key, entry)| {
                let start = crate::annotations::parse_address_key(key)?;
                let name = entry.value["name"].as_str()?;
                let size = entry.value["size"].as_u64()?;
                if !crate::annotations::is_vtable_symbol(name)
                    || size == 0
                    || size > crate::annotations::MAX_VTABLE_SIZE
                {
                    return None;
                }
                // The author an import records names its file already.
                let who = match (&entry.author, entry.value["from"].as_str()) {
                    (Some(author), _) => author.clone(),
                    (None, Some(from)) => format!("{}/{from}", entry.by.as_str()),
                    (None, None) => entry.by.as_str().to_owned(),
                };
                Some((
                    start,
                    start.checked_add(size)?,
                    who,
                    name.starts_with("_ZTV"),
                ))
            })
            .collect();
        sizes.sort_unstable();
        sizes
    })
}

/// Who stated an annotated `_ZTV` group size (`vtable_size`) that covers
/// the header and address point of the table at `table`: that object is
/// the group, so the table is one of it, given the annotation.
pub(crate) fn annotated_group(
    set: &crate::annotations::AnnotationSet,
    table: u64,
) -> Option<String> {
    let header = table.checked_sub(16)?;
    let sizes = vtable_sizes(set);
    let after = sizes.partition_point(|&(start, ..)| start <= header);
    sizes[..after]
        .iter()
        .rev()
        .take(MAX_COVERING_SIZES)
        .find(|&&(_, end, _, whole)| whole && table < end)
        .map(|(_, _, who, _)| who.clone())
}

/// Annotated vtable group sizes read per image.
const MAX_VTABLE_SIZES: usize = 1 << 20;
/// Sizes starting at or before a table checked for one covering a slot.
const MAX_COVERING_SIZES: usize = 64;

/// [`vtable_class`] for a function that only vtables enter, but that a
/// slot holds past what is observed of its table's extent
/// ([`ClassModel::extent_unknown`]), when a saved vtable group size covers
/// each such slot and the table it belongs to, and the answer shows
/// annotations. The class rests on that annotation, not on what the image
/// shows: the third value says who stated it.
pub(crate) fn annotated_vtable_class(
    session: &Session<'_>,
    model: &ClassModel,
    entry: u64,
) -> Option<(usize, i64, String)> {
    if !session.annotations_shown.get() || proven_vtable_class(model, entry).is_some() {
        return None;
    }
    let slots = model.extent_unknown.get(&entry)?;
    let found = vtable_class(model, entry)?;
    let set = crate::annotations::load(session.root, session.binary_id).ok()?;
    let sizes = vtable_sizes(&set);
    let mut who: Vec<&str> = Vec::new();
    for &(table, slot) in slots {
        let after = sizes.partition_point(|&(start, ..)| start <= table);
        let covering = sizes[..after]
            .iter()
            .rev()
            .take(MAX_COVERING_SIZES)
            .find(|(_, end, ..)| slot.checked_add(8).is_some_and(|slot_end| slot_end <= *end))?;
        if !who.contains(&covering.2.as_str()) {
            who.push(&covering.2);
        }
    }
    Some((found.0, found.1, who.join(", ")))
}

/// The class every vtable holding a function points `this` to when no one
/// of the tables' classes is the one the others derive from: the most
/// derived class that each holder places where its table's subobject
/// starts. `None` past [`MAX_HOLDERS`] holders or when they share none.
fn shared_holder_base(model: &ClassModel, holders: &[(usize, i64)]) -> Option<(usize, i64)> {
    if holders.len() > MAX_HOLDERS {
        return None;
    }
    let known: BTreeSet<(usize, i64)> = holders.iter().copied().collect();
    super::propagate::common_class(model, &known)
}

/// Holders of one function compared for the class they share.
const MAX_HOLDERS: usize = 512;

/// Whether `class` is the shared base of the function's holders rather
/// than the class of one of its tables.
pub(crate) fn is_shared_base(model: &ClassModel, entry: u64, class: usize) -> Option<usize> {
    let held = model.slot_functions.get(&entry)?;
    let classes: BTreeSet<usize> = held
        .iter()
        .filter_map(|&(table, _)| model.vtables[table].class)
        .collect();
    (!classes.contains(&class)).then_some(classes.len())
}

/// The class whose member the symbol of the function at `entry` names,
/// when nothing else places it: the function may be a static member, so
/// its first parameter is `this` only as a guess.
pub(crate) fn symbol_scope_class(
    model: &ClassModel,
    index: &FunctionIndex,
    entry: u64,
) -> Option<usize> {
    let symbol = own_symbol(index, entry, model.format == "macho")?;
    if symbol.structor.is_some() || symbol.special.is_some() {
        return None;
    }
    model.class(symbol.scope.as_ref()?)
}

/// The classes of the vtables that hold the function at `entry` when no
/// class places `this` for all of them (the linker folded the methods of
/// unrelated classes into one function): `None` when one class does or no
/// table names a class.
pub(crate) fn holder_classes(model: &ClassModel, entry: u64) -> Option<Vec<usize>> {
    let held = model.slot_functions.get(&entry)?;
    let classes: BTreeSet<usize> = held
        .iter()
        .filter_map(|&(table, _)| model.vtables[table].class)
        .collect();
    if classes.len() < 2 || method_class_of(model, entry, None).is_some() {
        return None;
    }
    Some(classes.into_iter().collect())
}
