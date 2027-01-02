//! Which argument registers, and whether RAX, a compiler counts as lost over
//! a call.
//!
//! The conventions of x86-64 keep no argument register over a call, but a
//! compiler that sees the callee may rely on more: GCC (`-fipa-ra`) and MSVC
//! (in one translation unit, and over all of them with link-time code
//! generation) leave a value in a register the callee does not use. Both
//! take the registers a function uses from all of its code, whatever a path
//! does: each one an instruction writes, each one a function it calls uses,
//! and all of them where it calls through a pointer or calls a function of
//! another module, also on a path that does not come back. So a register
//! that is lost by this count holds nothing the caller relies on after the
//! call.
//!
//! Code counts only where the file says that it is the function's own
//! ([`stated_extent`]). A path need not stop at a function's end: a compiler
//! puts nothing after one that cannot go on (`__builtin_unreachable()`, a call
//! that does not return), and what is read there is padding or the next
//! function. No instruction shows by itself that it stands before the end.
//!
//! The first block of a function counts whether or not a table states where it
//! ends (one of MSVC that calls nothing has no unwind data): every call of it
//! runs that block, so a caller that goes on after the call finds what the
//! block wrote ([`first_block`]).
//!
//! What is not certain is not counted: the rest of a function whose extent no
//! table states, a cold part that stands elsewhere, a call through a register that
//! holds the address of a known function (GCC's large code model), a call
//! through a slot of the linker's that is no import's (a TLS descriptor's
//! resolver keeps every register but RAX), a jump through a pointer other
//! than Control Flow Guard's, an import a compiler calls by a contract of
//! its own ([`Image::calls_foreign_import`]), code that is not read, and a
//! register a function saves and restores (a profiler's hook written in
//! assembly).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use crate::analysis::{AnalysisStatus, FunctionGraph, Limits};
use crate::callee_effects::pointer_slot;
use crate::image::Image;
use crate::ir::{
    BinaryOp, CallConvention, ControlTarget, Effect, FunctionIr, IrBlock, Location, Value,
    X86FloatOp, lift_function_for_schema,
};

use crate::libid::is_msvc_x64_cookie_check;

use super::calls::argument_registers;
use super::hir::{Function, Op, Target, ValueId};
use super::ssa_build::{self, BuildOptions};

/// Every argument register, [`RESULT`] and [`FLOAT_RESULT`].
pub(crate) const ALL: u32 = u32::MAX;

/// RAX, whether or not the function returns a value in it: a mask bit beside
/// those of the [`argument_registers`].
pub(crate) const RESULT: u32 = 1 << 16;

/// XMM0, likewise.
pub(crate) const FLOAT_RESULT: u32 = 1 << 17;

const LIMITS: Limits = Limits {
    max_instructions: 512,
    max_blocks: 64,
};
const WORK_BUDGET: u64 = 500_000;
/// Functions one answer looks at.
const MAX_FUNCTIONS: usize = 48;

/// What one function's own code loses, as masks over
/// [`argument_registers`], [`RESULT`] and [`FLOAT_RESULT`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OwnLosses {
    lost: u32,
    /// Registers it saves and puts back before it returns: neither its own
    /// code nor what it calls loses them.
    restored: u32,
    calls: Vec<u64>,
}

/// The argument registers of `convention`, RAX and XMM0, a compiler counts as lost
/// over a call of `address`, a function of `image` or a fixed slot: a lower
/// bound. The answer depends on the image alone.
pub(crate) fn over_call(image: &Image, address: u64, convention: CallConvention) -> u32 {
    over_call_where(image, address, convention, &|_| false)
}

/// As [`over_call`], where `jumps_away` tells for certain of a function that it
/// jumps to another one through a pointer.
pub(crate) fn over_call_where(
    image: &Image,
    address: u64,
    convention: CallConvention,
    jumps_away: &dyn Fn(u64) -> bool,
) -> u32 {
    let mut lost = 0u32;
    let mut seen: HashMap<u64, u32> = HashMap::new();
    let mut work = std::collections::VecDeque::from([(address, ALL)]);
    while let Some((at, counted)) = work.pop_front() {
        let known = seen.get(&at).copied().unwrap_or(0);
        let counted = counted & !known & !lost;
        if counted == 0 {
            continue;
        }
        if known == 0 && seen.len() == MAX_FUNCTIONS {
            break;
        }
        seen.insert(at, known | counted);
        if image.calls_foreign_import(at) || dispatches_pointer(image, at) {
            lost |= counted;
        } else {
            let own = own_losses(image, at, convention);
            let counted = counted & !own.restored;
            lost |= if jumps_away(at) { ALL } else { own.lost } & counted;
            work.extend(own.calls.iter().map(|&callee| (callee, counted)));
        }
        if lost == ALL {
            break;
        }
    }
    lost
}

/// Whether `at` is what an image checked by Control Flow Guard calls and
/// jumps to a pointer in RAX through: the loader's slot, a stub that jumps
/// through it, or `jmp rax`, which the slot holds in the file. Its callers
/// know nothing of the target.
fn dispatches_pointer(image: &Image, at: u64) -> bool {
    if image.info.format != "pe" {
        return false;
    }
    if image.is_executable_address(at)
        && image
            .read_code(at, 2)
            .is_ok_and(|code| code == [0xff, 0xe0])
    {
        return true;
    }
    image.pe_guard_dispatch_slot().is_some_and(|(slot, ..)| {
        slot == at || crate::analysis::x86_64_stub_slot(image, at) == Some(slot)
    })
}

fn own_losses(image: &Image, entry: u64, convention: CallConvention) -> Arc<OwnLosses> {
    let microsoft = convention == CallConvention::MicrosoftX64;
    if let Some(known) = image.argument_losses(entry, microsoft) {
        return known;
    }
    let found = Arc::new(read_losses(image, entry, convention).unwrap_or_default());
    image.keep_argument_losses(entry, microsoft, found.clone());
    found
}

/// The code of the function at `entry` as an unwind table or a sized symbol
/// of the file states it, whichever is the shorter.
fn stated_extent(image: &Image, entry: u64) -> Option<Range<u64>> {
    [
        image.unwind_facts().ranges.get(&entry).copied(),
        image
            .pe_x64_unwind_owner_extent(entry)
            .map(|extent| extent.end),
        image.function_extents().get(&entry).copied().flatten(),
    ]
    .into_iter()
    .flatten()
    .min()
    .filter(|&end| end > entry)
    .map(|mut end| {
        // MSVC describes a function that saves registers after a branch with
        // several rows, each later one chained to the first.
        while image.pe_x64_chained_owner(end) == Some(entry)
            && let Some(next) = image.pe_x64_unwind_row_end(end).filter(|&next| next > end)
        {
            end = next;
        }
        entry..end
    })
}

/// The first block of a function whose graph no limit cut short: each call of
/// it that returns has run all of the block, wherever the function ends.
fn first_block(graph: &FunctionGraph) -> Option<Range<u64>> {
    if graph.instruction_count >= LIMITS.max_instructions || graph.blocks.len() >= LIMITS.max_blocks
    {
        return None;
    }
    let block = graph
        .blocks
        .iter()
        .find(|block| block.start == graph.entry)?;
    let last = block.instructions.last()?;
    Some(graph.entry..last.address.checked_add(u64::from(last.size))?)
}

/// `extent` up to the first jump table in it: MSVC puts a function's tables
/// behind its code, where a path that cannot go on runs into them. `None`
/// where a jump to an address in a register has no known table.
fn before_tables(image: &Image, graph: &FunctionGraph, extent: Range<u64>) -> Option<Range<u64>> {
    let mut end = extent.end;
    if image.info.format == "pe" {
        for instruction in graph.blocks.iter().flat_map(|block| &block.instructions) {
            match &instruction.jump_table {
                Some(table) => {
                    let map = table.index_remap.as_ref().map(|map| map.address);
                    let tables = [Some(table.table_address), map];
                    for at in tables
                        .into_iter()
                        .flatten()
                        .filter(|at| extent.contains(at))
                    {
                        end = end.min(at);
                    }
                }
                None if instruction.flow == "indirect_branch"
                    && instruction.text.starts_with("jmp r") =>
                {
                    return None;
                }
                None => {}
            }
        }
    }
    Some(extent.start..end)
}

/// MSVC's `__security_check_cookie`: its callers rely on every register but
/// RCX, though it ends in a function that calls other modules.
fn checks_cookie(image: &Image, entry: u64) -> bool {
    const BODY_BYTES: usize = 48;
    image.info.format == "pe"
        && image.read_code(entry, BODY_BYTES).is_ok_and(|bytes| {
            // `cmp rcx, [rip + cookie]`: whether that is the cookie the load
            // configuration names does not matter for what the code keeps.
            let compared = bytes
                .get(3..7)
                .and_then(|bytes| bytes.try_into().ok())
                .map(i32::from_le_bytes)
                .and_then(|offset| (entry + 7).checked_add_signed(offset.into()));
            is_msvc_x64_cookie_check(entry, &bytes, compared)
        })
}

fn read_losses(image: &Image, entry: u64, convention: CallConvention) -> Option<OwnLosses> {
    if !image.is_executable_address(entry) || checks_cookie(image, entry) {
        return None;
    }
    let profile = super::profile::profile(super::profile::NATIVE_HIR_PROFILE)?;
    let graph = crate::analysis::analyze_function(image, entry, LIMITS).ok()?;
    let stated =
        stated_extent(image, entry).and_then(|extent| before_tables(image, &graph, extent));
    let extent = match (stated, first_block(&graph)) {
        (Some(stated), Some(first)) => entry..stated.end.max(first.end),
        (stated, first) => stated.or(first)?,
    };
    let ir = lift_function_for_schema(&graph, profile.ir_schema);
    let tail_jumps = super::pipeline::GraphSideInfo::tail_jumps_of(&graph);
    let mut own = losses_of_code(&ir, &extent, convention, &tail_jumps);
    let dispatch = image.pe_guard_dispatch_slot().map(|slot| slot.0);
    let foreign = |slot| Some(slot) == dispatch || image.calls_foreign_import(slot);
    let mut elsewhere = false;
    let mut in_register = false;
    for effect in ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
        .filter(|instruction| extent.contains(&instruction.address))
        .flat_map(|instruction| &instruction.effects)
    {
        match effect {
            Effect::AbiCall { target, .. } => match pointer_slot(target) {
                Some(slot) => elsewhere |= foreign(slot) || image.holds_own_pointer(slot),
                None => in_register |= matches!(target, ControlTarget::Indirect { .. }),
            },
            // A jump through the program's own data may stay in the function
            // (`goto *p`).
            Effect::Branch { target, .. } => elsewhere |= pointer_slot(target).is_some_and(foreign),
            _ => {}
        }
    }
    if elsewhere || in_register && calls_computed_pointer(&ir, &extent) {
        own.lost = ALL;
    }
    Some(own)
}

/// What the instructions of `ir` in `extent` write and call directly, and
/// what all of them restore.
fn losses_of_code(
    ir: &FunctionIr,
    extent: &Range<u64>,
    convention: CallConvention,
    tail_jumps: &[u64],
) -> OwnLosses {
    let registers = argument_registers(convention);
    let bit = |root: &str| {
        if root == "rax" {
            return RESULT;
        }
        if root == "xmm0" {
            return FLOAT_RESULT;
        }
        registers
            .iter()
            .position(|name| *name == root)
            .map_or(0, |index| 1u32 << index)
    };
    let mut own = OwnLosses::default();
    // Registers whose value goes to memory or to another register as it is
    // before the block writes them (a value of its own is no save; in RAX
    // also one from another block, or a call's result), and those a returning block takes from the stack or another register after
    // its last call.
    let (mut saved, mut put_back) = (0, 0);
    let mut calls = HashSet::new();
    let untouched = blocks_with_the_callers_rax(ir);
    for block in &ir.blocks {
        let mut last = 0;
        let mut written = if untouched.contains(&block.start) {
            0
        } else {
            RESULT
        };
        let mut returns = false;
        for instruction in &block.instructions {
            let owned = extent.contains(&instruction.address);
            for effect in &instruction.effects {
                match effect {
                    Effect::Write {
                        destination, value, ..
                    } => {
                        if let Value::Read { location } = value
                            && let Location::Register { slice } = location.as_ref()
                            && !matches!(destination, Location::Register { slice: to } if to.root == slice.root)
                        {
                            saved |= bit(&slice.root) & !written;
                        }
                        let Location::Register { slice } = destination else {
                            continue;
                        };
                        if slice.bits < 32 {
                            continue;
                        }
                        if owned {
                            own.lost |= bit(&slice.root);
                        }
                        written |= bit(&slice.root);
                        let copied = matches!(value, Value::Read { location } if match location.as_ref() {
                            Location::Register { .. } => true,
                            Location::Memory { address, .. } => address
                                .base
                                .as_ref()
                                .is_some_and(|base| matches!(&*base.root, "rsp" | "rbp")),
                        });
                        if copied {
                            last |= bit(&slice.root);
                        } else {
                            last &= !bit(&slice.root);
                        }
                    }
                    // An addition into XMM0, say; a comparison only reads.
                    Effect::X86Float { op, register, .. }
                        if owned
                            && !matches!(
                                op,
                                X86FloatOp::CompareOrdered | X86FloatOp::CompareUnordered
                            ) =>
                    {
                        own.lost |= bit(&register.root) & FLOAT_RESULT;
                    }
                    Effect::AbiCall { target, .. } => {
                        last = 0;
                        written |= RESULT;
                        if let ControlTarget::Direct { address } = target
                            && owned
                        {
                            calls.insert(*address);
                        }
                    }
                    Effect::Branch {
                        target: ControlTarget::Direct { address },
                        ..
                    } if owned && tail_jumps.contains(&instruction.address) => {
                        calls.insert(*address);
                    }
                    Effect::Return { .. } => returns = true,
                    _ => {}
                }
            }
        }
        if returns {
            put_back |= last;
        }
    }
    own.restored = saved & put_back;
    own.calls = calls.into_iter().collect();
    own.calls.sort_unstable();
    own
}

/// The blocks of `ir` some path reaches without a write of RAX or a call: only
/// there can a save of RAX keep the caller's value. All of them where such a
/// path goes on to a place that is not known.
fn blocks_with_the_callers_rax(ir: &FunctionIr) -> HashSet<u64> {
    let blocks: HashMap<u64, &IrBlock> =
        ir.blocks.iter().map(|block| (block.start, block)).collect();
    let mut found = HashSet::new();
    let mut work = vec![ir.entry];
    let mut known = true;
    while let Some(at) = work.pop() {
        if !found.insert(at) {
            continue;
        }
        let Some(block) = blocks.get(&at) else {
            known = false;
            break;
        };
        let effects = || {
            block
                .instructions
                .iter()
                .flat_map(|instruction| &instruction.effects)
        };
        let touched = effects().any(|effect| match effect {
            Effect::Write {
                destination: Location::Register { slice },
                ..
            } => slice.root == "rax" && slice.bits >= 32,
            Effect::AbiCall { .. } => true,
            _ => false,
        });
        if touched {
            continue;
        }
        if block.successors.is_empty()
            && !effects().any(|effect| matches!(effect, Effect::Return { .. }))
        {
            known = false;
            break;
        }
        work.extend(&block.successors);
    }
    if known || ir.status == AnalysisStatus::Complete {
        found
    } else {
        blocks.into_keys().collect()
    }
}

/// Whether the function calls, in `extent`, through a pointer it was given or
/// loads from a place that is itself no constant.
fn calls_computed_pointer(ir: &FunctionIr, extent: &Range<u64>) -> bool {
    let options = BuildOptions {
        work_budget: WORK_BUDGET,
        call_results: true,
        ..BuildOptions::default()
    };
    let owned = |function: &Function, origin| {
        let instructions = function.origins.members(origin);
        !instructions.is_empty()
            && instructions.iter().all(|&index| {
                function
                    .insns
                    .get(index as usize)
                    .is_some_and(|instruction| extent.contains(&instruction.address))
            })
    };
    ssa_build::build(ir, &options).is_ok_and(|build| {
        build.function.values.iter().any(|value| {
            matches!(&value.op, Op::Call(site)
                if owned(&build.function, value.origin)
                    && matches!(site.target, Target::Indirect { value }
                    if computed_pointer(&build.function, value, 8)))
        })
    })
}

/// Whether `value` is a pointer the program was given or loads from a place
/// that is itself no constant. The address of a known function in a register
/// (`movabs rax, f; call rax`) is not, nor whatever this cannot follow.
fn computed_pointer(function: &Function, value: ValueId, steps: usize) -> bool {
    let Some(steps) = steps.checked_sub(1) else {
        return false;
    };
    let op = |id: ValueId| function.values.get(id as usize).map(|value| &value.op);
    let constant = |id: ValueId| matches!(op(id), Some(Op::Const(_)));
    let follow = |id: ValueId| computed_pointer(function, id, steps);
    match op(value) {
        Some(Op::LiveIn(_) | Op::CallResult { .. }) => true,
        Some(Op::Load { addr, .. }) => match op(*addr) {
            Some(Op::Bin(BinaryOp::Add, a, b)) if constant(*b) => follow(*a),
            Some(Op::Bin(BinaryOp::Add, a, b)) if constant(*a) => follow(*b),
            _ => follow(*addr),
        },
        Some(Op::Phi { inputs, .. }) => {
            !inputs.is_empty()
                && inputs
                    .iter()
                    .all(|&(_, input)| input == value || follow(input))
        }
        _ => false,
    }
}

#[cfg(test)]
#[path = "argument_losses_tests.rs"]
mod tests;
