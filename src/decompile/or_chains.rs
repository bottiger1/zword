//! Conditions joined by `||` out of jumps into an `if`'s arm.
//!
//! A test whose arm is the arm of an earlier test is laid out as a jump to
//! that arm when more than two tests share it, or when the shared region
//! is not one the layout copies:
//!
//! ```c
//! if (a) { L: R } else if (b) goto L; else if (c) goto L; else E
//! ```
//!
//! runs `R` exactly when `a || b || c` holds (in that order) and `E`
//! otherwise, so it is `if (a || b || c) R else E`. The label may also
//! head the body of a loop that starts `R` (a `while`'s prelude): a jump
//! there runs the loop from its start, as entering it does. The tree keeps what
//! runs: each `goto L` becomes a copy of `R`, which is what control does
//! there, and the label goes. The printer prints the arms of `if (a) X
//! else { if (b) X else Y }` once, under `a || b`.
//!
//! Only the tests of the `else` chain may jump to the label: every other
//! jump to it (a jump table's case included), a label an indirect jump may
//! reach, a label some jump names inside `R`, or the landing of an
//! indirect jump keeps the tree as it is. Statements between two tests
//! must print nothing (memory joins, hidden saves, labels no jump names);
//! they run before the next test either way.

use std::collections::HashMap;

use super::emit::{MAX_NESTING, Node, Stmt};
use super::hir::BlockId;
use super::structure_merge::Rides;

/// Nodes the copies of shared arms may add to one tree at most.
const MAX_COPIED_NODES: u32 = 2_048;

/// Rewrite the jump chains of the tree; the number of `goto`s removed.
/// `rides` tells whether an assignment may print in the test behind it.
pub(super) fn joined(
    nodes: &mut [Node],
    label_used: &mut [bool],
    kept: &[bool],
    rides: &Rides<'_>,
) -> u32 {
    let mut jumps = HashMap::new();
    count_jumps(nodes, &mut jumps, 0);
    let mut state = State {
        label_used,
        kept,
        rides,
        jumps,
        budget: MAX_COPIED_NODES,
        removed: 0,
    };
    state.rewrite(nodes, 0);
    state.removed
}

struct State<'a> {
    label_used: &'a mut [bool],
    /// Labels an indirect jump may reach: they stay.
    kept: &'a [bool],
    rides: &'a Rides<'a>,
    /// `goto`s in the tree by target.
    jumps: HashMap<BlockId, u32>,
    budget: u32,
    removed: u32,
}

fn count_jumps(nodes: &[Node], jumps: &mut HashMap<BlockId, u32>, depth: usize) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    for node in nodes {
        match node {
            Node::Goto { target, .. } => *jumps.entry(*target).or_default() += 1,
            // A landing continues with a jump to its target.
            Node::Landing { target, .. } => *jumps.entry(*target).or_default() += 1,
            // A jump table names the targets of its cases.
            Node::Switch { cases, .. } => {
                for case in cases {
                    *jumps.entry(case.target).or_default() += 1;
                }
            }
            _ => {}
        }
        for list in children(node) {
            count_jumps(list, jumps, depth + 1);
        }
    }
}

fn children(node: &Node) -> Vec<&Vec<Node>> {
    match node {
        Node::If { then_, else_, .. } => vec![then_, else_],
        Node::While { prelude, body, .. } => vec![prelude, body],
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => vec![body],
        Node::Switch { cases, default, .. } => cases
            .iter()
            .map(|case| &case.body)
            .chain(default.as_ref())
            .collect(),
        _ => Vec::new(),
    }
}

fn children_mut(node: &mut Node) -> Vec<&mut Vec<Node>> {
    match node {
        Node::If { then_, else_, .. } => vec![then_, else_],
        Node::While { prelude, body, .. } => vec![prelude, body],
        Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => vec![body],
        Node::Switch { cases, default, .. } => cases
            .iter_mut()
            .map(|case| &mut case.body)
            .chain(default.as_mut())
            .collect(),
        _ => Vec::new(),
    }
}

/// The label control reaches first in `nodes`: one leading the list, or
/// one heading the body of a loop that leads it (the prelude of a
/// `while`), where entering runs the loop from its start.
fn head_label(nodes: &[Node], depth: usize) -> Option<BlockId> {
    if depth > MAX_NESTING * 2 {
        return None;
    }
    match nodes.first()? {
        Node::Label(label) => Some(*label),
        Node::DoWhile { body, .. } | Node::Loop { body, .. } => head_label(body, depth + 1),
        Node::While { prelude, .. } => head_label(prelude, depth + 1),
        _ => None,
    }
}

/// Take away the label `head_label` finds.
fn strip_head(nodes: &mut Vec<Node>, depth: usize) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    match nodes.first_mut() {
        Some(Node::Label(_)) => {
            nodes.remove(0);
        }
        Some(Node::DoWhile { body, .. } | Node::Loop { body, .. }) => strip_head(body, depth + 1),
        Some(Node::While { prelude, .. }) => strip_head(prelude, depth + 1),
        _ => {}
    }
}

fn is_jump_to(nodes: &[Node], label: BlockId) -> bool {
    matches!(nodes, [Node::Goto { target, .. }] if *target == label)
}

impl State<'_> {
    fn used(&self, block: BlockId) -> bool {
        self.label_used.get(block as usize).copied().unwrap_or(true)
    }

    /// Whether a node prints nothing and passes control straight on.
    fn silent(&self, node: &Node) -> bool {
        match node {
            Node::Label(block) => !self.used(*block),
            Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. }) => true,
            _ => false,
        }
    }

    /// Whether a region may be copied: no label a jump names other than
    /// `own`, the one that goes, and no landing in it.
    fn copyable(&self, nodes: &[Node], own: BlockId, depth: usize) -> bool {
        depth <= MAX_NESTING * 2
            && nodes.iter().all(|node| {
                !matches!(node, Node::Landing { .. })
                    && !matches!(node, Node::Label(block) if *block != own && self.used(*block))
                    && children(node)
                        .into_iter()
                        .all(|list| self.copyable(list, own, depth + 1))
            })
    }

    fn rewrite(&mut self, nodes: &mut [Node], depth: usize) {
        if depth > MAX_NESTING {
            return;
        }
        for node in nodes.iter_mut() {
            self.chain(node);
            for list in children_mut(node) {
                self.rewrite(list, depth + 1);
            }
        }
    }

    /// The next test of a chain whose failed tests jump to `label`, `if (b)
    /// goto L; else <rest>`, where it is all that prints but for an
    /// assignment before it that the test can print. Whether the jump is
    /// its `else` arm.
    fn link(&self, nodes: &[Node], label: BlockId) -> Option<(usize, bool)> {
        let mut rider = None;
        let index = nodes.iter().position(|node| match node {
            node if self.silent(node) => false,
            Node::Stmt(statement) if rider.is_none() => {
                rider = Some(statement);
                false
            }
            _ => true,
        })?;
        let Node::If {
            cond, then_, else_, ..
        } = &nodes[index]
        else {
            return None;
        };
        if rider.is_some_and(|statement| !(self.rides)(statement, cond)) {
            return None;
        }
        let jumps = [then_, else_].map(|arm| is_jump_to(arm, label));
        let lone = nodes[index + 1..].iter().all(|node| self.silent(node));
        (lone && jumps[0] != jumps[1]).then_some((index, jumps[1]))
    }

    /// The label that starts `labeled` and the number of tests of the
    /// chain in `other` that jump to it, when they are all its jumps.
    fn links(&self, labeled: &[Node], other: &[Node]) -> Option<(BlockId, u32)> {
        let label = head_label(labeled, 0)?;
        if !self.used(label)
            || self.kept.get(label as usize).copied().unwrap_or(false)
            || !self.copyable(labeled, label, 0)
        {
            return None;
        }
        // Each link's test jumps to the label on one arm and goes on to
        // the next link on the other.
        let mut links = 0;
        let mut at = other;
        while let Some((index, swap)) = self.link(at, label) {
            let Node::If { then_, else_, .. } = &at[index] else {
                break;
            };
            at = if swap { then_ } else { else_ };
            links += 1;
        }
        (links > 0 && self.jumps.get(&label).copied() == Some(links)).then_some((label, links))
    }

    /// Rewrite `if (a) { L: R } else <chain>` at `node`, or the same with
    /// the arms the other way round.
    fn chain(&mut self, node: &mut Node) {
        let Node::If {
            cond, then_, else_, ..
        } = node
        else {
            return;
        };
        let (label, links, swap) = if let Some((label, links)) = self.links(then_, else_) {
            (label, links, false)
        } else if let Some((label, links)) = self.links(else_, then_) {
            (label, links, true)
        } else {
            return;
        };
        let labeled = if swap { &*else_ } else { &*then_ };
        let mut region: Vec<Node> = labeled.to_vec();
        strip_head(&mut region, 0);
        let size = count(&region, self.budget.saturating_add(1)).saturating_mul(links);
        if size > self.budget {
            return;
        }
        self.budget -= size;
        if swap {
            std::mem::swap(then_, else_);
            cond.negate = !cond.negate;
        }
        // The copies jump where the region does, once more each.
        let mut copied = HashMap::new();
        count_jumps(&region, &mut copied, 0);
        for (target, jumps) in copied {
            *self.jumps.entry(target).or_default() += jumps * links;
        }
        strip_head(then_, 0);
        self.label_used[label as usize] = false;
        self.jumps.remove(&label);
        self.removed += links;
        let mut at: &mut Vec<Node> = else_;
        for _ in 0..links {
            let Some((index, swap)) = self.link(at, label) else {
                return;
            };
            let Node::If {
                cond,
                then_: t,
                else_: e,
                ..
            } = &mut at[index]
            else {
                return;
            };
            if swap {
                std::mem::swap(t, e);
                cond.negate = !cond.negate;
            }
            *t = region.clone();
            at = e;
        }
    }
}

fn count(nodes: &[Node], limit: u32) -> u32 {
    fn walk(nodes: &[Node], limit: u32, total: &mut u32) {
        for node in nodes {
            if *total >= limit {
                return;
            }
            *total += 1;
            for list in children(node) {
                walk(list, limit, total);
            }
        }
    }
    let mut total = 0;
    walk(nodes, limit, &mut total);
    total.min(limit)
}

#[cfg(test)]
mod tests {
    use super::super::emit::Cond;
    use super::*;

    fn effect(value: u32) -> Node {
        Node::Stmt(Stmt::Effect {
            value,
            binds: Vec::new(),
        })
    }

    fn test(value: u32, then_: Vec<Node>, else_: Vec<Node>) -> Node {
        Node::If {
            block: value,
            cond: Cond {
                value,
                negate: false,
            },
            then_,
            else_,
        }
    }

    fn jump(target: BlockId) -> Vec<Node> {
        vec![Node::Goto { block: 0, target }]
    }

    fn chain_tree() -> Vec<Node> {
        vec![test(
            1,
            vec![Node::Label(9), effect(20), effect(21)],
            vec![test(2, jump(9), vec![test(3, vec![effect(30)], jump(9))])],
        )]
    }

    #[test]
    fn jumps_from_an_else_chain_become_copies_of_the_arm() {
        let mut nodes = chain_tree();
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 2);
        assert!(!label_used[9]);
        let arm = vec![effect(20), effect(21)];
        assert_eq!(
            nodes,
            vec![test(
                1,
                arm.clone(),
                vec![test(
                    2,
                    arm.clone(),
                    vec![Node::If {
                        block: 3,
                        cond: Cond {
                            value: 3,
                            negate: true
                        },
                        then_: arm,
                        else_: vec![effect(30)],
                    }]
                )]
            )]
        );
    }

    #[test]
    fn another_jump_to_the_label_keeps_the_tree() {
        let mut nodes = chain_tree();
        nodes.extend(jump(9));
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        let before = nodes.clone();
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 0);
        assert_eq!(nodes, before);
        assert!(label_used[9]);
    }

    #[test]
    fn a_statement_before_a_test_or_a_named_label_in_the_arm_keeps_the_tree() {
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        label_used[8] = true;
        let mut nodes = vec![test(
            1,
            vec![Node::Label(9), effect(20)],
            vec![effect(5), test(2, jump(9), vec![])],
        )];
        let before = nodes.clone();
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 0);
        assert_eq!(nodes, before);
        let mut nodes = vec![
            test(
                1,
                vec![Node::Label(9), Node::Label(8), effect(20)],
                vec![test(2, jump(9), vec![])],
            ),
            Node::Goto {
                block: 0,
                target: 8,
            },
        ];
        let before = nodes.clone();
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 0);
        assert_eq!(nodes, before);
    }

    #[test]
    fn copied_jumps_count_for_their_own_labels() {
        // The copied arm jumps to label 8 too, outside label 8's chain, so
        // that chain stays.
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        label_used[8] = true;
        let mut nodes = vec![
            test(
                1,
                vec![
                    Node::Label(9),
                    effect(20),
                    Node::Goto {
                        block: 0,
                        target: 8,
                    },
                ],
                vec![test(2, jump(9), vec![])],
            ),
            test(
                4,
                vec![Node::Label(8), effect(40)],
                vec![test(5, jump(8), vec![])],
            ),
        ];
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 1);
        assert!(label_used[8]);
    }

    #[test]
    fn a_label_in_the_else_arm_swaps_the_arms_only_when_the_chain_holds() {
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        let mut nodes = vec![test(
            1,
            vec![test(2, jump(9), vec![])],
            vec![Node::Label(9), effect(20)],
        )];
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 1);
        assert_eq!(
            nodes,
            vec![Node::If {
                block: 1,
                cond: Cond {
                    value: 1,
                    negate: true
                },
                then_: vec![effect(20)],
                else_: vec![test(2, vec![effect(20)], vec![])],
            }]
        );
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        let mut nodes = vec![test(
            1,
            vec![effect(5), test(2, jump(9), vec![])],
            vec![Node::Label(9), effect(20)],
        )];
        let before = nodes.clone();
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 0);
        assert_eq!(nodes, before);
    }

    #[test]
    fn a_case_of_a_jump_table_naming_the_label_keeps_the_tree() {
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        let mut nodes = chain_tree();
        nodes.push(Node::Switch {
            block: 6,
            sel: 6,
            cases: vec![super::super::emit::SwitchCase {
                values: vec![1],
                target: 9,
                body: Vec::new(),
            }],
            default: None,
        });
        let before = nodes.clone();
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 0);
        assert_eq!(nodes, before);
    }

    #[test]
    fn a_label_heading_a_loop_body_joins_the_loop_and_one_in_a_while_body_does_not() {
        let mut label_used = vec![false; 10];
        label_used[9] = true;
        let do_loop = |head: Option<BlockId>| {
            let mut body: Vec<Node> = head.map(Node::Label).into_iter().collect();
            body.push(effect(20));
            Node::DoWhile {
                latch: 4,
                body,
                cond: Cond {
                    value: 4,
                    negate: false,
                },
            }
        };
        let mut nodes = vec![test(
            1,
            vec![do_loop(Some(9)), effect(21)],
            vec![test(2, jump(9), vec![effect(30)])],
        )];
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 1);
        assert!(!label_used[9]);
        let arm = vec![do_loop(None), effect(21)];
        assert_eq!(
            nodes,
            vec![test(1, arm.clone(), vec![test(2, arm, vec![effect(30)])])]
        );
        // Entering a `while`'s body skips its test.
        label_used[9] = true;
        let mut nodes = vec![test(
            1,
            vec![Node::While {
                header: 4,
                prelude: Vec::new(),
                cond: Cond {
                    value: 4,
                    negate: false,
                },
                body: vec![Node::Label(9), effect(20)],
            }],
            vec![test(2, jump(9), vec![effect(30)])],
        )];
        let before = nodes.clone();
        assert_eq!(joined(&mut nodes, &mut label_used, &[], &|_, _| false), 0);
        assert_eq!(nodes, before);
    }
}
