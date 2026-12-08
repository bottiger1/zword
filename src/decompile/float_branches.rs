//! Two branches on one floating-point compare joined into one.
//!
//! A compiler tests a C relation that an x86 condition code cannot test
//! alone with two branches on the flags of one COMISS/UCOMISS: `a != b` is
//! `jp L; jne L`, `a == b` is `jp M; jne M` falling through to the equal
//! case. Once the conditions are relations of the compare's operands
//! ([`Op::FloatCmp`]), the first branch goes to a block `x` when its
//! relation holds and otherwise to a block `b` that does nothing but test
//! a second relation of the same compare, going to `x` or to `y`. Then `x`
//! is reached exactly when either relation holds: the first branch tests
//! their union and goes to `x` or to `b`, and `b`, reached only when
//! neither holds, now always goes to `y` (its condition becomes the
//! constant it then has, which constant propagation folds).
//!
//! Each relation is a set of the four outcomes of a compare (less, equal,
//! greater, unordered), so the union is exact, NaN operands included.

use super::hir::{BlockId, Class, FloatPred, Function, Op, Terminator, ValueId};
use super::origin::Basis;
use super::rules::FLOAT_BRANCH_JOIN;

/// A branch whose condition is a relation of a floating-point compare:
/// the compare and the relations that send control to `then_`.
fn float_branch(
    function: &Function,
    block: BlockId,
) -> Option<(ValueId, ValueId, u8, BlockId, BlockId)> {
    let Terminator::Branch { cond, then_, else_ } = function.blocks.get(block as usize)?.term
    else {
        return None;
    };
    let Op::FloatCmp { pred, compare } = function.value(cond).op else {
        return None;
    };
    (then_ != else_).then_some((cond, compare, pred.relations(), then_, else_))
}

/// Whether running `block` can be skipped: it has one predecessor, no
/// phis, and computes nothing but plain values.
fn skippable(function: &Function, block: BlockId, from: BlockId) -> bool {
    let block = &function.blocks[block as usize];
    block.preds == [from]
        && block.phis.is_empty()
        && block.body.iter().all(|&id| {
            matches!(
                function.value(id).op,
                Op::FloatCmp { .. }
                    | Op::Cond { .. }
                    | Op::FlagBit { .. }
                    | Op::Cmp { .. }
                    | Op::Extract { .. }
                    | Op::Ext { .. }
                    | Op::Not(_)
                    | Op::Bin(..)
                    | Op::Const(_)
            )
        })
}

/// Join every such pair of branches. Returns whether anything changed.
pub fn run(function: &mut Function) -> bool {
    function.recount();
    let mut changed = false;
    for a in 0..function.blocks.len() as BlockId {
        let Some((first, compare, relations, then_, else_)) = float_branch(function, a) else {
            continue;
        };
        for (b, x, a_to_x) in [(else_, then_, relations), (then_, else_, !relations & 0xf)] {
            if b == a || !skippable(function, b, a) {
                continue;
            }
            let Some((second, other, b_relations, b_then, b_else)) = float_branch(function, b)
            else {
                continue;
            };
            if other != compare || b_then == b || b_else == b {
                continue;
            }
            let (b_to_x, y) = if b_then == x {
                (b_relations, b_else)
            } else if b_else == x {
                (!b_relations & 0xf, b_then)
            } else {
                continue;
            };
            // `x` must see the same values whether entered from `a` or `b`.
            let same_inputs = function.blocks[x as usize].phis.iter().all(|&phi| {
                let Op::Phi { inputs, .. } = &function.value(phi).op else {
                    return false;
                };
                let input = |from: BlockId| {
                    inputs
                        .iter()
                        .find(|(pred, _)| *pred == from)
                        .map(|&(_, value)| value)
                };
                input(a).is_some() && input(a) == input(b)
            });
            if !same_inputs || y == x {
                continue;
            }
            let to_x = a_to_x | b_to_x;
            let then_relations = if x == then_ { to_x } else { !to_x & 0xf };
            let Some(pred) = FloatPred::from_relations(then_relations) else {
                continue;
            };
            // `b` is now entered only when neither relation holds.
            let b_constant = u128::from(b_then != x);
            if function.value(first).uses != 1 || function.value(second).uses != 1 {
                continue;
            }
            let origin = function
                .origins
                .union(function.value(first).origin, function.value(second).origin);
            let joined = &mut function.values[first as usize];
            joined.op = Op::FloatCmp { pred, compare };
            joined.origin = origin;
            joined.rule = Some(FLOAT_BRANCH_JOIN);
            let constant = &mut function.values[second as usize];
            constant.op = Op::constant(b_constant);
            constant.class = Class::Int;
            constant.basis = Basis::Derived;
            constant.rule = Some(FLOAT_BRANCH_JOIN);
            function.blocks[b as usize].body.retain(|&id| id != second);
            changed = true;
            break;
        }
    }
    if changed {
        function.recount();
    }
    changed
}
