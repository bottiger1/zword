//! Loads the machine code makes and nothing reads.
//!
//! A compiler drops an ordinary load whose value it does not need. One it
//! keeps is there for its effect: a `volatile` object (a device register
//! whose read acknowledges an interrupt, a lock word another thread writes)
//! or an atomic read with its result discarded. A text without the load
//! computes something else, so it stays a statement
//! (`Value::for_effect`, `Function::is_root`).
//!
//! The test runs on the function as built, before simplification: a load
//! some instruction reads there and simplification makes dead (a canary
//! comparison, a jump table entry, a value a store forwards) was made for
//! that reader. A load only a return can see is one of these too, since the
//! text shows it only when the function returns the register.
//!
//! No effect is claimed for
//! - a load from the function's own frame: restored registers, spilled
//!   values and the locals of an unoptimised build, which nothing else sees.
//!   A part of another function finds that frame through the frame pointer it
//!   is entered with;
//! - a load whose instruction computes with it (`test byte [rax], al`, the
//!   null check of a managed runtime): it writes no register with the
//!   loaded value;
//! - the load half of an atomic exchange, which the exchange shows;
//! - a register a call may receive as an argument, and what a partly
//!   recovered exit may hand on. AL holds the number of vector registers a
//!   variadic call is made with, which a compiler never loads from memory.
//!   The calls of this form name no vector register, so a load into one is
//!   not claimed in a function that calls, nor where it reaches a return.

use super::hir::{
    Arg, ArgLoc, Block, CallSite, Class, Function, Op, RetLoc, Target, Terminator, Value, ValueId,
};
use crate::ir::BinaryOp;
use crate::ssa::Variable;

/// Mark every load kept for its effect alone.
pub(super) fn mark(function: &mut Function) {
    if !function
        .values
        .iter()
        .any(|value| matches!(value.op, Op::Load { .. }))
    {
        return;
    }
    let read = read_values(function);
    let unread = |(slot, value): (usize, &Value)| {
        matches!(value.op, Op::Load { .. }) && value.class != Class::Mem && !read[slot]
    };
    if !function.values.iter().enumerate().any(unread) {
        return;
    }
    let computed_with = computed_with(function);
    let frame = frame_addresses(function);
    let handed_on = handed_on_vectors(function);
    let atomic: Vec<bool> = function
        .values
        .iter()
        .map(|value| {
            let members = function.origins.members(value.origin);
            members.iter().any(|&instruction| {
                function
                    .insns
                    .get(instruction as usize)
                    .is_some_and(|instruction| instruction.atomic)
            })
        })
        .collect();
    for (slot, value) in function.values.iter_mut().enumerate() {
        if let Op::Load { addr, .. } = value.op
            && value.class != Class::Mem
            && !read[slot]
            && !computed_with[slot]
            && !frame[addr as usize]
            && !atomic[slot]
            && !handed_on[slot]
        {
            value.for_effect = true;
        }
    }
}

/// The values an effect, a branch or a call's possible arguments are
/// computed from.
fn read_values(function: &Function) -> Vec<bool> {
    let mut read = vec![false; function.values.len()];
    let mut work: Vec<ValueId> = Vec::new();
    for block in &function.blocks {
        work.extend(
            block
                .phis
                .iter()
                .chain(&block.body)
                .copied()
                .filter(|&id| function.is_root(id)),
        );
        match &block.term {
            Terminator::Return { target, .. } => work.extend(*target),
            Terminator::TailCall { site, .. } => work.extend(site_reads(function, site)),
            term => term.for_each_operand(|id| work.push(id)),
        }
    }
    while let Some(id) = work.pop() {
        if !std::mem::replace(&mut read[id as usize], true) {
            let op = &function.value(id).op;
            if let Op::Call(site) = op {
                work.extend(site_reads(function, site));
            } else if !cleared(function, op) {
                op.for_each_operand(|operand| work.push(operand));
            }
        }
    }
    read
}

/// The values a call may read. RAX passes a variadic callee the count of
/// vector registers (System V) and no argument.
fn site_reads(function: &Function, site: &CallSite) -> Vec<ValueId> {
    let argument = |arg: &&Arg| {
        let ArgLoc::Register(var) = arg.loc;
        !function.vars.get(usize::from(var)).is_some_and(
            |var| matches!(&var.variable, Variable::Register { root } if root.as_str() == "rax"),
        )
    };
    let target = match site.target {
        Target::Indirect { value } => Some(value),
        _ => None,
    };
    let args = site.args.iter().filter(argument).map(|arg| arg.value);
    let memory = site.stack.iter().chain([&site.mem]).copied();
    target.into_iter().chain(args).chain(memory).collect()
}

/// Whether the operation is the same whatever its operand holds: `xor eax,
/// eax` and `sub eax, eax` set a register, and the flags, without reading it.
fn cleared(function: &Function, op: &Op) -> bool {
    match op {
        Op::Bin(BinaryOp::Xor | BinaryOp::Subtract, a, b)
        | Op::Flags {
            op: BinaryOp::Xor | BinaryOp::Subtract,
            a,
            b,
            prev: None,
            ..
        } => same(function, *a, *b),
        _ => false,
    }
}

/// Whether two operands of an instruction are one register, or one part of it.
fn same(function: &Function, a: ValueId, b: ValueId) -> bool {
    if a == b {
        return true;
    }
    match (&function.value(a).op, &function.value(b).op) {
        (Op::Extract { lo: x, v: a }, Op::Extract { lo: y, v: b }) if x == y => {
            same(function, *a, *b)
        }
        (Op::Ext { signed: x, v: a }, Op::Ext { signed: y, v: b }) if x == y => {
            same(function, *a, *b)
        }
        _ => false,
    }
}

/// The values moved into a vector register that a call or the function's
/// caller may take.
fn handed_on_vectors(function: &Function) -> Vec<bool> {
    let calls = function
        .values
        .iter()
        .any(|value| matches!(value.op, Op::Call(_)))
        || function
            .blocks
            .iter()
            .any(|block| matches!(block.term, Terminator::TailCall { .. }));
    // Earlier forms name no vector register at a return either.
    let named = |block: &Block| match &block.term {
        Terminator::Return { values, .. } => values
            .iter()
            .any(|(place, _)| matches!(place, RetLoc::Vector(_))),
        _ => true,
    };
    let mut work: Vec<ValueId> = Vec::new();
    if calls || !function.blocks.iter().all(named) {
        work.extend(
            (0..function.values.len() as ValueId).filter(|&id| function.value(id).bits == 128),
        );
    }
    for block in &function.blocks {
        if let Terminator::Return { values, .. } = &block.term {
            work.extend(
                values
                    .iter()
                    .filter(|(place, _)| matches!(place, RetLoc::Vector(_)))
                    .map(|&(_, id)| id),
            );
        }
    }
    let mut handed_on = vec![false; function.values.len()];
    while let Some(id) = work.pop() {
        if !std::mem::replace(&mut handed_on[id as usize], true) && moves(&function.value(id).op) {
            function
                .value(id)
                .op
                .for_each_operand(|operand| work.push(operand));
        }
    }
    handed_on
}

/// The values some operation other than a move, an extension, a partial
/// register write or a join takes. A join passes nothing on: the value of
/// another path may be what is computed with.
fn computed_with(function: &Function) -> Vec<bool> {
    let count = function.values.len();
    let mut computed = vec![false; count];
    let mut work: Vec<ValueId> = Vec::new();
    for value in &function.values {
        if let Op::Call(site) = &value.op {
            work.extend(site_reads(function, site));
        } else if !moves(&value.op) {
            value.op.for_each_operand(|operand| {
                if !cleared(function, &value.op) && !extends(function, value, operand) {
                    work.push(operand);
                }
            });
        }
    }
    while let Some(id) = work.pop() {
        if !std::mem::replace(&mut computed[id as usize], true)
            && !matches!(function.value(id).op, Op::Phi { .. })
            && moves(&function.value(id).op)
        {
            function
                .value(id)
                .op
                .for_each_operand(|operand| work.push(operand));
        }
    }
    computed
}

/// Whether `value` is a step of the extension its instruction makes of what
/// it loads: `movzx` is a mask, `movsx` an exclusive or and a subtraction.
fn extends(function: &Function, value: &Value, operand: ValueId) -> bool {
    let of_load = |id: ValueId| {
        let mut id = id;
        while let Op::Ext { v, .. } | Op::Bin(BinaryOp::Xor, v, _) = function.value(id).op {
            id = v;
        }
        matches!(function.value(id).op, Op::Load { .. })
            && function.value(id).origin == value.origin
    };
    match value.op {
        Op::Bin(BinaryOp::And | BinaryOp::Xor | BinaryOp::Subtract, v, constant) => {
            matches!(function.value(constant).op, Op::Const(_))
                && (operand == constant || of_load(v))
        }
        _ => false,
    }
}

fn moves(op: &Op) -> bool {
    matches!(
        op,
        Op::Phi { .. } | Op::Ext { .. } | Op::Extract { .. } | Op::Insert { .. }
    )
}

/// The values computed from the entry stack or frame pointer without memory.
pub(super) fn frame_addresses(function: &Function) -> Vec<bool> {
    let count = function.values.len();
    let mut frame = vec![false; count];
    for (slot, value) in function.values.iter().enumerate() {
        frame[slot] = matches!(value.op, Op::LiveIn(var)
        if function.vars.get(usize::from(var)).is_some_and(|var| {
            matches!(&var.variable, Variable::Register { root }
                    if matches!(root.as_str(), "rsp" | "rbp" | "esp" | "ebp" | "sp" | "x29"))
        }));
    }
    // A join can come before the value it takes from the end of a loop.
    let mut changed = true;
    while changed {
        changed = false;
        for (slot, value) in function.values.iter().enumerate() {
            if frame[slot] || !(matches!(value.op, Op::Bin(..)) || moves(&value.op)) {
                continue;
            }
            let mut found = false;
            value
                .op
                .for_each_operand(|operand| found |= frame[operand as usize]);
            if found {
                frame[slot] = true;
                changed = true;
            }
        }
    }
    frame
}

#[cfg(test)]
#[path = "unread_loads_tests.rs"]
mod tests;
