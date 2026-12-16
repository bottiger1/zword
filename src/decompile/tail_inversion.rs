//! Shared tails laid out once by inverting an early exit.
//!
//! The layout prints a short tail again wherever a `goto` to it would
//! stand (`emit::Builder::goto`). Where one copy is the whole arm of an
//! `if` and the rest of the same sequence falls through to the other copy,
//! `if (c) { T } R; T` runs `T` when `c` holds and `R; T` otherwise, which
//! is `if (!c) { R } T`: the tail is printed once. `T` never falls through
//! (it leaves the function), so nothing follows it in either form. `R`
//! never leaves (no exit, `break`, `continue`, `goto` or landing, and no
//! label a jump names), so it reaches `T` whenever it runs; it is short, so
//! that little is nested one level deeper.
//!
//! Where an arm ends in its own copy of the tail that follows the `if`
//! (`if (c) { R; T } T`), the copy is dropped: the arm falls through to
//! the same tail.
//!
//! With nothing between (`if (c) { T } T`), both paths run `T` and the
//! `if` is dropped where evaluating `c` can do nothing: it reads only
//! registers and constants, with no call, store, memory read or division.
//!
//! The tree is rewritten, so that the evaluator runs what is printed.

use super::emit::{Cond, Kind, MAX_NESTING, Node};
use super::hir::{Function, Op, ValueId};
use super::structure_merge::{
    Silent, cost, names_labels, never_falls_through, printed_cost, same_code,
};

/// Fewest lines a tail printed once must print (`printed_cost`).
const MIN_TAIL_COST: u32 = 2;
/// Most lines the rest moved into the inverted `if` may print.
const MAX_REST_COST: u32 = 12;
/// Rewrites per sequence.
const MAX_REWRITES: usize = 64;
/// Operations followed when checking that a condition does nothing.
const MAX_PURE_STEPS: usize = 64;

/// Rewrite every sequence of the tree.
pub(crate) fn invert_shared_tails(
    function: &Function,
    kind: &[Kind],
    nodes: &mut Vec<Node>,
    label_used: &[bool],
    silent: &Silent,
) {
    let tests = Tests {
        pure: &|value| pure(function, kind, value),
        silent,
    };
    rewrite(&tests, nodes, label_used, 0);
}

/// What the rewrites ask of values.
struct Tests<'a> {
    pure: &'a Pure<'a>,
    silent: &'a Silent<'a>,
}

/// Whether evaluating a condition's value can do nothing.
type Pure<'a> = dyn Fn(ValueId) -> bool + 'a;

fn rewrite(tests: &Tests, nodes: &mut Vec<Node>, label_used: &[bool], depth: usize) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    for node in nodes.iter_mut() {
        match node {
            Node::If { then_, else_, .. } => {
                rewrite(tests, then_, label_used, depth + 1);
                rewrite(tests, else_, label_used, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                rewrite(tests, prelude, label_used, depth + 1);
                rewrite(tests, body, label_used, depth + 1);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                rewrite(tests, body, label_used, depth + 1)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    rewrite(tests, &mut case.body, label_used, depth + 1);
                }
                if let Some(default) = default {
                    rewrite(tests, default, label_used, depth + 1);
                }
            }
            _ => {}
        }
    }
    for _ in 0..MAX_REWRITES {
        if !rewrite_once(tests, nodes, label_used) {
            break;
        }
    }
}

/// One rewrite of the last `if` of the sequence that allows one.
fn rewrite_once(tests: &Tests, nodes: &mut Vec<Node>, label_used: &[bool]) -> bool {
    for at in (0..nodes.len()).rev() {
        if drop_arm_copy(nodes, at, label_used, tests.silent) {
            return true;
        }
        let Node::If {
            cond, then_, else_, ..
        } = &nodes[at]
        else {
            continue;
        };
        if !else_.is_empty()
            || !ends_in_exit(then_)
            || printed_cost(then_, tests.silent) < MIN_TAIL_COST
            || names_labels(then_, label_used)
        {
            continue;
        }
        let rest = &nodes[at + 1..];
        // Where the other copy starts: the shortest suffix that runs the
        // same code.
        let Some(split) = (0..=rest.len())
            .rev()
            .find(|&from| same_code(&rest[from..], then_))
        else {
            continue;
        };
        if split == rest.len() {
            continue;
        }
        let moved = &rest[..split];
        if moved.is_empty() {
            if !(tests.pure)(cond.value) {
                continue;
            }
            nodes.remove(at);
            return true;
        }
        if cost(moved) > MAX_REST_COST || leaves(moved, label_used) {
            continue;
        }
        let moved: Vec<Node> = moved.to_vec();
        let Node::If { block, cond, .. } = nodes[at].clone() else {
            continue;
        };
        nodes.drain(at..at + 1 + split);
        nodes.insert(
            at,
            Node::If {
                block,
                cond: Cond {
                    value: cond.value,
                    negate: !cond.negate,
                },
                then_: moved,
                else_: Vec::new(),
            },
        );
        return true;
    }
    false
}

/// `if (c) { R; T } T`: the arm's own copy of the tail that follows the
/// `if` is dropped, as the arm reaches that tail where its copy stood (in
/// either arm). An arm that is the copy alone is left to `rewrite_once`.
fn drop_arm_copy(nodes: &mut [Node], at: usize, label_used: &[bool], silent: &Silent) -> bool {
    let (head, rest) = nodes.split_at_mut(at + 1);
    let Node::If { then_, else_, .. } = &mut head[at] else {
        return false;
    };
    if rest.is_empty() || !ends_in_exit(rest) || printed_cost(rest, silent) < MIN_TAIL_COST {
        return false;
    }
    for arm in [then_, else_] {
        let Some(split) = (1..arm.len()).find(|&from| same_code(&arm[from..], rest)) else {
            continue;
        };
        if names_labels(&arm[split..], label_used) {
            continue;
        }
        arm.truncate(split);
        return true;
    }
    false
}

/// Whether a list ends in the exit of a block, never falling through.
fn ends_in_exit(nodes: &[Node]) -> bool {
    never_falls_through(nodes)
        && !nodes.iter().any(|node| matches!(node, Node::Goto { .. }))
        && matches!(
            nodes
                .iter()
                .rev()
                .find(|node| !matches!(node, Node::Stmt(super::emit::Stmt::MemJoin { .. }))),
            Some(Node::Exit { .. })
        )
}

/// Whether running a list may leave it other than by its end: an exit, a
/// `break`, `continue` or `goto` anywhere in it, the landing of an
/// indirect jump, a `switch`, or a label some jump names.
fn leaves(nodes: &[Node], label_used: &[bool]) -> bool {
    names_labels(nodes, label_used)
        || nodes.iter().any(|node| match node {
            Node::Exit { .. }
            | Node::Break { .. }
            | Node::Continue { .. }
            | Node::Goto { .. }
            | Node::Landing { .. }
            | Node::Switch { .. } => true,
            Node::If { then_, else_, .. } => leaves(then_, label_used) || leaves(else_, label_used),
            Node::While { prelude, body, .. } => {
                leaves(prelude, label_used) || leaves(body, label_used)
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                leaves(body, label_used)
            }
            _ => false,
        })
}

/// Whether evaluating `value` where the text prints it reads only
/// registers and constants: a value held in a variable is read as one;
/// one printed in place is register or constant arithmetic, a comparison
/// or a selection of such values (`BinaryOp` holds no division).
fn pure(function: &Function, kind: &[Kind], value: ValueId) -> bool {
    let mut work = vec![value];
    let mut steps = 0;
    while let Some(id) = work.pop() {
        steps += 1;
        if steps > MAX_PURE_STEPS {
            return false;
        }
        match kind.get(id as usize) {
            Some(Kind::Var | Kind::Bound | Kind::Phi | Kind::Leaf | Kind::Trivial) => continue,
            Some(Kind::Fold) => {}
            _ => return false,
        }
        let op = &function.value(id).op;
        match op {
            Op::Const(_) | Op::LiveIn(_) | Op::SlotAddr(_) => {}
            Op::Bin(..)
            | Op::Not(_)
            | Op::Neg(_)
            | Op::Ext { .. }
            | Op::Extract { .. }
            | Op::Insert { .. }
            | Op::Flags { .. }
            | Op::FlagBit { .. }
            | Op::Cond { .. }
            | Op::Cmp { .. }
            | Op::Select { .. } => op.for_each_operand(|operand| work.push(operand)),
            _ => return false,
        }
    }
    true
}

#[cfg(test)]
#[path = "tail_inversion_tests.rs"]
mod tests;
