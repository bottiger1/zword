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
    stats: simplify::Stats,
) -> simplify::Stats {
    if stats.limit.is_some() || !run(function) {
        return stats;
    }
    simplify::run_again(function, options, stats)
}
