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
use super::loop_entry::{Form, Relation, implies};
use super::remainder_branches::add;
use super::rules::SETTLED_TEST;
use super::{simplify, width_compares};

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
    // Not the test that says how many entries a table has whose targets are
    // not known: one of them may be where the test goes.
    let guards = width_compares::jump_values(function);
    let guard = |id: &ValueId| {
        guards.contains(id) || guards.contains(&width_compares::converted(function, *id))
    };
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
            || compared.iter().any(guard)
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

/// The function with these branches folded and simplified again, unless it
/// would no longer make each access or operation that may trap, one for one
/// (`width_compares::folded`).
fn fold(
    function: &Function,
    found: &[(usize, ValueId, bool)],
    options: &simplify::Options,
    stats: &simplify::Stats,
) -> Option<(Function, simplify::Stats)> {
    let mut marked = function.clone();
    let mut answered = Vec::new();
    for &(index, cond, way) in found {
        // Other branches may read the same comparison, which is not settled
        // there: this one gets its own.
        let op = marked.value(cond).op.clone();
        let own = add(&mut marked, op, 1, cond, SETTLED_TEST);
        let block = &mut marked.blocks[index];
        block.body.push(own);
        if let Terminator::Branch { cond, .. } = &mut block.term {
            *cond = own;
        }
        answered.push((own, way));
    }
    marked.recount();
    width_compares::folded(&marked, &answered, options, stats)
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
        let folded = fold(function, &found, options, &stats).or_else(|| {
            // One of them would lose an access.
            let mut kept = found.clone();
            kept.truncate(MAX_SINGLE);
            kept.retain(|&one| fold(function, &[one], options, &stats).is_some());
            if kept.is_empty() {
                return None;
            }
            fold(function, &kept, options, &stats)
        });
        let Some((changed, total)) = folded else {
            break;
        };
        *function = changed;
        stats = total;
    }
    stats
}

#[cfg(test)]
#[path = "settled_tests_tests.rs"]
mod tests;
