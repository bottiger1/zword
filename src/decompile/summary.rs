//! Local function summary: what one function's own body says about its
//! interface, with no knowledge of its callers or callees.
//!
//! A parameter is an argument location of the image's convention whose
//! entry value the function really uses. The return value is what reaches
//! the convention's return register at each return. A register is
//! preserved when the value at every return is the entry value itself;
//! only registers the body mentions are listed.
//! All of it is inference from one body: a parameter the function never
//! reads is not seen, and a register saved to the stack and restored is
//! not proven preserved until stack slots are tracked.

use serde::{Deserialize, Serialize};

use crate::ir::{BinaryOp, CallConvention};
use crate::ssa::Variable;

use super::calls::{
    CallTable, MAX_STACK_ARGUMENTS, argument_registers, entry_stack_offset, incoming_stack_base,
    stack_pointer,
};
use super::confidence::Confidence;
use super::emit::{printed_operands, terminator_operands};
use super::hir::{Function, Op, RetLoc, Terminator, ValueId, VarId};

pub const SUMMARY_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ParamPlace {
    Register(VarId),
    /// Bytes above the stack pointer at function entry.
    Stack {
        offset: u32,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Param {
    pub place: ParamPlace,
    /// The register's name, or `stack_<offset>`.
    pub name: String,
    /// `Medium` for a location the body uses; `Low` for one listed only
    /// because a later location is used.
    pub confidence: Confidence,
    /// The function's own symbols allow no parameter here, or its code reads
    /// the register only for the bits above an argument it writes: the header
    /// marks it `/*?*/`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub doubtful: bool,
}

/// Whether returns leave a value of the function's own making in the
/// return register.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Returns {
    /// Every return does.
    Value,
    /// Some returns do; the others leave the entry value or an unknown.
    Sometimes,
    /// No return does.
    Nothing,
    /// The function has no return.
    NoReturn,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FunctionSummary {
    pub schema: u32,
    pub entry: u64,
    /// The function's own name, when a table of the image names its entry.
    /// Set by the caller that has the name source; `summarize` sees only
    /// the body.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The convention the parameters and the return value assume.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convention: Option<CallConvention>,
    pub params: Vec<Param>,
    pub returns: Returns,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub return_register: Option<String>,
    /// Registers whose value at every return is their entry value.
    pub preserved: Vec<String>,
    /// Bytes the returns pop beyond the return address, when all agree.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack_pop_bytes: Option<u16>,
    pub return_count: u32,
    pub call_count: u32,
    pub tail_call_count: u32,
}

fn register(function: &Function, root: &str) -> Option<VarId> {
    function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root: name } if name == root))
        .map(|index| index as VarId)
}

/// Mark every value the function really reads: everything reached from
/// its stores, calls and other effects and from what its exits show.
///
/// A candidate argument list or an exit's observation only says a value
/// could be read; a recovered argument, an operand, a condition or a
/// returned value does read it. A join is read only when something reads
/// the join: a loop that merges an argument register's entry value with
/// what a call left in it, for the sake of a later call that shows no such
/// argument, does not read the register.
fn real_uses(function: &Function, calls: &CallTable) -> Vec<bool> {
    uses(function, calls, |_| None)
}

/// [`real_uses`], but not of the operand `kept` names for a value.
fn uses(
    function: &Function,
    calls: &CallTable,
    kept: impl Fn(ValueId) -> Option<ValueId>,
) -> Vec<bool> {
    let mut used = vec![false; function.values.len()];
    let mut work: Vec<ValueId> = Vec::new();
    let mark = |id: ValueId, used: &mut Vec<bool>, work: &mut Vec<ValueId>| {
        if let Some(slot) = used.get_mut(id as usize)
            && !std::mem::replace(slot, true)
        {
            work.push(id);
        }
    };
    let mut operands = Vec::new();
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in &block.body {
            if function.is_root(id) {
                mark(id, &mut used, &mut work);
            }
        }
        terminator_operands(function, calls, index as u32, &mut operands);
        for &operand in &operands {
            mark(operand, &mut used, &mut work);
        }
        if let Terminator::Return {
            target: Some(target),
            ..
        } = &block.term
        {
            mark(*target, &mut used, &mut work);
        }
    }
    while let Some(id) = work.pop() {
        let kept = kept(id);
        match &function.value(id).op {
            Op::Phi { inputs, .. } => {
                for &(_, input) in inputs.iter() {
                    mark(input, &mut used, &mut work);
                }
            }
            Op::Result { of, .. } | Op::CallResult { call: of, .. } => {
                mark(*of, &mut used, &mut work);
            }
            _ => {
                printed_operands(function, calls, id, &mut operands);
                for &operand in operands.iter().filter(|&&operand| Some(operand) != kept) {
                    mark(operand, &mut used, &mut work);
                }
            }
        }
    }
    used
}

/// `calls` without the arguments of `RecoveredCall::handed_on`, and
/// without what the function received among those of
/// `RecoveredCall::possible`.
fn without_handed_on(function: &Function, calls: &CallTable) -> CallTable {
    let mut calls = calls.clone();
    for call in &mut calls.calls {
        let numbers = call
            .args
            .iter()
            .rev()
            .take_while(|_| call.convention == Some(CallConvention::SysvAmd64))
            .take_while(|arg| arg.float.is_some())
            .count();
        let integers = call.args.len() - numbers;
        let [possible, last] = call.possible.map(usize::from);
        let handed_on: Vec<usize> = call
            .args
            .iter()
            .enumerate()
            .rev()
            .filter(|(_, arg)| arg.float.is_none())
            .map(|(index, _)| index)
            .take(call.handed_on)
            .collect();
        let mut index = 0;
        call.args.retain(|arg| {
            let at = index;
            index += 1;
            let possible =
                (integers - possible..integers).contains(&at) || at + last >= integers + numbers;
            !handed_on.contains(&at)
                && (!possible || !matches!(function.value(arg.value).op, Op::LiveIn(_)))
        });
    }
    calls
}

/// [`real_uses`] without those a value left over in a register has too: a
/// call that is handed it unchanged or through a join, and a write of the
/// register's low byte or word (`mov r8b, 1`), which keeps the bits above.
/// Microsoft x64 leaves nothing in a position's other register, so what the
/// function computes with otherwise is a parameter.
fn computed_uses(function: &Function, calls: &CallTable) -> Vec<bool> {
    let mut calls = calls.clone();
    for call in &mut calls.calls {
        call.args
            .retain(|arg| !matches!(function.value(arg.value).op, Op::LiveIn(_) | Op::Phi { .. }));
    }
    uses(function, &calls, |id| match function.value(id).op {
        Op::Insert { lo: 0, into, .. } => Some(into),
        Op::Bin(BinaryOp::And, a, b) => [(a, b), (b, a)].into_iter().find_map(|(kept, mask)| {
            matches!(function.value(mask).op, Op::Const(mask)
                if matches!(mask.get() as u64, 0xffff_ffff_ffff_ff00 | 0xffff_ffff_ffff_0000))
            .then_some(kept)
        }),
        _ => None,
    })
}

/// Summarise a simplified function under the convention of its image.
///
/// With `float_parameters` (semantic row 74) a Microsoft x64 function's
/// parameter at a position is its XMM register when the body reads that
/// register's entry value and not the integer register's: the convention
/// passes the argument of a position in one of the two.
pub fn summarize(
    function: &Function,
    calls: &CallTable,
    convention: Option<CallConvention>,
    float_parameters: bool,
) -> FunctionSummary {
    // Registers only handed on to a variadic callee, which may take none of
    // them, are no evidence of a parameter.
    let kept = calls
        .calls
        .iter()
        .any(|call| call.handed_on != 0 || call.possible != [0, 0])
        .then(|| without_handed_on(function, calls));
    // What the text names, the arguments only possible included: no evidence
    // of a parameter, but it says which register of a position is meant.
    let named = kept.as_ref().map(|_| real_uses(function, calls));
    let mut used = real_uses(function, kept.as_ref().unwrap_or(calls));
    let live_in = |var: VarId| {
        function
            .values
            .iter()
            .position(|value| matches!(value.op, Op::LiveIn(same) if same == var))
    };
    // A Microsoft x64 variadic function's spills for `va_start` are no
    // reads of a parameter: a register used only by them is not declared.
    if convention == Some(CallConvention::MicrosoftX64)
        && let Some(sp) =
            stack_pointer(CallConvention::MicrosoftX64).and_then(|root| register(function, root))
    {
        let mut may_read = |site: &super::hir::CallSite, at, root: &str| {
            super::home_space::call_may_read(calls, site, at, root)
        };
        let variadic = super::home_space::variadic_spills(function, sp, &mut may_read);
        for root in &variadic.registers {
            let Some(entry) = register(function, root).and_then(live_in) else {
                continue;
            };
            let entry = entry as ValueId;
            let other =
                super::home_space::computed_with(function, entry, &variadic.stores, &mut may_read);
            if !other && let Some(flag) = used.get_mut(entry as usize) {
                *flag = false;
            }
        }
    }
    let mut params = Vec::new();
    if let Some(convention) = convention {
        let registers = argument_registers(convention);
        let read: Vec<Option<(VarId, bool)>> = registers
            .iter()
            .map(|root| {
                let var = register(function, root)?;
                Some((var, live_in(var).is_some_and(|value| used[value])))
            })
            .collect();
        let count = read
            .iter()
            .rposition(|entry| entry.is_some_and(|(_, used)| used))
            .map_or(0, |last| last + 1);
        // Where the body reads both registers of a position, only one of them
        // passed the parameter.
        let computed = (float_parameters
            && convention == CallConvention::MicrosoftX64
            && super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
                .iter()
                .zip(&read)
                .any(|(root, integer)| {
                    integer.is_some_and(|(_, used)| used)
                        && register(function, root)
                            .and_then(live_in)
                            .is_some_and(|value| used[value])
                }))
        .then(|| computed_uses(function, calls));
        let computed = |var: VarId| {
            computed
                .as_ref()
                .zip(live_in(var))
                .is_some_and(|(computed, value)| computed[value])
        };
        // The XMM register of each position whose entry value the body
        // reads while it does not read the integer register's, or reads that
        // one only as what the caller left there.
        let floats: Vec<Option<VarId>> =
            if float_parameters && convention == CallConvention::MicrosoftX64 {
                super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
                    .iter()
                    .enumerate()
                    .map(|(index, root)| {
                        let var = register(function, root)?;
                        let integer =
                            read.get(index)
                                .copied()
                                .flatten()
                                .is_some_and(|(integer, used)| {
                                    used && (computed(integer) || !computed(var))
                                });
                        (!integer && live_in(var).is_some_and(|value| used[value])).then_some(var)
                    })
                    .collect()
            } else {
                Vec::new()
            };
        let count = count.max(
            floats
                .iter()
                .rposition(Option::is_some)
                .map_or(0, |last| last + 1),
        );
        for (index, root) in registers.iter().enumerate().take(count) {
            if let Some(var) = floats.get(index).copied().flatten() {
                params.push(Param {
                    place: ParamPlace::Register(var),
                    name: function.var_name(var),
                    confidence: Confidence::Medium,
                    doubtful: false,
                });
                continue;
            }
            // Neither register of the position is read and a later one is:
            // the text may still name the XMM register, and only that.
            if float_parameters
                && convention == CallConvention::MicrosoftX64
                && let Some(named) = &named
                && !read[index].is_some_and(|(var, used)| {
                    used || live_in(var).is_some_and(|value| named[value])
                })
                && let Some(var) = super::ssa_build::MICROSOFT_X64_FLOAT_ARGUMENTS
                    .get(index)
                    .and_then(|root| register(function, root))
                && live_in(var).is_some_and(|value| named[value])
            {
                params.push(Param {
                    place: ParamPlace::Register(var),
                    name: function.var_name(var),
                    confidence: Confidence::Low,
                    doubtful: false,
                });
                continue;
            }
            let (var, confidence) = match read[index] {
                Some((var, true)) => (Some(var), Confidence::Medium),
                Some((var, false)) => (Some(var), Confidence::Low),
                None => (None, Confidence::Low),
            };
            params.push(Param {
                // A register the body never mentions has no variable; the
                // gap is still a parameter position.
                place: ParamPlace::Register(var.unwrap_or(VarId::MAX)),
                name: (*root).to_owned(),
                confidence,
                doubtful: false,
            });
        }
        // Stack parameters: slots above the incoming base that the body
        // loads and never stores. They follow a full set of register
        // parameters, which the heuristic adds at low confidence.
        if let (Some(base), Some(sp)) = (
            incoming_stack_base(convention),
            stack_pointer(convention).and_then(|root| register(function, root)),
        ) {
            let mut loaded = vec![false; MAX_STACK_ARGUMENTS];
            let mut stored = vec![false; MAX_STACK_ARGUMENTS];
            let word = super::calls::stack_argument_slot_bytes(convention);
            let slot = |address: ValueId| {
                let relative = entry_stack_offset(function, address, sp)?.checked_sub(base)?;
                (relative >= 0
                    && relative % word == 0
                    && (relative / word) < MAX_STACK_ARGUMENTS as i64)
                    .then_some((relative / word) as usize)
            };
            for value in &function.values {
                match &value.op {
                    Op::Load { addr, .. } => {
                        if let Some(index) = slot(*addr) {
                            loaded[index] = true;
                        }
                    }
                    Op::Store { addr, .. } => {
                        if let Some(index) = slot(*addr) {
                            stored[index] = true;
                        }
                    }
                    _ => {}
                }
            }
            let stack = (0..MAX_STACK_ARGUMENTS)
                .rposition(|index| loaded[index] && !stored[index])
                .map_or(0, |last| last + 1);
            if stack > 0 {
                for (index, root) in registers.iter().enumerate().skip(params.len()) {
                    params.push(Param {
                        place: ParamPlace::Register(read[index].map_or(VarId::MAX, |(var, _)| var)),
                        name: (*root).to_owned(),
                        confidence: Confidence::Low,
                        doubtful: false,
                    });
                }
                for index in 0..stack {
                    let offset = (base + word * index as i64) as u32;
                    params.push(Param {
                        place: ParamPlace::Stack { offset },
                        name: format!("stack_{offset:x}"),
                        confidence: Confidence::Low,
                        doubtful: false,
                    });
                }
            }
        }
        // System V: XMM0 up to the last XMM argument register whose entry
        // value the body reads, after every other parameter. The convention
        // assigns the floating-point registers in order, so each one before
        // it is a parameter too; their interleaving with the integer
        // parameters is not known.
        if float_parameters && convention == CallConvention::SysvAmd64 {
            let floats: Vec<Option<(VarId, bool)>> = super::ssa_build::SYSV_FLOAT_ARGUMENTS
                .iter()
                .map(|root| {
                    let var = register(function, root)?;
                    Some((var, live_in(var).is_some_and(|value| used[value])))
                })
                .collect();
            let count = floats
                .iter()
                .rposition(|entry| entry.is_some_and(|(_, used)| used))
                .map_or(0, |last| last + 1);
            for (index, root) in super::ssa_build::SYSV_FLOAT_ARGUMENTS
                .iter()
                .enumerate()
                .take(count)
            {
                let (var, confidence) = match floats[index] {
                    Some((var, true)) => (var, Confidence::Medium),
                    Some((var, false)) => (var, Confidence::Low),
                    None => (VarId::MAX, Confidence::Low),
                };
                params.push(Param {
                    place: ParamPlace::Register(var),
                    name: (*root).to_owned(),
                    confidence,
                    doubtful: false,
                });
            }
        }
    }

    let mut return_count = 0u32;
    let mut tail_call_count = 0u32;
    let mut with_value = 0u32;
    let mut return_register = None;
    let mut pops: Option<Option<u16>> = None;
    let mut preserved: Option<Vec<VarId>> = None;
    for block in &function.blocks {
        let values = match &block.term {
            Terminator::Return {
                values,
                stack_pop_bytes,
                ..
            } => {
                return_count += 1;
                pops = Some(match pops {
                    None => Some(*stack_pop_bytes),
                    Some(Some(known)) if known == *stack_pop_bytes => Some(known),
                    Some(_) => None,
                });
                if let Some((RetLoc::Vector(var), _)) = super::emit::returned_at(function, values) {
                    // The return shows XMM0's value.
                    return_register = Some(function.var_name(var));
                    with_value += 1;
                } else if let Some(&(RetLoc::Integer(var), value)) = values
                    .iter()
                    .find(|(loc, _)| matches!(loc, RetLoc::Integer(_)))
                {
                    return_register = Some(function.var_name(var));
                    if returned_value(function, var, value) {
                        with_value += 1;
                    }
                }
                values
            }
            Terminator::TailCall { values, .. } => {
                tail_call_count += 1;
                values
            }
            _ => continue,
        };
        let here: Vec<VarId> = values
            .iter()
            .filter_map(|&(loc, value)| match loc {
                RetLoc::Preserved(var)
                    if matches!(function.value(value).op, Op::LiveIn(same) if same == var) =>
                {
                    Some(var)
                }
                _ => None,
            })
            .collect();
        preserved = Some(match preserved {
            None => here,
            Some(known) => known.into_iter().filter(|var| here.contains(var)).collect(),
        });
    }
    let returns = if return_count == 0 {
        Returns::NoReturn
    } else if with_value == return_count {
        Returns::Value
    } else if with_value == 0 {
        Returns::Nothing
    } else {
        Returns::Sometimes
    };
    let call_count = calls.calls.iter().filter(|call| !call.tail).count() as u32;
    // A tail-called function's result is this function's result, so a
    // function whose only exits are tail calls returns what they return.
    let returns = match (returns, tail_call_count) {
        (Returns::NoReturn, 1..) => Returns::Sometimes,
        (returns, _) => returns,
    };
    FunctionSummary {
        schema: SUMMARY_SCHEMA_VERSION,
        entry: function.entry,
        name: None,
        convention,
        params,
        returns,
        return_register,
        preserved: preserved
            .unwrap_or_default()
            .into_iter()
            .map(|var| function.var_name(var))
            .collect(),
        stack_pop_bytes: pops.flatten(),
        return_count,
        call_count,
        tail_call_count,
    }
}

/// Mark the parameters of a System V x86-64 function in registers past the
/// most its own symbols allow (`CalleeSource::declared_arguments`; none where
/// its code reads such a register: `calls::own_arguments`). Such a register
/// is listed because it holds, on some path, what the caller left where a
/// later call may take an argument, and the text may name it. A function with
/// stack parameters keeps its list as it is.
pub(super) fn doubt_parameters(
    summary: &mut FunctionSummary,
    own: super::calls::DeclaredArguments,
) {
    if summary.convention != Some(CallConvention::SysvAmd64)
        || (summary.params.iter()).any(|param| matches!(param.place, ParamPlace::Stack { .. }))
    {
        return;
    }
    let integers = argument_registers(CallConvention::SysvAmd64);
    let numbers = &super::ssa_build::SYSV_FLOAT_ARGUMENTS;
    for param in &mut summary.params {
        let past = |registers: &[&str], most: Option<u8>| {
            (registers.iter().position(|root| *root == param.name))
                .zip(most)
                .is_some_and(|(at, most)| at >= most.into())
        };
        param.doubtful = past(integers, own.most) || past(numbers, own.floats_most);
    }
}

/// Mark the last parameters of a Microsoft x64 function whose registers it
/// reads only for the bits above a byte or word it writes and hands to a call:
/// `mov dl, 1` for a `bool` argument leaves what the caller had in RDX above
/// it. MSVC does not write a register so to change a value it keeps (it masks
/// the whole register, or goes through memory), which is evidence and no
/// proof: the text shows the bits, and the parameter may be one. A parameter
/// before one that is read otherwise is one by its position.
/// So is the first of a `method`, a function named after its vtable slot: its
/// `this`.
pub(super) fn doubt_kept_bits(summary: &mut FunctionSummary, function: &Function, method: bool) {
    if summary.convention != Some(CallConvention::MicrosoftX64) {
        return;
    }
    let sites = (function.values.iter())
        .filter_map(|value| match &value.op {
            Op::Call(site) => Some(&**site),
            _ => None,
        })
        .chain(
            function
                .blocks
                .iter()
                .filter_map(|block| match &block.term {
                    Terminator::TailCall { site, .. } => Some(&**site),
                    _ => None,
                }),
        );
    // How many times a call takes each value as an argument.
    let mut handed = vec![0u32; function.values.len()];
    for site in sites.filter(|site| site.convention == Some(CallConvention::MicrosoftX64)) {
        for arg in &site.args {
            if let Some(count) = handed.get_mut(arg.value as usize) {
                *count += 1;
            }
        }
    }
    // How many times each value is only the bits above such an argument.
    let mut above = vec![0u32; function.values.len()];
    for (value, &handed) in function.values.iter().zip(&handed) {
        if let Op::Insert { lo: 0, into, v } = value.op
            && value.uses != 0
            && value.uses == handed
            && function.value(v).bits <= 16
        {
            above[into as usize] += 1;
        }
    }
    let kept_only = |register: VarId| {
        let mut entries = function
            .values
            .iter()
            .zip(&above)
            .filter(|(value, _)| {
                value.uses != 0 && matches!(value.op, Op::LiveIn(var) if var == register)
            })
            .peekable();
        entries.peek().is_some() && entries.all(|(value, &above)| value.uses == above)
    };
    for param in summary.params.iter_mut().rev() {
        match param.place {
            ParamPlace::Register(register)
                if kept_only(register) && !(method && param.name == "rcx") =>
            {
                param.doubtful = true;
            }
            _ => break,
        }
    }
}

/// List the integer parameters a System V x86-64 function's own symbols
/// say it takes (`CalleeSource::declared_arguments`) where its body uses
/// fewer: a caller passes them all the same.
pub fn declare_parameters(summary: &mut FunctionSummary, function: &Function, least: usize) {
    if summary.convention != Some(CallConvention::SysvAmd64) {
        return;
    }
    let registers = argument_registers(CallConvention::SysvAmd64);
    let number = |param: &Param| match param.place {
        ParamPlace::Register(_) => !registers.contains(&param.name.as_str()),
        ParamPlace::Stack { .. } => false,
    };
    // The integer parameters lead, then the stack's; numbers come last.
    let listed = summary
        .params
        .iter()
        .take_while(|param| !number(param))
        .count();
    let Some(base) = incoming_stack_base(CallConvention::SysvAmd64) else {
        return;
    };
    let word = super::calls::stack_argument_slot_bytes(CallConvention::SysvAmd64);
    let missing = (listed..least.min(registers.len() + MAX_STACK_ARGUMENTS)).map(|index| {
        let Some(root) = registers.get(index) else {
            let offset = (base + word * (index - registers.len()) as i64) as u32;
            return Param {
                place: ParamPlace::Stack { offset },
                name: format!("stack_{offset:x}"),
                confidence: Confidence::Low,
                doubtful: false,
            };
        };
        Param {
            place: ParamPlace::Register(register(function, root).unwrap_or(VarId::MAX)),
            name: (*root).to_owned(),
            confidence: Confidence::Low,
            doubtful: false,
        }
    });
    let missing: Vec<Param> = missing.collect();
    summary.params.splice(listed..listed, missing);
}

/// Whether the value reaching the return register at a return is one the
/// function produced on every path: not the register's own entry value,
/// not an unbound result, and not a join that some path reaches with either. A
/// function that leaves the register alone on one path does not return a
/// value a caller could use. Nor is the entry stack pointer one that a
/// Microsoft prologue left in RAX
/// (`callee_effects::prologue_copy_returned`).
pub fn returned_value(function: &Function, var: VarId, value: ValueId) -> bool {
    let mut seen: Vec<ValueId> = Vec::new();
    let mut work = vec![(value, 0u8)];
    while let Some((id, depth)) = work.pop() {
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        match &function.value(id).op {
            // An explicit DIT read after a clobber still produces a return
            // value. Its operand is unknown rather than an untouched result
            // register, so the printer keeps it visible.
            Op::Unknown { var: source, .. }
                if matches!(
                    &function.vars[usize::from(*source)].variable,
                    Variable::Register { root } if root == "dit"
                ) => {}
            Op::Unknown { .. } => return false,
            Op::LiveIn(same) if *same == var => return false,
            Op::LiveIn(same)
                if function.prologue_copy_returned && function.var_name(*same) == "rsp" =>
            {
                return false;
            }
            Op::Phi { inputs, .. } if depth < 8 && seen.len() < 64 => {
                work.extend(inputs.iter().map(|&(_, input)| (input, depth + 1)));
            }
            _ => {}
        }
    }
    true
}
