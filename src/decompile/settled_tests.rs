//! Tests every way to which has settled.
//!
//! MSVC writes the bounds check of an inlined loop again where the code
//! before it has already decided it:
//!
//! ```c
//! if (n == 0) goto L;
//! if (n <= 0) goto L;
//! copy: ...; goto done;
//! L: if (n > 0) goto copy;
//! done:
//! ```
//!
//! Each edge into `L` comes from a branch, or below one, that gives `n <= 0`,
//! so the test at `L` always goes the same way. Its condition becomes that
//! constant and constant propagation folds the branch.
//!
//! A branch says something of its operands to all that only one of its two
//! edges leads to, up to where such code is left again: a run that comes
//! there has passed the edge since it last computed the operands, for they
//! are computed before the branch. The test reads the same values unless its
//! own block computes them. A value loaded again is another value, and a
//! floating-point compare, which a NaN settles neither way, is no
//! [`Op::Cmp`].
//!
//! A row of tests of one value for equality prints as a `switch` and keeps
//! all its tests.
//!
//! A load or an operation that may trap keeps its reader: where one would go
//! from a block that still runs, the test stays ([`fold`]).

use super::hir::{BlockId, Function, Op, Pred, Terminator, ValueId};
use super::limits::Budget;
use super::loop_entry::{Form, Relation, implies};
use super::remainder_branches::add;
use super::rules::SETTLED_TEST;
use super::{dce, sccp, simplify, unread_loads};

/// Branches looked at above one edge.
const MAX_ABOVE: usize = 32;
/// Branches looked at in one function.
const MAX_STEPS: usize = 200_000;
/// Rounds: a folded test leaves fewer ways to the next.
const MAX_ROUNDS: usize = 4;
/// Tests folded one by one where folding all would leave a value unread.
const MAX_SINGLE: usize = 16;

/// `id` as the operand of a relation. A 64-bit constant that may be an
/// address says something only as the value it is.
fn operand(function: &Function, id: ValueId, depth: usize) -> Form {
    let value = function.value(id);
    match value.op {
        Op::Const(constant)
            if value.bits < 64 || (constant.get() as u64 as i64).unsigned_abs() < 0x1_0000 =>
        {
            Form::constant(constant.get(), value.bits)
        }
        Op::Ext { signed, v } if depth > 0 => Form::Ext(
            signed,
            value.bits,
            Box::new(operand(function, v, depth - 1)),
        ),
        _ => Form::Value(id, value.bits),
    }
}

/// What the condition `cond` says of its operands, or its opposite.
fn relation(function: &Function, cond: ValueId, holds: bool) -> Option<Relation> {
    let Op::Cmp { pred, a, b } = function.value(cond).op else {
        return None;
    };
    let form = Form::Cmp(
        pred,
        Box::new(operand(function, a, 2)),
        Box::new(operand(function, b, 2)),
    );
    Some(Relation::of(form, !holds))
}

/// The values a condition compares, widenings undone.
fn compared(function: &Function, cond: ValueId) -> Vec<ValueId> {
    let Op::Cmp { a, b, .. } = function.value(cond).op else {
        return Vec::new();
    };
    let mut out = vec![a, b];
    for index in 0..2 {
        let mut id = out[index];
        while let Op::Ext { v, .. } = function.value(id).op {
            id = v;
            out.push(id);
        }
    }
    out.retain(|&id| !matches!(function.value(id).op, Op::Const(_)));
    out
}

/// Whether the branch of `block` that has the condition `cond` is settled on
/// the edge from `from`: which way it goes.
fn settled(
    function: &Function,
    (block, from): (BlockId, BlockId),
    (holds, fails): (&Relation, &Relation),
    steps: &mut usize,
) -> Option<bool> {
    let (mut above, mut below) = (from, block);
    // The edge into the block needs no other test: it is this one.
    let mut only = true;
    for _ in 0..MAX_ABOVE {
        *steps += 1;
        if *steps > MAX_STEPS {
            return None;
        }
        if only
            && let Terminator::Branch { cond, then_, else_ } = function.blocks[above as usize].term
            && then_ != else_
            && (below == then_ || below == else_)
            && let Some(known) = relation(function, cond, below == then_)
        {
            if implies(&known, holds) {
                return Some(true);
            }
            if implies(&known, fails) {
                return Some(false);
            }
        }
        below = above;
        let up = function.blocks[below as usize].idom;
        if up == below {
            return None;
        }
        only = function.blocks[below as usize].preds == [up];
        above = up;
    }
    None
}

/// The value a condition tells from one constant.
fn equal_to(function: &Function, cond: ValueId) -> Option<ValueId> {
    match function.value(cond).op {
        Op::Cmp {
            pred: Pred::Eq | Pred::Ne,
            a,
            b,
        } if matches!(function.value(b).op, Op::Const(_)) => Some(a),
        _ => None,
    }
}

/// The branches whose test every way to them has settled: the block, the
/// condition and the way it goes.
fn found(function: &Function) -> Vec<(usize, ValueId, bool)> {
    let mut found = Vec::new();
    let mut steps = 0;
    for (index, block) in function.blocks.iter().enumerate() {
        let Terminator::Branch { cond, then_, else_ } = block.term else {
            continue;
        };
        if index == 0 || then_ == else_ || block.preds.is_empty() {
            continue;
        }
        // One of a row of tests that prints as a `switch`: without it the
        // rest is one that lacks a case.
        let next = |id: BlockId| match function.blocks[id as usize].term {
            Terminator::Branch { cond, .. } => equal_to(function, cond),
            _ => None,
        };
        if let Some(value) = equal_to(function, cond)
            && (next(then_) == Some(value) || next(else_) == Some(value))
        {
            continue;
        }
        let compared = compared(function, cond);
        if compared.is_empty()
            || (block.phis.iter().chain(&block.body)).any(|id| compared.contains(id))
        {
            continue;
        }
        let (Some(holds), Some(fails)) = (
            relation(function, cond, true),
            relation(function, cond, false),
        ) else {
            continue;
        };
        // Such a one no branch has settled.
        if holds.always() || fails.always() {
            continue;
        }
        let mut ways = (block.preds.iter()).map(|&from| {
            settled(
                function,
                (index as BlockId, from),
                (&holds, &fails),
                &mut steps,
            )
        });
        if let Some(Some(way)) = ways.next()
            && ways.all(|other| other == Some(way))
        {
            found.push((index, cond, way));
        }
    }
    found
}

/// The function with these branches folded, unless a value goes unread that
/// was read for more than its bits: a load may be of a `volatile` object or
/// fault, and a division may trap.
fn fold(
    function: &Function,
    found: &[(usize, ValueId, bool)],
    budget: &mut Budget,
) -> Option<Function> {
    let mut folded = function.clone();
    for &(index, cond, way) in found {
        let always = add(
            &mut folded,
            Op::constant(u128::from(way)),
            1,
            cond,
            SETTLED_TEST,
        );
        if let Terminator::Branch { cond, .. } = &mut folded.blocks[index].term {
            *cond = always;
        }
    }
    folded.recount();
    sccp::run(&mut folded, budget).ok()?;
    let (before, after) = (dce::live(function), dce::live(&folded));
    let frame = unread_loads::frame_addresses(function);
    let kept = (folded.blocks.iter())
        .flat_map(|block| &block.body)
        .all(|&id| {
            let index = id as usize;
            let counts = match function.values.get(index).map(|value| &value.op) {
                Some(Op::Load { addr, .. }) => !frame[*addr as usize],
                Some(Op::Intrinsic { .. }) => true,
                _ => false,
            };
            !counts || !before[index] || after[index]
        });
    kept.then_some(folded)
}

/// Fold the settled tests of a simplified function and simplify again what
/// that changed, within what is left of the budget.
pub fn run_and_simplify(
    function: &mut Function,
    options: &simplify::Options,
    mut stats: simplify::Stats,
) -> simplify::Stats {
    for _ in 0..MAX_ROUNDS {
        if stats.limit.is_some() {
            break;
        }
        let found = found(function);
        if found.is_empty() {
            break;
        }
        let mut budget = Budget::new(options.work_budget.saturating_sub(stats.work));
        let folded = fold(function, &found, &mut budget).or_else(|| {
            // One of them would leave a value unread.
            let mut kept = Vec::new();
            for &one in found.iter().take(MAX_SINGLE) {
                kept.push(one);
                if fold(function, &kept, &mut budget).is_none() {
                    kept.pop();
                }
            }
            if kept.is_empty() {
                None
            } else {
                fold(function, &kept, &mut budget)
            }
        });
        let Some(folded) = folded else {
            break;
        };
        *function = folded;
        let options = simplify::Options {
            work_budget: options.work_budget.saturating_sub(stats.work),
            ..options.clone()
        };
        stats = stats.then(simplify::run(function, &options));
    }
    stats
}

#[cfg(test)]
#[path = "settled_tests_tests.rs"]
mod tests;
