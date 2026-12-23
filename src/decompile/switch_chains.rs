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
//! * each test compares one SSA value with a constant for equality. Tests
//!   that each load the value again (code compiled without optimization,
//!   or a `volatile` object) stay a chain: a compiled `switch` reads its
//!   value once, and each printed test reads it again;
//! * the next test is alone in the `else` arm, or follows a test whose
//!   arm leaves and which has no `else` (labels no jump names and memory
//!   joins do nothing), so nothing runs between two tests;
//! * the constants are distinct (with a repeated one the first test wins,
//!   which a `switch` cannot say), there are at least `MIN_CASES`, and
//!   each has its top bit clear, so that its `case` label means the same
//!   whether the value prints as signed or unsigned;
//! * of tests in a row at least half have an arm of more than one line;
//! * no arm holds a `break` that would leave the `switch` instead of the
//!   loop or block around the chain.
//!
//! Arms that are the same nodes (copies of one region, as `or_chains`
//! makes for `if (x == 3 || x == 4)`) are one case with all their labels.
//! An arm that may run off its end gets a `break`; the arm of no test is
//! the `default`.

use super::emit::{MAX_NESTING, Node, Stmt, SwitchCase};
use super::hir::{BlockId, Function, Op, Pred, ValueId};
use super::structure_merge::{Lines, text_cost};

/// Fewest distinct constants a chain needs to become a `switch`.
const MIN_CASES: usize = 4;

/// Rewrite the chains of the tree; the number of `switch`es made.
pub(super) fn switches(
    function: &Function,
    nodes: &mut Vec<Node>,
    label_used: &[bool],
    lines: &Lines<'_>,
) -> u32 {
    let mut made = 0;
    rewrite(function, nodes, label_used, lines, &mut made, 0);
    made
}

fn rewrite(
    function: &Function,
    nodes: &mut Vec<Node>,
    label_used: &[bool],
    lines: &Lines<'_>,
    made: &mut u32,
    depth: usize,
) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    for index in 0.. {
        if index >= nodes.len() {
            break;
        }
        if let Some(Chain { switch, taken }) = chain(function, &nodes[index..], label_used, lines) {
            nodes.splice(index..index + taken, [switch]);
            *made += 1;
        }
        match &mut nodes[index] {
            Node::If { then_, else_, .. } => {
                rewrite(function, then_, label_used, lines, made, depth + 1);
                rewrite(function, else_, label_used, lines, made, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                rewrite(function, prelude, label_used, lines, made, depth + 1);
                rewrite(function, body, label_used, lines, made, depth + 1);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                rewrite(function, body, label_used, lines, made, depth + 1)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    rewrite(function, &mut case.body, label_used, lines, made, depth + 1);
                }
                if let Some(default) = default {
                    rewrite(function, default, label_used, lines, made, depth + 1);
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
    let constant = |id: ValueId| super::address_constants::number(function, id);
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

/// Whether `nodes` hold a `break` that a `switch` around them would take
/// for its own: one not inside a loop, `switch` or once block in them.
fn breaks(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => breaks(then_) || breaks(else_),
        _ => false,
    })
}

/// A `switch` and how many nodes of the list it stands for.
struct Chain {
    switch: Node,
    taken: usize,
}

/// The `switch` the chain that starts `list` is, when every step is shown.
///
/// The rest of a chain is the other arm of a test, or, where the arm of the
/// constant leaves and there is no other arm, what follows the test:
/// `if (x == 1) { ...; return; } if (x == 2) ...`. The same with the test
/// the other way round, `if (x != 1) { rest; return; } ...`: what follows is
/// the arm.
fn chain(
    function: &Function,
    list: &[Node],
    label_used: &[bool],
    lines: &Lines<'_>,
) -> Option<Chain> {
    let Some(Node::If { block, .. }) = list.first() else {
        return None;
    };
    let block: BlockId = *block;
    // Labels no jump names and memory joins do nothing.
    let silent = |node: &Node| match node {
        Node::Label(label) => !label_used.get(*label as usize).copied().unwrap_or(true),
        Node::Stmt(Stmt::MemJoin { .. }) => true,
        _ => false,
    };
    let empty = |nodes: &[Node]| nodes.iter().all(silent);
    // A label a jump names stays outside the arms.
    let labelled = |nodes: &[Node]| {
        nodes
            .iter()
            .any(|node| matches!(node, Node::Label(_)) && !silent(node))
    };
    let mut sel: Option<ValueId> = None;
    let mut cases: Vec<(u64, BlockId, &[Node])> = Vec::new();
    let mut rest = list;
    // The nodes of `list` in the chain; `whole` once `rest` has run to the
    // end of it.
    let mut whole = false;
    // Whether some of the first tests stand one after another, not in
    // `else` arms.
    let mut in_a_row = false;
    // Where the nodes after all arms that leave begin, in `list`.
    let mut after = Some(0);
    loop {
        let skipped = rest.iter().take_while(|node| silent(node)).count();
        let Some(Node::If {
            block: test,
            cond,
            then_,
            else_,
        }) = rest.get(skipped)
        else {
            break;
        };
        let Some((x, c, equal)) = equality(function, cond.value) else {
            break;
        };
        if sel.is_some_and(|sel| sel != x) {
            break;
        }
        if cases.iter().any(|&(value, ..)| value == c) {
            return None;
        }
        // The arm the value `c` takes, and the rest of the chain.
        let (arm, other) = if equal != cond.negate {
            (then_, else_)
        } else {
            (else_, then_)
        };
        let following = &rest[skipped + 1..];
        let first = cases.is_empty();
        let (body, next) = if empty(following) {
            (arm.as_slice(), other.as_slice())
        } else if empty(other) && super::emit::never_falls_through(arm) {
            whole |= first;
            in_a_row |= cases.len() < MIN_CASES;
            (arm.as_slice(), following)
        } else if empty(arm) && super::emit::never_falls_through(other) && !labelled(following) {
            whole |= first;
            in_a_row |= cases.len() < MIN_CASES;
            (following, other.as_slice())
        } else if first {
            // A chain of its own with more behind it.
            (arm.as_slice(), other.as_slice())
        } else {
            break;
        };
        after = match after {
            Some(at) if std::ptr::eq(next, following) => Some(at + skipped + 1),
            _ => None,
        };
        sel = Some(x);
        cases.push((c, *test, body));
        rest = next;
    }
    if cases.len() < MIN_CASES || cases.iter().any(|(.., body)| breaks(body)) {
        return None;
    }
    // Tests in a row that each fit on their line (`if (x == 1) return 5;`)
    // read well, and take fewer lines than cases.
    if in_a_row {
        let long = cases
            .iter()
            .filter(|(.., body)| text_cost(body, label_used, lines) > 1)
            .count();
        if long * 2 < cases.len() {
            return None;
        }
    }
    // What follows tests whose arms all leave stays behind the `switch`.
    let (default, taken) = match after {
        Some(at) => (&[][..], at),
        None if breaks(rest) || (whole && labelled(rest)) => return None,
        None => (rest, if whole { list.len() } else { 1 }),
    };
    // Arms that are copies of one region (the arms of an `||` of two
    // tests, `or_chains`) are one case with both labels.
    let mut merged: Vec<SwitchCase> = Vec::new();
    for (value, target, body) in cases {
        match merged.iter_mut().find(|other| other.body == body) {
            Some(other) => other.values.push(value),
            None => merged.push(SwitchCase {
                values: vec![value],
                target,
                body: body.to_vec(),
            }),
        }
    }
    let mut cases = merged;
    for case in &mut cases {
        if !super::emit::never_falls_through(&case.body) {
            case.body.push(Node::Break { block: case.target });
        }
    }
    Some(Chain {
        switch: Node::Switch {
            block,
            sel: sel?,
            cases,
            default: (!default.is_empty()).then(|| default.to_vec()),
        },
        taken,
    })
}
