//! Which argument registers a compiler counts as lost over a call.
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
//! What is not certain is not counted: a call through a register that holds
//! the address of a known function (GCC's large code model), a call through
//! a slot of the linker's that is no import's (a TLS descriptor's resolver
//! keeps every register but RAX), a jump through a pointer, an import a compiler calls by a contract of its own
//! ([`Image::calls_foreign_import`]), code that is not read, and a register
//! a function saves and restores (a profiler's hook written in assembly).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use crate::analysis::Limits;
use crate::callee_effects::pointer_slot;
use crate::image::Image;
use crate::ir::{
    BinaryOp, CallConvention, ControlTarget, Effect, FunctionIr, Location, Value,
    lift_function_for_schema,
};

use super::calls::argument_registers;
use super::hir::{Function, Op, Target, ValueId};
use super::ssa_build::{self, BuildOptions};

/// Every argument register.
pub(crate) const ALL: u32 = u32::MAX;

const LIMITS: Limits = Limits {
    max_instructions: 512,
    max_blocks: 64,
};
const WORK_BUDGET: u64 = 500_000;
/// Functions one answer looks at.
const MAX_FUNCTIONS: usize = 48;

/// What one function's own code loses, as masks over
/// [`argument_registers`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OwnLosses {
    lost: u32,
    /// Registers it saves and puts back before it returns: neither its own
    /// code nor what it calls loses them.
    restored: u32,
    calls: Vec<u64>,
}

/// The argument registers of `convention` a compiler counts as lost over a
/// call of `address`, a function of `image` or a fixed slot: a lower bound.
/// The answer depends on the image alone.
pub(crate) fn over_call(image: &Image, address: u64, convention: CallConvention) -> u32 {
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
        if image.calls_foreign_import(at) {
            lost |= counted;
        } else {
            let own = own_losses(image, at, convention);
            let counted = counted & !own.restored;
            lost |= own.lost & counted;
            work.extend(own.calls.iter().map(|&callee| (callee, counted)));
        }
        if lost == ALL {
            break;
        }
    }
    lost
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

fn read_losses(image: &Image, entry: u64, convention: CallConvention) -> Option<OwnLosses> {
    if !image.is_executable_address(entry) {
        return None;
    }
    let profile = super::profile::profile(super::profile::NATIVE_HIR_PROFILE)?;
    let graph = crate::analysis::analyze_function(image, entry, LIMITS).ok()?;
    let ir = lift_function_for_schema(&graph, profile.ir_schema);
    let tail_jumps = super::pipeline::GraphSideInfo::tail_jumps_of(&graph);
    let mut own = losses_of_code(&ir, convention, &tail_jumps);
    let dispatch = image.pe_guard_dispatch_slot().map(|slot| slot.0);
    let foreign = |slot| Some(slot) == dispatch || image.calls_foreign_import(slot);
    let mut elsewhere = false;
    let mut in_register = false;
    for effect in ir
        .blocks
        .iter()
        .flat_map(|block| &block.instructions)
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
    if elsewhere || in_register && calls_computed_pointer(&ir) {
        own.lost = ALL;
    }
    Some(own)
}

/// What the instructions of `ir` write, restore and call directly.
fn losses_of_code(ir: &FunctionIr, convention: CallConvention, tail_jumps: &[u64]) -> OwnLosses {
    let registers = argument_registers(convention);
    let bit = |root: &str| {
        registers
            .iter()
            .position(|name| *name == root)
            .map_or(0, |index| 1u32 << index)
    };
    let mut own = OwnLosses::default();
    // Registers whose value goes to memory or to another register as it is,
    // and those a returning block takes from the stack or another register
    // after its last call.
    let (mut saved, mut put_back) = (0, 0);
    let mut calls = HashSet::new();
    for block in &ir.blocks {
        let mut last = 0;
        let mut returns = false;
        for instruction in &block.instructions {
            for effect in &instruction.effects {
                match effect {
                    Effect::Write {
                        destination, value, ..
                    } => {
                        if let Value::Read { location } = value
                            && let Location::Register { slice } = location.as_ref()
                            && !matches!(destination, Location::Register { slice: to } if to.root == slice.root)
                        {
                            saved |= bit(&slice.root);
                        }
                        let Location::Register { slice } = destination else {
                            continue;
                        };
                        if slice.bits < 32 {
                            continue;
                        }
                        own.lost |= bit(&slice.root);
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
                    Effect::AbiCall { target, .. } => {
                        last = 0;
                        if let ControlTarget::Direct { address } = target {
                            calls.insert(*address);
                        }
                    }
                    Effect::Branch {
                        target: ControlTarget::Direct { address },
                        ..
                    } if tail_jumps.contains(&instruction.address) => {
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

/// Whether the function calls through a pointer it was given or loads from
/// a place that is itself no constant.
fn calls_computed_pointer(ir: &FunctionIr) -> bool {
    let options = BuildOptions {
        work_budget: WORK_BUDGET,
        call_results: true,
        ..BuildOptions::default()
    };
    ssa_build::build(ir, &options).is_ok_and(|build| {
        build.function.values.iter().any(|value| {
            matches!(&value.op, Op::Call(site)
                if matches!(site.target, Target::Indirect { value }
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
