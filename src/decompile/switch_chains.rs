//! Chains of equality tests on one value printed as a `switch`.
//!
//! ```c
//! if (x == 1) A else if (x == 2) B else if (x == 5) C else if (x != 7) D else E
//! ```
//!
//! runs `A` exactly when `x` is 1, `B` when it is 2, `C` when it is 5, `E`
//! when it is 7 and `D` otherwise, so it is
//!
//! ```c
//! switch (x) { case 1: A break; case 2: B break; case 5: C break; case 7: E break; default: D }
//! ```
//!
//! Compilers emit a short `switch` as such a chain. The tree is rewritten
//! only when every step is shown:
//!
//! * each test compares the same value with a constant for equality: one
//!   SSA value, or loads of one width from addresses with the same
//!   expression in one memory state, so that no store, call or other
//!   memory effect lies between them;
//! * each `else` arm holds the next test and nothing else (labels no jump
//!   names and memory joins do nothing), so nothing runs between two
//!   tests;
//! * the constants are distinct (with a repeated one the first test wins,
//!   which a `switch` cannot say), there are at least `MIN_CASES`, and
//!   each has its top bit clear, so that its `case` label means the same
//!   whether the value prints as signed or unsigned;
//! * no arm holds a `break` that would leave the `switch` instead of the
//!   loop or block around the chain.
//!
//! Arms that are the same nodes (copies of one region, as `or_chains`
//! makes for `if (x == 3 || x == 4)`) are one case with all their labels.
//! An arm that may run off its end gets a `break`; the arm of no test is
//! the `default`.

use super::emit::{MAX_NESTING, Node, Stmt, SwitchCase};
use super::hir::{BlockId, Function, Op, Pred, ValueId};

/// Fewest distinct constants a chain needs to become a `switch`.
const MIN_CASES: usize = 4;

/// Rewrite the chains of the tree; the number of `switch`es made.
pub(super) fn switches(function: &Function, nodes: &mut [Node], label_used: &[bool]) -> u32 {
    let mut made = 0;
    rewrite(function, nodes, label_used, &mut made, 0);
    made
}

fn rewrite(
    function: &Function,
    nodes: &mut [Node],
    label_used: &[bool],
    made: &mut u32,
    depth: usize,
) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    for node in nodes.iter_mut() {
        if let Some(switch) = chain(function, node, label_used) {
            *node = switch;
            *made += 1;
        }
        match node {
            Node::If { then_, else_, .. } => {
                rewrite(function, then_, label_used, made, depth + 1);
                rewrite(function, else_, label_used, made, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                rewrite(function, prelude, label_used, made, depth + 1);
                rewrite(function, body, label_used, made, depth + 1);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                rewrite(function, body, label_used, made, depth + 1)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    rewrite(function, &mut case.body, label_used, made, depth + 1);
                }
                if let Some(default) = default {
                    rewrite(function, default, label_used, made, depth + 1);
                }
            }
            _ => {}
        }
    }
}

/// `x == c` or `x != c` as `(x, c, equal)`, with the constant's value in
/// `x`'s width.
fn equality(function: &Function, cond: ValueId) -> Option<(ValueId, u64, bool)> {
    let Op::Cmp { pred, a, b } = function.values.get(cond as usize)?.op else {
        return None;
    };
    let equal = match pred {
        Pred::Eq => true,
        Pred::Ne => false,
        _ => return None,
    };
    let constant = |id: ValueId| match function.values.get(id as usize)?.op {
        Op::Const(constant) => Some(constant.get()),
        _ => None,
    };
    let (x, c) = match (constant(a), constant(b)) {
        (None, Some(c)) => (a, c),
        (Some(c), None) => (b, c),
        _ => return None,
    };
    let bits = function.values.get(x as usize)?.bits;
    if !(1..=64).contains(&bits) {
        return None;
    }
    let c = u64::try_from(c & ((1u128 << bits) - 1)).ok()?;
    // The top bit clear: the label reads the same signed or unsigned.
    if c >> (bits - 1) != 0 {
        return None;
    }
    Some((x, c, equal))
}

/// Whether two tested values are one: the same SSA value, or loads of
/// one width in one memory state from addresses computed the same way.
fn same_value(function: &Function, a: ValueId, b: ValueId) -> bool {
    a == b || super::switch::same_load(function, a, b)
}

/// Whether `nodes` hold a `break` that a `switch` around them would take
/// for its own: one not inside a loop, `switch` or once block in them.
fn breaks(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => breaks(then_) || breaks(else_),
        _ => false,
    })
}

/// The `switch` the chain that starts at `node` is, when every step is
/// shown.
fn chain(function: &Function, node: &Node, label_used: &[bool]) -> Option<Node> {
    let Node::If { block, .. } = node else {
        return None;
    };
    let block: BlockId = *block;
    let mut sel: Option<ValueId> = None;
    let mut cases: Vec<SwitchCase> = Vec::new();
    let mut at = node;
    let default = loop {
        let Node::If {
            block: test,
            cond,
            then_,
            else_,
        } = at
        else {
            break vec![at.clone()];
        };
        let Some((x, c, equal)) = equality(function, cond.value) else {
            if cases.is_empty() {
                return None;
            }
            break vec![at.clone()];
        };
        if let Some(sel) = sel {
            if !same_value(function, sel, x) {
                break vec![at.clone()];
            }
        } else {
            sel = Some(x);
        }
        // The arm the value `c` takes, and the rest of the chain.
        let (arm, rest) = if equal != cond.negate {
            (then_, else_)
        } else {
            (else_, then_)
        };
        if cases.iter().any(|case| case.values.contains(&c)) {
            return None;
        }
        cases.push(SwitchCase {
            values: vec![c],
            target: *test,
            body: arm.clone(),
        });
        // Labels no jump names and memory joins do nothing.
        let silent = |node: &Node| match node {
            Node::Label(label) => !label_used.get(*label as usize).copied().unwrap_or(true),
            Node::Stmt(Stmt::MemJoin { .. }) => true,
            _ => false,
        };
        let shown: Vec<&Node> = rest.iter().filter(|node| !silent(node)).collect();
        match shown.as_slice() {
            [next @ Node::If { .. }] => at = next,
            _ => break rest.clone(),
        }
    };
    if cases.len() < MIN_CASES || cases.iter().any(|case| breaks(&case.body)) || breaks(&default) {
        return None;
    }
    // Arms that are copies of one region (the arms of an `||` of two
    // tests, `or_chains`) are one case with both labels.
    let mut merged: Vec<SwitchCase> = Vec::new();
    for case in cases {
        match merged.iter_mut().find(|other| other.body == case.body) {
            Some(other) => other.values.extend(case.values),
            None => merged.push(case),
        }
    }
    let mut cases = merged;
    for case in &mut cases {
        if !super::emit::never_falls_through(&case.body) {
            case.body.push(Node::Break { block: case.target });
        }
    }
    Some(Node::Switch {
        block,
        sel: sel?,
        cases,
        default: (!default.is_empty()).then_some(default),
    })
}
