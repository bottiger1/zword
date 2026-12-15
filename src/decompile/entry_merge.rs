//! Partial writes over registers whose entry value means nothing.
//!
//! Under the x86-64 conventions RAX, R10 and R11 carry nothing into a
//! function: no parameter is passed in them and the callee need not
//! preserve them. Code that writes only part of one and then reads it
//! whole, `sete al` before a return, keeps the caller's other bits, and
//! the text showed them as such: `return (rax & ~0xff) | (rcx == 5);`.
//! The convention gives those bits no meaning, so the text reads the
//! register's entry value as 0 there and says so once in its `// assumes:`
//! line (`Function::entry_merges`).
//!
//! Only an entry value every reader of which keeps bits around a partial
//! write (the value an `Insert` writes into, a mask clearing a low byte or
//! word whose result is combined with another value) is read as 0. A mask
//! read alone, `rax & 0xff`, reads the entry value. One the text returns,
//! passes to a call, compares, stores or joins with another value stays as
//! it is. A register merged into a call's
//! argument is left whole too: at a System V variadic call AL is the
//! number of vector registers the call uses. A routine whose entry state
//! the code before it left (a part of another function, a landing pad's
//! routine) is not touched.

use super::hir::{Function, Op, Terminator, ValueId};
use super::simplify;
use crate::ir::{BinaryOp, CallConvention};
use crate::ssa::Variable;

/// The registers neither x86-64 convention passes arguments in or
/// preserves (`rax` holds AL for a System V variadic call, which [`run`]
/// leaves alone).
pub(crate) const MEANINGLESS: [&str; 3] = ["rax", "r10", "r11"];

/// Values followed back to tell whether the field a mask is combined with
/// is computed from the masked entry value.
const MAX_DERIVED: usize = 256;

/// The registers the convention passes nothing in and does not preserve,
/// whose entry value a partial write may keep bits of.
fn meaningless(convention: Option<CallConvention>) -> &'static [&'static str] {
    match convention {
        Some(CallConvention::MicrosoftX64 | CallConvention::SysvAmd64) => &MEANINGLESS,
        _ => &[],
    }
}

/// Read as 0 the entry value of every register of the convention's
/// [`meaningless`] ones that only partial writes keep bits of; record their
/// names in `Function::entry_merges`. Whether any changed.
pub fn run(function: &mut Function, convention: Option<CallConvention>) -> bool {
    if function.entry_registers_declared {
        return false;
    }
    let names = meaningless(convention);
    if names.is_empty() {
        return false;
    }
    let count = function.values.len();
    // The readers of each value among those the blocks place, and whether
    // a terminator reads it.
    let mut readers: Vec<Vec<ValueId>> = vec![Vec::new(); count];
    let mut ended = vec![false; count];
    let mut passed = vec![false; count];
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            let Some(value) = function.values.get(id as usize) else {
                continue;
            };
            value.op.for_each_operand(|operand| {
                if let Some(list) = readers.get_mut(operand as usize) {
                    list.push(id);
                }
            });
            if let Op::Call(site) = &value.op {
                for arg in &site.args {
                    if let Some(flag) = passed.get_mut(arg.value as usize) {
                        *flag = true;
                    }
                }
            }
        }
        block.term.for_each_operand(|operand| {
            if let Some(flag) = ended.get_mut(operand as usize) {
                *flag = true;
            }
        });
        if let Terminator::TailCall { site, .. } = &block.term {
            for arg in &site.args {
                if let Some(flag) = passed.get_mut(arg.value as usize) {
                    *flag = true;
                }
            }
        }
    }
    let constant = |id: ValueId| match function.values[id as usize].op {
        Op::Const(value) => Some(value.get()),
        _ => None,
    };
    // A mask that clears a low field of 8 or 16 bits and keeps the rest.
    let clears_low_field = |mask: u128, bits: u16| {
        let all = if bits >= 128 {
            u128::MAX
        } else {
            (1u128 << bits) - 1
        };
        [8u32, 16]
            .iter()
            .any(|&field| mask & all == all & !((1u128 << field) - 1))
    };
    // Whether `value` is computed from `entry` (or may be: past
    // MAX_DERIVED values followed, it counts as computed from it).
    let derived = |value: ValueId, entry: ValueId| {
        let mut seen = std::collections::HashSet::new();
        let mut work = vec![value];
        while let Some(id) = work.pop() {
            if id == entry || seen.len() > MAX_DERIVED {
                return true;
            }
            if !seen.insert(id) {
                continue;
            }
            if let Some(value) = function.values.get(id as usize) {
                value.op.for_each_operand(|operand| work.push(operand));
            }
        }
        false
    };
    // Whether `reader` keeps bits of `entry` around a partial write: an
    // `Insert` of another value into it, or a mask that clears a low field
    // of it whose result every reader combines (`|`) with a value not
    // computed from the entry value, the field the code writes, where
    // neither the mask nor the combination is returned or passed on. A
    // mask read alone (`rax & 0xff`), or two masks of it combined, read
    // the entry value.
    let merges = |reader: ValueId, entry: ValueId| match function.values[reader as usize].op {
        Op::Insert { into, v, .. } => into == entry && v != entry,
        Op::Bin(BinaryOp::And, a, b) => {
            let mask = if a == entry {
                constant(b)
            } else if b == entry {
                constant(a)
            } else {
                None
            };
            mask.is_some_and(|mask| clears_low_field(mask, function.values[reader as usize].bits))
                && !ended[reader as usize]
                && !passed[reader as usize]
                && !readers[reader as usize].is_empty()
                && readers[reader as usize].iter().all(|&combined| {
                    let Op::Bin(BinaryOp::Or, x, y) = function.values[combined as usize].op else {
                        return false;
                    };
                    let field = match (x == reader, y == reader) {
                        (true, false) => y,
                        (false, true) => x,
                        _ => return false,
                    };
                    !ended[combined as usize]
                        && !passed[combined as usize]
                        && !derived(field, entry)
                })
        }
        _ => false,
    };
    let mut zeroed = Vec::new();
    let mut changed = Vec::new();
    for (index, info) in function.vars.iter().enumerate() {
        let Variable::Register { root } = &info.variable else {
            continue;
        };
        if !names.contains(&root.as_str()) {
            continue;
        }
        let entries: Vec<ValueId> = (0..count as ValueId)
            .filter(|&id| {
                matches!(function.values[id as usize].op, Op::LiveIn(var) if usize::from(var) == index)
            })
            .collect();
        let read = entries
            .iter()
            .any(|&entry| !readers[entry as usize].is_empty());
        let only_merged = entries.iter().all(|&entry| {
            !ended[entry as usize]
                && !passed[entry as usize]
                && readers[entry as usize]
                    .iter()
                    .all(|&reader| merges(reader, entry) && !passed[reader as usize])
        });
        if read && only_merged {
            zeroed.push(root.clone());
            changed.extend(entries);
        }
    }
    for id in changed {
        // A field written at bit 0 over the entry value is the field
        // zero-extended; every other reader reads the entry value as 0.
        for &reader in &readers[id as usize] {
            let value = &function.values[reader as usize];
            if let Op::Insert { lo: 0, into, v } = value.op
                && into == id
                && function.values[v as usize].bits < value.bits
            {
                function.values[reader as usize].op = Op::Ext { signed: false, v };
                let entry = &mut function.values[id as usize];
                entry.uses = entry.uses.saturating_sub(1);
            }
        }
        function.values[id as usize].op = Op::constant(0);
    }
    let any = !zeroed.is_empty();
    function.entry_merges = zeroed;
    any
}

/// [`run`], then simplification again where it changed anything, so the
/// merges fold.
pub fn run_and_simplify(
    function: &mut Function,
    convention: Option<CallConvention>,
    options: &simplify::Options,
    mut stats: simplify::Stats,
) -> simplify::Stats {
    if stats.limit.is_some() || !run(function, convention) {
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
#[path = "entry_merge_tests.rs"]
mod tests;
