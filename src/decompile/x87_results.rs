//! `long double` results the pseudocode of a System V function does not
//! show.
//!
//! System V AMD64 returns a `long double` in ST0 (psABI, "Returning of
//! Values"). The text has no way to print one, so a value the function
//! computes and leaves in ST0 when it returns would be missing from it
//! without a word. The builder observes ST0 at every System V return
//! (`ssa_build::exit_observations`); this pass reports a value it finds
//! there that the function defines, and then drops every such observation
//! so that the rest of the pipeline sees the returns as before.
//!
//! A value the function does not define is no result of its own: the
//! register's entry value (a function that keeps the stack balanced
//! leaves ST0 as it found it) or one a call left unknown. The rule errs
//! toward reporting: a value left in ST0 by a function that returns
//! nothing there is reported too, except what a callee left there when
//! the function made its own integer result for that return or returns
//! ST0 as it received it on some path.
//!
//! The x87 status word FNSTSW AX leaves in the integer return register is
//! no result either (`forget_returned_status`), under every convention: a
//! byte `setcc` wrote over it is returned alone (`narrow_status_returns`).

use crate::ir::{BinaryOp, Effect};
use crate::ssa::Variable;

use super::hir::{
    Function, IntrinsicDef, Issue, IssueKind, MAX_ISSUES, Op, RetLoc, Terminator, Value, ValueId,
    VarId,
};
use super::origin::Basis;

/// Report each return that ST0 reaches with a value the function computed,
/// and drop the observations of ST0 at the returns.
pub(super) fn report(function: &mut Function) {
    let mut found = Vec::new();
    // The register stack is empty when a function is entered (psABI
    // 3.2.1), so a function some of whose returns may leave ST0 as it
    // received it returns no `long double` at all.
    let entry_returned = function.blocks.iter().any(|block| match &block.term {
        Terminator::Return { values, .. } => values.iter().any(|&(loc, value)| {
            matches!(loc, RetLoc::Live(var) if function.var_name(var) == "st0")
                && reaches_entry(function, value)
        }),
        _ => false,
    });
    for block in &function.blocks {
        let Terminator::Return { values, .. } = &block.term else {
            continue;
        };
        let integer_made = values
            .iter()
            .any(|&(loc, value)| matches!(loc, RetLoc::Integer(_)) && made(function, value));
        for &(loc, value) in values {
            if let RetLoc::Live(var) = loc
                && function.var_name(var) == "st0"
                && defined(function, value, integer_made || entry_returned)
            {
                found.push(value);
            }
        }
    }
    for value in found {
        if function.issues.len() >= MAX_ISSUES {
            break;
        }
        let origin = function.value(value).origin;
        let address = function
            .origins
            .members(origin)
            .first()
            .and_then(|&insn| function.insns.get(insn as usize))
            .map(|insn| insn.address);
        let issue = Issue {
            kind: IssueKind::X87ReturnNotRendered,
            address,
        };
        if !function.issues.contains(&issue) {
            function.issues.push(issue);
        }
    }
    let st0: Vec<bool> = (0..function.vars.len())
        .map(|var| function.var_name(var as _) == "st0")
        .collect();
    for block in &mut function.blocks {
        if let Terminator::Return { values, .. } = &mut block.term {
            values.retain(|(loc, _)| {
                !matches!(loc, RetLoc::Live(var) if st0.get(usize::from(*var)) == Some(&true))
            });
        }
    }
}

/// Whether some path gives `value` the entry value of its register, through
/// joins.
fn reaches_entry(function: &Function, value: ValueId) -> bool {
    let mut seen = vec![false; function.values.len()];
    let mut pending = vec![value];
    while let Some(id) = pending.pop() {
        let Some(slot) = seen.get_mut(id as usize) else {
            continue;
        };
        if std::mem::replace(slot, true) {
            continue;
        }
        match &function.value(id).op {
            Op::LiveIn(_) => return true,
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            _ => {}
        }
    }
    false
}

/// Whether every path gives `value` a value the function computed: not
/// the entry value of a register, an unknown or what a call left, through
/// joins.
fn made(function: &Function, value: ValueId) -> bool {
    let mut seen = vec![false; function.values.len()];
    let mut pending = vec![value];
    while let Some(id) = pending.pop() {
        let Some(slot) = seen.get_mut(id as usize) else {
            return false;
        };
        if std::mem::replace(slot, true) {
            continue;
        }
        match &function.value(id).op {
            Op::LiveIn(_) | Op::Unknown { .. } | Op::CallResult { .. } => return false,
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            _ => {}
        }
    }
    true
}

/// Whether some path gives `value` a value the function computed: not the
/// entry value of a register or an unknown, through joins. With
/// `no_long_double` what a call left is not either: a callee leaves a value
/// in ST0 only when it returns a `long double`, which its caller then
/// hands on (`return g();`), and a function that returns in RAX, or that
/// may return ST0 as it received it, returns no `long double`.
fn defined(function: &Function, value: ValueId, no_long_double: bool) -> bool {
    let mut seen = vec![false; function.values.len()];
    let mut pending = vec![value];
    while let Some(id) = pending.pop() {
        let Some(slot) = seen.get_mut(id as usize) else {
            return true;
        };
        if std::mem::replace(slot, true) {
            continue;
        }
        match &function.value(id).op {
            Op::LiveIn(_) | Op::Unknown { .. } => {}
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            // What a callee left: a result handed on only where the
            // function made no integer result for this return.
            Op::CallResult { .. } if no_long_double => {}
            _ => return true,
        }
    }
    false
}

/// Replace by an unknown the x87 status word that FNSTSW AX left in the
/// integer return register at a return, also below a join only returns
/// read and under a narrower value written over its low bits (`setcc al`).
/// Compilers store the word there only to test its bits, so it is no
/// result a caller could use, and what the register then holds is as good
/// as unknown to the caller; the status updates that computed it are left
/// for `condense_status` to drop. Returns whether anything changed.
pub(super) fn forget_returned_status(function: &mut Function) -> bool {
    if !function.intrinsics.iter().any(|def| {
        matches!(def, IntrinsicDef::Effect { effect, .. } if matches!(effect.as_ref(), Effect::X87 { .. }))
    }) {
        return false;
    }
    if narrow_status_returns(function) {
        return true;
    }
    // Values read other than as what a return observes.
    let mut read = vec![false; function.values.len()];
    let mut mark = |id: ValueId| {
        if let Some(slot) = read.get_mut(id as usize) {
            *slot = true;
        }
    };
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            function.value(id).op.for_each_operand(&mut mark);
        }
        match &block.term {
            Terminator::Return { target, .. } => target.iter().copied().for_each(&mut mark),
            term => term.for_each_operand(&mut mark),
        }
    }
    let mut changed = false;
    for block in 0..function.blocks.len() {
        let Terminator::Return { values, .. } = &function.blocks[block].term else {
            continue;
        };
        let integer: Vec<(usize, VarId, ValueId)> = values
            .iter()
            .enumerate()
            .filter_map(|(slot, &(loc, value))| match loc {
                RetLoc::Integer(var) => Some((slot, var, value)),
                _ => None,
            })
            .collect();
        for (slot, var, value) in integer {
            let Some(new) = without_status(function, value, var, &read, 0) else {
                continue;
            };
            if let Terminator::Return { values, .. } = &mut function.blocks[block].term {
                values[slot].1 = new;
            }
            changed = true;
        }
    }
    if changed {
        function.recount();
    }
    changed
}

/// Return the low byte or word alone where every return of the function
/// shows a value written over the x87 status word FNSTSW AX left in the
/// integer return register (`setcc al` after a compare). The bits above it
/// are then status bits and what the register held before: no result a
/// caller could use, so the source returned the narrow value (`bool`,
/// `char`), which g++ and clang leave in AL with the rest unspecified.
/// Records the width in `Function::integer_result_bits`.
fn narrow_status_returns(function: &mut Function) -> bool {
    let mut found: Vec<(usize, usize, ValueId)> = Vec::new();
    let mut width = None;
    for (block, data) in function.blocks.iter().enumerate() {
        let Terminator::Return { values, .. } = &data.term else {
            continue;
        };
        for (slot, &(loc, value)) in values.iter().enumerate() {
            if !matches!(loc, RetLoc::Integer(_)) {
                continue;
            }
            let Op::Insert { lo: 0, into, v } = function.value(value).op else {
                return false;
            };
            let bits = function.value(v).bits;
            if !matches!(bits, 8 | 16)
                || width.is_some_and(|width| width != bits)
                || !over_status(function, into, bits, 0)
            {
                return false;
            }
            width = Some(bits);
            found.push((block, slot, v));
        }
    }
    let Some(width) = width else {
        return false;
    };
    for (block, slot, v) in found {
        if let Terminator::Return { values, .. } = &mut function.blocks[block].term {
            values[slot].1 = v;
        }
    }
    function.integer_result_bits = Some(width);
    function.recount();
    true
}

/// Whether the register value `id` holds the x87 status word in bits from
/// `above` up: FNSTSW AX wrote it at bit 0, under later writes of the low
/// bits only.
fn over_status(function: &Function, id: ValueId, above: u16, depth: u8) -> bool {
    if depth > 8 {
        return false;
    }
    match function.value(id).op {
        Op::Insert { lo: 0, v, .. }
            if status_word(function, v) && function.value(v).bits > above =>
        {
            true
        }
        Op::Insert { lo, into, v } if u16::from(lo) + function.value(v).bits <= above => {
            over_status(function, into, above, depth + 1)
        }
        _ => false,
    }
}

/// `value` of the register `var` with the x87 status word in it replaced
/// by an unknown, or `None` when it holds none. New values go right after
/// the one they replace; a join only returns read is changed in place.
fn without_status(
    function: &mut Function,
    value: ValueId,
    var: VarId,
    read: &[bool],
    depth: u8,
) -> Option<ValueId> {
    if depth > 8 {
        return None;
    }
    match function.value(value).op.clone() {
        Op::Insert { v, .. } if status_word(function, v) => {
            let origin = function.value(value).origin;
            let cause = function
                .origins
                .members(origin)
                .first()
                .copied()
                .unwrap_or_default();
            Some(place_after(
                function,
                value,
                Op::Unknown { var, cause },
                Basis::Unknown,
            ))
        }
        Op::Insert { lo, into, v } => {
            let into = without_status(function, into, var, read, depth + 1)?;
            let basis = function.value(value).basis;
            Some(place_after(
                function,
                value,
                Op::Insert { lo, into, v },
                basis,
            ))
        }
        Op::Phi { inputs, .. } if !read.get(value as usize).copied().unwrap_or(true) => {
            let mut inputs = inputs.to_vec();
            let mut changed = false;
            for (_, input) in &mut inputs {
                if let Some(new) = without_status(function, *input, var, read, depth + 1) {
                    *input = new;
                    changed = true;
                }
            }
            if !changed {
                return None;
            }
            if let Op::Phi { inputs: slot, .. } = &mut function.values[value as usize].op {
                *slot = inputs.into_boxed_slice();
            }
            Some(value)
        }
        _ => None,
    }
}

/// A new value with `op` and the width, class and origin of `like`, placed
/// in the block body right after `like`.
fn place_after(function: &mut Function, like: ValueId, op: Op, basis: Basis) -> ValueId {
    let old = function.value(like);
    let value = Value {
        op,
        bits: old.bits,
        class: old.class,
        origin: old.origin,
        basis,
        uses: 0,
        tainted: false,
        address: 0,
        for_effect: false,
        pinned: false,
        rule: None,
    };
    function.values.push(value);
    let id = (function.values.len() - 1) as ValueId;
    for block in &mut function.blocks {
        if let Some(at) = block.body.iter().position(|&body| body == like) {
            block.body.insert(at + 1, id);
            break;
        }
    }
    id
}

/// Whether `value` is bits of the x87 status word an x87 instruction left,
/// which FNSTSW AX copies into a register: the word, a part of it, or the
/// word masked with a constant (`and ax, 0x4500`).
fn status_word(function: &Function, value: ValueId) -> bool {
    let mut id = value;
    for _ in 0..8 {
        match function.value(id).op {
            Op::Result { of, index } => {
                let Op::Intrinsic { name, .. } = &function.value(of).op else {
                    return false;
                };
                let Some(IntrinsicDef::Effect { effect, writes, .. }) =
                    function.intrinsics.get(*name as usize)
                else {
                    return false;
                };
                return matches!(effect.as_ref(), Effect::X87 { .. })
                    && writes
                        .get(usize::from(index))
                        .and_then(|&var| function.vars.get(usize::from(var)))
                        .is_some_and(|var| {
                            matches!(&var.variable,
                                Variable::Register { root } if root.as_str() == "x87_status")
                        });
            }
            Op::Ext { v, .. } => id = v,
            // The register the word was stored into, read back.
            Op::Extract { lo, v } => match function.value(v).op {
                Op::Insert {
                    lo: at, v: part, ..
                } if at == lo && function.value(part).bits == function.value(id).bits => id = part,
                Op::Insert { .. } => return false,
                _ => id = v,
            },
            Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, left, right) => {
                id = match (&function.value(left).op, &function.value(right).op) {
                    (_, Op::Const(_)) => left,
                    (Op::Const(_), _) => right,
                    _ => return false,
                };
            }
            _ => return false,
        }
    }
    false
}
