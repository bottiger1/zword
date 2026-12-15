//! The direction flag a function is entered with.
//!
//! Every x86 convention has a function entered with the direction flag
//! clear, and compilers compile on that: a string instruction that runs
//! before any `cld` or `std` moves forward. A text that reads the flag's
//! entry value (`rep stosb` with nothing setting the flag first) reads it as
//! clear, 0, and says so once in its `// assumes:` line
//! (`Function::direction_assumed`), the convention's own clause as the
//! calling convention's is. A string instruction whose direction is then
//! known is shown as moving forward.

use super::hir::{Function, Op};
use super::simplify;
use crate::ssa::Variable;

/// Read the entry value of the direction flag as 0 where a value or an exit
/// reads it; set `Function::direction_assumed`. Whether it did.
pub fn run(function: &mut Function) -> bool {
    if function.entry_registers_declared {
        return false;
    }
    let Some(index) = function
        .vars
        .iter()
        .position(|var| var.variable == Variable::DirectionFlag)
    else {
        return false;
    };
    let entries: Vec<usize> = function
        .values
        .iter()
        .enumerate()
        .filter(|(_, value)| matches!(value.op, Op::LiveIn(var) if usize::from(var) == index))
        .map(|(id, _)| id)
        .collect();
    if entries.is_empty() {
        return false;
    }
    let mut read = false;
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            if let Some(value) = function.values.get(id as usize) {
                value.op.for_each_operand(|operand| {
                    read |= entries.contains(&(operand as usize));
                });
            }
        }
        block.term.for_each_operand(|operand| {
            read |= entries.contains(&(operand as usize));
        });
    }
    if !read {
        return false;
    }
    for id in entries {
        function.values[id].op = Op::constant(0);
    }
    function.direction_assumed = true;
    true
}

/// [`run`], then simplification again where it changed anything.
pub fn run_and_simplify(
    function: &mut Function,
    options: &simplify::Options,
    mut stats: simplify::Stats,
) -> simplify::Stats {
    if stats.limit.is_some() || !run(function) {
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
