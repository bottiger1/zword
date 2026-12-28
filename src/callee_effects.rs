//! Registers a direct callee hands back unchanged, read from the callee's
//! own code.
//!
//! A call under the image's convention leaves every register the
//! convention does not preserve unknown at its continuation. Compilers
//! that allocate registers across functions (MSVC with link-time code
//! generation, GCC's `-fipa-ra`) let a caller keep a value in such a
//! register over a call to a callee they know does not write it, and read
//! it after the call. Under the convention alone that read is unknown.
//!
//! The summary here is an inference from the callee's bytes: the callee is
//! analyzed on its own (sweep profile v45 rules, a small bound), lifted and
//! built into SSA, and a register counts as handed back only when every
//! normal return of the callee holds the value the register had at its
//! entry, and the callee has no exit whose continuation is not recovered
//! (a tail jump, an unresolved jump), no instruction the lifter does not
//! model, and no call that may change the register. A callee that is not
//! understood that completely gives no summary, and the caller keeps the
//! convention's assumption.
//!
//! A callee that calls nothing and is understood completely also defines
//! every register it writes: a caller that reads such a register after the
//! call (code the compiler outlined into a shared tail, as LLVM's machine
//! outliner does) reads the callee's output, not an unknown. A register the
//! callee reloads from its own stack frame is not counted: the SSA form does
//! not follow the stack, so the reload may be the caller's value restored.
//!
//! The summaries are recorded in the caller's graph as warnings with
//! [`CALLEE_PRESERVES_WARNING_PREFIX`] and [`CALLEE_WRITES_WARNING_PREFIX`],
//! for the decompiler to read (see [`keep_across_calls`] and
//! `decompile::call_results`). They are evidence, not gaps: a graph is not
//! partial for them.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::analysis::{AnalysisStatus, Limits};
use crate::decompile::hir::{Op, Terminator, VarId};
use crate::decompile::ssa_build::{self, BuildOptions};
use crate::ir::{
    CallConvention, ControlTarget, Effect, FunctionIr, InstructionIr, LiftStatus, Location,
    RegisterSlice, Value,
};
use crate::ssa::Variable;

/// Prefix of the warning that lists, per direct callee, the registers
/// outside the image convention's preserved set that the callee hands back
/// unchanged.
pub const CALLEE_PRESERVES_WARNING_PREFIX: &str = "callee preserves: ";

/// Prefix of the warning that lists, per direct callee that calls nothing,
/// the registers and flags it leaves a value of its own in that this
/// function reads after a call (see [`Summary::written`]).
pub const CALLEE_WRITES_WARNING_PREFIX: &str = "callee writes: ";

/// Registers overwritten on a witnessed return despite the normal ABI.
pub const CALLEE_OVERWRITES_PRESERVED_WARNING_PREFIX: &str = "callee overwrites preserved: ";

const AARCH64_PRESERVED_GPRS: [&str; 10] = [
    "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27", "x28",
];

/// Bound of the callee analysis behind one summary: small functions are
/// the ones whose callers keep values in scratch registers over a call.
pub(crate) const SUMMARY_LIMITS: Limits = Limits {
    max_instructions: 512,
    max_blocks: 64,
};

/// Distinct callees summarized per function, in address order.
pub(crate) const MAX_SUMMARIZED_CALLEES: usize = 64;

/// The registers a summary is computed for: the general-purpose registers
/// the platform convention does not preserve, except the integer result
/// register (the call's result), and on AArch64 the intra-procedure-call
/// registers x16 and x17 (a linker veneer may change them), the platform
/// register x18 and the link register.
fn candidates(architecture: &str, format: &str) -> &'static [&'static str] {
    match (format, architecture) {
        ("pe", "x86_64") => &["rcx", "rdx", "r8", "r9", "r10", "r11"],
        ("elf" | "macho", "x86_64") => &["rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"],
        ("elf" | "macho" | "pe", "aarch64") => &[
            "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13",
            "x14", "x15",
        ],
        _ => &[],
    }
}

/// The names under which an instruction's text may mention a register of
/// [`candidates`]: its whole-register and narrower names.
pub(crate) fn text_names(root: &str) -> Vec<String> {
    match root {
        "rcx" => ["rcx", "ecx", "cx", "cl", "ch"].map(str::to_owned).to_vec(),
        "rdx" => ["rdx", "edx", "dx", "dl", "dh"].map(str::to_owned).to_vec(),
        "rsi" => ["rsi", "esi", "si", "sil"].map(str::to_owned).to_vec(),
        "rdi" => ["rdi", "edi", "di", "dil"].map(str::to_owned).to_vec(),
        x86 if x86.starts_with('r') => ["", "d", "w", "b"]
            .iter()
            .map(|suffix| format!("{x86}{suffix}"))
            .collect(),
        arm => match arm.strip_prefix('x') {
            Some(number) => vec![arm.to_owned(), format!("w{number}")],
            None => vec![arm.to_owned()],
        },
    }
}

/// What a callee does to the registers of its caller, as far as its code
/// shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Summary {
    /// Registers of [`candidates`] every normal return hands back with the
    /// value they had at entry.
    pub kept: Vec<&'static str>,
    /// For a callee that calls nothing: the registers and flags every
    /// normal return holds a value the callee's own code defined in. A
    /// caller that reads one after the call reads the callee's output.
    pub written: Vec<String>,
    /// Observed nonstandard writes and whether every normal return defines one.
    pub preserved_writes: Vec<(&'static str, bool)>,
}

/// Summaries one thread keeps, for one image at a time.
const MAX_CACHED_SUMMARIES: usize = 1 << 16;
/// Fingerprint bytes one thread keeps; the cache starts over beyond it, so
/// that callees of hostile size cannot grow it without bound.
const MAX_CACHED_BYTES: usize = 16 << 20;
/// Bytes at a callee's start read for the cache's image key.
const CHECKED_BYTES: usize = 64;

/// The bytes a summary was computed from: every instruction of the callee
/// graph, as runs of consecutive addresses. A cached summary is reused only
/// when the image still holds exactly these bytes there.
///
/// An image that reads a paged verified capture cannot come to hold other
/// bytes (see [`crate::image::Image::verified_capture_id`]): its summaries
/// are cached under the capture's identity with an empty fingerprint, and
/// the cache does not keep a second copy of the callees' code.
type Fingerprint = Vec<(u64, Vec<u8>)>;

struct Cache {
    image: u64,
    /// The verified capture the summaries were computed from, for an image
    /// that reads one.
    capture: Option<u64>,
    /// By callee and the depth of nested callees its summary looked into.
    summaries: std::collections::HashMap<(u64, u32), (Arc<Fingerprint>, Summary)>,
    /// Fingerprint bytes held in `summaries`.
    bytes: usize,
}

thread_local! {
    static CACHE: std::cell::RefCell<Cache> = std::cell::RefCell::new(Cache {
        image: 0,
        capture: None,
        summaries: std::collections::HashMap::new(),
        bytes: 0,
    });
}

/// The fingerprint of every summary of a verified capture.
fn no_fingerprint() -> Arc<Fingerprint> {
    static EMPTY: std::sync::OnceLock<Arc<Fingerprint>> = std::sync::OnceLock::new();
    Arc::clone(EMPTY.get_or_init(Arc::default))
}

impl Cache {
    /// Keep `summary` of `target`, within [`MAX_CACHED_SUMMARIES`] and
    /// [`MAX_CACHED_BYTES`]: the cache starts over when either would be
    /// exceeded, and a fingerprint larger than the byte bound is not kept.
    fn remember(&mut self, target: (u64, u32), fingerprint: Arc<Fingerprint>, summary: Summary) {
        let size = fingerprint_bytes(&fingerprint);
        if size > MAX_CACHED_BYTES {
            return;
        }
        if let Some((old, _)) = self.summaries.remove(&target) {
            self.bytes -= fingerprint_bytes(&old);
        }
        if self.summaries.len() >= MAX_CACHED_SUMMARIES || self.bytes + size > MAX_CACHED_BYTES {
            self.summaries.clear();
            self.bytes = 0;
        }
        self.summaries.insert(target, (fingerprint, summary));
        self.bytes += size;
    }
}

fn fingerprint_bytes(fingerprint: &Fingerprint) -> usize {
    fingerprint
        .iter()
        .map(|(_, bytes)| bytes.len() + std::mem::size_of::<(u64, Vec<u8>)>())
        .sum()
}

/// What identifies an image for the cache: its layout and the bytes at its
/// entry, so that every handle a sweep opens on one binary shares the
/// summaries. Two binaries can share a key (a patched copy of a binary has
/// its layout and usually its entry bytes): a summary is therefore reused
/// only after every byte of the callee code it was computed from is read
/// again and found equal ([`Fingerprint`]).
pub(crate) fn image_key(image: &crate::image::Image) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    if let Some(entry) = image.info.entry {
        image
            .read_code(entry, CHECKED_BYTES)
            .unwrap_or_default()
            .hash(&mut hasher);
    }
    image.info.format.hash(&mut hasher);
    image.info.architecture.hash(&mut hasher);
    image.info.entry.hash(&mut hasher);
    for segment in &image.info.segments {
        (
            segment.address,
            segment.memory_size,
            segment.file_offset,
            segment.file_size,
            segment.executable,
        )
            .hash(&mut hasher);
    }
    hasher.finish()
}

/// Whether `image` holds the bytes of `fingerprint`.
fn still_holds(image: &crate::image::Image, fingerprint: &Fingerprint) -> bool {
    fingerprint.iter().all(|(address, bytes)| {
        image
            .read_code(*address, bytes.len())
            .is_ok_and(|read| read == *bytes)
    })
}

/// How many levels of direct callees below a summarized callee are
/// summarized in turn, so that a callee that only calls functions which
/// hand registers back (an MSVC constructor calling member constructors)
/// hands them back too.
pub(crate) const NESTED_DEPTH: u32 = 2;
/// Distinct direct callees of one summarized callee summarized in turn.
const MAX_NESTED_CALLEES: usize = 4;
/// Instructions of a callee whose own callees are summarized in turn: the
/// callees that hand registers back through further calls are short
/// wrappers and constructors, and summarizing the callees of every callee
/// would cost more than all the rest of a sweep's callee summaries.
const MAX_NESTING_INSTRUCTIONS: usize = 32;

/// The [`Summary`] of `target`, or an empty one when the callee is not
/// understood completely. The summary is a function of the image's bytes
/// alone; a thread reuses it for later callers of the same callee.
/// `key` is the image's [`image_key`].
pub(crate) fn summarize(image: &crate::image::Image, key: u64, target: u64) -> Summary {
    summarize_at(image, key, target, NESTED_DEPTH).0
}

/// [`summarize`] looking `depth` levels into nested direct callees, with the
/// bytes the summary rests on when it may be cached. The cache is keyed by
/// the depth too: a summary that looked less deep must not answer for one
/// that may look deeper, or graphs would depend on analysis order.
fn summarize_at(
    image: &crate::image::Image,
    key: u64,
    target: u64,
    depth: u32,
) -> (Summary, Option<Arc<Fingerprint>>) {
    let capture = image.verified_capture_id();
    let cached = CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.image != key || cache.capture != capture {
            cache.image = key;
            cache.capture = capture;
            cache.summaries.clear();
            cache.bytes = 0;
        }
        let entry = cache.summaries.get(&(target, depth))?;
        // The bytes of a verified capture cannot have changed.
        if capture.is_some() || still_holds(image, &entry.0) {
            Some((entry.1.clone(), Arc::clone(&entry.0)))
        } else {
            crate::io_stats::count(crate::io_stats::Event::SummaryStale);
            None
        }
    });
    if let Some((summary, fingerprint)) = cached {
        crate::io_stats::count(crate::io_stats::Event::SummaryHit);
        return (summary, Some(fingerprint));
    }
    let (summary, fingerprint) = summarize_uncached_at(image, key, target, depth);
    let fingerprint = fingerprint.map(|fingerprint| {
        if fingerprint.is_empty() {
            no_fingerprint()
        } else {
            Arc::new(fingerprint)
        }
    });
    crate::io_stats::count(if fingerprint.is_some() {
        crate::io_stats::Event::SummaryMiss
    } else {
        crate::io_stats::Event::SummaryUncached
    });
    // A capture's summaries are reused without reading the callee again, so
    // none is kept once a read of the capture failed: the analysis above may
    // have seen an unreadable callee as an empty or shorter one.
    if let Some(fingerprint) = &fingerprint
        && image.capture_failure().is_none()
    {
        CACHE.with(|cache| {
            let mut cache = cache.borrow_mut();
            if cache.image == key && cache.capture == capture {
                cache.remember((target, depth), Arc::clone(fingerprint), summary.clone());
            }
        });
    }
    (summary, fingerprint)
}

/// The summary of `target` and, when it may be cached, the bytes it was
/// computed from. A summary that also rests on bytes other than the
/// callee's instructions (a jump table's entries), or on an analysis that
/// failed, is not cached.
#[cfg(test)]
fn summarize_uncached(image: &crate::image::Image, target: u64) -> (Summary, Option<Fingerprint>) {
    summarize_uncached_at(image, image_key(image), target, 0)
}

/// [`summarize_uncached`] with nested direct callees summarized `depth`
/// levels deep: a call of the callee to a function whose own summary hands
/// a register back keeps that register across the call. The fingerprint
/// then covers the nested callees' bytes as well.
fn summarize_uncached_at(
    image: &crate::image::Image,
    key: u64,
    target: u64,
    depth: u32,
) -> (Summary, Option<Fingerprint>) {
    let candidates = candidates(&image.info.architecture, &image.info.format);
    if candidates.is_empty() {
        return (Summary::default(), Some(Vec::new()));
    }
    let Ok(graph) = crate::analysis::analyze_function_with_profile(
        image,
        target,
        SUMMARY_LIMITS,
        crate::analysis::AnalysisProfile::Unrefined,
        None,
    ) else {
        return (Summary::default(), None);
    };
    let mut fingerprint = fingerprint(&graph, image.verified_capture_id().is_none());
    let check_preserved = image.info.format == "macho" && image.info.architecture == "aarch64";
    if graph.status != AnalysisStatus::Complete {
        let summary = Summary {
            preserved_writes: if check_preserved {
                return_suffix_writes(&graph)
            } else {
                Vec::new()
            },
            ..Summary::default()
        };
        return (summary, fingerprint);
    }
    let mut ir =
        crate::ir::lift_function_for_schema(&graph, crate::decompile::profile::native().ir_schema);
    if depth > 0 && graph.instruction_count <= MAX_NESTING_INSTRUCTIONS {
        let mut nested: Vec<(u64, Vec<String>)> = Vec::new();
        let mut callees = std::collections::BTreeSet::new();
        for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
            if let [
                Effect::AbiCall {
                    target: ControlTarget::Direct { address },
                    ..
                },
            ] = instruction.effects.as_slice()
                && *address != target
                && image.is_executable_address(*address)
            {
                callees.insert(*address);
            }
        }
        if callees.len() <= MAX_NESTED_CALLEES {
            for callee in callees {
                let (summary, bytes) = summarize_at(image, key, callee, depth - 1);
                match (&mut fingerprint, bytes) {
                    (Some(own), Some(bytes)) => own.extend(bytes.iter().cloned()),
                    _ => fingerprint = None,
                }
                if !summary.kept.is_empty() {
                    nested.push((
                        callee,
                        summary.kept.iter().map(|root| (*root).to_owned()).collect(),
                    ));
                }
            }
            keep_across_calls(&mut ir, &nested);
        }
    }
    (summarize_ir(&ir, candidates, check_preserved), fingerprint)
}

/// An incomplete callee can still show a possible overwrite: a normal
/// return has a decoded suffix that writes the register and does not
/// restore it afterwards. Never name an output from this local witness.
fn return_suffix_writes(graph: &crate::analysis::FunctionGraph) -> Vec<(&'static str, bool)> {
    let mut observed = [false; AARCH64_PRESERVED_GPRS.len()];
    for block in &graph.blocks {
        let Some((last, suffix)) = block.instructions.split_last() else {
            continue;
        };
        if last.flow != "return" {
            continue;
        }
        let mut decided = [false; AARCH64_PRESERVED_GPRS.len()];
        for record in suffix.iter().rev().take(24) {
            if record.flow != "next" {
                break;
            }
            let lifted = crate::ir::lift_aarch64_record(
                graph,
                record,
                // The schema current() had before row 80 (sweep v121): the
                // summaries, recorded as callee answers in every profile's
                // artifacts, keep their bytes. An instruction only schema 60
                // lifts ends the scan here, which is the conservative answer.
                crate::ir::X86_PACKED_CONVERT_IR_SCHEMA_VERSION,
            );
            if lifted.status != LiftStatus::Exact {
                break;
            }
            for effect in lifted.effects.iter().rev() {
                let Effect::Write {
                    destination: Location::Register { slice },
                    value,
                    ..
                } = effect
                else {
                    continue;
                };
                let Some(index) = AARCH64_PRESERVED_GPRS
                    .iter()
                    .position(|&root| root == slice.root)
                else {
                    continue;
                };
                if std::mem::replace(&mut decided[index], true) {
                    continue;
                }
                observed[index] |= is_local_register_value(value, &slice.root);
            }
        }
    }
    AARCH64_PRESERVED_GPRS
        .into_iter()
        .zip(observed)
        .filter_map(|(root, changed)| changed.then_some((root, false)))
        .collect()
}

/// An exact register expression from the decoded suffix, excluding reads
/// of memory or the register's own prior value.
fn is_local_register_value(value: &Value, destination: &str) -> bool {
    match value {
        Value::Constant { .. } => true,
        Value::Read { location } => matches!(
            location.as_ref(),
            Location::Register { slice } if slice.root != destination
        ),
        Value::Binary { left, right, .. } => {
            is_local_register_value(left, destination)
                && is_local_register_value(right, destination)
        }
        Value::Extend { value, .. } => is_local_register_value(value, destination),
        _ => false,
    }
}

/// The instruction bytes of `graph` as runs of consecutive addresses; none
/// when the graph also rests on table data or holds an instruction without
/// its bytes. Without `keep` the same graphs have a fingerprint, and it is
/// empty: the caller's image cannot change.
fn fingerprint(graph: &crate::analysis::FunctionGraph, keep: bool) -> Option<Fingerprint> {
    let mut instructions: Vec<(u64, Vec<u8>)> = Vec::new();
    let mut any = false;
    for record in graph.blocks.iter().flat_map(|block| &block.instructions) {
        if record.jump_table.is_some() {
            return None;
        }
        let bytes = crate::ir::decode_hex(&record.bytes)?;
        if bytes.len() != record.size as usize || bytes.is_empty() {
            return None;
        }
        any = true;
        if keep {
            instructions.push((record.address, bytes));
        }
    }
    if !keep {
        return any.then(Vec::new);
    }
    instructions.sort_by_key(|(address, _)| *address);
    instructions.dedup_by_key(|(address, _)| *address);
    let mut runs: Fingerprint = Vec::new();
    for (address, bytes) in instructions {
        match runs.last_mut() {
            Some((start, run))
                if start.checked_add(run.len() as u64) == Some(address)
                    && run.len() + bytes.len() <= 64 * 1024 =>
            {
                run.extend(bytes);
            }
            _ => runs.push((address, bytes)),
        }
    }
    if runs.is_empty() {
        return None;
    }
    Some(runs)
}

/// [`summarize`] over a lifted callee.
pub(crate) fn summarize_ir(
    ir: &FunctionIr,
    candidates: &[&'static str],
    check_preserved: bool,
) -> Summary {
    let mut conventions: Vec<CallConvention> = Vec::new();
    for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
        for effect in &instruction.effects {
            match effect {
                Effect::AbiCall { convention, .. } => conventions.push(*convention),
                Effect::Opaque { .. } | Effect::Call { .. } | Effect::BoundedOpaque { .. } => {
                    return Summary::default();
                }
                _ => {}
            }
        }
        let call = instruction
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::AbiCall { .. }));
        if instruction.status != LiftStatus::Exact && !call {
            return Summary::default();
        }
    }
    let options = BuildOptions {
        observe_all_exits: true,
        ..BuildOptions::default()
    };
    let Ok(build) = ssa_build::build(ir, &options) else {
        return Summary::default();
    };
    let function = build.function;
    let mut returns = 0usize;
    // By variable: whether every return seen so far holds its entry value,
    // and whether every one holds a value the callee defined.
    let mut kept: BTreeMap<VarId, bool> = BTreeMap::new();
    let mut defined: BTreeMap<VarId, bool> = BTreeMap::new();
    let mut preserved_returns = [0; AARCH64_PRESERVED_GPRS.len()];
    let check_preserved = check_preserved && conventions.is_empty();
    for block in &function.blocks {
        match &block.term {
            Terminator::Return { values, .. } => {
                returns += 1;
                let mut seen = Vec::new();
                for &(loc, value) in values {
                    let var = loc.var();
                    seen.push(var);
                    let op = &function.value(value).op;
                    let entry = matches!(op, Op::LiveIn(of) if *of == var);
                    *kept.entry(var).or_insert(true) &= entry;
                    *defined.entry(var).or_insert(true) &= !entry && defines(&function, value);
                    if check_preserved
                        && !entry
                        && let Variable::Register { root } =
                            &function.vars[usize::from(var)].variable
                        && let Some(index) =
                            AARCH64_PRESERVED_GPRS.iter().position(|&name| name == root)
                        && defines_preserved(&function, value, var)
                    {
                        preserved_returns[index] += 1;
                    }
                }
                // A tracked register a return does not list is not known
                // to be handed back there.
                for (index, _) in function.vars.iter().enumerate() {
                    let var = index as VarId;
                    if !seen.contains(&var) {
                        kept.insert(var, false);
                        defined.insert(var, false);
                    }
                }
            }
            Terminator::Jump(_)
            | Terminator::Branch { .. }
            | Terminator::Switch { .. }
            | Terminator::NoReturn => {}
            Terminator::TailCall { .. }
            | Terminator::IndirectJump { .. }
            | Terminator::Unrecovered { .. } => return Summary::default(),
        }
    }
    if returns == 0 {
        return Summary::default();
    }
    let kept_registers = candidates
        .iter()
        .copied()
        .filter(|root| {
            let tracked = function.vars.iter().position(
                |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
            );
            match tracked {
                Some(index) => kept.get(&(index as VarId)).copied().unwrap_or(false),
                // Untracked: no instruction names it, and no call may
                // change it.
                None => conventions
                    .iter()
                    .all(|convention| convention.preserves_register(root)),
            }
        })
        .collect();
    let written = if conventions.is_empty() {
        function
            .vars
            .iter()
            .enumerate()
            .filter(|(index, _)| defined.get(&(*index as VarId)).copied().unwrap_or(false))
            .filter_map(|(_, var)| match &var.variable {
                Variable::Register { root } if root != "sp" && root != "rsp" => Some(root.clone()),
                Variable::Flags => Some("flags".to_owned()),
                Variable::Nzcv => Some("nzcv".to_owned()),
                _ => None,
            })
            .collect()
    } else {
        Vec::new()
    };
    Summary {
        kept: kept_registers,
        written,
        preserved_writes: AARCH64_PRESERVED_GPRS
            .into_iter()
            .zip(preserved_returns)
            .filter_map(|(root, count)| (count != 0).then_some((root, count == returns)))
            .collect(),
    }
}

/// Prove the returned value comes from modeled register computations
/// independent of the entry value. A reload, including a wrapped load or
/// one through a frame pointer, may restore the ABI-preserved register.
fn defines_preserved(
    function: &crate::decompile::hir::Function,
    value: crate::decompile::hir::ValueId,
    register: VarId,
) -> bool {
    let mut pending = vec![value];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        let op = &function.value(id).op;
        match op {
            Op::Const(_) => {}
            Op::LiveIn(var) if *var != register => {}
            Op::Phi { .. }
            | Op::Bin(..)
            | Op::Cmp { .. }
            | Op::Not(_)
            | Op::Neg(_)
            | Op::Ext { .. }
            | Op::Extract { .. }
            | Op::Insert { .. }
            | Op::Select { .. }
            | Op::Flags { .. }
            | Op::FlagBit { .. }
            | Op::Cond { .. } => op.for_each_operand(|operand| pending.push(operand)),
            _ => return false,
        }
    }
    true
}

/// Whether `value`, held at a return, is one the callee's own code defined:
/// not unknown, not a call's result, and not a reload from the callee's
/// stack frame. A reload (`push rcx; ...; pop rcx`, `ldp x19, x20, [sp]`)
/// may restore the caller's value or load something else; the SSA form
/// does not tell which, so such a register is neither kept nor written.
/// Phis are followed to every input.
fn defines(
    function: &crate::decompile::hir::Function,
    value: crate::decompile::hir::ValueId,
) -> bool {
    let mut pending = vec![value];
    let mut seen = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Unknown { .. } | Op::CallResult { .. } => return false,
            Op::Load { addr, .. } if stack_based(function, *addr) => return false,
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            _ => {}
        }
    }
    true
}

/// Whether the address `value` is the entry stack pointer, a stack slot, or
/// either plus or minus constants.
fn stack_based(
    function: &crate::decompile::hir::Function,
    value: crate::decompile::hir::ValueId,
) -> bool {
    use crate::ir::BinaryOp;
    let mut current = value;
    for _ in 0..64 {
        match &function.value(current).op {
            Op::SlotAddr(_) => return true,
            Op::LiveIn(var) => {
                return function.vars.get(usize::from(*var)).is_some_and(|info| {
                    matches!(&info.variable, Variable::Register { root } if root == "rsp" || root == "sp")
                });
            }
            Op::Bin(op @ (BinaryOp::Add | BinaryOp::Subtract), left, right) => {
                let constant = |id| matches!(function.value(id).op, Op::Const(_));
                current = if constant(*right) {
                    *left
                } else if *op == BinaryOp::Add && constant(*left) {
                    *right
                } else {
                    return false;
                };
            }
            _ => return false,
        }
    }
    false
}

/// Bytes of one summary warning at most: the store keeps warnings of up to
/// 512 bytes (`store::MAX_WARNING_BYTES`), and a graph whose warning is
/// longer cannot be stored at all.
pub(crate) const MAX_SUMMARY_WARNING_BYTES: usize = 480;

/// The texts of the summary warnings: `prefix`, then per callee its address
/// and the registers listed, split over as many warnings as keep each
/// within [`MAX_SUMMARY_WARNING_BYTES`]; none when no callee lists one.
pub(crate) fn warnings(prefix: &str, summaries: &BTreeMap<u64, Vec<String>>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut current = String::new();
    for (target, registers) in summaries
        .iter()
        .filter(|(_, registers)| !registers.is_empty())
    {
        let part = format!("0x{target:x} {}", registers.join(" "));
        if prefix.len() + part.len() > MAX_SUMMARY_WARNING_BYTES {
            // No register list is this long (at most 15 names); skip it
            // rather than store a warning the store refuses.
            continue;
        }
        if !current.is_empty() && current.len() + 2 + part.len() > MAX_SUMMARY_WARNING_BYTES {
            out.push(std::mem::take(&mut current));
        }
        if current.is_empty() {
            current.push_str(prefix);
        } else {
            current.push_str("; ");
        }
        current.push_str(&part);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// The summaries a [`warning`] lists. Malformed parts are skipped.
pub fn parse_warning(prefix: &str, warning: &str) -> Vec<(u64, Vec<String>)> {
    let Some(rest) = warning.strip_prefix(prefix) else {
        return Vec::new();
    };
    rest.split("; ")
        .filter_map(|part| {
            let mut words = part.split(' ');
            let target = u64::from_str_radix(words.next()?.strip_prefix("0x")?, 16).ok()?;
            let kept: Vec<String> = words
                .filter(|word| !word.is_empty())
                .map(str::to_owned)
                .collect();
            (!kept.is_empty()).then_some((target, kept))
        })
        .collect()
}

fn whole_register(root: &str) -> Option<RegisterSlice> {
    let bits = if root.starts_with("xmm") {
        128
    } else if root.starts_with('r') || root.starts_with('x') {
        64
    } else {
        return None;
    };
    Some(RegisterSlice {
        root: root.into(),
        low_bit: 0,
        bits,
    })
}

/// A write that leaves a register as it was before the instruction.
fn keeps(effect: &Effect) -> bool {
    match effect {
        Effect::Write {
            destination: Location::Register { slice },
            value: Value::Read { location },
            zero_extend_upper: false,
        } => matches!(location.as_ref(), Location::Register { slice: read } if read == slice),
        _ => false,
    }
}

/// The convention of a call instruction whose effects are a call followed
/// only by what [`keep_across_calls`] adds: the registers the callee hands
/// back. A tail jump shown as a call (`decompile::tail_results`) returns
/// after it.
pub(crate) fn kept_call(effects: &[Effect]) -> Option<CallConvention> {
    let effects = match effects {
        [call @ .., Effect::Return { stack_pop_bytes: 0 }] => call,
        _ => effects,
    };
    match effects {
        // A 32-bit x86 call whose callee removes its arguments, or the
        // stack probe: the stack pointer it returns with (IR schema 49,
        // `crate::x86_32_abi`).
        [
            Effect::AbiCall {
                convention: convention @ CallConvention::I386(_),
                ..
            },
            adjustment,
        ] if crate::x86_32_abi::is_stack_adjustment(adjustment) => Some(*convention),
        [Effect::AbiCall { convention, .. }, kept @ ..] if !kept.is_empty() => {
            kept.iter().all(keeps).then_some(*convention)
        }
        _ => None,
    }
}

/// The registers a [`kept_call`] instruction leaves as they were.
pub(crate) fn handed_back(effects: &[Effect]) -> impl Iterator<Item = &str> {
    effects
        .iter()
        .filter(|effect| keeps(effect))
        .filter_map(|effect| match effect {
            Effect::Write {
                destination: Location::Register { slice },
                ..
            } => Some(slice.root.as_str()),
            _ => None,
        })
}

/// The registers a [`kept_call`] instruction hands back, or sets as the
/// call's convention says (the stack pointer of a 32-bit call).
pub(crate) fn kept_registers(effects: &[Effect]) -> Vec<&str> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Write {
                destination: Location::Register { slice },
                ..
            } if keeps(effect) || crate::x86_32_abi::is_stack_adjustment(effect) => {
                Some(slice.root.as_str())
            }
            _ => None,
        })
        .collect()
}

/// The fixed address of the 64-bit pointer slot `target` is loaded from
/// (`[rip + slot]`, an import slot or a GOT entry).
pub(crate) fn pointer_slot(target: &ControlTarget) -> Option<u64> {
    let ControlTarget::Indirect {
        value: Value::Read { location },
    } = target
    else {
        return None;
    };
    match location.as_ref() {
        Location::Memory { address, bits: 64 }
            if address.index.is_none() && address.segment.is_none() =>
        {
            address.absolute
        }
        _ => None,
    }
}

/// The write that leaves the register `root` as it was.
pub(crate) fn kept_write(root: &str) -> Option<Effect> {
    let slice = whole_register(root)?;
    Some(Effect::Write {
        destination: Location::Register {
            slice: slice.clone(),
        },
        value: Value::Read {
            location: Box::new(Location::Register { slice }),
        },
        zero_extend_upper: false,
    })
}

/// Add to every call of `ir` to a callee of `kept` (a direct call by its
/// target, a call through an import slot by the slot) a write of each
/// register the callee hands back with its value from before the call.
/// Returns how many calls changed.
pub(crate) fn keep_across_calls(ir: &mut FunctionIr, kept: &[(u64, Vec<String>)]) -> u32 {
    let mut changed = 0;
    for instruction in ir
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.instructions)
    {
        let [Effect::AbiCall { target, .. }] = instruction.effects.as_slice() else {
            continue;
        };
        let mut added = Vec::new();
        let callee = match target {
            ControlTarget::Direct { address } => Some(*address),
            _ => pointer_slot(target),
        };
        if let Some(callee) = callee
            && let Some((_, registers)) = kept.iter().find(|(kept, _)| *kept == callee)
        {
            added.extend(registers.iter().filter_map(|root| kept_write(root)));
        }
        if !added.is_empty() {
            instruction.effects.extend(added);
            changed += 1;
        }
    }
    changed
}

/// What a callee that never writes RAX does with a result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LeavesResult {
    /// It leaves XMM0 alone too: it returns nothing.
    Nothing,
    /// It writes XMM0, where its result may be, and reads this many XMM
    /// argument registers.
    Unknown { floats: u8 },
    /// As `Unknown`, and a documented prototype says what it returns.
    Stated,
}

/// As [`keep_across_calls`] for RAX, which the direct callees `kept` never
/// write. A callee that leaves XMM0 alone as well returns nothing:
/// RAX is after every call of it what it was before
/// (`int r = f(); note(); return r;`), and that is a result unless a `pop`
/// set it, which removes a stack argument. After a call of another an
/// instruction that is no return reads that value, and so does a return
/// where RAX was set for it alone
/// (`decompile::tail_results::made_for_the_return`), or on one path to
/// another return: the function returns an integer then. Where else only a
/// return may read it, RAX stays what the call left there, its result as
/// far as the return can tell: the callee may return in XMM0.
///
/// `at` names calls after which RAX is what it was whatever reads it: the
/// text made without that took RAX from them, or lost what it held
/// (`decompile::call_results::rax_misread`). So it is after each such call
/// they find it from. Where nothing has set RAX before one, it holds after it
/// what the function was entered with, which is no result.
pub(crate) fn keep_result(
    ir: &mut FunctionIr,
    kept: &BTreeMap<u64, LeavesResult>,
    at: &BTreeSet<u64>,
) {
    if kept.is_empty() {
        return;
    }
    let keeps_result = |instruction: &InstructionIr| {
        matches!(instruction.effects.first(), Some(Effect::AbiCall {
            target: ControlTarget::Direct { address }, ..
        }) if kept.contains_key(address))
            // Not kept already (the stack probe hands its size back).
            && !instruction.effects.iter().any(|effect| {
                matches!(effect, Effect::Write { destination: Location::Register { slice }, .. }
                    if slice.root == "rax")
            })
    };
    // The callees that leave RAX alone, with the floats they read.
    let passed = |address: u64| match kept.get(&address)? {
        LeavesResult::Unknown { floats } => Some(*floats),
        _ => Some(u8::MAX),
    };
    // Whether some return hands back, on some path, what RAX was set to for
    // it alone.
    let integer = std::cell::OnceCell::new();
    let returns_integer = |convention: CallConvention| {
        *integer.get_or_init(|| {
            (ir.blocks.iter().enumerate()).any(|(position, block)| {
                let mut returns = block.instructions.iter().enumerate();
                returns.any(|(at, instruction)| {
                    (instruction.effects.iter())
                        .any(|effect| matches!(effect, Effect::Return { .. }))
                        && crate::decompile::tail_results::one_made_for_the_return(
                            ir, position, at, convention, &passed,
                        )
                })
            })
        })
    };
    let named = crate::decompile::tail_results::passed_over(ir, at, &passed);
    // Whether RAX is the function's own result at a return after the call.
    let own_result = |position: usize, at: usize| {
        let Some(Effect::AbiCall {
            target: ControlTarget::Direct { address },
            convention,
            ..
        }) = ir.blocks[position].instructions[at].effects.first()
        else {
            return false;
        };
        if named.contains(&(position, at)) {
            use crate::decompile::tail_results;
            return !tail_results::popped(ir, position, at)
                && !tail_results::may_count_arguments(ir, position, at, *convention, &passed);
        }
        match kept.get(address) {
            Some(LeavesResult::Nothing) => {
                !crate::decompile::tail_results::popped(ir, position, at)
            }
            Some(LeavesResult::Unknown { .. }) => {
                use crate::decompile::tail_results;
                tail_results::made_for_the_return(ir, position, at, *convention, &passed)
                    || returns_integer(*convention)
                        && !tail_results::popped(ir, position, at)
                        && !tail_results::never_set(ir, position, at, &passed)
            }
            Some(LeavesResult::Stated) | None => false,
        }
    };
    let result =
        |variable: &Variable| matches!(variable, Variable::Register { root } if root == "rax");
    // Whether RAX may be read later, from what holds after an instruction.
    let schema = ir.schema_version;
    let before = |instruction: &InstructionIr, after: bool| {
        if keeps_result(instruction) {
            return after;
        }
        // Hands RAX back already.
        if kept_call(&instruction.effects).is_some()
            && instruction.effects[1..].iter().any(|effect| {
                matches!(effect, Effect::Write { destination: Location::Register { slice }, .. }
                    if slice.root == "rax")
            })
        {
            return after;
        }
        let call = instruction
            .effects
            .iter()
            .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }));
        let mut live = after && !call;
        for effect in instruction.effects.iter().rev() {
            // What a call reads is its target: the registers the convention
            // passes values in are listed whatever the callee takes.
            let target = match effect {
                Effect::AbiCall { target, .. } => Some(Effect::Call {
                    target: target.clone(),
                }),
                _ => None,
            };
            let effect = target.as_ref().unwrap_or(effect);
            match crate::ssa::effect_variables(effect, schema) {
                _ if matches!(effect, Effect::Return { .. }) => live = false,
                Some((read, written)) => {
                    live &= !written.iter().any(result);
                    live |= read.iter().any(result);
                }
                None => live = true,
            }
        }
        live
    };
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let leaving = |live_in: &[bool], position: usize| {
        ir.blocks[position]
            .successors
            .iter()
            .filter_map(|start| index.get(start))
            .any(|&next| live_in[next])
    };
    let mut live_in = vec![false; ir.blocks.len()];
    loop {
        let mut changed = false;
        for position in (0..ir.blocks.len()).rev() {
            let live = ir.blocks[position]
                .instructions
                .iter()
                .rev()
                .fold(leaving(&live_in, position), |after, instruction| {
                    before(instruction, after)
                });
            // Only ever set: at most one more round a block.
            if live && !live_in[position] {
                live_in[position] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut calls = BTreeSet::new();
    for position in 0..ir.blocks.len() {
        let mut live = leaving(&live_in, position);
        for (at, instruction) in ir.blocks[position].instructions.iter().enumerate().rev() {
            if keeps_result(instruction) && (live || own_result(position, at)) {
                calls.insert(instruction.address);
            }
            live = before(instruction, live);
        }
    }
    for instruction in ir
        .blocks
        .iter_mut()
        .flat_map(|block| &mut block.instructions)
        .filter(|instruction| calls.contains(&instruction.address))
    {
        instruction.effects.extend(kept_write("rax"));
    }
}

/// Whether a return of `ir` finds the stack pointer the function was
/// entered with in RAX only because a Microsoft x64 prologue copied it
/// there (`mov rax, rsp`, the base of the register saves that follow) and
/// the callees of every call since leave RAX alone: no result.
/// On a path without a call the copy must be seen as the base of a save of
/// a register the function preserves, on that path or another one: `return *p = _AddressOfReturnAddress();`
/// may be `mov rax, rsp; mov [rcx], rax; ret` (MSVC writes `lea rax, [rsp]`).
/// Not where some path to a return makes RAX from RSP otherwise
/// (`touch(); return _AddressOfReturnAddress();`): that address is one.
pub(crate) fn prologue_copy_returned(ir: &FunctionIr) -> bool {
    let rax = Variable::Register { root: "rax".into() };
    let rsp = Variable::Register { root: "rsp".into() };
    let access = |instruction: &InstructionIr| {
        let (mut reads, mut writes) = (Vec::new(), Vec::new());
        for effect in &instruction.effects {
            let (read, written) = crate::ssa::effect_variables(effect, ir.schema_version)?;
            reads.extend(read);
            writes.extend(written);
        }
        Some((reads, writes))
    };
    let Some(entry) = ir.blocks.iter().position(|block| block.start == ir.entry) else {
        return false;
    };
    // The copy: before anything moves RSP, and read before the first call.
    let mut copy = None;
    let mut read = false;
    let mut saves = false;
    let mut held = true;
    for (index, instruction) in ir.blocks[entry].instructions.iter().enumerate() {
        let Some((reads, writes)) = access(instruction) else {
            if read {
                held = false;
                break;
            }
            return false;
        };
        if copy.is_some() {
            read |= reads.contains(&rax);
            saves |= reads.contains(&rax) && stores_preserved(instruction);
            let calls = (instruction.effects.iter())
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }));
            if calls || writes.contains(&rax) {
                held = false;
                break;
            }
        } else if let [
            Effect::Write {
                destination: Location::Register { slice },
                value: Value::Read { location },
                ..
            },
        ] = instruction.effects.as_slice()
            && matches!(&**location, Location::Register { slice } if slice.root == "rsp" && slice.bits == 64)
            && slice.root == "rax"
            && slice.bits == 64
        {
            copy = Some(index);
        } else if writes.contains(&rsp) {
            return false;
        }
    }
    // The saves may follow a way out that needs none of them.
    let mut later: Vec<u64> = match copy {
        Some(_) if held && !saves => ir.blocks[entry].successors.clone(),
        _ => Vec::new(),
    };
    let mut passed = BTreeSet::new();
    while let Some(start) = later.pop() {
        let Some(block) = ir.blocks.iter().find(|block| block.start == start) else {
            continue;
        };
        if saves || start == ir.entry || !passed.insert(start) {
            continue;
        }
        let mut held = true;
        for instruction in &block.instructions {
            let Some((reads, writes)) = access(instruction) else {
                held = false;
                break;
            };
            if reads.contains(&rax) && stores_preserved(instruction) {
                (read, saves) = (true, true);
            }
            let calls = (instruction.effects.iter())
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }));
            if saves || calls || writes.contains(&rax) {
                held = false;
                break;
            }
        }
        if held {
            later.extend(&block.successors);
        }
    }
    let Some(copy) = copy.filter(|_| read) else {
        return false;
    };
    let mut work: Vec<(usize, usize, bool)> = ir
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| {
            block.instructions.last().is_some_and(|last| {
                (last.effects.iter()).any(|effect| matches!(effect, Effect::Return { .. }))
            })
        })
        .map(|(at, block)| (at, block.instructions.len() - 1, false))
        .collect();
    let mut seen = std::collections::BTreeSet::new();
    let mut found = false;
    'paths: while let Some((at, before, mut called)) = work.pop() {
        for (index, instruction) in ir.blocks[at].instructions[..before]
            .iter()
            .enumerate()
            .rev()
        {
            if (instruction.effects.iter())
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }))
            {
                if kept_call(&instruction.effects).is_some()
                    && kept_registers(&instruction.effects).contains(&"rax")
                {
                    called = true;
                    continue;
                }
                continue 'paths;
            }
            let Some((reads, writes)) = access(instruction) else {
                return false;
            };
            if writes.contains(&rax) {
                if (at, index) == (entry, copy) {
                    found |= called || saves;
                } else if reads.contains(&rsp) {
                    return false;
                }
                continue 'paths;
            }
        }
        let start = ir.blocks[at].start;
        for (from, block) in ir.blocks.iter().enumerate() {
            if block.successors.contains(&start) && seen.insert((from, called)) {
                work.push((from, block.instructions.len(), called));
            }
        }
    }
    found
}

/// Whether `instruction` stores a register Microsoft x64 preserves.
fn stores_preserved(instruction: &InstructionIr) -> bool {
    const PRESERVED: [&str; 18] = [
        "rbx", "rbp", "rsi", "rdi", "r12", "r13", "r14", "r15", "xmm6", "xmm7", "xmm8", "xmm9",
        "xmm10", "xmm11", "xmm12", "xmm13", "xmm14", "xmm15",
    ];
    instruction.effects.iter().any(|effect| {
        let Effect::Write {
            destination: Location::Memory { .. },
            value: Value::Read { location },
            ..
        } = effect
        else {
            return false;
        };
        matches!(&**location, Location::Register { slice }
            if PRESERVED.contains(&slice.root.as_str()))
    })
}

#[cfg(test)]
#[path = "callee_effects_tests.rs"]
mod tests;
