//! Parameters of which only the low 32 bits matter.
//!
//! `lea eax, [rdx+r8*8]` adds whole registers and keeps 32 bits of the sum,
//! as compilers write it for `int` parameters, and a call may be handed the
//! whole register an `int` came in. The text of such a function showed
//! `uint64_t rdx` although no bit above the low 32 reaches anything.
//!
//! [`find`] asks the demand of every bit (`condense_demand`) of what the text
//! shows. An argument needs its low 32 bits where the callee is a function of
//! the image proven to use no more (`CalleeSource::low_arguments`), and all of
//! it anywhere else. A parameter of which neither the function nor such a
//! callee needs a bit from 16 to 31 stays as it is, for it may as well be
//! shorter, and so does one the function's symbol says is a pointer.
//!
//! Of the operations on whole registers a compiler uses only `lea` for a
//! result of 32 bits. A subtraction of another variable, a bit operation or a
//! larger shift of the whole register says that it holds more, whatever is
//! kept of the result: `(int)(end - p)` keeps the low half of two pointers.
//! Such a register is not narrowed.

use std::{cell::RefCell, collections::HashMap};

use super::calls::{
    ArgPlace, CallTable, CalleeSource, POINTER_ARGUMENTS_SHIFT, RecoveredCall, Source,
    WORD_ARGUMENTS_SHIFT,
};
use super::condense_demand;
use super::hir::{BlockId, CallSite, Class, Function, Op, Target, Terminator, ValueId, VarId};
use crate::ir::{BinaryOp, CallConvention};
use crate::ssa::Variable;

/// The registers of `convention` of whose entry value the text needs some
/// bit from 16 to 31 and none above.
pub(super) fn find(
    function: &Function,
    calls: &CallTable,
    callees: &dyn CalleeSource,
    convention: CallConvention,
) -> Vec<VarId> {
    if !matches!(
        convention,
        CallConvention::MicrosoftX64 | CallConvention::SysvAmd64
    ) {
        return Vec::new();
    }
    let registers = super::calls::argument_registers(convention);
    let position = |var: VarId| match &function.vars.get(usize::from(var))?.variable {
        Variable::Register { root } => registers.iter().position(|name| name == root),
        _ => None,
    };
    let entry = |id: ValueId| {
        let value = function.value(id);
        match value.op {
            Op::LiveIn(var) if value.class == Class::Int && value.bits == 64 => {
                position(var).map(|_| var)
            }
            _ => None,
        }
    };
    let own = callees.low_arguments(function.entry, convention) >> POINTER_ARGUMENTS_SHIFT;
    let candidates: Vec<(ValueId, VarId)> = (0..function.values.len() as ValueId)
        .filter_map(|id| Some((id, entry(id)?)))
        .filter(|&(_, var)| position(var).is_some_and(|at| own & 1 << at == 0))
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let mut whole = condense_demand::unlisted_results(function);
    // What a landing pad starts with.
    for block in &function.blocks {
        for &id in &block.body {
            if let Op::Call(site) = &function.value(id).op {
                whole.extend(site.preserved.iter().map(|arg| arg.value));
            }
        }
        if let Terminator::TailCall { site, .. } = &block.term {
            whole.extend(site.preserved.iter().map(|arg| arg.value));
        }
    }
    let known: RefCell<HashMap<u64, u32>> = RefCell::default();
    let answer = |address: u64| {
        *known
            .borrow_mut()
            .entry(address)
            .or_insert_with(|| callees.low_arguments(address, convention))
    };
    // The bits of each value that matter: of an argument the callee is proven
    // to use 32 bits of at most, those, or with `shown` none unless it uses
    // one of the bits 16 to 31.
    let demand = |shown: bool| {
        // What a call reads: all it may be given where the list is not known.
        let given = |site: &CallSite, call: Option<&RecoveredCall>, out: &mut Vec<_>| {
            if let Target::Indirect { value } = site.target {
                out.push(all(value));
            }
            let direct = match site.target {
                Target::Direct { address } if site.convention == Some(convention) => Some(address),
                _ => None,
            };
            let Some(call) = call.filter(|call| listed(call)) else {
                out.extend(site.args.iter().map(|arg| all(arg.value)));
                out.extend(site.stack.iter().copied().map(all));
                out.extend(
                    call.iter()
                        .flat_map(|call| &call.args)
                        .map(|arg| all(arg.value)),
                );
                return;
            };
            for arg in &call.args {
                let (low, word) = match (arg.place, direct) {
                    (ArgPlace::Register(to), Some(address)) if arg.float.is_none() => position(to)
                        .map_or((false, false), |to| {
                            let answer = answer(address) >> to;
                            (answer & 1 != 0, answer >> WORD_ARGUMENTS_SHIFT & 1 != 0)
                        }),
                    _ => (false, false),
                };
                let bits = match (low, shown && !word) {
                    (true, true) => 0,
                    (true, false) => u128::from(u32::MAX),
                    (false, _) => u128::MAX,
                };
                out.push((arg.value, bits));
            }
            out.extend(call.beside().map(|arg| all(arg.value)));
        };
        condense_demand::demands_where(
            function,
            &whole,
            &[],
            &|id, out| {
                let Op::Call(site) = &function.value(id).op else {
                    return false;
                };
                given(site, calls.of_value(id), out);
                true
            },
            &|block: BlockId, out| {
                match &function.blocks[block as usize].term {
                    Terminator::Return { .. } => {
                        let mut operands = Vec::new();
                        super::emit::terminator_operands(function, calls, block, &mut operands);
                        out.extend(operands.into_iter().map(all));
                    }
                    Terminator::TailCall { site, .. } => given(site, calls.of_block(block), out),
                    _ => return false,
                }
                true
            },
        )
    };
    let of = |demand: &[u128], var: VarId| {
        candidates
            .iter()
            .filter(|&&(_, other)| other == var)
            .fold(0, |bits, &(id, _)| bits | demand[id as usize])
    };
    let Some(needed) = demand(false) else {
        return Vec::new();
    };
    let mut found: Vec<VarId> = candidates.iter().map(|&(_, var)| var).collect();
    found.sort_unstable();
    found.dedup();
    found.retain(|&var| (0x1_0000..=u128::from(u32::MAX)).contains(&of(&needed, var)));
    // One instruction adds and scales whole registers for a sum of 32 bits;
    // any other operation on a whole one says that it holds more than an
    // `int`, whatever is kept of the result.
    for value in &function.values {
        let Op::Bin(op, a, b) = value.op else {
            continue;
        };
        if value.bits == 64 && !of_an_address(op, constant(function, a), constant(function, b)) {
            found.retain(|&var| {
                !candidates
                    .iter()
                    .any(|&(id, of)| of == var && (id == a || id == b))
            });
        }
    }
    // A parameter only handed on may be shorter than 32 bits: its uses here
    // or there have to show that it is not.
    if !found.is_empty() {
        let Some(used) = demand(true) else {
            return Vec::new();
        };
        found.retain(|&var| of(&used, var) >= 0x1_0000);
    }
    found
}

/// Whether `lea` computes `op` of two registers or of one and a constant.
fn of_an_address(op: BinaryOp, a: Option<u128>, b: Option<u128>) -> bool {
    match op {
        BinaryOp::Add => true,
        BinaryOp::Subtract => b.is_some(),
        BinaryOp::Multiply => a.or(b).is_some_and(|by| by <= 9),
        BinaryOp::ShiftLeft => b.is_some_and(|by| by <= 3),
        _ => false,
    }
}

fn constant(function: &Function, id: ValueId) -> Option<u128> {
    match function.value(id).op {
        Op::Const(value) => Some(value.get()),
        _ => None,
    }
}

/// `value`, every bit of which matters.
fn all(value: ValueId) -> (ValueId, u128) {
    (value, u128::MAX)
}

/// Whether the text lists all `call` may take.
fn listed(call: &RecoveredCall) -> bool {
    !(call.hide_arguments
        || call.incomplete_arguments
        || call.stale_stack
        || call.integer_unshown
        || call.undecided_positions != 0
        || matches!(call.arity, Source::Unknown | Source::AbiDefault)
        || call.arity == Source::Heuristic && call.args.is_empty() && !call.takes_nothing)
}
