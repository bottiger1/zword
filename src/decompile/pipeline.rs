//! The single driver from a recorded function graph to semantic artifacts.
//!
//! Every caller that turns a graph into IR, SSA and pseudocode goes through
//! `run`. The semantic profile selects the pipeline. A legacy profile (35
//! and earlier) executes exactly the three legacy calls, so its output is
//! byte-identical to what those callers produced before this driver
//! existed. A native profile builds pruned SSA and HIR; when that hits a
//! resource cap the function is not failed: the driver falls back to the
//! legacy SSA and renderer under the native profile's header and records
//! which stage ran out.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::analysis::{
    AnalysisStatus, BoundaryConfidence, FunctionGraph, TAIL_JUMP_WARNING_PREFIX,
};
use crate::arm32::ArmMode;
use crate::callee_effects::LeavesResult;
use crate::ir::{
    CallConvention, ControlTarget, Effect, FlagRule, FunctionIr, LiftStatus,
    lift_function_for_schema,
};
use crate::jump_table::JumpTableEvidence;
use crate::ssa::{FunctionSsa, SsaStatus, Variable, build_ssa, effect_variables};

use super::calls::{self, CallTable, CalleeSource, NoCallees, Source};
use super::confidence::{Confidence, ConfidenceSummary};
use super::emit::{EmitError, Tree};
use super::emit_text::{self, EmitStats};
use super::go_recovery::{self, GoRecoveryDocument};
use super::hir::{self, Fate, IssueKind, Op, Status, Target, Terminator};
use super::limits::{Budget, Stage};
use super::macho_cleanup::{self, MachoCleanupDocument};
use super::origin::Basis;
use super::pe_catch;
use super::profile::{self, PassSet, SemanticProfile};
use super::provenance::{self, Provenance};
use super::ssa_build::{self, BuildError, BuildOptions, BuildStats};
use super::summary::{self, FunctionSummary};
use super::tokens::TokenKind;
use super::try_regions;
use super::{
    Decompilation, DecompilationStatus, listing, render, render_with_call_site_evidence, simplify,
};

/// Facts about the graph that are not carried by the IR.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GraphSideInfo {
    pub format: String,
    pub architecture: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arm_mode: Option<ArmMode>,
    pub call_targets: Vec<u64>,
    /// Jump-table evidence by the address of its indirect jump.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub jump_tables: Vec<(u64, JumpTableEvidence)>,
    /// The graph is partial for a reason the function's own issues do not
    /// account for: a limit, bytes that are missing or do not decode, or
    /// control flow that enters an instruction.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub graph_partial: bool,
    /// The warnings that say so ([`unaccounted_warnings`]).
    pub graph_gaps: Vec<String>,
    /// The image's PE exception directory is not indexed, which leaves the
    /// graph partial: the text names it
    /// (`IssueKind::ExceptionDirectoryNotRead`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exception_directory_unread: bool,
    /// That is the graph's only gap: the text gives it instead of the
    /// coverage being partial.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exception_directory_only_gap: bool,
    /// Direct jumps the graph does not follow because their target is the
    /// start of another function the image declares, by jump address.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tail_jumps: Vec<u64>,
    /// Named function starts the graph reached only by jumps, which the
    /// decompiler left out of the function: each such jump is a tail call
    /// (see `tailcall::trim`). The graph itself is not changed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tail_targets: Vec<u64>,
    /// The starts of other functions a tail call enters (the tail targets
    /// and the destinations of the tail jumps) that Go's function table
    /// lists: they are entered under Go's register convention.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub go_tail_targets: Vec<u64>,
    /// Direct callees and the registers outside the convention's preserved
    /// set each hands back unchanged, read from the callee's code by the
    /// analysis (see `crate::callee_effects`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kept_across_calls: Vec<(u64, Vec<String>)>,
    /// Source-verified return contract by call instruction and import slot.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) darwin_stack_checks: std::collections::BTreeMap<u64, u64>,
    /// Call instruction and direct stub target certified by the graph's
    /// import-binding/no-return witness and the callee's fixed zero-argument
    /// prototype. This is a post-call effect certificate, not an arity guess.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) terminal_noreturn_zero_args: Vec<(u64, u64)>,
    /// Direct callees that call nothing and the registers each leaves a
    /// value of its own in, that this function reads after a call.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callee_outputs: Vec<(u64, Vec<String>)>,
    /// Direct callees with a witnessed overwrite of an ABI-preserved register.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub callee_overwrites_preserved: Vec<(u64, Vec<String>)>,
    /// Jumps by which a compiler-split part continues in the function it
    /// belongs to, by jump address (see `analysis::fragment_exits`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fragment_exits: Vec<u64>,
    /// The other routines of the same function this routine continues in,
    /// by start, with the name the text gives each (an x86-64 ELF landing
    /// pad that goes on in code shown once, see
    /// `pe_catch::ROUTINE_EXIT_WARNING_PREFIX`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routine_exits: Vec<(u64, String)>,
    /// Calls the graph ends only because a function the image declares
    /// starts right after them (`analysis::NoReturnRules::deep`): no
    /// evidence about the callee says it does not return.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub assumed_noreturn: Vec<u64>,
    /// Where the function needs a floating-point value its text would not
    /// show (semantic row 74). Derived from the IR by `xmm_results::sites`
    /// for the build at hand, and not stored.
    #[serde(skip)]
    pub(crate) float_sites: super::xmm_results::Sites,
    /// The calls of an x86-64 ELF function's body an exception table
    /// protects (`pe_catch::protected_calls`), at which the build records
    /// the preserved registers. Not stored.
    #[serde(skip)]
    pub(crate) protected_calls: Vec<u64>,
    /// Where the landing pads of an x86-64 ELF function go back into its body
    /// (`handler_entries`). Not stored.
    #[serde(skip)]
    pub(crate) handler_entries: Vec<super::handler_entries::HandlerEntry>,
    /// What the body of a landing pad routine's function reads of what its
    /// routines leave (`handler_entries::reads`). Not stored.
    #[serde(skip)]
    pub(crate) handed_reads: super::handler_entries::Reads,
    /// The routine is an x86-64 ELF landing pad's, or code only such pads
    /// reach: it lists no register parameters (`pad_entry`). Not stored.
    #[serde(skip)]
    pub(crate) landing_pad: bool,
    /// The routine is an exception continuation's (`pe_catch::sections`,
    /// `pe_catch::elf_sections`): the notes before its text say what the
    /// registers it reads before writing hold. Not stored.
    #[serde(skip)]
    pub(crate) continuation: bool,
    /// What a landing pad's routine starts with, in its function's terms
    /// (`pad_entry::apply`). Not stored.
    #[serde(skip)]
    pub(crate) pad_entry: Option<super::pad_entry::Entry>,
    /// The bytes of the frame that carry a value between this code and a
    /// landing pad's routine, or another one of the function
    /// (`pad_slots::shared`). Not stored.
    #[serde(skip)]
    pub(crate) shared_slots: Vec<super::pad_slots::Bytes>,
    /// The PE x64 language handler that only its owners' data identifies,
    /// and the runtime handler it is taken to be (from the graph's handler
    /// provenance warning). Not stored.
    #[serde(skip)]
    pub(crate) handler_by_data: Option<(u64, super::hir::RuntimeHandler)>,
    /// Code only an exception reaches may run in the function's frame: a
    /// landing pad, a handler of a Windows exception table, or a table that
    /// was not read; or code after a call may run again when the function's
    /// memory has changed (`setjmp`). Not stored.
    #[serde(skip)]
    pub(crate) handled_frame: bool,
    /// The function calls a routine known to return a second time (`setjmp`).
    /// Not stored.
    #[serde(skip)]
    pub(crate) returns_twice: bool,
    /// Where the function's FH3 `FuncInfo` keeps the runtime's exception
    /// state, from the entry stack pointer. Not stored.
    #[serde(skip)]
    pub(crate) exception_state: Option<i64>,
    /// The lowest stack pointer (`stack_floor::lowest_stack_pointer`). Not
    /// stored.
    #[serde(skip)]
    pub(crate) lowest_stack_pointer: Option<i64>,
}

/// The handler a graph's provenance warning says only its owners' data
/// identifies (`image::pe_eh::kinds::identify_by_owner_data`): the address
/// written before "identified by its owners' data" and the runtime named
/// after "taken to be".
/// The registers each direct callee hands back, from the graph's
/// evidence: the summaries of the callees' code
/// ([`crate::callee_effects::CALLEE_PRESERVES_WARNING_PREFIX`]) and the
/// stack probe's contract ([`crate::analysis::STACK_PROBE_WARNING_PREFIX`]),
/// under which `sub rsp, rax` after the call subtracts what the function
/// put in RAX: a fixed frame when that is a constant.
fn kept_across_calls(graph: &FunctionGraph) -> Vec<(u64, Vec<String>)> {
    let mut kept: Vec<(u64, Vec<String>)> = graph
        .warnings
        .iter()
        .flat_map(|warning| {
            crate::callee_effects::parse_warning(
                crate::callee_effects::CALLEE_PRESERVES_WARNING_PREFIX,
                warning,
            )
        })
        .collect();
    for (probe, roots) in crate::analysis::stack_probes(graph) {
        let at = match kept.iter().position(|(callee, _)| *callee == probe) {
            Some(at) => at,
            None => {
                kept.push((probe, Vec::new()));
                kept.len() - 1
            }
        };
        let registers = &mut kept[at].1;
        for root in roots {
            if !registers.contains(&root) {
                registers.push(root);
            }
        }
    }
    kept
}

/// The entry stack offset of the exception state a function's FH3
/// `FuncInfo` names (`analysis::EXCEPTION_STATE_PREFIX`). The record counts
/// it from the stack pointer after the prologue, which is the lowest one of
/// a function whose stack pointer is known everywhere.
fn exception_state(graph: &FunctionGraph) -> Option<i64> {
    let above = graph
        .warnings
        .iter()
        .find_map(|warning| warning.strip_prefix(crate::analysis::EXCEPTION_STATE_PREFIX))?;
    let above = i64::from_str_radix(above, 16).ok()?;
    let offset = super::stack_floor::lowest_stack_pointer(graph)?.checked_add(above)?;
    (offset <= -8).then_some(offset)
}

fn handler_by_data(warnings: &[String]) -> Option<(u64, super::hir::RuntimeHandler)> {
    use super::hir::RuntimeHandler;
    let provenance = warnings
        .iter()
        .filter(|warning| !warning.starts_with(crate::analysis::EXCEPTION_STATE_PREFIX))
        .find_map(|warning| warning.strip_prefix(crate::analysis::HANDLER_PROVENANCE_PREFIX))?;
    let (before, after) = provenance.split_once(crate::analysis::HANDLER_BY_OWNER_DATA)?;
    let hex = &before[before.rfind("0x")? + 2..];
    let end = hex
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(hex.len());
    let handler = u64::from_str_radix(&hex[..end], 16).ok()?;
    let name = after.split_once("taken to be ")?.1;
    let runtime = [
        RuntimeHandler::CxxFrameHandler3,
        RuntimeHandler::CxxFrameHandler4,
        RuntimeHandler::CSpecificHandler,
    ]
    .into_iter()
    .find(|runtime| name.starts_with(&format!("{} ", runtime.name())))?;
    Some((handler, runtime))
}

/// Warnings of a partial graph whose cause is visible in the HIR itself.
/// An indirect call is a call through a computed value. An indirect branch
/// without destinations is an unresolved continuation, or a tail call
/// through an import slot. An interrupt is a trap or an instruction the
/// lifter marks unmodeled. A call that does not return ends its block
/// without a successor, which the HIR shows as a call followed by a trap,
/// and the warning names the evidence. A jump to another function's start
/// is a tail call, or an unrecovered continuation where the decompiler
/// cannot show it as one. Each is reported, or assumed and counted, where
/// it occurs, so none of them makes the whole function partial.
const ACCOUNTED_GRAPH_WARNINGS: [&str; 15] = [
    "unresolved indirect call at ",
    "unresolved indirect branch at ",
    "interrupt or exception at ",
    crate::analysis::NORETURN_WARNING_PREFIX,
    TAIL_JUMP_WARNING_PREFIX,
    crate::analysis::FRAGMENT_EXIT_WARNING_PREFIX,
    // Evidence about callees, not gaps.
    crate::callee_effects::CALLEE_PRESERVES_WARNING_PREFIX,
    crate::callee_effects::CALLEE_WRITES_WARNING_PREFIX,
    crate::callee_effects::CALLEE_OVERWRITES_PRESERVED_WARNING_PREFIX,
    crate::x86_32_abi::CALLEE_STACK_WARNING_PREFIX,
    crate::analysis::STACK_PROBE_WARNING_PREFIX,
    crate::analysis::RETURNS_TWICE_WARNING_PREFIX,
    // Evidence about the function's language handler, not a gap.
    crate::analysis::HANDLER_PROVENANCE_PREFIX,
    // The detached traversal of an x86-64 ELF function's landing pads: each
    // is reported in the pad's routine, or the pad is reported as not
    // rendered.
    crate::analysis::LANDING_PAD_WARNING_PREFIX,
    // A landing pad's routine that continues in code shown once as another
    // routine: the text names it there.
    pe_catch::ROUTINE_EXIT_WARNING_PREFIX,
];

impl GraphSideInfo {
    /// Whether nothing the graph says speaks against a frame the function has
    /// to itself. That says nothing where the image's tables were not read:
    /// `CalleeSource::never_resumed` is what shows it. A `setjmp` that is not
    /// recognised hides no code: what runs after its second return is in the
    /// graph.
    fn runs_alone(&self) -> bool {
        !self.returns_twice
            && !self.landing_pad
            && !self.continuation
            && self.pad_entry.is_none()
            && self.fragment_exits.is_empty()
            && self.routine_exits.is_empty()
    }
}

/// Where the instructions of each block start and end.
fn code_ranges(ir: &crate::ir::FunctionIr) -> Vec<(u64, u64)> {
    (ir.blocks.iter())
        .filter_map(|block| {
            let last = block.instructions.last()?;
            Some((block.start, last.address.checked_add(last.size.into())?))
        })
        .collect()
}

/// Whether code only an exception reaches may run in the function's frame, as
/// far as the exception tables read say, or code after a `setjmp` again.
fn handled_frame(graph: &FunctionGraph) -> bool {
    graph.exception_cleanup.as_ref().is_some_and(|cleanup| {
        let evidence = &cleanup.evidence;
        evidence
            .call_sites
            .iter()
            .any(|site| site.landing_pad.is_some())
            || evidence.go_recovery.is_some()
            || evidence
                .pe_scope_table
                .as_ref()
                .is_some_and(|scope| !scope.termination_callbacks.is_empty() || scope.fh4.is_some())
    }) || graph.warnings.iter().any(|warning| {
        warning.starts_with("Windows ")
            || warning.starts_with(crate::analysis::RETURNS_TWICE_WARNING_PREFIX)
            || unread_exception_directory(warning)
    })
}

/// Whether the graph lacks code of the function that none of its other parts
/// shows or names.
pub(crate) fn has_unaccounted_gaps(graph: &FunctionGraph) -> bool {
    warnings_leave_gaps(graph.status, &graph.warnings)
}

fn warnings_leave_gaps(status: AnalysisStatus, warnings: &[String]) -> bool {
    status != AnalysisStatus::Complete
        && (warnings.is_empty() || warnings.iter().any(|warning| leaves_gap(warning)))
}

/// The warnings of a graph that is not complete that name a gap the text does
/// not account for.
fn unaccounted_warnings(status: AnalysisStatus, warnings: &[String]) -> Vec<String> {
    if status == AnalysisStatus::Complete {
        return Vec::new();
    }
    warnings
        .iter()
        .filter(|warning| leaves_gap(warning))
        .cloned()
        .collect()
}

/// What [`hir::IssueKind::SourcePartial`] stands for in this function: the
/// first gap of its graph and the first instruction that is not lifted
/// whole, and how many more there are of each. `None` where neither says it.
fn source_gap(ir: &FunctionIr, side: Option<&GraphSideInfo>) -> Option<String> {
    let mut parts = Vec::new();
    if let Some((first, more)) = side.and_then(|side| side.graph_gaps.split_first()) {
        // `;` separates the reasons of the line.
        let mut text = first.replace(';', ",");
        if !more.is_empty() {
            text.push_str(&format!(" (and {} more)", more.len()));
        }
        parts.push(text);
    }
    let mut inexact = ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| !lifted_or_assumed(instruction));
    if let Some(first) = inexact.next() {
        let more = inexact.count();
        parts.push(if more == 0 {
            format!(
                "the instruction at {:#x} is not modeled whole",
                first.address
            )
        } else {
            format!(
                "{} instructions are not modeled whole, the first at {:#x}",
                more + 1,
                first.address
            )
        });
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Whether a graph warning says the image's PE exception directory is not
/// indexed.
fn unread_exception_directory(warning: &str) -> bool {
    warning.contains(crate::image::PE_EXCEPTION_DIRECTORY_NOT_INDEXED)
}

/// Whether a graph warning names a gap the text does not account for.
pub(crate) fn leaves_gap(warning: &str) -> bool {
    !ACCOUNTED_GRAPH_WARNINGS
        .iter()
        .any(|prefix| warning.starts_with(prefix))
}

impl GraphSideInfo {
    /// The jumps `graph` names as jumps to another function's start, by
    /// address (`tail_jumps`).
    pub(crate) fn tail_jumps_of(graph: &FunctionGraph) -> Vec<u64> {
        graph
            .warnings
            .iter()
            .filter_map(|warning| {
                let rest = warning
                    .strip_prefix(TAIL_JUMP_WARNING_PREFIX)?
                    .strip_prefix("jump at 0x")?;
                let end = rest.find(|c: char| !c.is_ascii_hexdigit())?;
                u64::from_str_radix(&rest[..end], 16).ok()
            })
            .collect()
    }

    pub fn from_graph(graph: &FunctionGraph) -> Self {
        Self {
            format: graph.format.clone(),
            architecture: graph.architecture.clone(),
            arm_mode: graph.arm_mode,
            graph_partial: has_unaccounted_gaps(graph),
            graph_gaps: unaccounted_warnings(graph.status, &graph.warnings),
            exception_directory_unread: graph.status != AnalysisStatus::Complete
                && graph
                    .warnings
                    .iter()
                    .any(|warning| unread_exception_directory(warning)),
            exception_directory_only_gap: graph.status != AnalysisStatus::Complete
                && graph
                    .warnings
                    .iter()
                    .any(|warning| unread_exception_directory(warning))
                && graph
                    .warnings
                    .iter()
                    .filter(|warning| leaves_gap(warning))
                    .all(|warning| unread_exception_directory(warning)),
            call_targets: graph.call_targets.clone(),
            jump_tables: graph
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .filter_map(|instruction| {
                    instruction
                        .jump_table
                        .as_ref()
                        .map(|table| (instruction.address, table.clone()))
                })
                .collect(),
            tail_jumps: Self::tail_jumps_of(graph),
            fragment_exits: graph
                .warnings
                .iter()
                .filter_map(|warning| {
                    let rest = warning
                        .strip_prefix(crate::analysis::FRAGMENT_EXIT_WARNING_PREFIX)?
                        .strip_prefix("jump at 0x")?;
                    let end = rest.find(|c: char| !c.is_ascii_hexdigit())?;
                    u64::from_str_radix(&rest[..end], 16).ok()
                })
                .collect(),
            routine_exits: pe_catch::routine_exits(&graph.warnings),
            assumed_noreturn: graph
                .warnings
                .iter()
                .filter(|warning| crate::analysis::layout_only_noreturn(warning))
                .filter_map(|warning| {
                    let rest = warning
                        .strip_prefix(crate::analysis::NORETURN_WARNING_PREFIX)?
                        .strip_prefix("call at 0x")?;
                    let end = rest.find(|c: char| !c.is_ascii_hexdigit())?;
                    u64::from_str_radix(&rest[..end], 16).ok()
                })
                .collect(),
            tail_targets: Vec::new(),
            go_tail_targets: Vec::new(),
            darwin_stack_checks: Default::default(),
            terminal_noreturn_zero_args: Vec::new(),
            kept_across_calls: kept_across_calls(graph),
            callee_outputs: graph
                .warnings
                .iter()
                .flat_map(|warning| {
                    crate::callee_effects::parse_warning(
                        crate::callee_effects::CALLEE_WRITES_WARNING_PREFIX,
                        warning,
                    )
                })
                .collect(),
            callee_overwrites_preserved: graph
                .warnings
                .iter()
                .flat_map(|warning| {
                    crate::callee_effects::parse_warning(
                        crate::callee_effects::CALLEE_OVERWRITES_PRESERVED_WARNING_PREFIX,
                        warning,
                    )
                })
                .collect(),
            float_sites: Default::default(),
            protected_calls: Vec::new(),
            handler_entries: Vec::new(),
            handed_reads: BTreeMap::new(),
            landing_pad: false,
            continuation: false,
            pad_entry: None,
            shared_slots: Vec::new(),
            handler_by_data: handler_by_data(&graph.warnings),
            handled_frame: handled_frame(graph),
            returns_twice: (graph.warnings.iter())
                .any(|warning| warning.starts_with(crate::analysis::RETURNS_TWICE_WARNING_PREFIX)),
            exception_state: exception_state(graph),
            lowest_stack_pointer: super::stack_floor::lowest_stack_pointer(graph),
        }
    }

    pub(super) fn for_semantics(
        graph: &FunctionGraph,
        profile: &SemanticProfile,
        callees: &dyn CalleeSource,
    ) -> Option<Self> {
        (!profile.is_legacy()).then(|| {
            let mut side = Self::from_graph(graph);
            if profile::has_darwin_stack_check(profile.id) {
                side.darwin_stack_checks =
                    super::darwin_stack_check::verified_calls(graph, callees);
            }
            if profile.has_terminal_noreturn_abi() {
                side.terminal_noreturn_zero_args = terminal_noreturn_zero_args(graph, callees);
            }
            side.protected_calls = pe_catch::protected_calls(graph);
            side.handler_entries = super::handler_entries::of(graph, profile.ir_schema, callees);
            if profile.renders_pe_catch_continuations() && pe_catch::has_continuations(graph) {
                // The continuations are rendered after the body
                // (`with_exception_continuations`), each with the warnings
                // of its own traversal; one that is not is reported there.
                let warnings = pe_catch::warnings(graph);
                side.graph_partial = warnings_leave_gaps(graph.status, &warnings);
                side.graph_gaps = unaccounted_warnings(graph.status, &warnings);
            }
            side
        })
    }
}

/// The warning is emitted only after graph construction decodes the direct
/// call and verifies the import stub's slot binding. Recheck its address and
/// target against the graph, then require a fixed zero-argument declaration.
fn terminal_noreturn_zero_args(
    graph: &FunctionGraph,
    callees: &dyn CalleeSource,
) -> Vec<(u64, u64)> {
    if graph.format != "macho" || graph.architecture != "aarch64" {
        return Vec::new();
    }
    graph
        .warnings
        .iter()
        .filter_map(|warning| {
            let rest = warning.strip_prefix("noreturn: call at 0x")?;
            let (at, rest) = rest.split_once(" to 0x")?;
            let (target, rest) = rest.split_once(": it is the import stub of slot 0x")?;
            let (slot, name) = rest.split_once(", and ")?;
            if !slot.bytes().all(|byte| byte.is_ascii_hexdigit())
                || name != "__stack_chk_fail does not return"
            {
                return None;
            }
            let at = u64::from_str_radix(at, 16).ok()?;
            let target = u64::from_str_radix(target, 16).ok()?;
            let prototype = callees.prototype(&calls::Callee::Address(target))?;
            if prototype.parameters != 0 || prototype.variadic {
                return None;
            }
            graph
                .blocks
                .iter()
                .any(|block| {
                    block.successors.is_empty()
                        && block.instructions.last().is_some_and(|record| {
                            record.address == at
                                && record.flow == "call"
                                && record.successors.is_empty()
                                && aarch64_bl_target(record) == Some(target)
                        })
                })
                .then_some((at, target))
        })
        .collect()
}

fn aarch64_bl_target(record: &crate::analysis::InstructionRecord) -> Option<u64> {
    if record.size != 4 || record.bytes.len() != 8 {
        return None;
    }
    let mut bytes = [0u8; 4];
    if crate::ir::decode_hex_into(&record.bytes, &mut bytes) != Some(4) {
        return None;
    }
    let word = u32::from_le_bytes(bytes);
    if word & 0xfc00_0000 != 0x9400_0000 {
        return None;
    }
    let displacement = ((word << 6) as i32 >> 4) as i64;
    Some(record.address.wrapping_add_signed(displacement))
}

/// No instruction after a certified terminal call can observe its ABI
/// clobbers or return register. The exact prototype proves it reads no ABI
/// argument registers. Retain the convention as descriptive metadata, but
/// remove the unused candidate inputs and the HIR assumption.
fn discharge_terminal_noreturn_abi(function: &mut hir::Function, side: &GraphSideInfo) {
    for block in &function.blocks {
        if !matches!(block.term, Terminator::NoReturn) || block.insn_count == 0 {
            continue;
        }
        let instruction = block.first_insn + block.insn_count - 1;
        let Some(at) = function
            .insns
            .get(instruction as usize)
            .map(|insn| insn.address)
        else {
            continue;
        };
        let Some(&(_, target)) = side
            .terminal_noreturn_zero_args
            .iter()
            .find(|&&(candidate, _)| candidate == at)
        else {
            continue;
        };
        for &id in &block.body {
            let value = &mut function.values[id as usize];
            if let Op::Call(site) = &mut value.op
                && site.target == (Target::Direct { address: target })
                && site.assumption.is_some()
                && function
                    .origins
                    .members(value.origin)
                    .contains(&instruction)
            {
                site.args.clear();
                site.assumption = None;
                value.basis = Basis::Derived;
            }
        }
    }
}

/// Everything outside the function body that decides the output.
#[derive(Debug, Clone, Copy)]
pub struct Context {
    pub profile: &'static SemanticProfile,
    /// Cooperative cancellation, checked between stages. See
    /// [`super::cancel`]: the output of a cancelled run must be discarded.
    pub cancel: Option<super::cancel::CancelId>,
}

impl Context {
    /// The profile new artifacts are generated under.
    pub fn current() -> Self {
        Self::for_profile(profile::current())
    }

    pub fn for_profile(profile: &'static SemanticProfile) -> Self {
        Self {
            profile,
            cancel: None,
        }
    }

    /// The legacy profile of an IR schema, as sweep profiles up to v45 pin it.
    pub fn legacy_for_ir(ir_schema: u32) -> Self {
        Self::for_profile(profile::legacy_for_ir(ir_schema))
    }

    /// This context with a cancellation token.
    pub fn with_cancel(self, cancel: super::cancel::CancelId) -> Self {
        Self {
            cancel: Some(cancel),
            ..self
        }
    }

    /// True when the token was cancelled: an output produced under this
    /// context may be incomplete and must not be saved. Without a token of
    /// its own the context uses the thread's ambient one (see
    /// [`super::cancel::with_ambient`]), as the run does.
    pub fn is_cancelled(&self) -> bool {
        self.token()
            .is_some_and(super::cancel::CancelId::is_cancelled)
    }

    /// The token a run under this context checks.
    fn token(&self) -> Option<super::cancel::CancelId> {
        self.cancel.or_else(super::cancel::ambient)
    }
}

/// Pruned SSA document, schema 9: the HIR after the passes of its profile.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrunedSsa {
    pub schema_version: u32,
    pub source_schema_version: u32,
    pub entry: u64,
    pub status: SsaStatus,
    pub boundary_confidence: BoundaryConfidence,
    pub function: hir::Function,
}

/// The SSA document stored in a manifest's `ssa` slot.
#[derive(Debug, Clone)]
pub enum SsaDocument {
    Legacy(FunctionSsa),
    Pruned(Box<PrunedSsa>),
}

impl SsaDocument {
    pub fn schema_version(&self) -> u32 {
        match self {
            Self::Legacy(ssa) => ssa.schema_version,
            Self::Pruned(ssa) => ssa.schema_version,
        }
    }

    pub fn source_schema_version(&self) -> u32 {
        match self {
            Self::Legacy(ssa) => ssa.source_schema_version,
            Self::Pruned(ssa) => ssa.source_schema_version,
        }
    }

    pub fn entry(&self) -> u64 {
        match self {
            Self::Legacy(ssa) => ssa.entry,
            Self::Pruned(ssa) => ssa.entry,
        }
    }

    pub fn status(&self) -> SsaStatus {
        match self {
            Self::Legacy(ssa) => ssa.status,
            Self::Pruned(ssa) => ssa.status,
        }
    }

    pub fn legacy(&self) -> Option<&FunctionSsa> {
        match self {
            Self::Legacy(ssa) => Some(ssa),
            Self::Pruned(_) => None,
        }
    }

    pub fn hir(&self) -> Option<&hir::Function> {
        match self {
            Self::Legacy(_) => None,
            Self::Pruned(ssa) => Some(&ssa.function),
        }
    }
}

/// Why a native profile's output came from an earlier stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fallback {
    /// A resource cap was hit in this stage.
    ResourceLimit { stage: Stage },
    /// The source IR is outside what the builder accepts.
    Rejected { error: BuildError },
    /// The emitter stopped: the output is the flat listing of the
    /// simplified function.
    Emitter { error: EmitError },
}

/// What the emitter stage produced beside the pseudocode.
#[derive(Debug, Clone)]
pub struct Emitted {
    pub calls: CallTable,
    pub summary: FunctionSummary,
    pub tree: Tree,
    /// The number the text gives each variable of the tree, or 0.
    pub var_numbers: Vec<u32>,
    /// The register parameters the header shows: variable, name, type.
    pub params_shown: Vec<(hir::VarId, String, String)>,
    /// The type the text declares each variable of the tree with.
    pub var_types: Vec<Option<String>>,
    pub stats: EmitStats,
    /// The library types the text was printed with (`library_types`).
    pub types: Option<super::library_types::Typing>,
}

#[derive(Debug, Clone)]
pub struct Output {
    pub profile: &'static SemanticProfile,
    pub ir: FunctionIr,
    pub ssa: SsaDocument,
    /// A separate HIR document, for a stage whose output is not SSA. The
    /// simplified function is the pruned SSA document itself.
    pub hir: Option<hir::Function>,
    pub decompilation: Decompilation,
    /// Present for native profiles only.
    pub side: Option<GraphSideInfo>,
    pub fallback: Option<Fallback>,
    pub stats: Option<BuildStats>,
    /// What simplification did, for a profile that runs it.
    pub simplify: Option<simplify::Stats>,
    /// The emitter's tree, call table and summary, for a profile that
    /// runs the emitter and when it did not fall back.
    pub emitted: Option<Box<Emitted>>,
    /// The document stored in the `ssa` slot instead of the SSA values,
    /// for a profile that runs the emitter. Token origins of the
    /// pseudocode index its origin sets.
    pub provenance: Option<Box<Provenance>>,
    pub go_recovery: Option<Box<GoRecoveryDocument>>,
    pub macho_cleanup: Option<Box<MachoCleanupDocument>>,
}

impl Output {
    /// Release what no stored document reads, for a caller that stores the
    /// output and reads nothing else of it, as a sweep does: the emitter's
    /// tree, call table and summary, and the body of the simplified
    /// function where the provenance document fills the `ssa` slot in its
    /// place. The IR, the pseudocode, the provenance and detached documents
    /// and the header of the SSA document stay as they are.
    ///
    /// For a large function this is several megabytes that would
    /// otherwise stay allocated while the documents are encoded.
    pub(crate) fn release_working_state(&mut self) {
        self.emitted = None;
        if self.provenance.is_some()
            && let SsaDocument::Pruned(ssa) = &mut self.ssa
        {
            ssa.function.release_body();
        }
    }
}

/// Run the pipeline the profile selects. The graph is only read while
/// lifting.
pub fn run(graph: &FunctionGraph, context: &Context) -> Output {
    run_with(graph, context, &NoCallees)
}

/// As `run`, with names and prototypes of callees from `callees`; see
/// `run_owned_with`.
pub fn run_with(graph: &FunctionGraph, context: &Context, callees: &dyn CalleeSource) -> Output {
    super::cancel::scoped(context.token(), || {
        let profile = profile::for_graph_with_callees(context.profile, graph, callees);
        let ir = lift_function_for_schema(graph, profile.ir_schema);
        let side = GraphSideInfo::for_semantics(graph, profile, callees);
        let expected =
            profile::has_go_recovery_profile(profile.id) && profile::graph_has_go_recovery(graph);
        let recovery = recovery_document(graph, profile, expected);
        let cleanup = cleanup_document(graph, profile);
        let continuations = exception_continuations(graph, profile);
        let regions = protected_regions(graph, profile);
        with_part_owner(
            with_detached_documents(
                with_try_regions(
                    || run_with_continuations(ir, side, continuations, profile, callees),
                    &regions,
                    profile,
                ),
                recovery,
                expected,
                cleanup,
            ),
            callees,
        )
    })
}

/// As `run`, releasing the graph before SSA construction.
pub fn run_owned(graph: FunctionGraph, context: &Context) -> Output {
    run_owned_with(graph, context, &NoCallees)
}

/// As `run_owned`, with names and prototypes of callees from `callees`.
///
/// The output depends on what the source answers. A caller that saves the
/// output under the profile's cache key must pass a source whose answers
/// are a function of the pinned graph and profile alone; `NoCallees` is
/// one.
pub fn run_owned_with(
    graph: FunctionGraph,
    context: &Context,
    callees: &dyn CalleeSource,
) -> Output {
    super::cancel::scoped(context.token(), || {
        let profile = profile::for_graph_with_callees(context.profile, &graph, callees);
        let ir = lift_function_for_schema(&graph, profile.ir_schema);
        let side = GraphSideInfo::for_semantics(&graph, profile, callees);
        let expected =
            profile::has_go_recovery_profile(profile.id) && profile::graph_has_go_recovery(&graph);
        let recovery = recovery_document(&graph, profile, expected);
        let cleanup = cleanup_document(&graph, profile);
        let continuations = exception_continuations(&graph, profile);
        let regions = protected_regions(&graph, profile);
        drop(graph);
        with_part_owner(
            with_detached_documents(
                with_try_regions(
                    || run_with_continuations(ir, side, continuations, profile, callees),
                    &regions,
                    profile,
                ),
                recovery,
                expected,
                cleanup,
            ),
            callees,
        )
    })
}

/// End the header of a part of another function at the last stack slot its
/// own text names or addresses (`rsp + 0x70`). The slots above the stack
/// pointer a part starts with are its owner's frame, which no caller
/// passes: a slot whose load is only a register the owner's prologue saved,
/// read back, stands in no line of the part, and the slots below it were
/// listed to fill the gap. A register that was listed only because a later
/// location is used (`Confidence::Low`) goes with them once no slot is
/// left. Only the header's text changes: the summary, from which nothing is
/// taken away, keeps every slot.
fn end_part_header(
    decompilation: &mut super::Decompilation,
    summary: &super::summary::FunctionSummary,
) {
    use super::summary::ParamPlace;
    use super::tokens::{EntityRef, TokenKind};
    let params = &summary.params;
    let stack = |index: usize| matches!(params[index].place, ParamPlace::Stack { .. });
    let Some(end) = (0..params.len()).rfind(|&index| stack(index)) else {
        return;
    };
    let end = end + 1;
    let entry = decompilation.entry;
    let Some(at) = decompilation.lines.iter().position(|line| {
        line.tokens.iter().any(|token| {
            token.kind == TokenKind::Function
                && token.entity == Some(EntityRef::Address { address: entry })
        }) && line.text.ends_with(") {")
    }) else {
        return;
    };
    // Each parameter's name ends the parameter.
    let header = &decompilation.lines[at];
    let name = |token: &super::tokens::Token| {
        header
            .text
            .get(token.start as usize..token.start as usize + usize::from(token.len))
    };
    let shown: Vec<_> = (header.tokens.iter())
        .filter(|token| token.kind == TokenKind::Param)
        .collect();
    if shown.len() != params.len()
        || !(0..params.len())
            .all(|index| !stack(index) || name(shown[index]) == Some(params[index].name.as_str()))
    {
        return;
    }
    let ends: Vec<usize> = (shown.iter())
        .map(|token| token.start as usize + usize::from(token.len))
        .collect();
    let word =
        |byte: Option<u8>| byte.is_some_and(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
    let body = || {
        let lines = decompilation.lines.iter().enumerate();
        lines
            .filter(|(line, _)| *line != at)
            .map(|(_, line)| line.text.as_str())
    };
    let named = |name: &str| {
        body().any(|text| {
            text.match_indices(name).any(|(start, _)| {
                let bytes = text.as_bytes();
                !word(start.checked_sub(1).map(|before| bytes[before]))
                    && !word(bytes.get(start + name.len()).copied())
            })
        })
    };
    // The slots the text addresses: a later layer names one after the
    // parameter the header lists for it (`stack_locals`).
    let addressed: std::collections::BTreeSet<u32> = body()
        .flat_map(|text| {
            text.match_indices("rsp + ").filter_map(|(start, before)| {
                let rest = &text[start + before.len()..];
                let digits = rest.strip_prefix("0x");
                let radix = if digits.is_some() { 16 } else { 10 };
                let digits = digits.unwrap_or(rest);
                let length = digits
                    .find(|digit: char| !digit.is_digit(radix))
                    .unwrap_or(digits.len());
                let offset = u32::from_str_radix(&digits[..length], radix).ok()?;
                Some(offset & !7)
            })
        })
        .collect();
    let used = |param: &super::summary::Param| {
        named(&param.name)
            || matches!(param.place, ParamPlace::Stack { offset } if addressed.contains(&(offset & !7)))
    };
    let mut from = end;
    while from > 0 && stack(from - 1) && !used(&params[from - 1]) {
        from -= 1;
    }
    if from == end {
        return;
    }
    if from == 0 || !stack(from - 1) {
        while from > 0
            && params[from - 1].confidence == super::confidence::Confidence::Low
            && !named(&params[from - 1].name)
        {
            from -= 1;
        }
    }
    let Some(open) = header.text[..shown[0].start as usize].find('(') else {
        return;
    };
    // From the end of the parameter before, with the comma; with none before,
    // from the bracket up to the next parameter's type.
    let (cut, until) = match from.checked_sub(1) {
        Some(before) => (ends[before], ends[end - 1]),
        None => (
            open + 1,
            ends[end - 1] + if end < params.len() { ", ".len() } else { 0 },
        ),
    };
    let line = &mut decompilation.lines[at];
    line.text.replace_range(cut..until, "");
    line.tokens
        .retain(|token| (token.start as usize) < cut || token.start as usize >= until);
    for token in &mut line.tokens {
        if token.start as usize >= until {
            token.start -= (until - cut) as u32;
        }
    }
}

/// A part of another function ([`CalleeSource::part_owner`]: a later row
/// of a function the PE x64 unwind table describes with several, or an
/// x86-64 ELF cold part) is code that runs in its owner's frame. It keeps
/// its own text, entered with nothing known, under a line that says whose
/// part it is, and that the owner's graph does not reach it where that is so.
/// A graph that holds its first instruction shows nothing about the owner's
/// text, which leaves out a branch it decided, so the line does not speak of
/// that text. Its status is that of its own text:
/// the line does not stand for the owner's, whose status may differ. A
/// second line says, as a landing pad's routine's does, that the registers
/// it reads before writing hold what the code before it left: the text
/// names them, and no parameter carries them
/// (`Function::entry_registers_declared`).
fn with_part_owner(mut output: Output, callees: &dyn CalleeSource) -> Output {
    if output.profile.is_legacy() {
        return output;
    }
    let decompilation = &mut output.decompilation;
    let Some(part) = callees.part_owner(decompilation.entry) else {
        return output;
    };
    let owner = callees.name(part.owner).map_or_else(
        || format!("sub_{:x}", part.owner),
        |name| super::callees::c_identifier(&name),
    );
    let what = match part.kind {
        super::calls::PartKind::ChainedUnwind => "chained unwind record (observed)",
        super::calls::PartKind::ColdPart { landing_pad: false } => "cold part (observed)",
        super::calls::PartKind::ColdPart { landing_pad: true } => {
            "cold part entered from its landing pads (observed)"
        }
    };
    let reach = if part.covered {
        ""
    } else {
        "; not reached by its graph"
    };
    let declared = super::pad_entry::note(None);
    if let Some(emitted) = &output.emitted {
        end_part_header(decompilation, &emitted.summary);
    }
    for (at, text) in [format!("// part of {owner}: {what}{reach}"), declared]
        .into_iter()
        .enumerate()
    {
        decompilation.lines.insert(
            at,
            super::SourceLine {
                frame_store: None,
                text,
                source: None,
                call_sites: Vec::new(),
                stack_accesses: Vec::new(),
                tokens: Vec::new(),
            },
        );
    }
    output
}

fn recovery_document(
    graph: &FunctionGraph,
    profile: &SemanticProfile,
    expected: bool,
) -> Option<Box<GoRecoveryDocument>> {
    if !expected || super::cancel::ambient_cancelled() {
        return None;
    }
    go_recovery::build(graph, profile.ir_schema).map(Box::new)
}

fn cleanup_document(
    graph: &FunctionGraph,
    profile: &SemanticProfile,
) -> Option<Box<MachoCleanupDocument>> {
    if super::cancel::ambient_cancelled() {
        return None;
    }
    macho_cleanup::build(graph, profile::macho_cleanup_schema(profile.id)?).map(Box::new)
}

/// The continuations of a PE32+ x86-64 function that only an exception
/// reaches, for a profile that renders them (`pe_catch`).
fn exception_continuations(
    graph: &FunctionGraph,
    profile: &SemanticProfile,
) -> Vec<pe_catch::Section> {
    if profile.renders_pe_catch_continuations() {
        pe_catch::sections(graph)
    } else if !profile.is_legacy() {
        // The landing pads of an x86-64 ELF function, under any current
        // profile.
        pe_catch::elf_sections(graph)
    } else {
        Vec::new()
    }
}

/// Decompile each continuation as a routine of its own and put its text
/// after the function's. The function's IR, SSA and provenance documents
/// stay those of the ordinary body; the lines of a routine carry their
/// source spans and call sites and no tokens.
///
/// The function is complete only when every routine is: a continuation
/// that could not be cut out of the graph, a routine that is partial and a
/// text that does not fit are each a reason of the function. A section
/// with `own_status` (an x86-64 ELF landing pad) also prints a partial
/// routine's first reason as a `// partial:` line of its own, so that the
/// text says which routine is partial.
///
/// `shared` is what the runs before this one found of the frame, and `earlier`
/// their routines, which are taken as they are where nothing they were built
/// from is new. Where a text has a variable that stands for bytes other code
/// of the function uses too, and a `further` run may follow, `shared` gets
/// them, and the output is returned without the routines, and these beside it.
fn with_exception_continuations(
    mut output: Output,
    sections: &[pe_catch::Section],
    shared: &mut SharedSlots,
    mut earlier: Vec<Prepared>,
    further: bool,
    profile: &'static SemanticProfile,
    callees: &dyn CalleeSource,
) -> (Output, Option<Vec<Prepared>>) {
    if sections.is_empty() {
        return (output, None);
    }
    if !profile.passes.contains(PassSet::EMIT) || output.fallback.is_some() {
        // No structured text to put the routines after.
        output.decompilation.unknown(
            None,
            "exception continuations are not rendered: the function's own text is a fallback",
        );
        return (output, None);
    }
    let mut bytes: usize = output
        .decompilation
        .lines
        .iter()
        .map(|line| line.text.len() + 1)
        .sum();
    // What the function's protected calls leave in the preserved
    // registers, as its text shows it (`pad_entry`).
    let (mut observed, last_var) = match (output.ssa.hir(), output.emitted.as_deref()) {
        (Some(function), Some(emitted))
            if sections.iter().any(|section| !section.sites.is_empty()) =>
        {
            let text = super::pad_entry::Text::new(function, emitted);
            (text.observed(), text.last_var_number())
        }
        _ => Default::default(),
    };
    let routines: Vec<_> = (sections.iter())
        .map(|section| (section.address, section.graph.as_ref().ok()))
        .collect();
    let handed_reads = super::handler_entries::reads(
        (output.decompilation.lines.iter()).map(|line| line.text.as_str()),
        &routines,
        profile.ir_schema,
        callees,
    );
    // The unwinder enters a pad with the stack pointer a call leaves plus
    // the stack-argument bytes the call's unwind row states.
    let stack_arguments: BTreeMap<u64, Option<u64>> = sections
        .iter()
        .flat_map(|section| &section.stack_arguments)
        .map(|(&call, &bytes)| (call, bytes))
        .collect();
    for (call, held) in &mut observed {
        if let Some(&bytes) = stack_arguments.get(call) {
            super::pad_entry::at_pad(held, bytes);
        }
    }
    // Each routine is built once the routines that go on in it are, so
    // that it starts with what they leave it (`pad_entry::exits`).
    let count = sections.len();
    let exits_to: Vec<Vec<u64>> = sections
        .iter()
        .map(|section| match &section.graph {
            Ok(graph) => pe_catch::routine_exits(&graph.warnings)
                .into_iter()
                .map(|(start, _)| start)
                .collect(),
            Err(_) => Vec::new(),
        })
        .collect();
    // The protected calls of each routine: those of its code whose
    // exceptions go to a landing pad (`pad_entry::observed_in`).
    let all_sites: BTreeSet<u64> = sections
        .iter()
        .flat_map(|section| section.sites.iter().copied())
        .collect();
    let calls_of: Vec<Vec<u64>> = sections
        .iter()
        .map(|section| match &section.graph {
            Ok(graph) => {
                let mut calls: Vec<u64> = graph
                    .blocks
                    .iter()
                    .flat_map(|block| &block.instructions)
                    .map(|instruction| instruction.address)
                    .filter(|address| all_sites.contains(address))
                    .collect();
                calls.sort_unstable();
                calls.dedup();
                calls
            }
            Err(_) => Vec::new(),
        })
        .collect();
    let mut order = Vec::with_capacity(count);
    let mut done = vec![false; count];
    while order.len() < count {
        let before = order.len();
        for index in 0..count {
            let section = &sections[index];
            let waits = (0..count).any(|other| {
                !done[other]
                    && other != index
                    && (exits_to[other].contains(&section.address)
                        || section
                            .sites
                            .iter()
                            .any(|site| calls_of[other].binary_search(site).is_ok()))
            });
            if !done[index] && !waits {
                done[index] = true;
                order.push(index);
            }
        }
        if order.len() == before {
            // Routines that go on in each other: the rest as listed.
            for (index, done) in done.iter_mut().enumerate() {
                if !*done {
                    *done = true;
                    order.push(index);
                }
            }
        }
    }
    let mut prepared: Vec<Prepared> = (0..count).map(|_| Prepared::Cancelled).collect();
    let mut left: Vec<BTreeMap<u64, Vec<(String, super::pad_entry::Held)>>> =
        vec![BTreeMap::new(); count];
    for &index in &order {
        if super::cancel::ambient_cancelled() {
            continue;
        }
        let section = &sections[index];
        let address = section.address;
        let graph = match &section.graph {
            Ok(graph) => graph,
            Err(reason) => {
                prepared[index] = Prepared::Failed(reason.clone());
                continue;
            }
        };
        let landing_pad = graph.format == "elf";
        // What the unwinder gives a pad, and what the routines that go on
        // in this one leave it: every way in must agree.
        let from_calls =
            (!section.sites.is_empty()).then(|| super::pad_entry::join(&observed, &section.sites));
        let enterers: Vec<Option<&Vec<(String, super::pad_entry::Held)>>> = (0..count)
            .filter(|&other| exits_to[other].contains(&address))
            .map(|other| left[other].get(&address))
            .collect();
        let from_routines = (!enterers.is_empty()).then(|| super::pad_entry::join_exits(&enterers));
        let registers = match (from_calls, from_routines) {
            (Some(calls), Some(routines)) => calls.zip(routines).map(|(mut calls, routines)| {
                calls.retain(|entry| routines.contains(entry));
                calls
            }),
            (Some(joined), None) | (None, Some(joined)) => joined,
            (None, None) => None,
        };
        let given = registers
            .filter(|registers| !registers.is_empty())
            .map(|registers| super::pad_entry::Entry {
                registers,
                var_number_base: last_var,
            });
        // They count from the function's entry stack pointer.
        let shared_slots = match super::pad_entry::placed(given.as_ref()) {
            true => shared.routines.get(&address).cloned().unwrap_or_default(),
            false => Vec::new(),
        };
        let before = match earlier.get_mut(index) {
            Some(Prepared::Ran(built))
                if built.given == given
                    && built.handed_reads == handed_reads
                    && !names_slots(&built.routine.decompilation.lines, &shared_slots) =>
            {
                Some(std::mem::replace(&mut earlier[index], Prepared::Cancelled))
            }
            _ => None,
        };
        let built = if let Some(Prepared::Ran(built)) = before {
            built
        } else {
            let ir = lift_function_for_schema(graph, profile.ir_schema);
            let mut side = GraphSideInfo::for_semantics(graph, profile, callees);
            if let Some(side) = side.as_mut() {
                side.protected_calls = calls_of[index].clone();
                side.landing_pad = landing_pad;
                side.handed_reads = handed_reads.clone();
                side.continuation = true;
                side.pad_entry = given.clone();
                side.shared_slots = shared_slots;
            }
            let mut entry = given.clone();
            let again = entry
                .as_ref()
                .filter(|entry| !entry.names().is_empty())
                .map(|_| (ir.clone(), side.clone()));
            let mut routine = run_lifted(ir, side, profile, callees);
            // A name the routine prints for one of its own values as well is
            // left out, and the routine rendered again without it.
            if let (Some((ir, mut side)), Some(given)) = (again, entry.as_ref()) {
                let clashes = super::pad_entry::clashes(&routine.decompilation.lines, given);
                if !clashes.is_empty() {
                    let fewer = given.without(&clashes);
                    if let Some(side) = side.as_mut() {
                        side.pad_entry = Some(fewer.clone());
                    }
                    entry = Some(fewer);
                    routine = run_lifted(ir, side, profile, callees);
                }
            }
            Box::new(Built {
                given,
                handed_reads: handed_reads.clone(),
                entry,
                landing_pad,
                routine,
            })
        };
        let (routine, entry) = (&built.routine, &built.entry);
        if let Some(function) = routine.ssa.hir() {
            left[index] = super::pad_entry::exits(function, entry.as_ref());
            for (call, mut held) in super::pad_entry::observed_in(function, entry.as_ref()) {
                if let Some(&bytes) = stack_arguments.get(&call) {
                    super::pad_entry::at_pad(&mut held, bytes);
                }
                match observed.get_mut(&call) {
                    Some(known) => known.retain(|entry| held.contains(entry)),
                    None => {
                        observed.insert(call, held);
                    }
                }
            }
        }
        prepared[index] = Prepared::Ran(built);
    }
    let found = shared_slots(&output, sections, &prepared);
    if further && found.is_some_and(|found| shared.add(found)) {
        return (output, Some(prepared));
    }
    for (section, prepared) in sections.iter().zip(prepared) {
        let address = section.address;
        for reason in &section.open {
            output.decompilation.unknown(Some(address), reason.clone());
        }
        let not_rendered = |output: &mut Output, reason: &str| {
            if output.decompilation.lines.len() + 1 < super::MAX_LINES {
                output.decompilation.lines.push(pe_catch::comment(format!(
                    "// exception continuation 0x{address:x}: code of this function that only an exception reaches; not rendered: {reason}"
                )));
            }
            output.decompilation.unknown(
                Some(address),
                format!("exception continuation is not rendered: {reason}"),
            );
        };
        let (routine, entry, landing_pad) = match prepared {
            Prepared::Cancelled => {
                output.decompilation.unknown(
                    Some(address),
                    "exception continuation is not rendered: cancelled at a stage boundary",
                );
                continue;
            }
            Prepared::Failed(reason) => {
                not_rendered(&mut output, &reason);
                continue;
            }
            Prepared::Ran(built) => (built.routine, built.entry, built.landing_pad),
        };
        if routine.fallback.is_some()
            || matches!(
                routine.decompilation.status,
                DecompilationStatus::Unsupported | DecompilationStatus::Failed
            )
        {
            not_rendered(&mut output, "its routine has no structured text");
            continue;
        }
        let routine = routine.decompilation;
        let mut notes = section.notes.clone();
        if landing_pad {
            notes.push(super::pad_entry::note(entry.as_ref()));
        }
        let in_frame = super::pad_entry::placed(entry.as_ref());
        let named = entry.map(|entry| entry.names()).unwrap_or_default();
        let own_partial = section.own_status && routine.status != DecompilationStatus::Complete;
        if own_partial {
            notes.push(match routine.unknowns.first() {
                Some(first) => super::quiet::partial_line(
                    first,
                    routine.unknowns.len() - 1 + routine.omitted_unknowns,
                ),
                None => "// partial: the landing pad's routine is partial".to_owned(),
            });
        }
        let added: usize = notes
            .iter()
            .map(|note| note.len() + 1)
            .chain(routine.lines.iter().map(|line| line.text.len() + 1))
            .sum();
        let lines = output.decompilation.lines.len() + notes.len() + routine.lines.len();
        if lines >= super::MAX_LINES || bytes + added >= super::MAX_TEXT_BYTES {
            not_rendered(&mut output, "the text would exceed the pseudocode limit");
            continue;
        }
        bytes += added;
        output
            .decompilation
            .lines
            .extend(notes.into_iter().map(pe_catch::comment));
        let (from, to) = (pe_catch::routine_names(address).0, &section.name);
        output
            .decompilation
            .lines
            .extend(routine.lines.into_iter().map(|mut line| {
                // The tokens index the routine's own provenance document,
                // which is not stored. Those of the function's own names
                // stay, citing nothing, so that read-time layers see every
                // place the function's text names them, and so do those of
                // its frame slots, which debug information names.
                let text = &line.text;
                line.tokens.retain(|token| {
                    if in_frame && token.kind == TokenKind::Operator {
                        return text.get(token.start as usize..).is_some_and(accesses_slot);
                    }
                    matches!(token.kind, TokenKind::Param | TokenKind::Local)
                        && text
                            .get(
                                token.start as usize..token.start as usize + usize::from(token.len),
                            )
                            .is_some_and(|word| named.contains(word))
                });
                for token in &mut line.tokens {
                    token.origin = super::origin::EMPTY_ORIGIN;
                    token.origin_truncated = false;
                }
                if line.text.contains(&from) {
                    line.text = line.text.replace(&from, to);
                    line.tokens = Vec::new();
                }
                line
            }));
        // A partial routine makes the function partial: its code is the
        // function's. The routine's own `// partial:` line (a landing pad)
        // also says where.
        if routine.status != DecompilationStatus::Complete && routine.unknowns.is_empty() {
            output
                .decompilation
                .unknown(Some(address), "exception continuation is partial");
        }
        for unknown in routine.unknowns {
            output.decompilation.unknown(
                unknown.address.or(Some(address)),
                format!("in an exception continuation: {}", unknown.reason),
            );
        }
        output.decompilation.omitted_unknowns += routine.omitted_unknowns;
        if let (Some(total), Some(part)) =
            (output.decompilation.confidence.as_mut(), routine.confidence)
        {
            total.abi_assumed_calls += part.abi_assumed_calls;
            total.prototype_calls += part.prototype_calls;
            total.documented_arc_signature_calls += part.documented_arc_signature_calls;
            total.summary_calls += part.summary_calls;
            total.heuristic_arity_calls += part.heuristic_arity_calls;
            total.alias_assumptions += part.alias_assumptions;
            total.live_unknown_values += part.live_unknown_values;
            total.unstructured_edges += part.unstructured_edges;
            total.min = total.min.min(part.min);
        }
    }
    (output, None)
}

/// Whether `text` starts with an access to a frame slot by its address,
/// `*(uint64_t*)(rsp - 0x10)`.
fn accesses_slot(text: &str) -> bool {
    (text
        .strip_prefix("*(")
        .and_then(|rest| rest.split_once("*)(rsp ")))
    .is_some_and(|(ty, _)| {
        ty.bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    })
}

/// The bytes of a function's frame that no variable of a text stands for,
/// since they carry a value between its body and its landing pads' routines
/// (`pad_slots::shared`).
#[derive(Default)]
struct SharedSlots {
    body: Vec<super::pad_slots::Bytes>,
    /// By the address of the routine.
    routines: BTreeMap<u64, Vec<super::pad_slots::Bytes>>,
}

/// What `pad_slots::shared` finds for the body `output` and the landing pads'
/// routines in `prepared`. None where the text of none of them has a variable
/// that may stand for one of the bytes.
fn shared_slots(
    output: &Output,
    sections: &[pe_catch::Section],
    prepared: &[Prepared],
) -> Option<SharedSlots> {
    let mut texts = vec![&output.decompilation.lines];
    let mut routines = vec![super::pad_slots::Routine {
        address: None,
        function: output.ssa.hir()?,
        sites: &[],
        entry: None,
    }];
    for (section, prepared) in sections.iter().zip(prepared) {
        let Prepared::Ran(built) = prepared else {
            continue;
        };
        let (routine, entry) = (&built.routine, &built.entry);
        if let Some(function) = routine.ssa.hir()
            && built.landing_pad
        {
            texts.push(&routine.decompilation.lines);
            routines.push(super::pad_slots::Routine {
                address: Some(section.address),
                function,
                sites: &section.sites,
                entry: entry.as_ref(),
            });
        }
    }
    if routines.len() == 1
        || !texts
            .iter()
            .any(|lines| names_slots(lines, &[super::pad_slots::FRAME]))
    {
        return None;
    }
    let mut found = super::pad_slots::shared(&routines);
    let changes = (found.iter().zip(&texts)).any(|(bytes, lines)| names_slots(lines, bytes));
    if !changes {
        return None;
    }
    let body = std::mem::take(&mut found[0]);
    let routines = (routines.iter().zip(found).skip(1))
        .filter_map(|(routine, bytes)| Some((routine.address?, bytes)))
        .collect();
    Some(SharedSlots { body, routines })
}

/// Whether `lines` have a variable that may hold one of `bytes`, offsets from
/// the entry stack pointer.
fn names_slots(lines: &[super::SourceLine], bytes: &[super::pad_slots::Bytes]) -> bool {
    /// More than the bytes of any `local_<offset>`.
    const WIDEST: i64 = 64;
    let holds = |start: i64, size: i64| {
        (bytes.iter()).any(|&(low, high)| start < high && low < start.saturating_add(size))
    };
    !bytes.is_empty()
        && lines.iter().any(|line| {
            [("local_", WIDEST), ("buf_", i64::MAX)]
                .iter()
                .any(|&(prefix, size)| {
                    line.text.split(prefix).skip(1).any(|rest| {
                        let digits = rest
                            .bytes()
                            .take_while(|byte| byte.is_ascii_hexdigit())
                            .count();
                        i64::from_str_radix(&rest[..digits], 16)
                            .is_ok_and(|below| holds(-below, size))
                    })
                })
        })
}

impl SharedSlots {
    /// Adds what `found` has. Whether that is more than there was.
    fn add(&mut self, found: SharedSlots) -> bool {
        let within = |known: &[super::pad_slots::Bytes], found: &[super::pad_slots::Bytes]| {
            (found.iter()).all(|new| known.iter().any(|old| old.0 <= new.0 && new.1 <= old.1))
        };
        let mut more = !within(&self.body, &found.body);
        self.body.extend(found.body);
        for (address, bytes) in found.routines {
            let known = self.routines.entry(address).or_default();
            more |= !within(known, &bytes);
            known.extend(bytes);
        }
        more
    }
}

/// The function and its exception continuations. A variable of one text that
/// stands for bytes another one uses too would lose the value: where there
/// may be one, the texts are made again without it, the function's own only
/// where it has such a variable itself. What a pad's routine starts with
/// depends on the text of the function, so the new texts are looked at again;
/// after [`MAX_SHARED_RUNS`] none has a variable in the frame.
fn run_with_continuations(
    ir: FunctionIr,
    side: Option<GraphSideInfo>,
    sections: Vec<pe_catch::Section>,
    profile: &'static SemanticProfile,
    callees: &dyn CalleeSource,
) -> Output {
    const MAX_SHARED_RUNS: usize = 3;
    let pads =
        (sections.iter().flat_map(|section| &section.graph)).any(|graph| graph.format == "elf");
    let mut shared = SharedSlots::default();
    let body = |ir: FunctionIr, shared: &SharedSlots| {
        let mut side = side.clone();
        if let Some(side) = side.as_mut() {
            side.shared_slots.clone_from(&shared.body);
        }
        run_lifted(ir, side, profile, callees)
    };
    let kept = pads.then(|| ir.clone());
    let mut output = body(ir, &shared);
    let mut earlier = Vec::new();
    for run in 1.. {
        let further = pads && run <= MAX_SHARED_RUNS;
        let (whole, routines) = with_exception_continuations(
            output,
            &sections,
            &mut shared,
            earlier,
            further,
            profile,
            callees,
        );
        let (Some(routines), Some(ir)) = (routines, kept.as_ref()) else {
            return whole;
        };
        if run == MAX_SHARED_RUNS {
            let frame = vec![super::pad_slots::FRAME];
            shared.body.clone_from(&frame);
            for section in &sections {
                shared.routines.insert(section.address, frame.clone());
            }
        }
        earlier = routines;
        output = if names_slots(&whole.decompilation.lines, &shared.body) {
            body(ir.clone(), &shared)
        } else {
            whole
        };
    }
    unreachable!("the last run returns")
}

/// A routine of `with_exception_continuations`, built before the text is
/// put together.
enum Prepared {
    Cancelled,
    Failed(String),
    Ran(Box<Built>),
}

struct Built {
    /// What the code before it leaves it.
    given: Option<super::pad_entry::Entry>,
    handed_reads: super::handler_entries::Reads,
    /// What it was built to start with: `given`, without the names it has for
    /// values of its own.
    entry: Option<super::pad_entry::Entry>,
    /// Whether it is an x86-64 ELF landing pad's.
    landing_pad: bool,
    routine: Output,
}

/// The protected regions of the function's exception tables, for a
/// current profile (`try_regions`).
fn protected_regions(graph: &FunctionGraph, profile: &SemanticProfile) -> Vec<try_regions::Region> {
    if profile.is_legacy() || !profile.passes.contains(PassSet::EMIT) {
        return Vec::new();
    }
    try_regions::of(graph)
}

/// Mark the regions in the text `render` produces: the function's body,
/// its exception continuations and landing pads, whose calls may be in
/// regions too. Only comment lines are added; a text that is a fallback is
/// left alone. The regions are found by the calls each line prints, which
/// lines record while rendering; a profile that does not store them gets
/// its lines without them, as before.
fn with_try_regions(
    render: impl FnOnce() -> Output,
    regions: &[try_regions::Region],
    profile: &SemanticProfile,
) -> Output {
    if regions.is_empty() {
        return render();
    }
    let stored = profile.has_call_site_evidence();
    let mut output = if stored {
        render()
    } else {
        emit_text::with_call_sites(render)
    };
    if output.fallback.is_none() {
        try_regions::mark(
            &mut output.decompilation.lines,
            regions,
            super::MAX_LINES,
            super::MAX_TEXT_BYTES,
        );
    }
    if !stored {
        for line in &mut output.decompilation.lines {
            line.call_sites = Vec::new();
        }
    }
    output
}

fn with_detached_documents(
    mut output: Output,
    recovery: Option<Box<GoRecoveryDocument>>,
    expected: bool,
    cleanup: Option<Box<MachoCleanupDocument>>,
) -> Output {
    if expected && recovery.is_none() && !super::cancel::ambient_cancelled() {
        output.decompilation.unknown(
            None,
            "Go panic recovery evidence could not be lifted as an isolated continuation",
        );
    }
    output.go_recovery = recovery;
    output.macho_cleanup = cleanup;
    output
}

/// Look up today's semantic profile for a pinned graph. An older base
/// artifact may predate a supported call or detached continuation.
pub fn cached_current_for_pin(
    root: &std::path::Path,
    binary_id: &str,
    address: u64,
    graph_id: &str,
) -> anyhow::Result<Option<crate::decomp_store::SavedDecompilation>> {
    cached_current_for_graph(root, binary_id, address, graph_id, |complete_base| {
        // The store selects the lift and call contract; current text uses
        // the readable twin with explicit call argument uncertainty.
        crate::store::pinned_graph_semantic_profile(
            root,
            binary_id,
            address,
            graph_id,
            complete_base,
        )
        .map(profile::with_readable)
        .map(profile::with_explicit_call_arguments)
        .map(profile::with_objc_arc_contracts)
        .map(profile::with_terminal_noreturn_abi)
        .map(profile::with_qualified_abi_header)
        .map(profile::with_constant_literals)
        .map(profile::with_library_types)
        .map(profile::with_readable_text)
        .map(profile::with_inferred_types)
        .map(profile::with_readable_structure)
        .map(profile::with_readable_declarations)
        .map(profile::with_named_types)
        .map(profile::with_exact_casts)
        .map(profile::with_struct_types)
        .map(profile::with_propagated_types)
        .map(profile::with_callee_types)
        .map(profile::with_array_types)
        .map(profile::with_cast_types)
        .map(profile::with_names)
        .map(profile::with_return_types)
        .map(profile::with_reloaded_selector)
    })
}

/// Select the profile using the verified pin or the graph staged under that ID.
pub(crate) fn cached_current_for_graph(
    root: &std::path::Path,
    binary_id: &str,
    address: u64,
    graph_id: &str,
    selected: impl FnOnce(bool) -> anyhow::Result<&'static SemanticProfile>,
) -> anyhow::Result<Option<crate::decomp_store::SavedDecompilation>> {
    let cached = |profile| {
        crate::decomp_store::cached_decompilation_for_profile(
            root, binary_id, address, graph_id, profile,
        )
    };
    let native = profile::with_call_site_evidence(profile::native());
    let base = cached(native);
    let old = if matches!(&base, Ok(None)) {
        cached(profile::native())
    } else {
        Ok(None)
    };
    let complete = |result: &anyhow::Result<Option<crate::decomp_store::SavedDecompilation>>| matches!(result, Ok(Some(saved)) if saved.ir_status == AnalysisStatus::Complete);
    let selected = selected(complete(&base) || complete(&old))?;
    if selected == native {
        return if matches!(&base, Ok(None)) { old } else { base };
    }

    let mut hit = cached(selected);
    if matches!(&hit, Ok(None))
        && selected.has_call_site_evidence()
        && let Some(previous) = profile::profile(profile::evidence_base_id(selected.id))
    {
        // A sweep may already have published a verified answer under the
        // same lift and call contract. Keep its pin rather than rendering a
        // second copy on a warm request.
        hit = cached(previous);
    }

    // A damaged base hint cannot hide a verified hit for the selected profile.
    let base_error = base.err().or_else(|| old.err());
    match (base_error, hit) {
        (None, result) | (Some(_), result @ Ok(Some(_))) => result,
        (Some(base), Ok(None)) => Err(base),
        (Some(base), Err(extended)) => Err(base.context(format!(
            "current semantic cache lookup failed: {extended:#}"
        ))),
    }
}

fn run_lifted(
    ir: FunctionIr,
    side: Option<GraphSideInfo>,
    profile: &'static SemanticProfile,
    callees: &dyn CalleeSource,
) -> Output {
    if profile.is_legacy() {
        let ssa = build_ssa(&ir);
        let decompilation = render(&ir, &ssa);
        return Output {
            profile,
            ir,
            ssa: SsaDocument::Legacy(ssa),
            hir: None,
            decompilation,
            side: None,
            fallback: None,
            stats: None,
            simplify: None,
            emitted: None,
            provenance: None,
            go_recovery: None,
            macho_cleanup: None,
        };
    }
    debug_assert!(profile.passes.contains(PassSet::PRUNED_SSA));
    let options = BuildOptions {
        call_results: profile.passes.contains(PassSet::CALLS),
        aarch64_ccmp_flags: profile.has_readable_structure(),
        observe_preserved: side
            .as_ref()
            .map(|side| side.protected_calls.clone())
            .unwrap_or_default(),
        handler_entries: side
            .as_ref()
            .map(|side| side.handler_entries.clone())
            .unwrap_or_default(),
        handed_reads: side
            .as_ref()
            .map(|side| side.handed_reads.clone())
            .unwrap_or_default(),
        ..BuildOptions::default()
    };
    let mut output = native(ir, side, profile, &options, callees);
    super::resource_calls::annotate(&mut output, callees);
    output
}

/// The SSA values of the code of `graph` and its calling convention, without
/// names, structure or text: for a reader that follows what the function
/// stores.
pub(crate) fn values_of(graph: &FunctionGraph) -> Option<(hir::Function, Option<CallConvention>)> {
    let ir = lift_function_for_schema(graph, profile::native().ir_schema);
    let side = GraphSideInfo::from_graph(graph);
    let options = BuildOptions {
        call_results: true,
        ..BuildOptions::default()
    };
    let mut function = ssa_build::build(&ir, &options).ok()?.function;
    simplify::run(&mut function, &simplify::Options::default());
    let convention = calls::function_convention(&ir, Some(&side));
    Some((function, convention))
}

fn ssa_status(status: Status) -> SsaStatus {
    match status {
        Status::Complete => SsaStatus::Complete,
        Status::Partial => SsaStatus::Partial,
        Status::Unsupported => SsaStatus::Unsupported,
        Status::Failed => SsaStatus::Failed,
    }
}

/// Whether the IR is partial for one reason only: calls lifted under the
/// convention inferred from the image. Such a call is an assumption, which
/// the confidence summary counts, and its results are named values. The
/// lifter marks the instruction and the function partial all the same,
/// because the IR alone cannot say what the callee does.
fn only_assumed_calls_are_inexact(ir: &FunctionIr, side: Option<&GraphSideInfo>) -> bool {
    side.is_some_and(|side| !side.graph_partial)
        && ir
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .all(lifted_or_assumed)
}

/// Whether `instruction` is lifted whole, or is a call modeled by the
/// convention its results are assumed to follow.
fn lifted_or_assumed(instruction: &crate::ir::InstructionIr) -> bool {
    instruction.status == LiftStatus::Exact
                    // A call and what its callee hands back.
                    || crate::callee_effects::kept_call(&instruction.effects)
                        .is_some_and(calls::names_integer_result)
                    || matches!(
                        instruction.effects.as_slice(),
                        // An authenticated call (IR schema 33) checks its
                        // target first; the check writes nothing.
                        [checks @ .., Effect::AbiCall { convention, .. }]
                            if (calls::names_integer_result(*convention)
                                // The stack growth call of a Go prologue
                                // returns no value.
                                || matches!(
                                    convention,
                                    CallConvention::GoMorestackAmd64
                                        | CallConvention::GoMorestackArm64
                                ))
                                && checks.iter().all(|effect| matches!(
                                    effect,
                                    Effect::Aarch64PointerAuth { destination: None, .. }
                                ))
                    )
}

/// The second status axis of a function: what its output assumes.
fn confidence(calls: &CallTable, stats: &EmitStats, hidden_saves: usize) -> ConfidenceSummary {
    let count = |test: fn(&calls::RecoveredCall) -> bool| {
        calls.calls.iter().filter(|call| test(call)).count() as u32
    };
    let abi_assumed_calls = count(|call| call.assumption.is_some());
    // A stack argument is a guess, and so is the convention of a callee
    // that is handed a register the convention does not pass or that is
    // taken to keep the return register.
    let low_argument = calls.calls.iter().any(|call| {
        call.lowest_confidence() == Some(Confidence::Low)
            || call
                .carried
                .is_some_and(|carried| carried.confidence == Confidence::Low)
            || call.keeps_result
    });
    ConfidenceSummary {
        abi_assumed_calls,
        assumed_noreturn_calls: stats.assumed_noreturn,
        prototype_calls: count(|call| call.arity == Source::Prototype),
        documented_arc_signature_calls: count(|call| {
            call.signature_evidence == Some(calls::SignatureEvidence::ObjcArcRuntimeContract)
        }),
        summary_calls: count(|call| call.arity == Source::Summary),
        heuristic_arity_calls: count(|call| call.arity == Source::Heuristic),
        // Each register save left out of the text assumes that nothing
        // reaches its slot through another pointer.
        alias_assumptions: hidden_saves as u32,
        live_unknown_values: stats.live_unknowns,
        unstructured_edges: stats.tree.gotos,
        min: if stats.live_unknowns > 0 || low_argument {
            Confidence::Low
        } else if abi_assumed_calls > 0 || hidden_saves > 0 || stats.assumed_noreturn > 0 {
            Confidence::Medium
        } else {
            Confidence::High
        },
    }
}

#[cfg(test)]
thread_local! {
    /// Tail-start retry rounds run on this thread and the work charged for
    /// their own passes (tests only).
    pub(crate) static TAIL_RETRY: std::cell::Cell<(u32, u64)> =
        const { std::cell::Cell::new((0, 0)) };
}

#[cfg(test)]
#[path = "pipeline_tests.rs"]
mod tests;

/// List, among the registers a direct call may take (`Sites::results`),
/// the XMM argument registers that still hold the function's entry value
/// at the call and that the callee reads at entry as its argument: under
/// System V XMM N, under Microsoft x64 XMM N and not the integer register
/// of position N (`calls::callee_takes_float`). A parameter handed on in
/// its own position is then the call's argument. So is a value the
/// function wrote there and shows elsewhere as well (`Sites::arguments`
/// has those nothing else shows), for a callee that reads it or that was
/// not followed (`callee_reads::ArgumentUses::unfollowed`). The jumps of `tail_jumps`
/// (by address, the start each enters) are tail calls and count as calls.
/// Under System V a callee nothing is known of (a call through a pointer, an
/// import without a declaration) may take each register the function wrote.
fn entry_values_handed_on(
    ir: &FunctionIr,
    abi: super::xmm_results::Abi,
    callees: &dyn CalleeSource,
    tail_jumps: &BTreeMap<u64, u64>,
    sites: &mut super::xmm_results::Sites,
) {
    let convention = match abi {
        super::xmm_results::Abi::SystemV => CallConvention::SysvAmd64,
        super::xmm_results::Abi::Microsoft => CallConvention::MicrosoftX64,
    };
    for (call, (target, held, known)) in
        super::xmm_results::entry_held_at_calls(ir, abi, tail_jumps)
    {
        let reads = target.and_then(|target| callees.argument_reads(target, convention));
        let (Some(target), Some(reads)) = (target, reads) else {
            let declared = target.is_some_and(|target| {
                [calls::Callee::Address(target), calls::Callee::Slot(target)]
                    .iter()
                    .any(|callee| callees.prototype(callee).is_some())
            });
            let written = known & !held & !sites.shown(call);
            if abi == super::xmm_results::Abi::SystemV && !declared && written != 0 {
                *sites.results.entry(call).or_default() |= written;
            }
            continue;
        };
        let mut floats = (reads >> super::callee_reads::FLOAT_READS_SHIFT) as u8;
        if abi == super::xmm_results::Abi::Microsoft {
            floats &= !(reads as u8) & 0xf;
        }
        let mut taken = known & floats;
        let written = known & !held & !floats;
        if written != 0 && callees.argument_uses(target, convention).unfollowed {
            taken |= written;
        }
        taken &= !sites.shown(call);
        if taken != 0 {
            *sites.results.entry(call).or_default() |= taken;
        }
    }
}

/// Returns where XMM0 holds a value that a call shows as its XMM0
/// argument and whose callee leaves XMM0 as it was (`xmm0_kept`, from
/// [`keep_floats_across_calls`]). Once a compiler knows the callee keeps
/// the register, `long f(T *p, double x) { return g(p, x); }` and
/// `double f(T *p, double x) { g(p, x); return x; }` compile alike: the
/// value may be the result or only the argument. Each such return gets the
/// issue of a floating-point result not rendered and the function is
/// partial; under System V no XMM0 value is then a certain result
/// (`Function::sysv_float_shared`), so a value the function made in RAX is
/// shown.
fn handed_and_kept_returns(
    function: &mut hir::Function,
    table: &CallTable,
    xmm0_kept: &BTreeSet<u64>,
) {
    if xmm0_kept.is_empty() {
        return;
    }
    let Some(xmm0) = function.vars.iter().position(
        |var| matches!(&var.variable, crate::ssa::Variable::Register { root } if root == "xmm0"),
    ) else {
        return;
    };
    let xmm0 = xmm0 as hir::VarId;
    // What XMM0 holds at each call to such a callee that shows it.
    let mut handed: BTreeSet<hir::ValueId> = BTreeSet::new();
    for &id in function.blocks.iter().flat_map(|block| &block.body) {
        let Op::Call(site) = &function.value(id).op else {
            continue;
        };
        let Some(call) = table.of_value(id) else {
            continue;
        };
        if !call
            .target
            .is_some_and(|target| xmm0_kept.contains(&target))
            || call.possible_result(function)
            || !call.args.iter().enumerate().any(|(position, arg)| {
                // Microsoft x64 shows a double in the first position under
                // the integer register of that position.
                arg.place == calls::ArgPlace::Register(xmm0)
                    || (position == 0 && arg.float.is_some())
            })
        {
            continue;
        }
        handed.extend(
            site.args
                .iter()
                .filter(|arg| arg.loc == hir::ArgLoc::Register(xmm0))
                .map(|arg| arg.value),
        );
    }
    if handed.is_empty() {
        return;
    }
    let mut flagged = Vec::new();
    for block in &function.blocks {
        let Terminator::Return { values, .. } = &block.term else {
            continue;
        };
        let Some(&(_, value)) = values
            .iter()
            .find(|(loc, _)| *loc == hir::RetLoc::Vector(xmm0))
        else {
            continue;
        };
        // The values the register may hold there, through joins.
        let mut seen = Vec::new();
        let mut work = vec![(value, 0u8)];
        let mut found = false;
        while let Some((id, depth)) = work.pop() {
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            if handed.contains(&id) {
                found = true;
                break;
            }
            match &function.value(id).op {
                Op::Phi { inputs, .. } if depth < 8 && seen.len() < 64 => {
                    work.extend(inputs.iter().map(|&(_, input)| (input, depth + 1)));
                }
                // A join too deep to follow may hold it.
                Op::Phi { .. } => {
                    found = true;
                    break;
                }
                _ => {}
            }
        }
        if found {
            flagged.push(
                block
                    .insn_count
                    .checked_sub(1)
                    .and_then(|last| function.insns.get((block.first_insn + last) as usize))
                    .map(|insn| insn.address),
            );
        }
    }
    if flagged.is_empty() {
        return;
    }
    if function.sysv_float_returns {
        function.sysv_float_shared = true;
    }
    for address in flagged {
        if function.issues.len() >= hir::MAX_ISSUES {
            break;
        }
        let issue = hir::Issue {
            kind: IssueKind::FloatReturnNotRendered,
            address,
        };
        if !function.issues.contains(&issue) {
            function.issues.push(issue);
        }
    }
    if function.status == Status::Complete {
        function.status = Status::Partial;
    }
}

/// A tail call whose callee leaves XMM0 as it was
/// (`CalleeSource::float_results`) and that shows XMM0 as an argument:
/// the function's own result is then what XMM0 holds there, so, as for a
/// return ([`handed_and_kept_returns`]), `return g(p, x)` and `g(p, x);
/// return x` compile alike. The tail call gets the issue of a
/// floating-point result not rendered and the function is partial. A
/// return thunk, which keeps every register, is such a callee.
fn handed_and_kept_tail_calls(
    function: &mut hir::Function,
    table: &CallTable,
    callees: &dyn CalleeSource,
) {
    let Some(xmm0) = register_var(function, "xmm0") else {
        return;
    };
    let mut flagged = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        if !matches!(block.term, Terminator::TailCall { .. }) {
            continue;
        }
        let Some(call) = table.of_block(index as hir::BlockId) else {
            continue;
        };
        let (Some(address), Some(convention)) = (call.target, call.convention) else {
            continue;
        };
        if !matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        ) {
            continue;
        }
        if call.possible_result(function) {
            continue;
        }
        let shown = call.args.iter().enumerate().any(|(position, arg)| {
            arg.place == calls::ArgPlace::Register(xmm0) || (position == 0 && arg.float.is_some())
        });
        if shown
            && callees
                .float_results(address, convention)
                .is_some_and(|results| results.kept & 1 != 0)
        {
            flagged.push(
                function
                    .insns
                    .get(call.instruction as usize)
                    .map(|insn| insn.address),
            );
        }
    }
    if !flagged.is_empty() && function.sysv_float_returns {
        function.sysv_float_shared = true;
    }
    not_rendered(function, IssueKind::FloatReturnNotRendered, flagged);
}

/// The issue `kind` at each of `addresses`, and the function partial
/// (nothing when there are none).
fn not_rendered(function: &mut hir::Function, kind: IssueKind, addresses: Vec<Option<u64>>) {
    if addresses.is_empty() {
        return;
    }
    for address in addresses {
        if function.issues.len() >= hir::MAX_ISSUES {
            break;
        }
        let issue = hir::Issue { kind, address };
        if !function.issues.contains(&issue) {
            function.issues.push(issue);
        }
    }
    if function.status == Status::Complete {
        function.status = Status::Partial;
    }
}

/// The variable of the register `root`, when the function has one.
fn register_var(function: &hir::Function, root: &str) -> Option<hir::VarId> {
    function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, crate::ssa::Variable::Register { root: name } if name == root))
        .map(|position| position as hir::VarId)
}

/// Marks the calls and tail calls that were given a value in an XMM argument
/// register the text does not show (`left`: by the address of the call,
/// `xmm_results::discharge`), so that the text says so at the call and not
/// in the header alone. A register the text names beside the integer one
/// (`RecoveredCall::rivals`) is marked there.
fn mark_unshown_floats(function: &hir::Function, table: &mut CallTable, left: &BTreeMap<u64, u8>) {
    if left.is_empty() {
        return;
    }
    for call in &mut table.calls {
        let Some(insn) = function.insns.get(call.instruction as usize) else {
            continue;
        };
        let named = call.rivals.iter().fold(0_u8, |named, rival| {
            let calls::ArgPlace::Register(var) = rival.place else {
                return named;
            };
            named
                | super::xmm_results::argument_register(&function.var_name(var))
                    .and_then(|register| 1_u8.checked_shl(register.into()))
                    .unwrap_or(0)
        });
        call.unshown_floats |= left.get(&insn.address).copied().unwrap_or(0) & !named;
    }
}

/// A direct call whose callee takes a floating-point argument in an XMM
/// register (`CalleeSource::argument_reads`: its code reads the entry
/// value as a number, and under Microsoft x64 not the integer register of
/// that position) that the recovered call does not show. The register
/// then holds what the function does not say: a value kept across an
/// earlier call that does not use it (GCC's `-fipa-ra`), or one a call
/// left. The call gets the unrendered floating-point argument issue and
/// the function is partial, rather than the argument left out. So does a
/// tail call, which hands on what the function received there.
fn dropped_float_arguments(
    function: &mut hir::Function,
    table: &mut CallTable,
    callees: &dyn CalleeSource,
) {
    use super::callee_reads::FLOAT_READS_SHIFT;
    let mut flagged = Vec::new();
    let mut unshown = Vec::new();
    // Calls in the blocks, and tail calls.
    let calls = function
        .blocks
        .iter()
        .flat_map(|block| &block.body)
        .filter(|&&id| matches!(function.value(id).op, Op::Call(_)))
        .filter_map(|&id| table.of_value(id))
        .chain(
            function
                .blocks
                .iter()
                .enumerate()
                .filter(|(_, block)| matches!(block.term, Terminator::TailCall { .. }))
                .filter_map(|(index, _)| table.of_block(index as hir::BlockId)),
        );
    for call in calls {
        let (Some(address), Some(convention)) = (call.target.or(call.slot), call.convention) else {
            continue;
        };
        let registers = match convention {
            CallConvention::SysvAmd64 => 8,
            CallConvention::MicrosoftX64 => 4,
            _ => continue,
        };
        let Some(mask) = callees.argument_reads(address, convention) else {
            continue;
        };
        let missing = (0..registers).filter(|&index| {
            let takes = mask >> FLOAT_READS_SHIFT & (1 << index) != 0
                && (convention == CallConvention::SysvAmd64 || mask & (1 << index) == 0);
            if !takes {
                return false;
            }
            let var = register_var(function, &format!("xmm{index}"));
            let shown = call.args.iter().enumerate().any(|(position, arg)| {
                var.is_some_and(|var| arg.place == calls::ArgPlace::Register(var))
                    || (convention == CallConvention::MicrosoftX64
                        && position == index
                        && arg.float.is_some())
            });
            !shown
        });
        let missing = missing.fold(0_u8, |mask, index| mask | 1 << index);
        if missing != 0 {
            unshown.push((call.instruction, missing));
            flagged.push(
                function
                    .insns
                    .get(call.instruction as usize)
                    .map(|insn| insn.address),
            );
        }
    }
    for call in &mut table.calls {
        for &(instruction, missing) in &unshown {
            if instruction == call.instruction {
                call.unshown_floats |= missing;
            }
        }
    }
    not_rendered(function, IssueKind::FloatCallArgumentNotRendered, flagged);
}

/// Microsoft x64: where every exit is a tail call, the function returns
/// what its callees return, in RAX or in XMM0. Where one of them may
/// return a double (a direct callee that `CalleeSource::float_results`
/// does not show to keep XMM0, or a jump through a pointer, neither with a
/// declared prototype), the exits are `Function::forwarded_returns`, which
/// the text declares `auto` (`emit_text`), as System V's are
/// (`unknown_float_returns`). A return that shows a value decides the type
/// by its register. Where the returns show none, the type is nothing
/// unless one of them may leave a value the function wrote to XMM0 (one an
/// instruction the text shows read first, which the text takes for a
/// temporary), or the floating-point parameter it received there
/// unchanged: then those tail calls are not rendered
/// (`FloatReturnNotRendered`), since the function may return the double
/// its callee leaves there. The last also holds under System V, whose
/// all-tail exits `unknown_float_returns` forwards.
fn tail_call_float_returns(
    function: &mut hir::Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
) {
    if !function.forwarded_returns.is_empty() {
        return;
    }
    let sysv = function.sysv_float_returns;
    let mut tails = Vec::new();
    let mut flagged = Vec::new();
    let mut returns = false;
    let mut may = false;
    for (index, block) in function.blocks.iter().enumerate() {
        match &block.term {
            Terminator::Return { values, .. } => {
                if super::emit::returned(function, values).is_some() {
                    return;
                }
                returns = true;
            }
            Terminator::TailCall { site, .. } => {
                let convention = if sysv {
                    CallConvention::SysvAmd64
                } else {
                    CallConvention::MicrosoftX64
                };
                if site.convention != Some(convention) {
                    return;
                }
                tails.push(index as hir::BlockId);
                let declared = table
                    .of_block(index as hir::BlockId)
                    .is_some_and(|recovered| recovered.arity == Source::Prototype);
                let double = !declared
                    && match site.target {
                        Target::Direct { address } => callees
                            .float_results(address, convention)
                            .is_none_or(|results| results.kept & 1 == 0),
                        Target::Indirect { .. } => true,
                    };
                may |= double;
                if double {
                    flagged.push(
                        table
                            .of_block(index as hir::BlockId)
                            .and_then(|call| function.insns.get(call.instruction as usize))
                            .map(|insn| insn.address),
                    );
                }
            }
            _ => {}
        }
    }
    if !returns {
        // System V forwards such exits itself (`unknown_float_returns`).
        if may && !sysv {
            function.forwarded_returns = tails;
        }
        return;
    }
    if flagged.is_empty() {
        return;
    }
    // A floating-point parameter handed back unchanged is such a value
    // too: XMM0 at the return still holds what the caller passed, which an
    // instruction reads or a tail call hands on.
    let handed_parameter = || {
        let (returned, read) = super::xmm_results::entry_xmm0_at_returns(ir);
        returned
            && (read
                || register_var(function, "xmm0").is_some_and(|xmm0| {
                    table.calls.iter().any(|call| {
                        !call.possible_result(function)
                            && (call.args.iter())
                                .any(|arg| arg.place == calls::ArgPlace::Register(xmm0))
                    })
                }))
    };
    if (!sysv && !super::xmm_results::written_at_returns(ir).is_empty()) || handed_parameter() {
        not_rendered(function, IssueKind::FloatReturnNotRendered, flagged);
    }
}

/// A tail call to a direct callee that loads a stack argument the
/// recovered call does not show (`CalleeSource::stack_argument_reads`): a
/// jump whose stack pointer is not known to be the entry one, or a
/// register position before the stack arguments that holds nothing known
/// (`calls::tail_stack_arguments`). The tail call gets the unrendered
/// stack argument issue and the function is partial, rather than the
/// argument left out. A tail call printed `(?)` lists no argument: the clause
/// it prints says it may take what the function received, which its stack
/// arguments are; those of an ordinary call lie in the caller's own frame. So
/// is any call whose list stops before a stack argument the caller wrote only
/// part of (`RecoveredCall::narrow_stack`).
fn dropped_stack_arguments(
    function: &mut hir::Function,
    table: &mut CallTable,
    callees: &dyn CalleeSource,
) {
    // The text says so at the call as well.
    for call in &mut table.calls {
        let (dropped, in_doubt) = drops_stack_argument(call, callees);
        let missing = call.narrow_stack || dropped;
        call.stack_count_in_doubt = !missing && (call.stack_count_in_doubt || in_doubt);
        call.unshown_stack = missing || call.stack_count_in_doubt;
    }
    let tail_calls: Vec<&calls::RecoveredCall> = function
        .blocks
        .iter()
        .enumerate()
        .filter(|(_, block)| matches!(block.term, Terminator::TailCall { .. }))
        .filter_map(|(index, _)| table.of_block(index as hir::BlockId))
        .collect();
    // An ordinary call drops a stack argument the same way: one the caller
    // wrote in a way not read as one slot value (a 128-bit store across two
    // slots), for one.
    let ordinary: Vec<&calls::RecoveredCall> =
        table.calls.iter().filter(|call| !call.tail).collect();
    for (calls, kind) in [
        (tail_calls, IssueKind::StackArgumentNotRendered),
        (ordinary, IssueKind::CallStackArgumentNotRendered),
    ] {
        let flagged = calls
            .into_iter()
            .filter(|call| call.unshown_stack && !call.stack_count_in_doubt)
            .map(|call| {
                function
                    .insns
                    .get(call.instruction as usize)
                    .map(|insn| insn.address)
            })
            .collect();
        not_rendered(function, kind, flagged);
    }
    let at = |of: &dyn Fn(&calls::RecoveredCall) -> bool| -> Vec<Option<u64>> {
        let calls = table.calls.iter().filter(|call| of(call));
        calls
            .map(|call| (function.insns.get(call.instruction as usize)).map(|insn| insn.address))
            .collect()
    };
    let (width, count) = (
        at(&|call| call.low_in_doubt),
        at(&|call| call.stack_count_in_doubt),
    );
    not_rendered(function, IssueKind::CallStackArgumentWidth, width);
    not_rendered(function, IssueKind::CallStackArgumentCount, count);
}

/// Calls of a function whose prototype is not known (an import, a PLT
/// entry of a function the image does not define, a stub that only jumps
/// through a pointer slot, a call through a pointer) that may take a floating-point argument this function received
/// and hands on untouched: the call shows the integer arguments its
/// registers give, and nothing shows whether the XMM register of a
/// position also holds one. Microsoft x64: the XMM register of a position
/// still holds what the function received, the function never uses its
/// own entry value of the position's integer register as an integer, and
/// nothing says the caller set that register for this call
/// (`undecided_integer`: its entry value on some path, a value also passed
/// to an earlier call, or a count of the function's own shift in RCX,
/// which x86 takes in CL). The XMM register counts as still holding what the function
/// received only where nothing has written it on any path to the call and
/// every call between is known to leave it (`entry_xmm`, by instruction
/// address: `xmm_results::entry_held_before`). Past the positions shown,
/// where the XMM register of a position still holds what the function
/// received: the function is partial where it reads that
/// register as a number itself, and the call is otherwise
/// `RecoveredCall::float_unshown`. System V: XMM0 still holds what the function
/// received (no call can come before this one, and the function does not
/// write it) and the call shows no XMM argument; the function is partial
/// only where it reads the entry value of an XMM register as a number
/// itself, as a parameter (the convention fills XMM0 first): otherwise the
/// call is `RecoveredCall::float_unshown`, and
/// the text says it may also take one. A callee with a declared prototype
/// (a database row, or the parameters its C++ symbol gives) is not one,
/// and a call shown with `(?)` already says it may take what the function
/// received. Each flagged call makes the function partial: "a call of a
/// function with no known prototype may take a floating-point argument
/// this function received (at ADDRESS)".
fn unknown_float_passthroughs(
    function: &mut hir::Function,
    table: &mut CallTable,
    callees: &dyn CalleeSource,
    entry_xmm: &BTreeMap<u64, u8>,
    table_registers: &BTreeMap<u64, String>,
) {
    use crate::decompile::hir::{ArgLoc, Op};
    let mut sites: Vec<(
        hir::BlockId,
        Option<usize>,
        hir::CallSite,
        &calls::RecoveredCall,
    )> = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for (position, &id) in block.body.iter().enumerate() {
            if let Op::Call(site) = &function.value(id).op
                && let Some(call) = table.of_value(id)
            {
                sites.push((
                    index as hir::BlockId,
                    Some(position),
                    (**site).clone(),
                    call,
                ));
            }
        }
        if let Terminator::TailCall { site, .. } = &block.term
            && let Some(call) = table.of_block(index as hir::BlockId)
        {
            sites.push((index as hir::BlockId, None, (**site).clone(), call));
        }
    }
    let var_of = |root: &str| {
        function
            .vars
            .iter()
            .position(|var| matches!(&var.variable, crate::ssa::Variable::Register { root: name } if name == root))
            .map(|var| var as hir::VarId)
    };
    // Whether the function's code uses `value` other than as an argument
    // of a call (a register it hands on).
    // A join of it counts only where the join is used so in turn.
    let used_here = |value: hir::ValueId, joins: &mut Vec<hir::ValueId>| {
        let mut hit = false;
        for (id, other) in function.values.iter().enumerate() {
            match other.op {
                Op::Call(_) => {}
                Op::Phi { .. } => {
                    let mut operand_of = false;
                    other
                        .op
                        .for_each_operand(|operand| operand_of |= operand == value);
                    if operand_of && !joins.contains(&(id as hir::ValueId)) {
                        joins.push(id as hir::ValueId);
                    }
                }
                _ => other.op.for_each_operand(|operand| hit |= operand == value),
            }
        }
        for block in &function.blocks {
            if !matches!(block.term, Terminator::TailCall { .. }) {
                block
                    .term
                    .for_each_operand(|operand| hit |= operand == value);
            }
        }
        hit
    };
    // The value and the joins it flows into, at most 16 of them: past
    // that, the value counts as used.
    let joined = |value: hir::ValueId| -> Option<Vec<hir::ValueId>> {
        let mut values = vec![value];
        let mut at = 0;
        while at < values.len() {
            if values.len() > 16 {
                return None;
            }
            let mut joins = values.clone();
            if used_here(values[at], &mut joins) {
                return None;
            }
            values = joins;
            at += 1;
        }
        Some(values)
    };
    // Blocks from which the block of each call can be reached.
    let reaching = |target: hir::BlockId| {
        let mut seen = vec![false; function.blocks.len()];
        let mut work = vec![target];
        let predecessors = |block: hir::BlockId| {
            function
                .blocks
                .iter()
                .enumerate()
                .filter(move |(_, from)| from.term.successors().contains(&block))
                .map(|(index, _)| index as hir::BlockId)
        };
        while let Some(block) = work.pop() {
            for from in predecessors(block) {
                if let Some(slot) = seen.get_mut(from as usize)
                    && !std::mem::replace(slot, true)
                {
                    work.push(from);
                }
            }
        }
        seen
    };
    // What the function received in each XMM argument register, where its
    // own code reads it.
    let numbers: Vec<Option<hir::VarId>> = (0..4)
        .map(|index| {
            let var = var_of(&format!("xmm{index}"))?;
            let value = (function.values.iter())
                .position(|value| matches!(value.op, Op::LiveIn(held) if held == var))?
                as hir::ValueId;
            reads_itself(function, value).then_some(var)
        })
        .collect();
    let mut flagged = Vec::new();
    let mut unshown = Vec::new();
    let mut integers_unshown = Vec::new();
    let mut undecided: Vec<(super::origin::InsnIx, u8)> = Vec::new();
    // Calls shown with their table where a number may be the argument.
    let mut tables: Vec<super::origin::InsnIx> = Vec::new();
    // Numbers received beside an integer that may be the argument as well.
    let mut beside: Vec<(super::origin::InsnIx, usize)> = Vec::new();
    for (block, position, site, call) in &sites {
        let Some(convention) = call.convention else {
            continue;
        };
        let address = call.target.or(call.slot);
        let unknown = call.import.is_some()
            || address.is_some_and(|address| callees.unbound_import(address))
            || address.is_none();
        // A function of the image that hands these registers on, still
        // holding what it received, to a destination whose reads are not
        // known (`CalleeSource::handed_unknown`).
        let handed = match address {
            Some(address) if !unknown => callees.handed_unknown(address, convention),
            _ => 0,
        };
        if call.arity != Source::Heuristic
            || call.args.is_empty()
            || call.prototyped
            || !(unknown || handed != 0)
        {
            continue;
        }
        // The value the call finds in a register, when it is listed.
        let at_call = |var: hir::VarId| {
            site.args
                .iter()
                .find(|arg| arg.loc == ArgLoc::Register(var))
                .map(|arg| arg.value)
        };
        let shows = |var: hir::VarId| {
            call.args
                .iter()
                .any(|arg| matches!(arg.place, calls::ArgPlace::Register(shown) if shown == var))
        };
        // No other call comes before this one on any path.
        let first = || {
            let reach = reaching(*block);
            sites.iter().all(|(other, other_position, _, other_call)| {
                std::ptr::eq(*other_call, *call)
                    || !(reach[*other as usize]
                        || (*other == *block
                            && match (other_position, position) {
                                (Some(a), Some(b)) => a < b,
                                (Some(_), None) => true,
                                _ => false,
                            }))
            })
        };
        // Whether the function reads the entry value of XMM `index` as a
        // number (`callee_reads::FLOAT_READS_SHIFT`): it received a float
        // there.
        let reads_float = |index: usize| {
            callees
                .argument_reads(function.entry, convention)
                .is_some_and(|reads| {
                    (reads >> super::callee_reads::FLOAT_READS_SHIFT) & (1 << index) != 0
                })
        };
        // The integer argument register right after those shown (System
        // V: the next integer register; Microsoft x64: the next position)
        // still holding what the function received, on a call no other
        // call comes before: the callee may read it as an argument this
        // function hands on (`RecoveredCall::integer_unshown`). A later
        // register alone says nothing the next one does not. A tail call
        // that may hand on more already shows `?`. Through a function of
        // the image, the register must be one it hands on.
        let positions: &[&str] = match convention {
            CallConvention::SysvAmd64 => &["rdi", "rsi", "rdx", "rcx", "r8", "r9"],
            CallConvention::MicrosoftX64 => &["rcx", "rdx", "r8", "r9"],
            _ => &[],
        };
        let shown_integers = match convention {
            // A position passes its integer or its XMM register.
            CallConvention::MicrosoftX64 => call.args.len(),
            _ => call
                .args
                .iter()
                .filter(|arg| {
                    arg.float.is_none()
                        && matches!(arg.place, calls::ArgPlace::Register(var)
                            if positions.contains(&function.var_name(var).as_str()))
                })
                .count(),
        };
        if position.is_some()
            && !call.incomplete_arguments
            && (unknown || handed & (1 << shown_integers) != 0)
            && positions
                .get(shown_integers)
                .is_some_and(|root| match var_of(root) {
                    // The function never names the register.
                    None => true,
                    Some(var) => at_call(var).is_some_and(
                        |value| matches!(function.value(value).op, Op::LiveIn(held) if held == var),
                    ),
                })
            && first()
        {
            integers_unshown.push(call.instruction);
        }
        // What a function of the image reads of the XMM registers is
        // known: no floating-point clause.
        if !unknown {
            continue;
        }
        let integers = ["rcx", "rdx", "r8", "r9"];
        // The XMM argument registers that hold the function's entry value
        // at the call on every path (`xmm_results::entry_held_before`).
        let held_xmm = |index: usize| {
            function
                .insns
                .get(call.instruction as usize)
                .and_then(|insn| entry_xmm.get(&insn.address))
                .is_some_and(|held| held & (1 << index) != 0)
        };
        let found = match convention {
            // Past the positions shown, an XMM register still holding what
            // the function received may be an argument too: nothing has
            // changed it since the entry. The text says the call
            // may take one (`RecoveredCall::float_unshown`), and the
            // function is partial when it read that register as a number.
            CallConvention::MicrosoftX64
                if call.args.len() < 4
                    && (call.args.len()..4).any(|index| {
                        let kept = held_xmm(index);
                        let shown = var_of(integers[index]).is_some_and(shows);
                        kept && !shown && {
                            if !reads_float(index) {
                                unshown.push(call.instruction);
                            }
                            reads_float(index)
                        }
                    }) =>
            {
                true
            }
            // Every position is checked (no `any`): each undecided one is
            // shown as `?`.
            CallConvention::MicrosoftX64 => integers
                .iter()
                .enumerate()
                .take(call.args.len().min(4))
                .map(|(index, root)| {
                    let Some(int) = var_of(root) else {
                        return false;
                    };
                    let Some(value) = at_call(int) else {
                        return false;
                    };
                    // XMM of the position still holds what the function
                    // received on every path: nothing wrote it, and every
                    // call between leaves it as it was (`kept_across_calls`).
                    let float_kept = held_xmm(index);
                    // An integer the function never uses as one, so
                    // nothing says it received an integer there.
                    let unused = |value: hir::ValueId| {
                        joined(value).is_some_and(|values| {
                            values
                                .iter()
                                .all(|&value| !passed_elsewhere(table, call, value, callees))
                        })
                    };
                    // The function never uses its own entry value of the
                    // position as an integer: it may have received a
                    // float there instead.
                    let own_unused = || {
                        function.values.iter().enumerate().all(|(id, entry)| {
                            !matches!(entry.op, Op::LiveIn(held) if held == int)
                                || unused(id as hir::ValueId)
                        })
                    };
                    // What the register holds is no evidence that the
                    // caller set it for this call (`undecided_integer`).
                    let found = shows(int)
                        && float_kept
                        && own_unused()
                        && undecided_integer(
                            function, site, &sites, *block, *position, int, value, index, &reaching,
                        );
                    // Shown as `?` only where the register holds the
                    // function's own entry value on every path: a value it
                    // wrote, on any path, keeps its expression.
                    if found && handed_entry_value(function, site, value, int) {
                        undecided.push((call.instruction, 1 << index));
                    }
                    // The table the call finds its target in, `call [r8 +
                    // 0x80]`, was loaded for that; a certain argument past
                    // it says that the position passes something: the
                    // table, or the number. Found through another register,
                    // `mov rdx, rax; call [rax + 0x10]`, the table was
                    // copied for the call and is the argument. In RCX it is
                    // an object that holds its functions.
                    if !found
                        && index > 0
                        && float_kept
                        && let Some(arg) = call.args.get(index)
                        && arg.place == calls::ArgPlace::Register(int)
                    {
                        let is_table = calls::target_table(function, site, value);
                        let table = is_table
                            && (function.insns.get(call.instruction as usize))
                                .and_then(|insn| table_registers.get(&insn.address))
                                .is_some_and(|register| register == root)
                            && (call.args.iter().skip(index + 1))
                                .any(|shown| calls::written_for_call(function, site, shown));
                        // Set for something else in this function, and
                        // marked as an argument the callee may not take.
                        let leftover = !is_table
                            && arg.confidence == Confidence::Low
                            && !handed_entry_value(function, site, value, int);
                        if numbers[index].is_some() && (table || leftover) {
                            beside.push((call.instruction, index));
                        } else if table && numbers[index].is_none() && own_unused() {
                            tables.push(call.instruction);
                        }
                    }
                    found
                })
                .fold(false, |any, found| any | found),
            CallConvention::SysvAmd64 => {
                let kept = var_of("xmm0").is_none_or(|xmm0| {
                    at_call(xmm0).is_none_or(|value| {
                        matches!(function.value(value).op, Op::LiveIn(held) if held == xmm0)
                    })
                });
                let first = first();
                let float_shown = call.args.iter().any(|arg| {
                    arg.float.is_some()
                        || matches!(arg.place, calls::ArgPlace::Register(var) if function.var_name(var).starts_with("xmm"))
                });
                if kept && first && !float_shown {
                    // Without a read of an XMM entry value as a number of
                    // its own (`callee_reads::FLOAT_READS_SHIFT`) nothing
                    // says the function received a float there: the text
                    // says the call may take one
                    // (`RecoveredCall::float_unshown`).
                    // A read of a later XMM register says so too: the
                    // convention fills XMM0 first.
                    let reads_float = callees
                        .argument_reads(function.entry, convention)
                        .is_some_and(|reads| {
                            (reads >> super::callee_reads::FLOAT_READS_SHIFT) & 0xff != 0
                        });
                    if !reads_float {
                        unshown.push(call.instruction);
                    }
                    reads_float
                } else {
                    false
                }
            }
            _ => false,
        };
        if found {
            flagged.push(
                function
                    .insns
                    .get(call.instruction as usize)
                    .map(|insn| insn.address),
            );
        }
    }
    not_rendered(function, IssueKind::UnknownFloatArgument, flagged);
    for call in &mut table.calls {
        call.float_unshown = unshown.contains(&call.instruction);
        call.integer_unshown = integers_unshown.contains(&call.instruction);
        call.undecided_positions = undecided
            .iter()
            .filter(|(instruction, _)| *instruction == call.instruction)
            .fold(0, |mask, (_, bit)| mask | bit);
        call.table_or_number = tables.contains(&call.instruction);
        for &(instruction, index) in &beside {
            if instruction == call.instruction
                && let Some(place) = numbers[index]
                && !(call.rivals.iter())
                    .any(|rival| rival.place == calls::ArgPlace::Register(place))
            {
                // Which of the two it is, nothing says.
                call.args[index].confidence = Confidence::Low;
                call.rivals.push(calls::RecoveredArg {
                    place: calls::ArgPlace::Register(place),
                    value: call.args[index].value,
                    confidence: Confidence::Low,
                    float: None,
                });
            }
        }
    }
}

/// [`RecoveredCall::number_left`](calls::RecoveredCall): the calls of a
/// function with no known prototype at which the register of the next
/// floating-point argument holds one of `numbers`
/// (`xmm_results::numbers_at_calls`) and the list does not show it. System V:
/// the XMM register after those listed. Microsoft x64: that of the position
/// after the list, or of one whose integer register was not written for the
/// call alone, but for the first, which an object passes in RCX. Nothing is
/// said where the call names the register already.
fn numbers_left(
    function: &hir::Function,
    table: &mut CallTable,
    callees: &dyn CalleeSource,
    numbers: &BTreeMap<u64, u8>,
) {
    if numbers.is_empty() {
        return;
    }
    let mut left = Vec::new();
    let mut visit = |site: &hir::CallSite, call: &calls::RecoveredCall| {
        let Some(mask) = (function.insns.get(call.instruction as usize))
            .and_then(|insn| numbers.get(&insn.address))
        else {
            return;
        };
        let address = call.target.or(call.slot);
        let unknown =
            call.import.is_some() || address.is_none_or(|address| callees.unbound_import(address));
        if !unknown || call.arity != Source::Heuristic || call.prototyped {
            return;
        }
        let named = call
            .rivals
            .iter()
            .fold(call.unshown_floats, |named, rival| {
                let calls::ArgPlace::Register(var) = rival.place else {
                    return named;
                };
                named
                    | super::xmm_results::argument_register(&function.var_name(var))
                        .map_or(0, |register| 1 << register)
            });
        let open = |index: usize| mask & !named & (1 << index) != 0;
        let found = match call.convention {
            Some(CallConvention::SysvAmd64) => {
                let listed = call.args.iter().filter(|arg| arg.float.is_some()).count();
                listed < 8 && open(listed)
            }
            Some(CallConvention::MicrosoftX64) => {
                let past = call.args.len();
                past < 4 && open(past)
                    || (call.args.iter().enumerate().take(4).skip(1)).any(|(index, arg)| {
                        open(index)
                            && arg.float.is_none()
                            && !calls::written_for_call(function, site, arg)
                    })
            }
            _ => false,
        };
        if found {
            left.push(call.instruction);
        }
    };
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in &block.body {
            if let hir::Op::Call(site) = &function.value(id).op
                && let Some(call) = table.of_value(id)
            {
                visit(site, call);
            }
        }
        if let Terminator::TailCall { site, .. } = &block.term
            && let Some(call) = table.of_block(index as hir::BlockId)
        {
            visit(site, call);
        }
    }
    for call in &mut table.calls {
        call.number_left = left.contains(&call.instruction);
    }
}

/// Whether the function's own code reads `value`, what it received in an XMM
/// register: not only calls and joins take it.
fn reads_itself(function: &hir::Function, value: hir::ValueId) -> bool {
    use crate::decompile::hir::Op;
    function.values.iter().any(|other| {
        let mut read = false;
        if !matches!(other.op, Op::Call(_) | Op::Phi { .. }) {
            other
                .op
                .for_each_operand(|operand| read |= operand == value);
        }
        read
    })
}

/// Whether `value`, what integer register `int` holds at the call `site`,
/// is the function's own entry value of `int` on every path (through
/// joins), and not the object the call's target is loaded from (a virtual
/// call's `this`, `call [[rcx] + 0x10]`). Only such a position may pass
/// what the function received in either register and is shown as `?`:
/// an earlier call's argument list says nothing of this one (a compiler
/// keeps a register across a call it knows preserves it, and an inferred
/// list may hold a register only live there).
fn handed_entry_value(
    function: &hir::Function,
    site: &hir::CallSite,
    value: hir::ValueId,
    int: hir::VarId,
) -> bool {
    use crate::decompile::hir::{Op, Target};
    /// Values followed back from the register's, at most.
    const MAX_SOURCES: usize = 64;
    let mut sources = vec![value];
    let mut at = 0;
    while at < sources.len() {
        if sources.len() > MAX_SOURCES {
            return false;
        }
        match &function.value(sources[at]).op {
            Op::Phi { inputs, .. } => {
                for &(_, input) in inputs {
                    if !sources.contains(&input) {
                        sources.push(input);
                    }
                }
            }
            Op::LiveIn(held) if *held == int => {}
            _ => return false,
        }
        at += 1;
    }
    // The object the target's table is read from.
    let Target::Indirect { value: target } = site.target else {
        return true;
    };
    let Op::Load { addr, .. } = function.value(target).op else {
        return true;
    };
    let base = match function.value(addr).op {
        Op::Bin(crate::ir::BinaryOp::Add, a, b) if matches!(function.value(b).op, Op::Const(_)) => {
            a
        }
        Op::Bin(crate::ir::BinaryOp::Add, a, b) if matches!(function.value(a).op, Op::Const(_)) => {
            b
        }
        _ => addr,
    };
    let Op::Load { addr: object, .. } = function.value(base).op else {
        return true;
    };
    !sources.contains(&object)
}

/// Whether `value`, what integer register `int` (argument position
/// `index`) holds at the Microsoft x64 call `site`, says nothing of whether
/// the caller set the register for this call: a position passes either its
/// integer or its XMM register, and only an integer written for this call
/// rules the XMM register out. It is not one where, on some path, it is
/// the function's own entry value of the register; or a value it may be
/// (through joins) is an integer register argument of a call that may
/// come before this one (that call's argument setup, left in place, as
/// where a register set for a call on one path carries a value on to
/// another position); or, in RCX, it is, or is made from or into, the
/// count of a shift, which x86 takes in CL.
#[allow(clippy::too_many_arguments)]
fn undecided_integer(
    function: &hir::Function,
    site: &hir::CallSite,
    sites: &[(
        hir::BlockId,
        Option<usize>,
        hir::CallSite,
        &calls::RecoveredCall,
    )],
    block: hir::BlockId,
    position: Option<usize>,
    int: hir::VarId,
    value: hir::ValueId,
    index: usize,
    reaching: &dyn Fn(hir::BlockId) -> Vec<bool>,
) -> bool {
    use crate::decompile::hir::{ArgLoc, Op};
    /// Values followed back from the register's, at most: past it, the
    /// register is taken to be undecided.
    const MAX_SOURCES: usize = 64;
    // The convention's integer argument registers (a call also lists
    // registers it observes, and XMM candidates).
    let integer =
        |var: hir::VarId| matches!(function.var_name(var).as_str(), "rcx" | "rdx" | "r8" | "r9");
    // What the register may hold, through joins.
    let mut sources = vec![value];
    let mut at = 0;
    while at < sources.len() {
        if sources.len() > MAX_SOURCES {
            return true;
        }
        if let Op::Phi { inputs, .. } = &function.value(sources[at]).op {
            for &(_, input) in inputs {
                if !sources.contains(&input) {
                    sources.push(input);
                }
            }
        }
        at += 1;
    }
    if sources
        .iter()
        .any(|&source| matches!(function.value(source).op, Op::LiveIn(held) if held == int))
    {
        return true;
    }
    let reach = reaching(block);
    let earlier = sites.iter().any(|(other, other_position, other_site, _)| {
        !std::ptr::eq(other_site, site)
            && (reach[*other as usize]
                || (*other == block
                    && match (*other_position, position) {
                        (Some(a), Some(b)) => a < b,
                        (Some(_), None) => true,
                        _ => false,
                    }))
            && other_site.args.iter().any(|arg| {
                matches!(arg.loc, ArgLoc::Register(var) if integer(var))
                    && sources.contains(&arg.value)
            })
    });
    if earlier {
        return true;
    }
    if index != 0 {
        return false;
    }
    // In RCX: the values the count is made from, through cuts, masks,
    // extensions and selections, as well as what the register holds.
    let mut related = sources;
    let mut at = 0;
    while at < related.len() {
        if related.len() > MAX_SOURCES {
            return true;
        }
        let mut inputs = Vec::new();
        match &function.value(related[at]).op {
            Op::Ext { .. } | Op::Extract { .. } | Op::Phi { .. } => {
                function
                    .value(related[at])
                    .op
                    .for_each_operand(|input| inputs.push(input));
            }
            Op::Select { t, f, .. } => inputs.extend([*t, *f]),
            Op::Bin(crate::ir::BinaryOp::And, a, b) => {
                if matches!(function.value(*b).op, Op::Const(_)) {
                    inputs.push(*a);
                } else if matches!(function.value(*a).op, Op::Const(_)) {
                    inputs.push(*b);
                }
            }
            _ => {}
        }
        for input in inputs {
            if !related.contains(&input) {
                related.push(input);
            }
        }
        at += 1;
    }
    // A constant count is the instruction's own, not CL's.
    related.iter().any(|&count| {
        !matches!(function.value(count).op, Op::Const(_)) && shift_count(function, count)
    })
}

/// Whether `value` is the count of a shift or rotation (the count operand
/// of an x86 shift), directly or through the cuts and masks a compiler
/// makes of a count (`cl`, `& 0x3f`).
fn shift_count(function: &hir::Function, value: hir::ValueId) -> bool {
    use crate::decompile::hir::Op;
    use crate::ir::BinaryOp;
    let mut counts = vec![value];
    let mut index = 0;
    while index < counts.len() && counts.len() <= 8 {
        let count = counts[index];
        index += 1;
        for (id, other) in function.values.iter().enumerate() {
            match other.op {
                Op::Bin(
                    BinaryOp::X86ShiftLeft
                    | BinaryOp::X86ShiftRight
                    | BinaryOp::X86ShiftArithmeticRight
                    | BinaryOp::ShiftLeft
                    | BinaryOp::ShiftRight
                    | BinaryOp::ShiftArithmeticRight
                    | BinaryOp::RotateLeft
                    | BinaryOp::RotateRight,
                    _,
                    by,
                ) if by == count => return true,
                Op::Bin(BinaryOp::And, a, b)
                    if (a == count && matches!(function.value(b).op, Op::Const(_)))
                        || (b == count && matches!(function.value(a).op, Op::Const(_))) =>
                {
                    counts.push(id as hir::ValueId);
                }
                Op::Ext { .. } | Op::Extract { .. } => {
                    let mut operand = false;
                    other.op.for_each_operand(|input| operand |= input == count);
                    if operand {
                        counts.push(id as hir::ValueId);
                    }
                }
                _ => {}
            }
        }
    }
    false
}

/// Whether `value` is an integer argument of a call other than `call`
/// whose callee's argument reads are known: the function hands it on as
/// an integer there, so it is one.
fn passed_elsewhere(
    table: &CallTable,
    call: &calls::RecoveredCall,
    value: hir::ValueId,
    callees: &dyn CalleeSource,
) -> bool {
    table.calls.iter().any(|other| {
        other.instruction != call.instruction
            && other
                .args
                .iter()
                .any(|arg| arg.value == value && arg.float.is_none())
            && other.target.or(other.slot).is_some_and(|address| {
                other
                    .convention
                    .is_some_and(|convention| callees.argument_reads(address, convention).is_some())
            })
    })
}

/// Whether `call` does not show a stack argument its callee loads; and whether
/// it shows no stack argument to a callee that takes the address of its slots
/// (`calls::STACK_ARGUMENTS_BY_ADDRESS`), or is a jump to one.
fn drops_stack_argument(call: &calls::RecoveredCall, callees: &dyn CalleeSource) -> (bool, bool) {
    let none = (false, false);
    let (Some(address), Some(convention)) = (call.target.or(call.slot), call.convention) else {
        return none;
    };
    if !matches!(
        convention,
        CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
    ) || (call.tail
        && call.import.is_none()
        && call.args.is_empty()
        && call.arity == Source::Heuristic
        && !call.hide_arguments)
    {
        return none;
    }
    let (Some(base), Some(reads)) = (
        calls::outgoing_stack_base(convention),
        callees.stack_argument_reads(address, convention),
    ) else {
        return none;
    };
    // Behind the first slot shown, the stores before an ordinary call say how
    // many were written for it (`calls::further_argument_in_doubt`). Nothing
    // says it at a jump.
    let listed = !call.tail
        && (call.args.iter()).any(|arg| matches!(arg.place, calls::ArgPlace::Stack { .. }));
    let in_doubt = !listed && reads & calls::STACK_ARGUMENTS_BY_ADDRESS != 0;
    let reads = reads & calls::STACK_ARGUMENT_SLOTS;
    let slot_bytes = calls::stack_argument_slot_bytes(convention);
    let dropped = (0..i64::from(u32::BITS))
        .filter(|slot| reads & (1 << slot) != 0)
        .any(|slot| {
            let offset = base + slot_bytes * slot;
            !call.args.iter().any(|arg| {
                matches!(arg.place, calls::ArgPlace::Stack { offset: shown } if i64::from(shown) == offset)
            })
        });
    (dropped, in_doubt)
}

/// System V: a return of what a call left in RAX (`return f()`), or a
/// jump to f in tail position, where XMM0 also holds what f left, and
/// nothing says which of the two f returns.
///
/// Where every exit that shows a value hands on a call's whole result (a
/// tail call, or a return of what a call in its block left in RAX, with
/// nothing after the call writing RAX, RDX, XMM0 or XMM1, and no
/// instruction reading that RAX: a compiler reads it only from a callee
/// that returns there) and one of those calls may return a double (a
/// direct callee that `CalleeSource::float_results` does not show to keep
/// XMM0, or a call through a pointer, neither with a declared prototype),
/// the function returns whatever those calls return, of whichever type: no
/// return is flagged, and the exits are `Function::forwarded_returns`,
/// which the text declares `auto` (`emit_text`).
///
/// Otherwise f is decided where a declared prototype gives its result, or
/// where `float_results` answers that f writes XMM0 or keeps it. An f
/// with no answer (an instruction of unknown effect, code not found, a
/// function past the depth limit) may return a double there as well as an
/// integer, so either may be the function's result: the return gets the
/// unrendered floating-point result issue and the function is partial.
/// After a call the call's XMM0 must reach the return
/// (`xmm_results::result_paths`), and where the function names XMM0 the
/// value the return observes there must be unknown, or the call's. f is a
/// direct callee: a call through a pointer leaves the convention's.
fn unknown_float_returns(
    function: &mut hir::Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
    moved: &BTreeMap<u64, bool>,
) {
    if !function.sysv_float_returns {
        return;
    }
    // The direct callees whose XMM0 some path takes to a return.
    let mut reaching: Option<Vec<u64>> = None;
    let xmm0 = register_var(function, "xmm0");
    // The values `value` may be, through joins; `None` past the bound.
    let sources = |value: hir::ValueId| -> Option<Vec<hir::ValueId>> {
        let mut seen = Vec::new();
        let mut found = Vec::new();
        let mut work = vec![(value, 0u8)];
        while let Some((id, depth)) = work.pop() {
            if seen.contains(&id) {
                continue;
            }
            seen.push(id);
            match &function.value(id).op {
                Op::Phi { inputs, .. } if depth < 8 && seen.len() < 64 => {
                    work.extend(inputs.iter().map(|&(_, input)| (input, depth + 1)));
                }
                Op::Phi { .. } => return None,
                _ => found.push(id),
            }
        }
        Some(found)
    };
    // What a direct callee leaves in XMM0: undecided (no answer), written,
    // or kept (its result, if any, is in RAX).
    let mut asked: BTreeMap<u64, Option<super::callee_reads::FloatResults>> = BTreeMap::new();
    let mut answer = |address: u64| {
        *asked
            .entry(address)
            .or_insert_with(|| callees.float_results(address, CallConvention::SysvAmd64))
    };
    let mut undecided = |address: u64| {
        answer(address).is_none_or(|results| (results.written | results.kept) & 1 == 0)
    };
    let declared = |recovered: Option<&calls::RecoveredCall>| {
        recovered.is_some_and(|recovered| recovered.arity == Source::Prototype)
    };
    let mut flagged = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        let undecided_result = match &block.term {
            Terminator::Return { values, .. } => {
                // What the return observes in XMM0: `None` where the
                // function does not name it (nothing after the call
                // writes it).
                let observed = xmm0.and_then(|xmm0| {
                    values
                        .iter()
                        .find(|(loc, _)| *loc == hir::RetLoc::Vector(xmm0))
                        .map(|&(_, value)| (xmm0, sources(value)))
                });
                let observes = |call: hir::ValueId| match &observed {
                    None => true,
                    Some((_, None)) => true,
                    Some((xmm0, Some(found))) => {
                        found.iter().any(|&id| match function.value(id).op {
                            Op::Unknown { var, .. } => var == *xmm0,
                            Op::CallResult { call: from, .. } => from == call,
                            _ => false,
                        })
                    }
                };
                values.iter().any(|&(loc, value)| {
                    matches!(loc, hir::RetLoc::Integer(_))
                        && sources(value).is_some_and(|found| {
                            found.iter().any(|&id| {
                                let Op::CallResult { call, .. } = function.value(id).op else {
                                    return false;
                                };
                                let Op::Call(site) = &function.value(call).op else {
                                    return false;
                                };
                                let recovered = table.of_value(call);
                                if declared(recovered) || !observes(call) {
                                    return false;
                                }
                                match site.target {
                                    Target::Direct { address } => {
                                        let reaching = reaching.get_or_insert_with(|| {
                                            let [paths, ..] = super::xmm_results::result_paths(
                                                ir,
                                                true,
                                                None,
                                                super::xmm_results::Abi::SystemV,
                                                moved,
                                                &BTreeSet::new(),
                                            );
                                            paths.via
                                        });
                                        reaching.contains(&address) && undecided(address)
                                    }
                                    Target::Indirect { .. } => false,
                                }
                            })
                        })
                })
            }
            Terminator::TailCall { site, .. } => {
                let recovered = table.of_block(index as hir::BlockId);
                !declared(recovered)
                    && match site.target {
                        Target::Direct { address } => undecided(address),
                        Target::Indirect { .. } => false,
                    }
            }
            _ => false,
        };
        if undecided_result {
            flagged.push(
                block
                    .insn_count
                    .checked_sub(1)
                    .and_then(|last| function.insns.get((block.first_insn + last) as usize))
                    .map(|insn| insn.address),
            );
        }
    }
    let (forwarded, own) = forwarded_returns(function, ir, table, &mut answer);
    let mut open = |address: u64| answer(address).is_none_or(|results| results.kept & 1 == 0);
    if !own.is_empty() {
        // An exit whose callee keeps (or may keep) XMM0 leaves there what
        // the function had, which may be its double, while another exit's
        // callee may return one: the type is not the callees' alone.
        not_rendered(function, IssueKind::FloatReturnNotRendered, own);
        return;
    }
    if !forwarded.is_empty() {
        function.forwarded_returns = forwarded;
        return;
    }
    let ambiguous = ambiguous_returns(function, ir, table, callees, &flagged, &mut open);
    not_rendered(function, IssueKind::FloatReturnNotRendered, flagged);
    // Not an error in the body: the return type rests on the callers
    // (`return_type::classify`), and the text claims neither register.
    function.ambiguous_returns = ambiguous;
}

/// Whether, on every path to the return that ends block `block` of
/// `function`, RAX holds what a call left (the last instruction to write it
/// is a call) or a value the function set for the return alone: the last
/// instruction to write RAX writes nothing else the function reads (no
/// memory, no other register, not the stack pointer, no flag another
/// instruction tests, [`flags_tested`]), and no instruction after it reads
/// RAX (after a call, a test of its result does). A compiler
/// sets no register nothing reads, so such a write makes RAX the result:
/// `xor eax, eax`, `lea eax, [rax+rax*2]` and `mov eax, r15d` before the
/// return. `sub rax, [guard]; jne` is not one (the jump tests what the
/// subtraction set), nor is `mov rax, [slot]; mov [rax], edx`, nor `pop
/// rax`, which compilers use to release a slot they pushed to align the
/// stack, nor a load or another write a compiler makes for its effect
/// alone (`return_uses::kept_for_its_effect`: `mov eax, [rdi]` is a
/// volatile read as well), nor a write read on another path ([`rax_read_after`]; `table`
/// says which calls may read RAX). `None` where some path has no such
/// write (past the bound, at an instruction not lifted exactly, at a call
/// that hands RAX back or at the entry too); otherwise whether every path
/// has one, that is no path's RAX is what a call left.
pub(crate) fn rax_set_for_the_return(
    function: &hir::Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
    block: &hir::Block,
) -> Option<bool> {
    const BOUND: usize = 256;
    let rax = Variable::Register { root: "rax".into() };
    let Some(last) = block
        .insn_count
        .checked_sub(1)
        .and_then(|last| function.insns.get((block.first_insn + last) as usize))
    else {
        return None;
    };
    let access = |instruction: &crate::ir::InstructionIr| {
        if instruction.status != LiftStatus::Exact {
            return None;
        }
        let mut reads = BTreeSet::new();
        let mut writes = Vec::new();
        for effect in &instruction.effects {
            let (read, written) = effect_variables(effect, ir.schema_version)?;
            reads.extend(read);
            writes.extend(written);
        }
        Some((reads, writes))
    };
    // RAX cleared for hardening before a return is no result
    // (`return_uses::hardening_zeroes`), nor is RAX cleared alone after a
    // call that may leave a double in code built so
    // (`return_uses::unproven_rax_zeroes`).
    let hardening = super::return_uses::hardening_zeroes(ir);
    let lone = super::return_uses::unproven_rax_zeroes(ir, callees.clears_call_used());
    // Each path back from the return, with whether an instruction on it
    // read RAX.
    let mut work = vec![(last.ir_block as usize, last.ir_index as usize, false)];
    let mut seen = Vec::new();
    let mut steps = 0;
    let mut by_call = false;
    // A callee that leaves RAX as it was (`callee_effects::keep_across_calls`,
    // `tail_results`): whether it reads RAX is not known.
    let hands_back = |instruction: &crate::ir::InstructionIr| {
        crate::callee_effects::kept_call(&instruction.effects).is_some()
            && crate::callee_effects::kept_registers(&instruction.effects).contains(&"rax")
    };
    if ir
        .blocks
        .get(last.ir_block as usize)
        .and_then(|block| block.instructions.get(last.ir_index as usize))
        .is_some_and(hands_back)
    {
        return None;
    }
    while let Some((at, before, mut read)) = work.pop() {
        if seen.contains(&(at, before, read)) {
            continue;
        }
        seen.push((at, before, read));
        let Some(this) = ir.blocks.get(at) else {
            return None;
        };
        let mut found = false;
        for (index, instruction) in this.instructions[..before.min(this.instructions.len())]
            .iter()
            .enumerate()
            .rev()
        {
            steps += 1;
            if steps > BOUND {
                return None;
            }
            if instruction
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }))
            {
                if hands_back(instruction) {
                    return None;
                }
                found = true;
                by_call = true;
                break;
            }
            let Some((reads, writes)) = access(instruction) else {
                return None;
            };
            if writes.contains(&rax) {
                if read
                    || hardening.contains_key(&instruction.address)
                    || lone.contains(&instruction.address)
                {
                    return None;
                }
                // A write of RSP as well (`pop rax`) moves the stack: a
                // compiler uses it to adjust the frame whatever RAX holds.
                let alone = writes
                    .iter()
                    .all(|written| *written == rax || *written == Variable::Flags)
                    && !super::return_uses::lifted_kept_for_its_effect(instruction);
                let instruction = function.insns.iter().position(|insn| {
                    insn.ir_block as usize == at && insn.ir_index as usize == index
                });
                if !alone
                    || instruction.is_none_or(|instruction| {
                        flags_tested(function, ir, instruction as super::origin::InsnIx)
                    })
                    || rax_read_after(ir, at, index, &|call| {
                        call_reads_rax(function, table, callees, call)
                    })
                {
                    return None;
                }
                found = true;
                break;
            }
            read |= reads.contains(&rax);
        }
        if found {
            continue;
        }
        let start = this.start;
        let preds: Vec<usize> = ir
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| block.successors.contains(&start))
            .map(|(index, _)| index)
            .collect();
        if preds.is_empty() {
            return None;
        }
        work.extend(preds.into_iter().map(|pred| (pred, usize::MAX, read)));
    }
    Some(!by_call)
}

/// Whether XMM0, at the return that ends block `block` of `function`, holds
/// on every path nothing written for the return: what the function
/// received, what a call left, or a value an instruction between its write
/// and the return reads. Past the bound, or at an instruction not lifted
/// exactly, no.
pub(crate) fn xmm0_spent(function: &hir::Function, ir: &FunctionIr, block: &hir::Block) -> bool {
    const BOUND: usize = 512;
    let xmm0 = Variable::Register {
        root: "xmm0".into(),
    };
    let Some(last) = block
        .insn_count
        .checked_sub(1)
        .and_then(|last| function.insns.get((block.first_insn + last) as usize))
    else {
        return false;
    };
    let mut work = vec![(last.ir_block as usize, last.ir_index as usize, false)];
    let mut seen = BTreeSet::new();
    let mut steps = 0;
    while let Some((at, before, mut read)) = work.pop() {
        if !seen.insert((at, before, read)) {
            continue;
        }
        let Some(this) = ir.blocks.get(at) else {
            return false;
        };
        let mut found = false;
        for instruction in this.instructions[..before.min(this.instructions.len())]
            .iter()
            .rev()
        {
            steps += 1;
            if steps > BOUND {
                return false;
            }
            if instruction
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }))
            {
                // A callee shown to keep XMM0 leaves what was there.
                if crate::callee_effects::kept_call(&instruction.effects).is_some()
                    && crate::callee_effects::kept_registers(&instruction.effects).contains(&"xmm0")
                {
                    continue;
                }
                found = true;
                break;
            }
            if instruction.status != LiftStatus::Exact {
                return false;
            }
            let (mut reads, mut writes) = (false, false);
            for effect in &instruction.effects {
                let Some((read, written)) = effect_variables(effect, ir.schema_version) else {
                    return false;
                };
                reads |= read.contains(&xmm0);
                writes |= written.contains(&xmm0);
            }
            if writes {
                if !read {
                    return false;
                }
                found = true;
                break;
            }
            read |= reads;
        }
        if !found {
            let start = this.start;
            work.extend(
                ir.blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, block)| block.successors.contains(&start))
                    .map(|(index, _)| (index, usize::MAX, read)),
            );
        }
    }
    true
}

/// Whether an instruction may read the value that instruction `index` of
/// IR block `at` writes to RAX: on some path from it, one that reads RAX,
/// a call (which may read AL), one not lifted exactly or an exit other
/// than a return comes before one that writes RAX. A return reads it as
/// the result and is not counted. A write read on another path than the
/// one to a return is a temporary there, not a result: `mov rax, rdi`
/// before a branch, RAX standing for `rdi` on one side alone. Past the
/// bound, yes.
fn rax_read_after(
    ir: &FunctionIr,
    at: usize,
    index: usize,
    call_reads: &dyn Fn(&crate::ir::InstructionIr) -> bool,
) -> bool {
    const BOUND: usize = 512;
    let rax = Variable::Register { root: "rax".into() };
    let mut work = vec![(at, index + 1)];
    let mut seen = BTreeSet::new();
    let mut steps = 0;
    while let Some((at, from)) = work.pop() {
        if !seen.insert((at, from)) {
            continue;
        }
        let Some(block) = ir.blocks.get(at) else {
            return true;
        };
        let mut written = false;
        let mut returns = false;
        for instruction in block.instructions.iter().skip(from) {
            steps += 1;
            if steps > BOUND {
                return true;
            }
            if instruction
                .effects
                .iter()
                .any(|effect| matches!(effect, Effect::Call { .. } | Effect::AbiCall { .. }))
            {
                if call_reads(instruction) {
                    return true;
                }
                // The call sets RAX: what it returns, or nothing a caller
                // may read.
                written = true;
                break;
            }
            if instruction.status != LiftStatus::Exact {
                return true;
            }
            for effect in &instruction.effects {
                match effect {
                    Effect::Opaque { .. } => return true,
                    Effect::Return { .. } => returns = true,
                    _ => {}
                }
                let Some((reads, writes)) = effect_variables(effect, ir.schema_version) else {
                    return true;
                };
                if reads.contains(&rax) {
                    return true;
                }
                written |= writes.contains(&rax);
            }
            if written || returns {
                break;
            }
        }
        if written || returns {
            continue;
        }
        if block.successors.is_empty() {
            return true;
        }
        for successor in &block.successors {
            let Some(next) = ir.blocks.iter().position(|block| block.start == *successor) else {
                return true;
            };
            work.push((next, 0));
        }
    }
    false
}

/// Whether the call `instruction` of `function` may read RAX: under System V
/// a variadic callee reads AL, the count of the vector registers its
/// arguments use, so a call without a declared prototype that is not
/// variadic may. Under Microsoft x64 no call reads RAX. A call the table
/// does not recover (a stack check's failure path) is asked of `callees`
/// by its direct target.
fn call_reads_rax(
    function: &hir::Function,
    table: &CallTable,
    callees: &dyn CalleeSource,
    instruction: &crate::ir::InstructionIr,
) -> bool {
    let recovered = table.calls.iter().find(|call| {
        function
            .insns
            .get(call.instruction as usize)
            .is_some_and(|insn| insn.address == instruction.address)
    });
    if let Some(call) = recovered {
        return call.convention != Some(CallConvention::MicrosoftX64)
            && call.variadic != Some(false);
    }
    let target = instruction.effects.iter().find_map(|effect| match effect {
        Effect::Call {
            target: crate::ir::ControlTarget::Direct { address },
        }
        | Effect::AbiCall {
            target: crate::ir::ControlTarget::Direct { address },
            ..
        } => Some(*address),
        _ => None,
    });
    let convention = instruction.effects.iter().find_map(|effect| match effect {
        Effect::AbiCall { convention, .. } => Some(*convention),
        _ => None,
    });
    if convention == Some(CallConvention::MicrosoftX64) {
        return false;
    }
    !target
        .and_then(|target| callees.prototype(&calls::Callee::Address(target)))
        .and_then(calls::Prototype::of_integers)
        .is_some_and(|prototype| !prototype.variadic)
}

/// Whether the x86 flags instruction `instruction` of `function` sets may be
/// tested before anything sets them again: on some path from it, an
/// instruction that reads them (a conditional jump, `setcc`, `cmovcc`,
/// `adc`) or that is not lifted exactly comes before one that sets every
/// flag, a call (the convention keeps no flag across one) or the end of
/// the function. Past the bound, yes.
fn flags_tested(
    function: &hir::Function,
    ir: &FunctionIr,
    instruction: super::origin::InsnIx,
) -> bool {
    const BOUND: usize = 64;
    let Some(insn) = function.insns.get(instruction as usize) else {
        return true;
    };
    let Some(first) = ir
        .blocks
        .get(insn.ir_block as usize)
        .and_then(|block| block.instructions.get(insn.ir_index as usize))
    else {
        return true;
    };
    if !first
        .effects
        .iter()
        .any(|effect| matches!(effect, Effect::Flags { .. }))
    {
        return first.status != LiftStatus::Exact;
    }
    let tests = |instruction: &crate::ir::InstructionIr| {
        instruction.status != LiftStatus::Exact
            || instruction.effects.iter().any(|effect| {
                effect_variables(effect, ir.schema_version)
                    .is_none_or(|(read, _)| read.contains(&Variable::Flags))
            })
    };
    let sets_all = |instruction: &crate::ir::InstructionIr| {
        instruction.effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Call { .. }
                    | Effect::AbiCall { .. }
                    | Effect::Flags {
                        rule: FlagRule::X86Add
                            | FlagRule::X86Subtract
                            | FlagRule::X86Logic
                            | FlagRule::X86AddCarry
                            | FlagRule::X86SubtractBorrow,
                        ..
                    }
            )
        })
    };
    let mut work = vec![(insn.ir_block as usize, insn.ir_index as usize + 1)];
    let mut seen = Vec::new();
    let mut steps = 0;
    while let Some((at, from)) = work.pop() {
        if seen.contains(&(at, from)) {
            continue;
        }
        seen.push((at, from));
        let block = &ir.blocks[at];
        let mut ended = false;
        for instruction in &block.instructions[from.min(block.instructions.len())..] {
            steps += 1;
            if steps > BOUND || tests(instruction) {
                return true;
            }
            if sets_all(instruction) {
                ended = true;
                break;
            }
        }
        if ended {
            continue;
        }
        // A successor outside the function is another function, which the
        // convention passes no flag to.
        work.extend(
            block
                .successors
                .iter()
                .filter_map(|&next| ir.blocks.iter().position(|block| block.start == next))
                .map(|next| (next, 0)),
        );
    }
    false
}

/// System V: the returns of `function` whose RAX and XMM0 may each be the
/// result. On some path to the return, XMM0 holds what a call left that
/// may return a double (`open`: a direct callee not shown to keep XMM0, or
/// a call through a pointer, neither with a declared prototype): the
/// call's result or unknown value the return names, or, where the return
/// does not name XMM0, the last call on the path past calls that keep it.
/// On that path RAX is neither what the last call left (that call's own
/// result, or the result of a later call that may itself write XMM0: a
/// later call that keeps XMM0 settles nothing, since GCC's `-fipa-ra` keeps
/// a double there across it) nor a value the function set
/// for the return alone ([`rax_set_for_the_return`]): it is a leftover of
/// other work. `double f() { char b[16]; fill(b); return g(b[0]); }` built
/// with a stack check leaves g's result in XMM0 and in RAX what the check
/// subtracted, as a `long` function returning 0 would. Nothing in the code
/// says which register the caller reads. A return the text already shows
/// XMM0 at and one already `flagged` (its address) are left out. Each
/// comes with the evidence the text states: what RAX holds and which calls
/// left XMM0.
fn ambiguous_returns(
    function: &hir::Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
    flagged: &[Option<u64>],
    open: &mut dyn FnMut(u64) -> bool,
) -> Vec<(hir::BlockId, String)> {
    const NAMED: usize = 3;
    const BOUND: usize = 256;
    let xmm0 = register_var(function, "xmm0");
    let name = |call: hir::ValueId| {
        let recovered = table.of_value(call);
        match (
            &function.value(call).op,
            recovered.and_then(|call| call.name.as_ref()),
        ) {
            (_, Some(name)) => format!("{name}()"),
            (Op::Call(site), None) => match site.target {
                Target::Direct { address } => format!("sub_{address:x}()"),
                Target::Indirect { .. } => "a call through a pointer".to_owned(),
            },
            _ => "a call".to_owned(),
        }
    };
    // Where each value is: its block and its place in the block's body
    // (joins first).
    let mut place: BTreeMap<hir::ValueId, (hir::BlockId, usize)> = BTreeMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in &block.phis {
            place.insert(id, (index as hir::BlockId, 0));
        }
        for (at, &id) in block.body.iter().enumerate() {
            place.insert(id, (index as hir::BlockId, at + 1));
        }
    }
    // The calls by instruction.
    let call_at: BTreeMap<super::origin::InsnIx, hir::ValueId> = place
        .keys()
        .copied()
        .filter(|&id| matches!(function.value(id).op, Op::Call(_)))
        .filter_map(|id| Some((table.of_value(id)?.instruction, id)))
        .collect();
    let declared = |call: hir::ValueId| {
        table.of_value(call).is_some_and(|recovered| {
            recovered.arity == Source::Prototype && !recovered.float_result
        })
    };
    // A call that may leave a double in XMM0: a direct callee not shown to
    // keep XMM0, or a call through a pointer, neither declared to return
    // no floating-point value.
    let mut may = |call: hir::ValueId| match &function.value(call).op {
        Op::Call(_)
            if table
                .of_value(call)
                .is_some_and(|recovered| recovered.float_result) =>
        {
            true
        }
        Op::Call(site) if !declared(call) => match site.target {
            Target::Direct { address } => open(address),
            Target::Indirect { .. } => true,
        },
        _ => false,
    };
    // The calls whose XMM0 something but a return reads: they returned a
    // floating-point value there, so RAX after them is no result.
    let scalars = super::call_results::read_scalars(function);
    // Whether call `later` runs after call `earlier`: later in the same
    // block, or in a block `earlier`'s block dominates.
    let after = |later: hir::ValueId, earlier: hir::ValueId| {
        let (Some(&(at, index)), Some(&(from, before))) = (place.get(&later), place.get(&earlier))
        else {
            return false;
        };
        if at == from {
            return index > before;
        }
        let mut block = at;
        for _ in 0..function.blocks.len() {
            let up = function.blocks[block as usize].idom;
            if up == block {
                return false;
            }
            if up == from {
                return true;
            }
            block = up;
        }
        false
    };
    let mut found = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        let Terminator::Return {
            values,
            target: None,
            ..
        } = &block.term
        else {
            continue;
        };
        let address = block
            .insn_count
            .checked_sub(1)
            .and_then(|last| function.insns.get((block.first_insn + last) as usize))
            .map(|insn| insn.address);
        if flagged.contains(&address)
            || super::emit::float_returned_lane(function, values).is_some()
        {
            continue;
        }
        let Some(&(_, rax)) = values
            .iter()
            .find(|(loc, _)| matches!(loc, hir::RetLoc::Integer(_)))
        else {
            continue;
        };
        let held = xmm0.and_then(|xmm0| {
            values
                .iter()
                .find(|(loc, _)| *loc == hir::RetLoc::Vector(xmm0))
                .map(|&(_, held)| (xmm0, held))
        });
        // What RAX and XMM0 hold together on each path to the return: RAX's
        // source, and the calls that left XMM0 on that path. Past the bound
        // every call that may leave a double.
        let mut pairs: Vec<(hir::ValueId, Vec<hir::ValueId>)> = Vec::new();
        let mut whole = false;
        match held {
            Some((xmm0, held)) => {
                let mut work = vec![(rax, held)];
                let mut seen = Vec::new();
                while let Some((rax, held)) = work.pop() {
                    if seen.contains(&(rax, held)) {
                        continue;
                    }
                    if seen.len() >= BOUND {
                        whole = true;
                        break;
                    }
                    seen.push((rax, held));
                    match (&function.value(rax).op, &function.value(held).op) {
                        (Op::Phi { inputs: left, .. }, Op::Phi { inputs: right, .. })
                            if place.get(&rax).map(|&(b, _)| b)
                                == place.get(&held).map(|&(b, _)| b) =>
                        {
                            for &(from, input) in left {
                                for &(other, kept) in right {
                                    if other == from {
                                        work.push((input, kept));
                                    }
                                }
                            }
                        }
                        (Op::Phi { inputs, .. }, _) => {
                            work.extend(inputs.iter().map(|&(_, input)| (input, held)));
                        }
                        (_, Op::Phi { inputs, .. }) => {
                            work.extend(inputs.iter().map(|&(_, input)| (rax, input)));
                        }
                        (_, op) => {
                            // What the call left, as its result or as the
                            // register's unknown value after it.
                            let call = match *op {
                                Op::CallResult { call, .. } => Some(call),
                                Op::Unknown { var, cause } if var == xmm0 => {
                                    call_at.get(&cause).copied()
                                }
                                _ => None,
                            };
                            pairs.push((rax, call.into_iter().collect()));
                        }
                    }
                }
            }
            None => {
                // The function does not name XMM0 here: on each path the
                // last call before the return, past calls that keep it.
                let mut work = vec![(rax, index as hir::BlockId)];
                let mut seen = Vec::new();
                while let Some((rax, end)) = work.pop() {
                    if seen.contains(&(rax, end)) {
                        continue;
                    }
                    if seen.len() >= BOUND {
                        whole = true;
                        break;
                    }
                    seen.push((rax, end));
                    if let Op::Phi { inputs, .. } = &function.value(rax).op
                        && place.get(&rax).map(|&(b, _)| b) == Some(end)
                    {
                        work.extend(inputs.iter().map(|&(from, input)| (input, from)));
                        continue;
                    }
                    let mut calls = Vec::new();
                    let mut blocks = vec![(end, usize::MAX)];
                    let mut visited = Vec::new();
                    while let Some((at, upto)) = blocks.pop() {
                        if visited.contains(&(at, upto)) {
                            continue;
                        }
                        if visited.len() >= BOUND {
                            whole = true;
                            break;
                        }
                        visited.push((at, upto));
                        let block = &function.blocks[at as usize];
                        let last = block.body[..upto.min(block.body.len())]
                            .iter()
                            .enumerate()
                            .rev()
                            .find(|&(_, &id)| matches!(function.value(id).op, Op::Call(_)));
                        match last {
                            Some((position, &call)) => {
                                let kept = matches!(&function.value(call).op,
                                    Op::Call(site) if !declared(call)
                                        && matches!(site.target, Target::Direct { .. }))
                                    && !may(call);
                                if kept {
                                    blocks.push((at, position));
                                } else {
                                    calls.push(call);
                                }
                            }
                            None => {
                                blocks.extend(block.preds.iter().map(|&pred| (pred, usize::MAX)))
                            }
                        }
                    }
                    pairs.push((rax, calls));
                }
            }
        }
        if whole {
            let calls: Vec<hir::ValueId> = call_at.values().copied().collect();
            pairs = vec![(rax, calls)];
        }
        // Per path: the calls that may leave a double in XMM0, and whether
        // RAX is the result all the same. A call's own result is (a hand-on
        // of the call that left XMM0, or the result of a later call that
        // may write XMM0 itself), and so is a value the function made for the
        // return alone (a compiler computes no value that nothing reads).
        // Anything else in RAX (what the function computed for other work,
        // or an earlier call's result it kept) may be a leftover.
        let mut rax_held: Vec<hir::ValueId> = Vec::new();
        let mut calls: Vec<hir::ValueId> = Vec::new();
        let mut set: Option<Option<bool>> = None;
        for (source, held) in pairs {
            let held: Vec<hir::ValueId> = held.into_iter().filter(|&call| may(call)).collect();
            if held.is_empty() {
                continue;
            }
            let settled = match function.value(source).op {
                // RAX after a call declared to return a floating-point
                // value is nothing the callee returns.
                Op::CallResult { call, .. }
                    if scalars.contains(&call)
                        || table
                            .of_value(call)
                            .is_some_and(|recovered| recovered.float_result) =>
                {
                    false
                }
                Op::CallResult { call, .. } => {
                    let writes_xmm0 = may(call);
                    held.iter()
                        .all(|&left| left == call || (writes_xmm0 && after(call, left)))
                }
                _ => false,
            } || (!whole && {
                let set = *set.get_or_insert_with(|| {
                    rax_set_for_the_return(function, ir, table, callees, block)
                });
                // A call's result kept across later calls is the result
                // only where it was moved back into RAX on every path; a
                // path on which RAX is what a call left is the call's.
                match function.value(source).op {
                    Op::CallResult { .. } => set == Some(true),
                    _ => set.is_some(),
                }
            });
            if settled {
                continue;
            }
            if !rax_held.contains(&source) {
                rax_held.push(source);
            }
            for call in held {
                if !calls.contains(&call) {
                    calls.push(call);
                }
            }
        }
        if calls.is_empty() {
            continue;
        }
        let set = match rax_held.as_slice() {
            [id] => match function.value(*id).op {
                Op::Const(c) if c.get() < 10 => format!("RAX = {}", c.get()),
                Op::Const(c) => format!("RAX = {:#x}", c.get()),
                Op::CallResult { call, .. } => format!("RAX from {}", name(call)),
                _ => "RAX set by this function".to_owned(),
            },
            _ => "RAX set by this function".to_owned(),
        };
        let mut names: Vec<String> = Vec::new();
        for &call in &calls {
            let name = name(call);
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let more = names.len().saturating_sub(NAMED);
        names.truncate(NAMED);
        let mut from = names;
        if more > 0 {
            from.push(format!("{more} more callees"));
        }
        found.push((
            index as hir::BlockId,
            format!("{set}, or XMM0 from {}", from.join(" or ")),
        ));
    }
    found
}

/// Microsoft x64: the exits of `function` where XMM0 may hold a
/// floating-point result its text does not show, with what each register
/// may hold there (`Function::ambiguous_returns`, read by
/// `return_type::classify`). The builder observes XMM0 at a return only
/// where it holds a value the function wrote and nothing it shows read
/// (`xmm_results::Sites::returns`), so elsewhere a function returning a
/// `float` or `double` prints what RAX holds, or nothing. XMM0 at an exit
/// may hold the value it had at the entry (the first argument, unless the
/// function reads RCX), one the function wrote and also used, or what a
/// call left there: the callee's, unless it is shown to keep XMM0
/// (`CalleeSource::float_results`), is a stack-cookie check, or its
/// prototype is known. A tail jump to a callee that may leave its result in
/// XMM0 hands it on.
fn win64_float_returns(
    function: &mut hir::Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
) {
    const NAMED: usize = 3;
    let rax_written = std::cell::OnceCell::new();
    // A function already partial for a floating-point return it does not
    // show says so at that return.
    if function
        .issues
        .iter()
        .any(|issue| issue.kind == IssueKind::FloatReturnNotRendered)
    {
        return;
    }
    let recovered: BTreeMap<u64, &calls::RecoveredCall> = table
        .calls
        .iter()
        .filter_map(|call| Some((function.insns.get(call.instruction as usize)?.address, call)))
        .collect();
    let target_of = |instruction: &crate::ir::InstructionIr| {
        instruction.effects.iter().find_map(|effect| match effect {
            Effect::Call {
                target: crate::ir::ControlTarget::Direct { address },
            }
            | Effect::AbiCall {
                target: crate::ir::ControlTarget::Direct { address },
                ..
            }
            | Effect::Branch {
                target: crate::ir::ControlTarget::Direct { address },
                ..
            } => Some(*address),
            _ => None,
        })
    };
    let mut asked: BTreeMap<u64, Option<super::callee_reads::FloatResults>> = BTreeMap::new();
    let mut leaves = |instruction: &crate::ir::InstructionIr| {
        use super::xmm_results::CallXmm0;
        match recovered.get(&instruction.address) {
            // A prototype says what the callee leaves: its floating-point
            // result, or nothing that may be one.
            Some(call) if call.float_result => return CallXmm0::Callee,
            Some(call) if call.arity == Source::Prototype => return CallXmm0::Nothing,
            // A stack-cookie check is taken to change no register a caller
            // reads (`calls::keep_checked_results`).
            Some(call) if call.keeps_result => return CallXmm0::Kept,
            _ => {}
        }
        match target_of(instruction) {
            Some(address)
                if asked
                    .entry(address)
                    .or_insert_with(|| callees.float_results(address, CallConvention::MicrosoftX64))
                    .is_some_and(|results| (results.kept & !results.written) & 1 != 0) =>
            {
                CallXmm0::Kept
            }
            _ => CallXmm0::Callee,
        }
    };
    let instruction_at = |address: u64| {
        ir.blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find(|instruction| instruction.address == address)
    };
    let Some(exits) = super::xmm_results::xmm0_at_exits(ir, &mut leaves) else {
        // Without a fixed point every exit may hold anything.
        let found: Vec<(hir::BlockId, String)> = function
            .blocks
            .iter()
            .enumerate()
            .filter(|(_, block)| {
                matches!(
                    block.term,
                    Terminator::Return { target: None, .. } | Terminator::TailCall { .. }
                )
            })
            .map(|(index, _)| (index as hir::BlockId, "RAX, or XMM0 unknown".to_owned()))
            .collect();
        function.ambiguous_returns = found;
        return;
    };
    let name = |address: u64| match recovered.get(&address) {
        // A Control Flow Guard dispatch calls the target it is handed.
        Some(call) if call.cfg_dispatch => "a call through a pointer".to_owned(),
        Some(call) => match (&call.name, call.target) {
            (Some(name), _) => format!("{name}()"),
            (None, Some(target)) => format!("sub_{target:x}()"),
            (None, None) => "a call through a pointer".to_owned(),
        },
        None => match instruction_at(address).and_then(target_of) {
            Some(target) => format!("sub_{target:x}()"),
            None => "a call through a pointer".to_owned(),
        },
    };
    let xmm0 = register_var(function, "xmm0");
    // Whether the text reads RCX's entry value: the first argument is then
    // an integer, and XMM0 at the entry none.
    let rcx = register_var(function, "rcx");
    let entry_rcx: BTreeSet<hir::ValueId> = rcx.map_or_else(BTreeSet::new, |rcx| {
        (0..function.values.len() as hir::ValueId)
            .filter(|&id| function.value(id).op == Op::LiveIn(rcx))
            .collect()
    });
    let reads_rcx = !entry_rcx.is_empty()
        && (table
            .calls
            .iter()
            .any(|call| call.args.iter().any(|arg| entry_rcx.contains(&arg.value)))
            || function.blocks.iter().any(|block| {
                block.phis.iter().chain(&block.body).any(|&id| {
                    let mut found = false;
                    match &function.value(id).op {
                        // A call's candidate arguments are not its arguments:
                        // the recovered calls above say which are.
                        Op::Call(site) => {
                            if let Target::Indirect { value } = site.target {
                                found |= entry_rcx.contains(&value);
                            }
                        }
                        op => op.for_each_operand(|operand| found |= entry_rcx.contains(&operand)),
                    }
                    found
                }) || match &block.term {
                    Terminator::Branch { cond, .. } => entry_rcx.contains(cond),
                    Terminator::Switch { sel, .. } => entry_rcx.contains(sel),
                    Terminator::IndirectJump { target, .. } => entry_rcx.contains(target),
                    _ => false,
                }
            }));
    let mut found = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        let (values, tail) = match &block.term {
            Terminator::Return {
                values,
                target: None,
                ..
            } => (values, false),
            Terminator::TailCall { values, .. } => (values, true),
            _ => continue,
        };
        // A return that observes XMM0 shows what it holds.
        if values
            .iter()
            .any(|&(loc, _)| Some(loc) == xmm0.map(hir::RetLoc::Vector))
        {
            continue;
        }
        let Some(last) = block
            .insn_count
            .checked_sub(1)
            .and_then(|last| function.insns.get((block.first_insn + last) as usize))
        else {
            continue;
        };
        let rax = if tail {
            let Some(instruction) = instruction_at(last.address) else {
                continue;
            };
            match leaves(instruction) {
                super::xmm_results::CallXmm0::Nothing => continue,
                super::xmm_results::CallXmm0::Callee => {
                    found.push((
                        index as hir::BlockId,
                        format!("RAX or XMM0 from {}", name(last.address)),
                    ));
                    continue;
                }
                super::xmm_results::CallXmm0::Kept => format!("RAX from {}", name(last.address)),
            }
        } else if values.iter().any(|&(loc, value)| {
            matches!(loc, hir::RetLoc::Integer(var)
                if summary::returned_value(function, var, value))
        }) || *rax_written.get_or_init(|| super::return_uses::writes_dedicated_result(ir))
        {
            // RAX written for a return alone is a result where some path
            // leaves another value there too (`return_type::classify`).
            "RAX".to_owned()
        } else {
            "void".to_owned()
        };
        let Some(origins) = exits.get(&last.address) else {
            continue;
        };
        let mut held = Vec::new();
        if !origins.calls.is_empty() {
            let mut from: Vec<String> = origins.calls.iter().map(|&call| name(call)).collect();
            from.dedup();
            let more = from.len().saturating_sub(NAMED);
            from.truncate(NAMED);
            if more > 0 {
                from.push(format!("{more} more calls"));
            }
            held.push(format!("XMM0 from {}", from.join(" or ")));
        }
        if origins.written {
            held.push("XMM0 set by this function".to_owned());
        }
        if origins.entry && !reads_rcx {
            held.push("its first float argument unchanged".to_owned());
        }
        if origins.unknown {
            held.push("XMM0 unknown".to_owned());
        }
        if !held.is_empty() {
            found.push((
                index as hir::BlockId,
                format!("{rax}, or {}", held.join(" or ")),
            ));
        }
    }
    function.ambiguous_returns = found;
}

/// The exits of `function` that hand on a call's whole result, when every
/// exit that shows a value does and some such call's result may be a
/// double (`open`: a direct callee not shown to keep XMM0, or a call
/// through a pointer); otherwise none. See [`unknown_float_returns`].
/// Second, when there are such exits: the addresses of those among them
/// where XMM0 may hold what the function had (its own double under GCC's
/// `-fipa-ra`, say, or the one it received), not a result of the
/// callee's: the callee is shown to keep XMM0, or nothing says what it
/// does with XMM0 (`answer`) and the exit calls it and returns rather than
/// jumping to it. The function then forwards nothing.
fn forwarded_returns(
    function: &hir::Function,
    ir: &FunctionIr,
    table: &CallTable,
    answer: &mut dyn FnMut(u64) -> Option<super::callee_reads::FloatResults>,
) -> (Vec<hir::BlockId>, Vec<Option<u64>>) {
    let declared = |recovered: Option<&calls::RecoveredCall>| {
        recovered.is_some_and(|recovered| recovered.arity == Source::Prototype)
    };
    let mut forwarded = Vec::new();
    let mut kept = Vec::new();
    let mut unknown = false;
    for (index, block) in function.blocks.iter().enumerate() {
        let (recovered, site) = match &block.term {
            Terminator::TailCall { site, .. } => (table.of_block(index as hir::BlockId), site),
            Terminator::Return { values, .. } => {
                // No value: the function's exits are not all hand-ons.
                let Some(&(_, value)) = values
                    .iter()
                    .find(|(loc, _)| matches!(loc, hir::RetLoc::Integer(_)))
                else {
                    return (Vec::new(), Vec::new());
                };
                let Op::CallResult {
                    call,
                    loc: hir::RetLoc::Integer(_),
                } = function.value(value).op
                else {
                    return (Vec::new(), Vec::new());
                };
                let (Op::Call(site), Some(recovered)) =
                    (&function.value(call).op, table.of_value(call))
                else {
                    return (Vec::new(), Vec::new());
                };
                // The call in the return's block, and nothing after it that
                // may change what it left in the result registers.
                let first = block.first_insn as usize;
                let end = first + block.insn_count as usize;
                let at = recovered.instruction as usize;
                if !(first..end).contains(&at)
                    || function.insns[at + 1..end].iter().any(|insn| {
                        ir.blocks
                            .get(insn.ir_block as usize)
                            .and_then(|ir_block| ir_block.instructions.get(insn.ir_index as usize))
                            .is_none_or(|instruction| {
                                super::xmm_results::may_change_results(
                                    instruction,
                                    ir.schema_version,
                                )
                            })
                    })
                {
                    return (Vec::new(), Vec::new());
                }
                // An instruction that reads the call's RAX: the callee
                // returns there, and so does the function, which then
                // returns an integer on every exit.
                if calls::read_by_an_instruction(function, value) {
                    return (Vec::new(), Vec::new());
                }
                (Some(recovered), site)
            }
            _ => continue,
        };
        let target = site.target;
        let may = match target {
            Target::Direct { address } => {
                answer(address).is_none_or(|results| results.kept & 1 == 0)
            }
            Target::Indirect { .. } => true,
        };
        if !declared(recovered) {
            unknown |= may;
        }
        // Nothing says what the callee does with XMM0: it may keep it, and
        // then a function that calls it and returns may return what XMM0
        // held before the call, whatever the callee reads. A compiler jumps
        // to a callee in tail position only where the source returns the
        // callee's result (or neither returns one), so a tail jump hands on
        // the whole result. A call through a pointer (an import's slot too)
        // leaves the convention's: no compiler sees what it calls.
        let unanswered = !declared(recovered)
            && match target {
                Target::Direct { address } => {
                    answer(address).is_none_or(|results| (results.written | results.kept) & 1 == 0)
                }
                Target::Indirect { .. } => false,
            };
        let tail = matches!(block.term, Terminator::TailCall { .. });
        if !may || (unanswered && !tail) {
            kept.push(
                block
                    .insn_count
                    .checked_sub(1)
                    .and_then(|last| function.insns.get((block.first_insn + last) as usize))
                    .map(|insn| insn.address),
            );
        }
        forwarded.push(index as hir::BlockId);
    }
    match (unknown, kept.is_empty()) {
        (false, _) => (Vec::new(), Vec::new()),
        (true, true) => (forwarded, Vec::new()),
        (true, false) => (Vec::new(), kept),
    }
}

/// Microsoft x64: the exits of `function` where each hands on the whole result
/// of a direct call ([`forwarded_returns`]) whose callee writes XMM0 and never
/// RAX (`tail_results::left_alone`): the result, if there is one, is the
/// callee's number. None otherwise.
fn returns_of_floats(
    function: &hir::Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
) -> Vec<hir::BlockId> {
    if function.sysv_float_returns {
        return Vec::new();
    }
    let convention = CallConvention::MicrosoftX64;
    let mut asked = BTreeSet::new();
    let (forwarded, own) = forwarded_returns(function, ir, table, &mut |address| {
        asked.insert(address);
        callees.float_results(address, convention)
    });
    let number = |&address: &u64| {
        super::tail_results::left_alone(callees, address, convention).0
            && callees
                .float_results(address, convention)
                .is_some_and(|results| results.written & 1 != 0)
    };
    let direct = |&block: &hir::BlockId| match &function.blocks[block as usize].term {
        Terminator::TailCall { site, .. } => matches!(site.target, Target::Direct { .. }),
        Terminator::Return { values, .. } => values.iter().any(|&(_, value)| {
            matches!(function.value(value).op, Op::CallResult { call, .. }
                if matches!(&function.value(call).op, Op::Call(site)
                    if matches!(site.target, Target::Direct { .. })))
        }),
        _ => false,
    };
    if own.is_empty() && forwarded.iter().all(direct) && asked.iter().all(number) {
        forwarded
    } else {
        Vec::new()
    }
}

/// A C function returns one type on every path: where one return shows a
/// floating-point result in XMM0 (`emit::returned_at`) and another shows
/// an integer or nothing, the text says two things of one result. Each
/// such other return gets the issue of a floating-point result not
/// rendered, and the function is partial.
fn mixed_float_returns(function: &mut hir::Function) {
    let mut float = false;
    let mut other = Vec::new();
    for block in &function.blocks {
        let Terminator::Return { values, .. } = &block.term else {
            continue;
        };
        let address = block
            .insn_count
            .checked_sub(1)
            .and_then(|last| function.insns.get((block.first_insn + last) as usize))
            .map(|insn| insn.address);
        match super::emit::returned_at(function, values) {
            // Under System V only a value nothing else reads is surely
            // the result; another one shown is marked uncertain.
            Some((hir::RetLoc::Vector(var), _)) => {
                float |= !function.sysv_float_returns
                    || function.float_result.is_some()
                    || values.iter().any(|&(loc, value)| {
                        loc == hir::RetLoc::Vector(var)
                            && super::emit::sysv_float_result(function, var, value)
                                == super::emit::FloatResult::Certain
                    });
            }
            _ => other.push(address),
        }
    }
    if !float || other.is_empty() {
        return;
    }
    for address in other {
        if function.issues.len() >= hir::MAX_ISSUES {
            break;
        }
        let issue = hir::Issue {
            kind: IssueKind::FloatReturnNotRendered,
            address,
        };
        if !function.issues.contains(&issue) {
            function.issues.push(issue);
        }
    }
    if function.status == Status::Complete {
        function.status = Status::Partial;
    }
}

/// Add to `kept` the floating-point result registers (XMM0, and XMM1
/// under System V) that the direct callees of `ir`'s System V and
/// Microsoft x64 calls leave as they were (`CalleeSource::float_results`),
/// and those of a call through the import slot of a stack probe
/// (`callee_reads::is_stack_probe`), which keeps them all: after such a
/// call the register still holds the caller's value.
fn keep_floats_across_calls(
    ir: &FunctionIr,
    callees: &dyn CalleeSource,
    kept: &mut Vec<(u64, Vec<String>)>,
) {
    // Only a callee whose result register the caller may read after the
    // call is asked about (the System V registers cover Microsoft x64's).
    let read = super::xmm_results::results_read_after_calls(ir, super::xmm_results::Abi::SystemV);
    let mut asked = std::collections::BTreeSet::new();
    for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
        let [
            Effect::AbiCall {
                target, convention, ..
            },
        ] = instruction.effects.as_slice()
        else {
            continue;
        };
        let (address, probe) = match target {
            ControlTarget::Direct { address } => (*address, false),
            _ => match super::xmm_results::call_slot(instruction) {
                Some(slot) => (slot, true),
                None => continue,
            },
        };
        if !matches!(
            convention,
            CallConvention::SysvAmd64 | CallConvention::MicrosoftX64
        ) || !read.contains_key(&address)
            || !asked.insert(address)
        {
            continue;
        }
        let results = if probe {
            if !callees
                .slot_name(address)
                .is_some_and(|name| super::callee_reads::is_stack_probe(&name))
            {
                continue;
            }
            super::callee_reads::FloatResults {
                kept: 0b11,
                ..Default::default()
            }
        } else {
            let Some(results) = callees.float_results(address, *convention) else {
                continue;
            };
            results
        };
        let roots: Vec<String> = ["xmm0", "xmm1"]
            .iter()
            .enumerate()
            .filter(|&(index, _)| results.kept & (1 << index) != 0)
            .map(|(_, root)| (*root).to_owned())
            .collect();
        if roots.is_empty() {
            continue;
        }
        match kept.iter_mut().find(|(callee, _)| *callee == address) {
            Some((_, registers)) => {
                for root in roots {
                    if !registers.contains(&root) {
                        registers.push(root);
                    }
                }
            }
            None => kept.push((address, roots)),
        }
    }
}

/// Add to `kept` the registers the direct callees of `ir`'s System V and
/// Microsoft x64 calls never write (`CalleeSource::left_alone`): GCC
/// (`-fipa-ra`) and MSVC (in one unit, or with /LTCG) keep arguments of a
/// later call, a result and other values in them. Returns the callees that
/// leave RAX alone, which is not added, and what they do with a result
/// (`crate::callee_effects::keep_result`).
fn keep_untouched_registers(
    ir: &FunctionIr,
    callees: &dyn CalleeSource,
    kept: &mut Vec<(u64, Vec<String>)>,
) -> BTreeMap<u64, LeavesResult> {
    let mut result_kept = BTreeMap::new();
    let mut asked = BTreeSet::new();
    for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
        let [
            Effect::AbiCall {
                target: ControlTarget::Direct { address },
                convention: convention @ (CallConvention::SysvAmd64 | CallConvention::MicrosoftX64),
                ..
            },
        ] = instruction.effects.as_slice()
        else {
            continue;
        };
        if !asked.insert(*address) {
            continue;
        }
        let mut roots = super::register_flow::names(callees.left_alone(*address, *convention));
        if roots.iter().any(|root| root == "rax") {
            let result = if roots.iter().any(|root| root == "xmm0") {
                LeavesResult::Nothing
            } else if callees
                .prototype(&calls::Callee::Address(*address))
                .is_some_and(|prototype| !prototype.from_itanium_symbol())
            {
                LeavesResult::Stated
            } else {
                let reads = callees
                    .argument_reads(*address, *convention)
                    .map_or(0, |reads| {
                        reads >> super::callee_reads::FLOAT_READS_SHIFT & 0xff
                    });
                LeavesResult::Unknown {
                    floats: reads.count_ones() as u8,
                }
            };
            result_kept.insert(*address, result);
            roots.retain(|root| root != "rax");
        }
        if roots.is_empty() {
            continue;
        }
        match kept.iter_mut().find(|(callee, _)| callee == address) {
            Some((_, registers)) => {
                for root in roots {
                    if !registers.contains(&root) {
                        registers.push(root);
                    }
                }
            }
            None => kept.push((*address, roots)),
        }
    }
    result_kept
}

/// The calls and jumps of `ir` through a constant memory slot (`call
/// [rip+X]`, a PLT entry's `jmp [rip+X]`), by instruction address, with
/// the slot's address. `CalleeSource::argument_reads` answers for a slot
/// the loader binds to a function the image defines, and for no other.
fn slot_transfers(ir: &FunctionIr) -> BTreeMap<u64, u64> {
    let slot = |target: &crate::ir::ControlTarget| match target {
        crate::ir::ControlTarget::Indirect {
            value: crate::ir::Value::Read { location },
        } => match &**location {
            crate::ir::Location::Memory { address, bits: 64 }
                if address.base.is_none()
                    && address.index.is_none()
                    && address.segment.is_none() =>
            {
                address.absolute
            }
            _ => None,
        },
        _ => None,
    };
    let mut out = BTreeMap::new();
    for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
        let found = instruction.effects.iter().find_map(|effect| match effect {
            Effect::Call { target }
            | Effect::AbiCall { target, .. }
            | Effect::Branch {
                target,
                condition: None,
            } => slot(target),
            _ => None,
        });
        if let Some(found) = found {
            out.insert(instruction.address, found);
        }
    }
    out
}

/// List the XMM registers a library function's declaration says it takes
/// (`calls::Prototype::numbers`) at each call of it, whatever they hold
/// there: a value the text shows elsewhere as well (`sqrtf(x)` after `x < 0`
/// was tested), or the function's own parameter.
fn declared_numbers(
    ir: &FunctionIr,
    side: Option<&GraphSideInfo>,
    abi: super::xmm_results::Abi,
    callees: &dyn CalleeSource,
    sites: &mut super::xmm_results::Sites,
) {
    let convention = match abi {
        super::xmm_results::Abi::SystemV => CallConvention::SysvAmd64,
        super::xmm_results::Abi::Microsoft => CallConvention::MicrosoftX64,
    };
    let registers = super::ssa_build::float_argument_registers(convention);
    for (call, destination) in destinations(ir, side) {
        let Some(places) = callees
            .prototype(&match destination {
                Destination::Function(address) => calls::Callee::Address(address),
                Destination::Slot(slot) => calls::Callee::Slot(slot),
            })
            .and_then(|prototype| prototype.numbers(convention))
        else {
            continue;
        };
        let taken = registers
            .iter()
            .enumerate()
            .filter(|(_, root)| places.iter().any(|(place, _)| place == *root))
            .fold(0u8, |mask, (index, _)| mask | 1 << index)
            & !sites.shown(call);
        if taken != 0 {
            *sites.results.entry(call).or_default() |= taken;
        }
    }
}

/// Where a call or a jump out of a function goes.
#[derive(Clone, Copy)]
enum Destination {
    Function(u64),
    /// The function a constant memory slot holds.
    Slot(u64),
}

/// The calls and jumps out of `ir` whose destination `wanted` takes, by
/// address: the function, or the slot of a call through one.
fn calls_to(
    ir: &FunctionIr,
    side: Option<&GraphSideInfo>,
    wanted: impl Fn(u64) -> bool,
) -> BTreeSet<u64> {
    destinations(ir, side)
        .into_iter()
        .filter(|(_, destination)| match *destination {
            Destination::Function(address) | Destination::Slot(address) => wanted(address),
        })
        .map(|(at, _)| at)
        .collect()
}

/// The calls and jumps out of `ir` with a constant destination, by address.
fn destinations(ir: &FunctionIr, side: Option<&GraphSideInfo>) -> BTreeMap<u64, Destination> {
    let mut to: BTreeMap<u64, Destination> = side
        .map(|side| tail_jump_destinations(ir, side))
        .unwrap_or_default()
        .into_iter()
        .map(|(at, address)| (at, Destination::Function(address)))
        .collect();
    for instruction in ir.blocks.iter().flat_map(|block| &block.instructions) {
        let destination = instruction.effects.iter().find_map(|effect| match effect {
            Effect::AbiCall { target, .. } | Effect::Call { target } => match target {
                ControlTarget::Direct { address } => Some(Destination::Function(*address)),
                _ => crate::callee_effects::pointer_slot(target).map(Destination::Slot),
            },
            _ => None,
        });
        if let Some(destination) = destination {
            to.insert(instruction.address, destination);
        }
    }
    to
}

/// The direct jumps of `ir` that leave for another function's start, the
/// conditional ones included, by address: the graph's tail jumps
/// (`GraphSideInfo::tail_jumps`) and the jumps to a start left out of `ir`
/// (`GraphSideInfo::tail_targets`), each with the start it enters.
fn tail_jump_destinations(ir: &FunctionIr, side: &GraphSideInfo) -> BTreeMap<u64, u64> {
    let starts: BTreeSet<u64> = ir.blocks.iter().map(|block| block.start).collect();
    ir.blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter_map(|instruction| {
            let destination = instruction.effects.iter().find_map(|effect| match effect {
                Effect::Branch {
                    target: ControlTarget::Direct { address },
                    ..
                } => Some(*address),
                _ => None,
            })?;
            let leaves = side.tail_jumps.contains(&instruction.address)
                || (side.tail_targets.contains(&destination) && !starts.contains(&destination));
            leaves.then_some((instruction.address, destination))
        })
        .collect()
}

/// The starts of other functions Go's function table lists among those a
/// tail call may enter: the starts left out of `ir` and the destinations of
/// the graph's tail jumps.
fn go_tail_targets(ir: &FunctionIr, side: &GraphSideInfo, callees: &dyn CalleeSource) -> Vec<u64> {
    let jumped = ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| side.tail_jumps.contains(&instruction.address))
        .filter_map(|instruction| super::tailcall::jump_destination(&instruction.effects));
    let mut starts: Vec<u64> = side
        .tail_targets
        .iter()
        .copied()
        .chain(jumped)
        .filter(|&start| callees.start(start) == Some(calls::Start::Go))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// The call passes run on a built function before simplification, so that
/// state only an unknown continuation could observe is free to be removed:
/// tail calls, direct and indirect, and Go runtime routines' contracts.
fn call_shapes(
    function: &mut hir::Function,
    side: Option<&GraphSideInfo>,
    callees: &dyn CalleeSource,
    objc_arc_calls: &std::collections::BTreeMap<u64, calls::ObjcArcRegister>,
    arc_contracts: bool,
) {
    if let Some((handler, runtime)) = side.and_then(|side| side.handler_by_data) {
        let kind = hir::AssumptionKind::LanguageHandlerByData { handler, runtime };
        if !function.assumptions.iter().any(|known| known.kind == kind) {
            let id = function.assumptions.len() as super::origin::AssumptionId;
            function.assumptions.push(hir::Assumption { id, kind });
        }
    }
    function.lowest_stack_pointer = side.and_then(|side| side.lowest_stack_pointer);
    if let Some(offset) = side.and_then(|side| side.exception_state) {
        let kind = hir::AssumptionKind::ExceptionState { offset };
        if !function.assumptions.iter().any(|known| known.kind == kind) {
            let id = function.assumptions.len() as super::origin::AssumptionId;
            function.assumptions.push(hir::Assumption { id, kind });
        }
    }
    calls::prepare(function, side);
    super::structure_tail::indirect_tail_calls(function, side);
    super::structure_tail::fragment_exits(function, side);
    calls::complete_tail_inputs(function);
    calls::tail_stack_arguments(function, callees);
    calls::keep_go_runtime_registers(function, callees);
    super::narrow_args::narrow_arguments(function);
    super::call_results::name_extra_results_with_objc_arc(
        function,
        side,
        objc_arc_calls,
        Some(callees),
    );
    if arc_contracts {
        calls::forget_void_results(function, callees);
    }
    calls::void_handovers(function, callees);
}

/// The native pipeline with explicit build options. Tests use it to reach
/// the resource fallback.
pub(crate) fn native(
    ir: FunctionIr,
    side: Option<GraphSideInfo>,
    profile: &'static SemanticProfile,
    options: &BuildOptions,
    callees: &dyn CalleeSource,
) -> Output {
    let again = calls_over_rax(&ir, profile, callees).then(|| (ir.clone(), side.clone()));
    let none = BTreeSet::new();
    let (output, misread) = native_keeping(ir, side, profile, options, callees, &none, false);
    let Some((ir, side)) = again.filter(|_| !misread.calls.is_empty()) else {
        return output;
    };
    // The readable view declares a text that says this `void /*~*/`.
    let left_over = (output.decompilation.return_type.as_ref())
        .is_some_and(|shown| shown.evidence.contains(super::left_over::EVIDENCE));
    let partial = output.decompilation.status == DecompilationStatus::Partial;
    let spent = |output: &Output| {
        output.stats.as_ref().map_or(0, |stats| stats.work)
            + output.simplify.as_ref().map_or(0, |stats| stats.work)
    };
    // Built once more, with RAX kept over the calls the text misreads it
    // after. The work of a build left out counts against the function's
    // budget.
    let mut options = options.clone();
    options.work_budget = options.work_budget.saturating_sub(spent(&output));
    let (retried, left) = native_keeping(
        ir.clone(),
        side.clone(),
        profile,
        &options,
        callees,
        &misread.calls,
        false,
    );
    if retried.fallback.is_none() && left.calls.is_empty() {
        // The first text returns nothing. So does the function where nothing
        // set RAX to a result on some path.
        if misread.nothing && (left.nothing || left.unset) {
            return output;
        }
        // The text returns RAX, and what it holds at every return is known.
        // Without joined scalars a text that is complete before types are
        // applied does not become partial for it, and what a call whose XMM0
        // is read left in RAX is no result where the first text returned
        // nothing or said that RAX looks left over.
        if left.returned
            && !left.unset
            && !left.unknown
            && (misread.joined
                || !(left.scalar && (misread.nothing || left_over))
                    && (partial || retried.decompilation.status != DecompilationStatus::Partial))
        {
            return retried;
        }
    }
    // The first text is what it was without the join, which left it partial.
    if !misread.joined {
        return output;
    }
    options.work_budget = options.work_budget.saturating_sub(spent(&retried));
    native_keeping(ir, side, profile, &options, callees, &none, true).0
}

/// Whether `ir` calls a function that never writes RAX and may return in
/// XMM0.
fn calls_over_rax(
    ir: &FunctionIr,
    profile: &'static SemanticProfile,
    callees: &dyn CalleeSource,
) -> bool {
    if !profile.passes.contains(PassSet::CALLS) {
        return false;
    }
    let mut asked = BTreeSet::new();
    let mut effects = (ir.blocks.iter())
        .flat_map(|block| &block.instructions)
        .flat_map(|instruction| &instruction.effects);
    effects.any(|effect| match effect {
        Effect::AbiCall {
            target: ControlTarget::Direct { address },
            convention: convention @ (CallConvention::SysvAmd64 | CallConvention::MicrosoftX64),
            ..
        } => {
            asked.insert(*address)
                && super::tail_results::left_alone(callees, *address, *convention) == (true, false)
        }
        _ => false,
    })
}

/// Why a text that takes RAX from a call that leaves it as it was, or
/// leaves out what it held, is partial.
const RAX_MISREAD: &str = "RAX is after this call what it was before, which may be the result, and \
     the text does not show that";

/// Why a text that returns XMM0 beside a value set in RAX is partial
/// (`call_results::rax_beside_joined_scalars`).
const RAX_BESIDE: &str = "RAX may hold the result, and the text shows no integer register";

/// Why a text declared `void` that reads what different calls left in XMM0
/// after they join is partial where the return type is unknown.
const RESULT_UNSHOWN: &str = "RAX or XMM0 may hold a result, and the text shows none";

/// [`native`] with RAX kept over the calls at `rax_kept`, whatever reads it,
/// and the calls the text still misreads RAX after
/// (`call_results::rax_misread`), which make it partial where it is to
/// `tell`.
fn native_keeping(
    mut ir: FunctionIr,
    mut side: Option<GraphSideInfo>,
    profile: &'static SemanticProfile,
    options: &BuildOptions,
    callees: &dyn CalleeSource,
    rax_kept: &BTreeSet<u64>,
    tell: bool,
) -> (Output, super::call_results::RaxMisread) {
    let mut misread = super::call_results::RaxMisread::default();
    let calls_pass = profile.passes.contains(PassSet::CALLS);
    let objc_arc_calls = if profile::has_objc_arc_register_profile(profile.id) {
        calls::objc_arc_calls(&ir, callees)
    } else {
        Default::default()
    };
    // The IR before any start was left out, kept while some was.
    let mut untrimmed = None;
    // The callees known to leave XMM0 as it was (`keep_floats_across_calls`).
    let mut xmm0_kept = BTreeSet::new();
    // The callees known to leave RAX as it was.
    let mut result_kept = BTreeMap::new();
    // The XMM argument registers each callee is known to leave as they
    // were, as bits (XMM0 to XMM3).
    let mut xmm_kept: BTreeMap<u64, u8> = BTreeMap::new();
    if calls_pass {
        // Before construction, so that the stored IR is the one the HIR
        // was built from.
        if let Some(side) = side.as_mut() {
            let starts = super::tailcall::tail_starts(&ir, callees, &[]);
            if !starts.is_empty() {
                untrimmed = Some(ir.clone());
                super::tailcall::leave_out(&mut ir, &starts);
            }
            side.tail_targets = starts;
            side.go_tail_targets = go_tail_targets(&ir, side, callees);
        }
        calls::assume_go_register_abi(&mut ir, side.as_ref());
        if let Some(side) = side.as_mut() {
            keep_floats_across_calls(&ir, callees, &mut side.kept_across_calls);
            result_kept = keep_untouched_registers(&ir, callees, &mut side.kept_across_calls);
            crate::callee_effects::keep_across_calls(&mut ir, &side.kept_across_calls);
            crate::callee_effects::keep_result(&mut ir, &result_kept, rax_kept);
            xmm0_kept = side
                .kept_across_calls
                .iter()
                .filter(|(_, registers)| registers.iter().any(|root| root == "xmm0"))
                .map(|(callee, _)| *callee)
                .collect();
            if let Some(convention @ CallConvention::MicrosoftX64) =
                calls::function_convention(&ir, Some(side))
            {
                xmm0_kept.extend(tail_jump_destinations(&ir, side).into_values().filter(
                    |&target| super::tail_results::left_alone(callees, target, convention).1,
                ));
            }
            xmm_kept = side
                .kept_across_calls
                .iter()
                .map(|(callee, registers)| {
                    let bits = registers
                        .iter()
                        .filter_map(|root| {
                            ["xmm0", "xmm1", "xmm2", "xmm3"]
                                .iter()
                                .position(|name| name == root)
                        })
                        .fold(0u8, |bits, index| bits | 1 << index);
                    (*callee, bits)
                })
                .collect();
        }
    }
    let stack_checks = side
        .as_ref()
        .filter(|_| profile::has_darwin_stack_check(profile.id))
        .map_or_else(std::collections::BTreeMap::new, |side| {
            side.darwin_stack_checks.clone()
        });
    let keeps_stack_check_x12 = profile::keeps_darwin_stack_check_x12(profile.id);
    // The places that need a floating-point value the text would not show:
    // the builder observes the value there, so that it can be rendered.
    let renders_xmm_values = profile.renders_xmm_values();
    // System V AMD64 returns a floating-point result in XMM0: whether one
    // does is observed at every return.
    let sysv_float = calls::function_convention(&ir, side.as_ref())
        == Some(crate::ir::CallConvention::SysvAmd64);
    let float_abi = if sysv_float {
        super::xmm_results::Abi::SystemV
    } else {
        super::xmm_results::Abi::Microsoft
    };
    // The prototype states a `float` or `double` result: every return
    // observes XMM0, whatever the code does with the value otherwise, and
    // also where the function names no XMM register (`renders_xmm_values`).
    let stated_float = (calls_pass
        && profile.has_library_types()
        && (sysv_float
            || calls::function_convention(&ir, side.as_ref())
                == Some(CallConvention::MicrosoftX64)))
    .then(|| super::library_types::stated_float(callees, ir.entry))
    .flatten();
    let renders_xmm_values = renders_xmm_values || !sysv_float && stated_float.is_some();
    let float_sites = |ir: &FunctionIr, side: Option<&GraphSideInfo>| {
        let mut sites = if sysv_float {
            super::xmm_results::sites_for(ir, float_abi)
        } else if renders_xmm_values {
            super::xmm_results::sites(ir)
        } else {
            return super::xmm_results::Sites::default();
        };
        if stated_float.is_some() {
            sites.returns.extend(super::xmm_results::returns_of(ir));
            sites.stated = true;
        }
        sites.read_integers = super::xmm_results::read_integers(ir, float_abi);
        sites.read_elsewhere = super::xmm_results::read_elsewhere(ir, float_abi);
        sites.read_for_more = super::xmm_results::read_for_more(ir, float_abi);
        if calls_pass && !sysv_float {
            // Where a callee may hand on the stack arguments it was given.
            let at = calls_to(ir, side, |address| {
                callees.hands_on_stack(address, crate::ir::CallConvention::MicrosoftX64)
            });
            sites.since_written = super::register_flow::since_written(ir, &at, |slot| {
                callees
                    .slot_name(slot)
                    .is_some_and(|name| super::callees::keeps_registers(&name))
            });
        }
        if calls_pass {
            let convention = if sysv_float {
                crate::ir::CallConvention::SysvAmd64
            } else {
                crate::ir::CallConvention::MicrosoftX64
            };
            let to = destinations(ir, side);
            sites.carried =
                super::xmm_results::carried(ir, float_abi, &sites.read_integers, |at| {
                    match to.get(&at) {
                        Some(&Destination::Function(address)) => {
                            calls::passed_over(address, convention, callees)
                        }
                        _ => 0,
                    }
                });
            let mut tail_jumps =
                side.map_or_else(BTreeMap::new, |side| tail_jump_destinations(ir, side));
            // A transfer through a loader-bound slot (a PLT entry's jump)
            // asks the reads of the function the slot binds.
            for (at, slot) in slot_transfers(ir) {
                tail_jumps.entry(at).or_insert(slot);
            }
            entry_values_handed_on(ir, float_abi, callees, &tail_jumps, &mut sites);
            declared_numbers(ir, side, float_abi, callees, &mut sites);
            if !sysv_float {
                super::xmm_results::returns_across_kept_calls(ir, &xmm0_kept, &mut sites);
            }
        }
        sites
    };
    let mut sites = float_sites(&ir, side.as_ref());
    // A two-register result the code or its callers prove (the
    // return-types layer): its second register is observed at returns.
    if sysv_float && profile.has_return_types() && stated_float.is_none() {
        sites.pair = super::return_uses::result_pair(&ir, || {
            profile
                .has_library_types()
                .then(|| callees.unread_result(ir.entry))
                .flatten()
                .and_then(|answer| answer.reads.as_ref().map(|reads| reads.registers))
                .unwrap_or(0)
        });
    }
    if let Some(side) = side.as_mut() {
        side.float_sites = sites.clone();
    }
    let mut built = ssa_build::build_with_float_sites(
        &ir,
        options,
        &objc_arc_calls,
        &stack_checks,
        keeps_stack_check_x12,
        side.as_ref()
            .map_or(&[][..], |side| &side.callee_overwrites_preserved),
        &sites,
    );
    // Construction work spent on builds that were discarded for a retry,
    // charged against the function's budget with the kept build's own.
    let mut discarded_work = 0u64;
    if calls_pass && let Ok(build) = built.as_mut() {
        call_shapes(
            &mut build.function,
            side.as_ref(),
            callees,
            &objc_arc_calls,
            profile.has_objc_arc_contracts(),
        );
        // A start left out whose jump is not in tail position is no tail
        // call: decompile its blocks as part of the function again. Putting
        // a start back exposes the jumps inside it, which may refuse a start
        // further on (a frame-live chain A -> S1 -> S2), so this repeats
        // until no jump is refused. `kept` only grows, and only with starts
        // of the first trim, so it ends within that many rounds.
        if let (Some(untrimmed), Some(side)) = (untrimmed, side.as_mut()) {
            let mut kept: Vec<u64> = Vec::new();
            // What a round does besides construction: it copies the
            // untrimmed IR and walks it to trim it, to find Go tail targets
            // and to shape calls. Construction charges its own work; these
            // passes are charged here as one unit per instruction and block
            // of the untrimmed IR, so that a chain which puts back one start
            // per round cannot repeat them unpaid as many times as the
            // function has starts.
            let round_work = untrimmed
                .blocks
                .iter()
                .map(|block| 1 + block.instructions.len() as u64)
                .sum::<u64>();
            for _ in 0..side.tail_targets.len() {
                let Ok(build) = built.as_ref() else {
                    break;
                };
                let refused = calls::refused_tail_targets(&build.function, Some(side));
                if refused.is_empty() {
                    break;
                }
                let earlier = discarded_work
                    .saturating_add(build.stats.work)
                    .saturating_add(round_work);
                if earlier >= options.work_budget {
                    // Out of budget before the round's own passes: keep the
                    // build already made, whose refused jumps stay explicit
                    // unrecovered jumps.
                    break;
                }
                #[cfg(test)]
                TAIL_RETRY.with(|retry| {
                    let (rounds, charged) = retry.get();
                    retry.set((rounds + 1, charged + round_work));
                });
                kept.extend(refused);
                kept.sort_unstable();
                kept.dedup();
                let mut again = untrimmed.clone();
                let mut trimmed_side = side.clone();
                trimmed_side.tail_targets =
                    super::tailcall::trim_except(&mut again, callees, &kept);
                trimmed_side.go_tail_targets = go_tail_targets(&again, &trimmed_side, callees);
                calls::assume_go_register_abi(&mut again, Some(&trimmed_side));
                crate::callee_effects::keep_across_calls(
                    &mut again,
                    &trimmed_side.kept_across_calls,
                );
                crate::callee_effects::keep_result(&mut again, &result_kept, rax_kept);
                let retry_options = BuildOptions {
                    work_budget: options.work_budget.saturating_sub(earlier),
                    ..options.clone()
                };
                let mut retry_sites = float_sites(&again, Some(&trimmed_side));
                retry_sites.pair = sites.pair;
                trimmed_side.float_sites = retry_sites.clone();
                let Ok(mut retried) = ssa_build::build_with_float_sites(
                    &again,
                    &retry_options,
                    &objc_arc_calls,
                    &stack_checks,
                    keeps_stack_check_x12,
                    &trimmed_side.callee_overwrites_preserved,
                    &retry_sites,
                ) else {
                    // Out of budget (or otherwise failed): keep the build
                    // already made, whose refused jumps stay explicit
                    // unrecovered jumps.
                    break;
                };
                call_shapes(
                    &mut retried.function,
                    Some(&trimmed_side),
                    callees,
                    &objc_arc_calls,
                    profile.has_objc_arc_contracts(),
                );
                discarded_work = earlier;
                *side = trimmed_side;
                ir = again;
                built = Ok(retried);
            }
        }
        // Under Microsoft x64 a jump to a function that returns nothing is a
        // call and a return (`tail_results`): build once more with it as one.
        if let Some(side) = side.as_mut()
            && let Ok(build) = built.as_ref()
            && let Some(convention @ CallConvention::MicrosoftX64) =
                calls::function_convention(&ir, Some(side))
        {
            let found = super::tail_results::find(&build.function, &ir, callees);
            let earlier = discarded_work
                .saturating_add(build.stats.work)
                .saturating_add(
                    ir.blocks
                        .iter()
                        .map(|block| 1 + block.instructions.len() as u64)
                        .sum(),
                );
            if !found.is_empty() && earlier < options.work_budget {
                let mut again = ir.clone();
                super::tail_results::apply(&mut again, &found, convention);
                let retry_options = BuildOptions {
                    work_budget: options.work_budget.saturating_sub(earlier),
                    ..options.clone()
                };
                let mut again_side = side.clone();
                let mut retry_sites = float_sites(&again, Some(&again_side));
                retry_sites.pair = sites.pair;
                again_side.float_sites = retry_sites.clone();
                if let Ok(mut retried) = ssa_build::build_with_float_sites(
                    &again,
                    &retry_options,
                    &objc_arc_calls,
                    &stack_checks,
                    keeps_stack_check_x12,
                    &again_side.callee_overwrites_preserved,
                    &retry_sites,
                ) {
                    call_shapes(
                        &mut retried.function,
                        Some(&again_side),
                        callees,
                        &objc_arc_calls,
                        profile.has_objc_arc_contracts(),
                    );
                    discarded_work = earlier;
                    *side = again_side;
                    ir = again;
                    built = Ok(retried);
                }
            }
        }
    }
    match built {
        Ok(build) => {
            let mut function = build.function;
            function.prologue_copy_returned =
                matches!(
                    calls::function_convention(&ir, side.as_ref()),
                    Some(CallConvention::MicrosoftX64)
                ) && crate::callee_effects::prologue_copy_returned(&ir);
            super::address_constants::mark(&mut function, &ir, callees);
            super::unread_loads::mark(&mut function);
            // Read before any pass removes a store into the return address.
            // A part of another function, or a landing pad's routine, starts
            // in that function's frame: its entry stack pointer does not
            // point at a return address.
            let in_frame = side
                .as_ref()
                .is_some_and(|side| side.landing_pad || side.pad_entry.is_some())
                || callees.part_owner(function.entry).is_some();
            // The note before a part's or an exception continuation's text
            // says what the registers it reads before writing hold
            // (`with_part_owner`, `pad_entry::note`, `pe_catch::notes`).
            function.entry_registers_declared = side
                .as_ref()
                .is_some_and(|side| side.landing_pad || side.continuation)
                || (!profile.is_legacy() && callees.part_owner(function.entry).is_some());
            let moved = if in_frame {
                BTreeMap::new()
            } else {
                super::xmm_results::moved_returns(&function)
            };
            // A landing pad's routine starts in its function's frame, with
            // what the function's text names there (`pad_entry`).
            if let Some(entry) = side.as_ref().and_then(|side| side.pad_entry.as_ref()) {
                super::pad_entry::apply(&mut function, entry);
            }
            if let Some(side) = side.as_ref() {
                function.shared_slots.clone_from(&side.shared_slots);
                function.landing_pad = side.landing_pad;
            }
            // The graph of such a routine is followed from the routine's own
            // stack pointer, and its text counts from the function's.
            if (side.as_ref()).is_some_and(|side| side.landing_pad || side.pad_entry.is_some()) {
                function.lowest_stack_pointer = None;
            }
            function.source_gap = source_gap(&ir, side.as_ref());
            if calls_pass {
                if only_assumed_calls_are_inexact(&ir, side.as_ref()) {
                    function
                        .issues
                        .retain(|issue| issue.kind != IssueKind::SourcePartial);
                }
            }
            // A graph left partial by an exception directory that is not
            // read says so first; where that is its only gap, instead of
            // its coverage being partial.
            if let Some(side) = side.as_ref().filter(|side| side.exception_directory_unread) {
                if side.exception_directory_only_gap {
                    function
                        .issues
                        .retain(|issue| issue.kind != IssueKind::SourcePartial);
                }
                function.issues.insert(
                    0,
                    hir::Issue {
                        kind: IssueKind::ExceptionDirectoryNotRead,
                        address: None,
                    },
                );
                function.issues.truncate(hir::MAX_ISSUES);
                if function.status == Status::Complete {
                    function.status = Status::Partial;
                }
            }
            // A floating-point result the text will not show makes the
            // function partial, with the instruction that left it.
            if profile.reports_unrendered_xmm_results() || sysv_float {
                super::xmm_results::report(&ir, &mut function, float_abi);
            }
            // So does a `long double` result left in ST0.
            if sysv_float {
                super::x87_results::report(&mut function);
            }
            // The x87 status word left in the return register is none.
            super::x87_results::forget_returned_status(&mut function);
            // Simplification spends what construction left of the
            // function's budget. At a cap it stops with a valid, partially
            // simplified function and records the issue itself.
            // Cancellation is checked at each stage boundary below: a
            // cancelled run skips the stages left and returns the flat
            // listing, which its caller discards.
            let mut cancelled = super::cancel::requested();
            let entry_convention = calls::function_convention(&ir, side.as_ref());
            let simplify = (profile.passes.contains(PassSet::SIMPLIFY) && !cancelled).then(|| {
                let options = simplify::Options {
                    work_budget: options
                        .work_budget
                        .saturating_sub(discarded_work.saturating_add(build.stats.work)),
                    constants: true,
                    conditions: profile.passes.contains(PassSet::CONDITIONS),
                    aarch64_signed_add: profile.passes.contains(PassSet::AARCH64_SIGNED_ADD),
                };
                // The registers a counted `rep stos` / `rep movs` leaves, as
                // `0` and the start plus the bytes it wrote.
                super::string_results::resolve(&mut function);
                let stats = simplify::run(&mut function, &options);
                let stats = super::pac::run_and_simplify(&mut function, &ir, &options, stats);
                let stats =
                    super::condense_canary::run_and_simplify(&mut function, &options, stats);
                if profile.is_legacy() {
                    stats
                } else {
                    let stats =
                        super::entry_direction::run_and_simplify(&mut function, &options, stats);
                    let stats = super::insert_demand::run_and_simplify(
                        &mut function,
                        side.as_ref().map_or(&[][..], |side| &side.jump_tables[..]),
                        entry_convention,
                        &options,
                        stats,
                    );
                    super::entry_merge::run_and_simplify(
                        &mut function,
                        entry_convention,
                        &options,
                        stats,
                    )
                }
            });
            let mut fallback = None;
            let mut emitted = None;
            let mut provenance = None;
            cancelled = cancelled || super::cancel::requested();
            let decompilation = if profile.passes.contains(PassSet::EMIT) && !cancelled {
                if profile.has_terminal_noreturn_abi()
                    && let Some(side) = side.as_ref()
                {
                    discharge_terminal_noreturn_abi(&mut function, side);
                }
                if let Some(side) = side.as_ref() {
                    function.assumed_noreturn = side.assumed_noreturn.clone();
                }
                calls::keep_checked_results(&mut function);
                // 128-bit stores of two 64-bit values as the two stores,
                // so that each half prints as what it is.
                if simplify.is_some()
                    && super::wide_stores::split(&mut function, &ir)
                        + super::wide_stores::split_loads(&mut function)
                        > 0
                {
                    let records = simplify::records_of(&function);
                    super::dce::run(&mut function, &records);
                }
                // 32-bit counters in 64-bit registers. Before anything that
                // keeps a table by value: removing the dead renumbers them.
                if simplify.is_some()
                    && profile.has_readable_declarations()
                    && super::loop_steps::narrow_joins(&mut function)
                {
                    let records = simplify::records_of(&function);
                    super::dce::run(&mut function, &records);
                }
                if simplify.is_some() && profile.has_readable_declarations() {
                    super::loop_steps::join_loads(&mut function);
                }
                // The joins of the shifted lanes of a register, before their
                // lanes are looked for.
                if simplify.is_some() && super::packed_shifts::run(&mut function) {
                    let records = simplify::records_of(&function);
                    super::dce::run(&mut function, &records);
                }
                // What loads of read-only constants read (floating-point
                // literals and sign masks).
                super::literals::read_only_loads(&mut function, callees);
                // Packed values that hold separate numbers, as those.
                if simplify.is_some() && super::vector_lanes::run(&mut function) {
                    let records = simplify::records_of(&function);
                    super::dce::run(&mut function, &records);
                    super::literals::read_only_loads(&mut function, callees);
                }
                // Lanes of frame slots written back as they were, and scalars
                // stored as registers of zeros above them.
                let system_v = calls::function_convention(&ir, side.as_ref())
                    == Some(crate::ir::CallConvention::SysvAmd64);
                if simplify.is_some() && super::frame_lanes::run(&mut function, system_v) {
                    let records = simplify::records_of(&function);
                    super::dce::run(&mut function, &records);
                    super::literals::read_only_loads(&mut function, callees);
                }
                // Values a compiler kept in the frame for want of a register.
                if simplify.is_some()
                    && !in_frame
                    && !function.entry_registers_declared
                    && side.as_ref().is_some_and(|side| !side.handled_frame)
                    && super::parked_values::run(&mut function, entry_convention, &ir, callees)
                {
                    let records = simplify::records_of(&function);
                    super::dce::run(&mut function, &records);
                    super::literals::read_only_loads(&mut function, callees);
                }
                // Numbers loaded two at a time that are computed with alone.
                if simplify.is_some() && super::vector_lanes::float_halves(&mut function) {
                    let records = simplify::records_of(&function);
                    super::dce::run(&mut function, &records);
                    super::literals::read_only_loads(&mut function, callees);
                }
                // Loop steps where the loop tests them, so that a join and
                // its step can share a variable.
                if profile.has_readable_declarations() {
                    super::loop_steps::sink_steps(&mut function);
                }
                // Whether a Microsoft x64 packed conversion returned in
                // XMM0 is read as a vector by some caller (asked only of a
                // function that returns one).
                // So is a shuffle's result, under both conventions.
                // A scalar negated in every lane of its register is one only
                // where each caller found is proven to use that lane alone.
                let converted = function.blocks.iter().find_map(|block| match &block.term {
                    super::hir::Terminator::Return { values, .. } => {
                        super::emit::conversion_return_bits(&function, values)
                            .or_else(|| super::emit::shuffle_return_bits(&function, values))
                    }
                    _ => None,
                });
                let negated = {
                    let returns: Vec<_> = function
                        .blocks
                        .iter()
                        .filter_map(|block| match &block.term {
                            super::hir::Terminator::Return { values, .. } => Some(values.clone()),
                            _ => None,
                        })
                        .collect();
                    returns
                        .iter()
                        .find_map(|values| super::emit::negated_return_bits(&mut function, values))
                };
                function.vector_result_read = converted
                    .is_some_and(|bits| callees.xmm0_vector_read(function.entry, bits))
                    || negated
                        .is_some_and(|bits| callees.xmm0_vector_possible(function.entry, bits));
                // The arena still has the room construction and rewriting
                // needed; most of those values are gone, and nothing from
                // here on adds one.
                function.values.shrink_to_fit();
                let after_calls = std::cell::OnceCell::new();
                let mut table = calls::recover_with_objc_arc(
                    &function,
                    callees,
                    &objc_arc_calls,
                    profile.has_explicit_call_arguments(),
                    profile.has_objc_arc_contracts(),
                    profile.carries_registers_through_loads(),
                    profile.dispatches_guard_targets(),
                    &sites.since_written,
                    &|at| {
                        after_calls
                            .get_or_init(|| {
                                let Some(convention) =
                                    calls::function_convention(&ir, side.as_ref())
                                else {
                                    return BTreeMap::new();
                                };
                                let mut told = BTreeMap::new();
                                super::register_flow::after_calls(
                                    &ir,
                                    convention,
                                    |callee| {
                                        *told.entry(callee).or_insert_with(|| {
                                            calls::at_call(callee, convention, callees)
                                        })
                                    },
                                    |slot| {
                                        callees.slot_name(slot).is_some_and(|name| {
                                            super::callees::keeps_registers(&name)
                                        })
                                    },
                                )
                            })
                            .get(&at)
                            .copied()
                    },
                );
                function.rax_result = super::return_type::rax_result(
                    &function,
                    &ir,
                    &table,
                    callees,
                    calls::function_convention(&ir, side.as_ref()),
                );
                if sysv_float
                    || renders_xmm_values
                        && calls::function_convention(&ir, side.as_ref())
                            == Some(CallConvention::MicrosoftX64)
                {
                    let fixed = function
                        .read_only
                        .keys()
                        .flat_map(|&load| {
                            function.origins.members(function.value(load).origin).iter()
                        })
                        .filter_map(|&insn| function.insns.get(insn as usize))
                        .map(|insn| insn.address)
                        .collect();
                    let second_held = sysv_float && super::xmm_results::second_held(&ir);
                    let settled = super::emit::float_result(
                        &function,
                        &table,
                        super::xmm_results::written_for_return(&ir, float_abi, 0, &fixed),
                        sysv_float
                            && super::xmm_results::written_for_return(&ir, float_abi, 1, &fixed)
                                .is_some(),
                        second_held,
                        super::xmm_results::rax_spent(&ir),
                    );
                    function.float_result =
                        (stated_float.map(super::emit::stated_result)).or(settled);
                    function.second_beside = super::emit::second_beside(&function, &table, || {
                        second_held || callees.xmm1_read(function.entry)
                    });
                }
                // Under Microsoft x64, whatever the profile renders of XMM
                // values: where XMM0 may hold a result the text does not
                // show.
                if calls::function_convention(&ir, side.as_ref())
                    == Some(CallConvention::MicrosoftX64)
                {
                    win64_float_returns(&mut function, &ir, &table, callees);
                }
                // The floating-point values the recovered calls and
                // returns show are no longer missing from the text.
                if renders_xmm_values || sysv_float {
                    let left = super::xmm_results::discharge(&ir, &mut function, &table, float_abi);
                    mark_unshown_floats(&function, &mut table, &left);
                    handed_and_kept_returns(&mut function, &table, &xmm0_kept);
                    handed_and_kept_tail_calls(&mut function, &table, callees);
                    mixed_float_returns(&mut function);
                    dropped_float_arguments(&mut function, &mut table, callees);
                    unknown_float_returns(&mut function, &ir, &table, callees, &moved);
                    tail_call_float_returns(&mut function, &ir, &table, callees);
                    // A retpoline's return goes where the function sent it,
                    // and a return thunk's where the function's caller did.
                    let mut stored: BTreeSet<u64> =
                        super::xmm_results::returns_through_stored_addresses(&ir)
                            .into_iter()
                            .chain(super::xmm_results::calls_into_traps(&ir))
                            .collect();
                    stored.extend(moved.keys());
                    not_rendered(
                        &mut function,
                        IssueKind::UnresolvedContinuation,
                        stored.into_iter().map(Some).collect(),
                    );
                }
                dropped_stack_arguments(&mut function, &mut table, callees);
                let entry_xmm = super::xmm_results::entry_held_before(
                    &ir,
                    super::xmm_results::Abi::Microsoft,
                    &xmm_kept,
                );
                let tables = super::xmm_results::table_registers(&ir);
                unknown_float_passthroughs(&mut function, &mut table, callees, &entry_xmm, &tables);
                if renders_xmm_values || sysv_float {
                    let numbers = super::xmm_results::numbers_at_calls(&ir, float_abi);
                    numbers_left(&function, &mut table, callees, &numbers);
                }
                if profile.renders_constant_literals() {
                    table.constants = if profile.has_names() {
                        super::names::resolve(
                            &function,
                            callees,
                            &ir,
                            &table,
                            profile,
                            profile.has_readable_structure(),
                        )
                    } else {
                        super::literals::resolve_with(
                            &function,
                            callees,
                            profile.has_readable_structure(),
                        )
                    };
                }
                // The callee-types layer reads each callee of the image
                // under the profile without it (`PassSet::CALLEE_TYPES`).
                let callee_types = profile
                    .has_callee_types()
                    .then(|| profile::without_callee_types(profile));
                // The readable-declarations layer: a `void` callee's
                // leftover register that only reaches returns is no result.
                let forgotten = match side.as_ref() {
                    Some(side) if profile.has_readable_declarations() => {
                        let results = super::library_types::void_call_results(
                            &function,
                            &table,
                            callees,
                            &side.format,
                            &side.architecture,
                            callee_types,
                        );
                        super::readable_declarations::forget_void_results(&mut function, &results)
                    }
                    _ => Vec::new(),
                };
                let convention = calls::function_convention(&ir, side.as_ref());
                // What the return type rests on beyond the code: what the
                // callers read (under the return-types layer).
                let answer = (profile.has_return_types() && profile.has_library_types())
                    .then(|| callees.unread_result(function.entry))
                    .flatten();
                // A function the C runtime alone calls as `void (*)(void)`
                // returns nothing: what its exits leave is no result.
                let registered_void = answer.as_ref().is_some_and(|answer| {
                    super::return_type::registered_void(&function, &ir, callees, answer)
                });
                if registered_void {
                    super::return_type::forget_result(&mut function);
                }
                // A Microsoft x64 function that reads an XMM argument
                // register declares it whatever its profile renders: the
                // text names the register either way.
                let mut summary = summary::summarize(
                    &function,
                    &table,
                    convention,
                    renders_xmm_values
                        || sysv_float
                        || convention == Some(crate::ir::CallConvention::MicrosoftX64),
                );
                function.rax_kept = !rax_kept.is_empty();
                if !result_kept.is_empty() {
                    let rax = summary.return_register.as_deref() == Some("rax")
                        && function.float_result.is_none();
                    let nothing = matches!(summary.returns, summary::Returns::Nothing);
                    if rax || nothing && !registered_void {
                        misread =
                            super::call_results::rax_misread(&function, nothing, &result_kept);
                    }
                }
                if side.as_ref().is_some_and(|side| side.landing_pad) {
                    // No caller passes a landing pad's routine anything in a
                    // register: the unwinder defines only the preserved
                    // registers, the exception object and the selector.
                    summary
                        .params
                        .retain(|param| !matches!(param.place, summary::ParamPlace::Register(_)));
                }
                if registered_void {
                    // Its tail calls hand on no result either.
                    summary.returns = summary::Returns::Nothing;
                }
                if profile.has_explicit_call_arguments()
                    && let Some(own) = convention
                        .and_then(|own| super::calls::own_arguments(&function, own, callees))
                {
                    summary::doubt_parameters(&mut summary, own);
                }
                if profile.has_explicit_call_arguments() {
                    let method =
                        callees.name_evidence(function.entry).as_deref() == Some("vtable_slot");
                    summary::doubt_kept_bits(&mut summary, &function, method);
                }
                if profile.has_explicit_call_arguments()
                    && let Some(own) =
                        convention.and_then(|own| callees.declared_arguments(function.entry, own))
                {
                    summary::declare_parameters(&mut summary, &function, own.least.into());
                }
                summary.name = callees
                    .name(function.entry)
                    .map(|name| super::callees::c_identifier(&name));
                let spent = discarded_work
                    .saturating_add(build.stats.work)
                    .saturating_add(simplify.as_ref().map_or(0, |stats| stats.work));
                let budget = Budget::new(options.work_budget.saturating_sub(spent));
                let counts = provenance::Counts {
                    blocks: function.blocks.len() as u32,
                    values: function.values.len() as u32,
                    phis: function.phi_count() as u32,
                    ..provenance::Counts::default()
                };
                let jump_tables = side.as_ref().map_or(&[][..], |side| &side.jump_tables[..]);
                let types = side
                    .as_ref()
                    .filter(|_| profile.has_library_types())
                    .map(|side| {
                        let mut typing = super::library_types::infer_all(
                            &function,
                            &table,
                            callees,
                            &side.format,
                            &side.architecture,
                            profile.has_readable_text(),
                            profile.has_readable_declarations(),
                            profile.has_named_types(),
                            profile.has_propagated_types(),
                            callee_types,
                            profile.has_array_types(),
                        );
                        typing.forgot_void_results(forgotten.clone());
                        typing
                    });
                // What the return type rests on: the code, a prototype the
                // readable declarations follow, or (under the return-types
                // layer) what the callers read.
                let declared_void = types
                    .as_ref()
                    .filter(|_| profile.has_readable_declarations())
                    .and_then(|types| {
                        super::readable_declarations::void_return(
                            &function,
                            &summary,
                            types.void_exits(),
                        )
                    })
                    .is_some()
                    || (profile.has_readable_declarations()
                        && matches!(summary.returns, summary::Returns::Nothing));
                // A two-register result the text cannot show keeps the
                // unknown evidence, and no one-register type is proven.
                if let Some(proof) = function.result_pair
                    && !super::emit::pair_shown(&function)
                {
                    function.result_pair = None;
                    function.pair_declined = Some(proof.pair);
                }
                function.kept_tail_results =
                    super::return_type::kept_over_tail_calls(&function, callees);
                function.return_claim = super::return_type::classify(
                    &function,
                    &ir,
                    &table,
                    callees,
                    convention,
                    answer.as_deref(),
                    declared_void,
                )
                .map(|claim| {
                    if !claim.inferred_void()
                        && !claim.is_stated()
                        && super::return_type::returns_rax_of_another(&function, callees)
                    {
                        // The type the callee returns, whatever it is.
                        if function.forwarded_returns.is_empty() && function.float_result.is_none()
                        {
                            function.forwarded_returns =
                                returns_of_floats(&function, &ir, &table, callees);
                        }
                        super::return_type::Claim::rax_or_xmm0()
                    } else {
                        claim
                    }
                })
                .map(|claim| {
                    if profile.has_return_types() {
                        claim.marked_if_unknown()
                    } else {
                        claim
                    }
                });
                // A proven result 0 after a call that may leave a double,
                // in code that shows no clearing of call-used registers:
                // the proof assumes the function does not clear RAX alone
                // for hardening (`return_uses::lone_rax_zeroes`).
                function.zero_return_assumed = function.sysv_float_returns
                    && function.return_claim.as_ref().is_some_and(|claim| {
                        claim.stored.status == super::return_type::ReturnTypeStatus::Proven
                            && claim.stored.ty.is_none()
                    })
                    && !callees.clears_call_used()
                    && super::return_uses::hardening_zeroes(&ir).is_empty()
                    && !super::return_uses::lone_rax_zeroes(&ir).is_empty();
                super::x86_atomic::mark(&mut function, &ir);
                if let Some(convention) = convention.filter(|_| profile.has_readable_declarations())
                {
                    function.low_params =
                        super::narrow_params::find(&function, &table, callees, convention);
                }
                let emit = |function: &super::hir::Function, budget: Budget| {
                    emit_text::emit_typed(
                        &ir,
                        function,
                        &table,
                        &summary,
                        profile,
                        jump_tables,
                        budget,
                        types.as_ref(),
                    )
                };
                let mut text = emit(&function, budget.clone());
                // Only then are the frame addresses this code leaves in the
                // frame all that it may find there.
                if (text.as_ref()).is_ok_and(|text| text.tree.lone_frame_stores > 0)
                    && side.as_ref().is_some_and(GraphSideInfo::runs_alone)
                    && callees.part_owner(function.entry).is_none()
                    && callees.never_resumed(function.entry, &code_ranges(&ir))
                {
                    function.own_frame = true;
                    text = emit(&function, budget);
                }
                match text {
                    Ok(result) => {
                        let mut decompilation = result.decompilation;
                        decompilation.return_type = function
                            .return_claim
                            .as_ref()
                            .map(|claim| claim.stored.clone());
                        if profile.renders_objc_messages() {
                            super::objc_messages::annotate(
                                &function,
                                &table,
                                callees,
                                &mut decompilation,
                            );
                        }
                        // A 32-bit x86 call shown with fewer arguments than
                        // its evidence fixes (`calls::i386`).
                        for (address, reason) in calls::i386::unlocated(&function, &table) {
                            decompilation.unknown(Some(address), reason);
                        }
                        // The other register may hold the result.
                        if let Some(reason) = (function.return_claim.as_ref())
                            .and_then(super::return_type::Claim::unshown)
                        {
                            decompilation.unknown(None, reason.to_owned());
                        }
                        if super::call_results::rax_beside_joined_scalars(&function) {
                            decompilation.unknown(None, RAX_BESIDE.to_owned());
                        }
                        if function.joined_scalars
                            && !declared_void
                            && function.float_result.is_none()
                            && let Some(call) =
                                super::return_type::tail_call_over_rax(&function, callees)
                        {
                            decompilation.unknown(Some(call), RAX_MISREAD);
                        }
                        // Declared void with a result the evidence leaves
                        // open: the text shows neither register.
                        if function.joined_scalars
                            && declared_void
                            && decompilation.return_type.as_ref().is_some_and(|shown| {
                                shown.status == super::return_type::ReturnTypeStatus::Unknown
                            })
                        {
                            decompilation.unknown(None, RESULT_UNSHOWN.to_owned());
                        }
                        for &call in misread.calls.iter().filter(|_| tell) {
                            decompilation.unknown(Some(call), RAX_MISREAD);
                        }
                        // An atomic operation the text does not print as one.
                        if !decompilation.coverage.output_limited {
                            for index in &result.unshown_atomics {
                                let insn = function.insns.get(*index as usize);
                                decompilation.unknown(
                                    insn.map(|insn| insn.address),
                                    "an atomic operation is not shown as one".to_owned(),
                                );
                            }
                        }
                        for &(instruction, reason) in &result.elided {
                            if let Some(insn) = function.insns.get_mut(instruction as usize) {
                                insn.fate = Fate::Eliminated { reason };
                            }
                        }
                        // A partial body proves no return type: what the
                        // text does not show may decide it. An unknown one
                        // says so among its evidence.
                        if decompilation.status == DecompilationStatus::Partial
                            && let Some(stored) = decompilation.return_type.as_mut()
                            && stored.status != super::return_type::ReturnTypeStatus::Inferred
                            // That evidence already says why.
                            && !stored
                                .evidence
                                .starts_with("a floating-point result the text does not show")
                        {
                            let reason = decompilation
                                .unknowns
                                .first()
                                .map_or("the text is partial", |first| {
                                    first.reason.lines().next().unwrap_or_default()
                                });
                            stored.status = super::return_type::ReturnTypeStatus::Unknown;
                            stored.ty = None;
                            stored.evidence = if stored.evidence.is_empty() {
                                format!("partial: {reason}")
                            } else {
                                format!("partial: {reason}; {}", stored.evidence)
                            };
                        }
                        // The status of the function is the status of what
                        // was emitted: an assumed convention alone does not
                        // make it partial, and is counted instead.
                        function.status = match decompilation.status {
                            DecompilationStatus::Complete => Status::Complete,
                            DecompilationStatus::Partial => Status::Partial,
                            DecompilationStatus::Unsupported => Status::Unsupported,
                            DecompilationStatus::Failed => Status::Failed,
                        };
                        let assumed = confidence(
                            &table,
                            &result.stats,
                            result.tree.hidden_saves.len()
                                + result.tree.bounded_stores as usize
                                + result.tree.homes.registers.len()
                                + result.tree.variadic.registers.len(),
                        );
                        decompilation.confidence = Some(assumed.clone());
                        provenance = Some(Box::new(provenance::build(
                            &function,
                            &table,
                            Some(summary.clone()),
                            Some(assumed),
                            &mut decompilation.lines,
                            profile.ssa_schema,
                            ssa_status(function.status),
                            provenance::Counts {
                                variables: result.stats.tree.variables,
                                tokens: result.stats.tokens,
                                ..counts
                            },
                        )));
                        emitted = Some(Box::new(Emitted {
                            calls: table,
                            summary,
                            tree: result.tree,
                            var_numbers: result.var_numbers,
                            params_shown: result.params_shown,
                            var_types: result.var_types,
                            stats: result.stats,
                            types,
                        }));
                        decompilation
                    }
                    Err(error) => {
                        // Previous completed stage: the flat listing of the
                        // simplified function.
                        let mut decompilation = listing::render(&ir, &function, profile);
                        decompilation.unknown(
                            None,
                            match error {
                                EmitError::Limit(limit) => format!(
                                    "resource limit in the emitter ({}): output is the flat listing",
                                    limit.stage.name()
                                ),
                                EmitError::Internal(what) => {
                                    format!("the emitter stopped ({what}): output is the flat listing")
                                }
                            },
                        );
                        function.status = Status::Partial;
                        fallback = Some(Fallback::Emitter { error });
                        provenance = Some(Box::new(provenance::build(
                            &function,
                            &CallTable::default(),
                            None,
                            None,
                            &mut decompilation.lines,
                            profile.ssa_schema,
                            SsaStatus::Partial,
                            counts,
                        )));
                        decompilation
                    }
                }
            } else if cancelled {
                let mut decompilation = listing::render(&ir, &function, profile);
                decompilation.unknown(
                    None,
                    "cancelled at a stage boundary: output is the flat listing".to_owned(),
                );
                function.status = Status::Partial;
                decompilation
            } else {
                listing::render(&ir, &function, profile)
            };
            let ssa = PrunedSsa {
                schema_version: profile.ssa_schema,
                source_schema_version: ir.schema_version,
                entry: ir.entry,
                status: ssa_status(function.status),
                boundary_confidence: ir.boundary_confidence,
                function,
            };
            let output = Output {
                profile,
                ir,
                ssa: SsaDocument::Pruned(Box::new(ssa)),
                hir: None,
                decompilation,
                side,
                fallback,
                stats: Some(build.stats),
                simplify,
                emitted,
                provenance,
                go_recovery: None,
                macho_cleanup: None,
            };
            (output, misread)
        }
        Err(error) => {
            // Previous completed stage: the legacy SSA and renderer, which
            // report unsupported and failed inputs themselves.
            let ssa = build_ssa(&ir);
            let mut decompilation =
                render_with_call_site_evidence(&ir, &ssa, profile.has_call_site_evidence());
            let fallback = match error {
                BuildError::Limit(limit) => Fallback::ResourceLimit { stage: limit.stage },
                error => Fallback::Rejected { error },
            };
            decompilation.unknown(
                None,
                match fallback {
                    Fallback::ResourceLimit { stage } => format!(
                        "resource limit in {}: output is the legacy pipeline's",
                        stage.name()
                    ),
                    Fallback::Rejected { error } => {
                        format!("native pipeline rejected the IR ({error:?}): output is the legacy pipeline's")
                    }
                    Fallback::Emitter { .. } => String::new(),
                },
            );
            let output = Output {
                profile,
                ir,
                ssa: SsaDocument::Legacy(ssa),
                hir: None,
                decompilation,
                side,
                fallback: Some(fallback),
                stats: None,
                simplify: None,
                emitted: None,
                provenance: None,
                go_recovery: None,
                macho_cleanup: None,
            };
            (output, misread)
        }
    }
}
