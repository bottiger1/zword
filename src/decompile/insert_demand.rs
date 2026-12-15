//! Partial writes over an entry value no reader observes.
//!
//! Code that writes only the low part of a callee-saved register and reads
//! only that part again, `xor r13b, r13b` or `setne bl` with only R13B or
//! BL compared, stored or returned afterwards, keeps the caller's other
//! bits in the register. The text showed them as such,
//! `v1 = (r13 & 0xffffffffffffff00) | 1;`, and so read a register the
//! function never received as an argument, although no bit of it reaches
//! anything the function computes, stores, compares, returns or passes on.
//!
//! This pass takes the bits every value's readers demand
//! (`condense_demand::demands`: from nothing demanded, only growing, and
//! no answer where it does not settle) and writes each field written at
//! bit 0 over a value that carries entry bits, `Insert { lo: 0, into, v }`,
//! as `v` zero-extended where no bit outside the field is demanded. No
//! reader can tell the two apart, so nothing is assumed and the text
//! states nothing. Exits (the registers a return or tail call leaves,
//! callee-saved ones included), call and intrinsic operands, stores, whole
//! comparisons, addresses and every operation the demand does not know
//! demand their values whole, and so do the registers a landing pad starts
//! with (`CallSite::preserved`): a merge any of them reads whole stays.
//! The state an indirect jump lists for a continuation outside the
//! function is read whole too, unless the jump is a table dispatch that
//! `switch::recover` shows to be a switch (a selector a guard bounds, read
//! directly, every value of which decodes to one of the jump's
//! destinations): control does not leave the function there.
//! Where a return does not list XMM0, the register may still hold the
//! result there, so every value as wide as XMM0 is observed whole too.

use super::condense_demand;
use super::hir::{BlockId, Class, Function, Op, Terminator, ValueId};
use super::simplify;
use crate::ir::CallConvention;
use crate::jump_table::JumpTableEvidence;

fn mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

/// Whether `id` carries bits of an entry value: an entry value itself, or
/// a join or partial write over one.
fn carries_entry(function: &Function, id: ValueId) -> bool {
    let mut seen = vec![false; function.values.len()];
    let mut stack = vec![id];
    while let Some(id) = stack.pop() {
        let Some(flag) = seen.get_mut(id as usize) else {
            continue;
        };
        if std::mem::replace(flag, true) {
            continue;
        }
        match &function.values[id as usize].op {
            Op::LiveIn(_) => return true,
            Op::Phi { inputs, .. } => stack.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Insert { into, .. } => stack.push(*into),
            _ => {}
        }
    }
    false
}

/// Write as its field zero-extended every partial write over a value that
/// carries entry bits where no bit outside the field is demanded. Whether
/// any changed.
pub fn run(
    function: &mut Function,
    jump_tables: &[(u64, JumpTableEvidence)],
    convention: Option<CallConvention>,
) -> bool {
    let count = function.values.len();
    // What a landing pad starts with is observed whole, though no
    // operand names it.
    let mut whole = Vec::new();
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            if let Some(Op::Call(site)) = function.values.get(id as usize).map(|value| &value.op) {
                whole.extend(site.preserved.iter().map(|arg| arg.value));
            }
        }
        if let Terminator::TailCall { site, .. } = &block.term {
            whole.extend(site.preserved.iter().map(|arg| arg.value));
        }
    }
    // XMM0 at a return that does not list it.
    whole.extend(condense_demand::unlisted_results(function));
    let candidates: Vec<ValueId> = (0..count as ValueId)
        .filter(|&id| {
            let value = &function.values[id as usize];
            match value.op {
                Op::Insert { lo: 0, into, v } => {
                    value.class == Class::Int
                        && value.uses > 0
                        && function.values[v as usize].bits < value.bits
                        && carries_entry(function, into)
                }
                _ => false,
            }
        })
        .collect();
    if candidates.is_empty() {
        return false;
    }
    // A table dispatch shown to be a switch on a guard-bounded selector
    // read directly (never reloaded), every value of which decodes to one
    // of its destinations: its state goes nowhere but those blocks.
    let switched: Vec<BlockId> = super::switch::recover(function, jump_tables, false, convention)
        .into_keys()
        .collect();
    let Some(demand) = condense_demand::demands(function, &whole, &switched) else {
        return false;
    };
    let mut changed = false;
    for id in candidates {
        let Op::Insert { into, v, .. } = function.values[id as usize].op else {
            continue;
        };
        let field = mask(function.values[v as usize].bits);
        if demand[id as usize] & !field != 0 {
            continue;
        }
        function.values[id as usize].op = Op::Ext { signed: false, v };
        let into = &mut function.values[into as usize];
        into.uses = into.uses.saturating_sub(1);
        changed = true;
    }
    changed
}

/// [`run`], then simplification again where it changed anything, so the
/// joins and entry values it leaves unread fold away.
pub fn run_and_simplify(
    function: &mut Function,
    jump_tables: &[(u64, JumpTableEvidence)],
    convention: Option<CallConvention>,
    options: &simplify::Options,
    mut stats: simplify::Stats,
) -> simplify::Stats {
    if stats.limit.is_some() || !run(function, jump_tables, convention) {
        return stats;
    }
    let again = simplify::run(
        function,
        &simplify::Options {
            work_budget: options.work_budget.saturating_sub(stats.work),
            ..options.clone()
        },
    );
    stats.values_after = again.values_after;
    stats.placed_after = again.placed_after;
    stats.rounds += again.rounds;
    stats.rewrites += again.rewrites;
    stats.forwards += again.forwards;
    stats.merged += again.merged;
    stats.constants += again.constants;
    stats.folded_branches += again.folded_branches;
    stats.removed_blocks += again.removed_blocks;
    stats.dead_values += again.dead_values;
    stats.eliminated_dead += again.eliminated_dead;
    stats.eliminated_forwarded += again.eliminated_forwarded;
    stats.eliminated_never_executed += again.eliminated_never_executed;
    if stats.fired.len() < again.fired.len() {
        stats.fired.resize(again.fired.len(), 0);
    }
    for (total, count) in stats.fired.iter_mut().zip(&again.fired) {
        *total += count;
    }
    stats.limit = again.limit;
    stats.work += again.work;
    stats
}

#[cfg(test)]
#[path = "insert_demand_tests.rs"]
mod tests;
