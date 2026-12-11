//! Jumps that `break` or `continue` already make.
//!
//! A `break` goes on right after the loop, `switch` or once block that
//! holds it; a `continue` of a `while (true)` loop goes on at the top of
//! its body. A `goto L` whose innermost such construct is directly
//! followed by `L` (only labels and memory joins between, which do
//! nothing) is that `break`; one whose innermost loop is a `while (true)`
//! whose body starts with `L` (with the same nodes before it), not crossing
//! a once block on the way, is that `continue`. A `goto L` directly
//! followed by `L` in its own list (the same nodes between) jumps where
//! control goes anyway, and goes. The tree is rewritten, so the evaluator
//! runs what is printed. A label no jump names afterwards is no longer
//! printed, unless an indirect jump may reach it.

use std::collections::HashMap;

use super::emit::{MAX_NESTING, Node, Stmt};
use super::hir::BlockId;

/// Rewrite the jumps of the tree; the number of `goto`s replaced.
pub(super) fn exits(nodes: &mut Vec<Node>, label_used: &mut [bool], kept: &[bool]) -> u32 {
    let mut replaced: HashMap<BlockId, u32> = HashMap::new();
    rewrite(nodes, &[], None, &mut replaced, 0);
    falls_through(nodes, &mut replaced, 0);
    if replaced.is_empty() {
        return 0;
    }
    let mut left: HashMap<BlockId, u32> = HashMap::new();
    named(nodes, &mut left, 0);
    for &label in replaced.keys() {
        let slot = label as usize;
        if !left.contains_key(&label)
            && !kept.get(slot).copied().unwrap_or(true)
            && let Some(used) = label_used.get_mut(slot)
        {
            *used = false;
        }
    }
    replaced.values().sum()
}

/// Take out each `goto` that the label it names directly follows.
fn falls_through(nodes: &mut Vec<Node>, removed: &mut HashMap<BlockId, u32>, depth: usize) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    let mut index = 0;
    while index < nodes.len() {
        if let Node::Goto { target, .. } = nodes[index]
            && labels_from(nodes, index + 1).contains(&target)
        {
            nodes.remove(index);
            *removed.entry(target).or_default() += 1;
            continue;
        }
        match &mut nodes[index] {
            Node::If { then_, else_, .. } => {
                falls_through(then_, removed, depth + 1);
                falls_through(else_, removed, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                falls_through(prelude, removed, depth + 1);
                falls_through(body, removed, depth + 1);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                falls_through(body, removed, depth + 1)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    falls_through(&mut case.body, removed, depth + 1);
                }
                if let Some(default) = default {
                    falls_through(default, removed, depth + 1);
                }
            }
            _ => {}
        }
        index += 1;
    }
}

/// The labels at `nodes[from..]` before anything that does something.
fn labels_from(nodes: &[Node], from: usize) -> Vec<BlockId> {
    let mut labels = Vec::new();
    for node in &nodes[from.min(nodes.len())..] {
        match node {
            Node::Label(block) => labels.push(*block),
            Node::Stmt(Stmt::MemJoin { .. }) => {}
            _ => break,
        }
    }
    labels
}

/// `breaks`: the labels right after the innermost construct a `break`
/// leaves; `continues`: the labels at the top of the innermost loop's body
/// when a `continue` goes there.
fn rewrite(
    nodes: &mut [Node],
    breaks: &[BlockId],
    continues: Option<&[BlockId]>,
    replaced: &mut HashMap<BlockId, u32>,
    depth: usize,
) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    for index in 0..nodes.len() {
        if let Node::Goto { block, target } = nodes[index] {
            if breaks.contains(&target) {
                nodes[index] = Node::Break { block };
                *replaced.entry(target).or_default() += 1;
            } else if continues.is_some_and(|top| top.contains(&target)) {
                nodes[index] = Node::Continue { block };
                *replaced.entry(target).or_default() += 1;
            }
            continue;
        }
        let after = labels_from(nodes, index + 1);
        match &mut nodes[index] {
            Node::If { then_, else_, .. } => {
                rewrite(then_, breaks, continues, replaced, depth + 1);
                rewrite(else_, breaks, continues, replaced, depth + 1);
            }
            Node::Loop { body, .. } => {
                let top = labels_from(body, 0);
                rewrite(body, &after, Some(&top), replaced, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                rewrite(prelude, breaks, continues, replaced, depth + 1);
                rewrite(body, &after, Some(&[]), replaced, depth + 1);
            }
            Node::DoWhile { body, .. } => rewrite(body, &after, Some(&[]), replaced, depth + 1),
            // A `continue` in `do { } while (0)` would leave the block.
            Node::Once { body } => rewrite(body, &after, None, replaced, depth + 1),
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    rewrite(&mut case.body, &after, continues, replaced, depth + 1);
                }
                if let Some(default) = default {
                    rewrite(default, &after, continues, replaced, depth + 1);
                }
            }
            _ => {}
        }
    }
}

/// Jumps by target, landings of indirect jumps included.
fn named(nodes: &[Node], jumps: &mut HashMap<BlockId, u32>, depth: usize) {
    if depth > MAX_NESTING * 2 {
        return;
    }
    for node in nodes {
        match node {
            Node::Goto { target, .. } | Node::Landing { target, .. } => {
                *jumps.entry(*target).or_default() += 1
            }
            Node::If { then_, else_, .. } => {
                named(then_, jumps, depth + 1);
                named(else_, jumps, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                named(prelude, jumps, depth + 1);
                named(body, jumps, depth + 1);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                named(body, jumps, depth + 1)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    *jumps.entry(case.target).or_default() += 1;
                    named(&case.body, jumps, depth + 1);
                }
                if let Some(default) = default {
                    named(default, jumps, depth + 1);
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decompile::emit::Cond;

    fn goto(target: BlockId) -> Node {
        Node::Goto { block: 0, target }
    }

    fn test(then_: Vec<Node>) -> Node {
        Node::If {
            block: 1,
            cond: Cond {
                value: 1,
                negate: false,
            },
            then_,
            else_: Vec::new(),
        }
    }

    fn effect(value: u32) -> Node {
        Node::Stmt(Stmt::Effect {
            value,
            binds: Vec::new(),
        })
    }

    #[test]
    fn a_jump_past_its_loop_is_a_break_and_to_its_top_a_continue() {
        let mut nodes = vec![
            Node::Loop {
                header: 2,
                body: vec![
                    Node::Label(2),
                    effect(3),
                    test(vec![goto(9)]),
                    test(vec![goto(2)]),
                    effect(4),
                ],
            },
            Node::Stmt(Stmt::MemJoin { phi: 5 }),
            Node::Label(9),
            effect(6),
        ];
        let mut label_used = vec![true; 10];
        assert_eq!(exits(&mut nodes, &mut label_used, &[false; 10]), 2);
        let Node::Loop { body, .. } = &nodes[0] else {
            panic!()
        };
        assert_eq!(body[2], test(vec![Node::Break { block: 0 }]));
        assert_eq!(body[3], test(vec![Node::Continue { block: 0 }]));
        assert!(!label_used[9] && !label_used[2]);
    }

    #[test]
    fn a_once_block_or_a_tested_loop_takes_no_continue_and_a_statement_no_break() {
        let mut nodes = vec![
            Node::Loop {
                header: 2,
                body: vec![
                    Node::Label(2),
                    Node::Once {
                        body: vec![test(vec![goto(2)])],
                    },
                    Node::DoWhile {
                        latch: 3,
                        body: vec![Node::Label(4), test(vec![goto(4)])],
                        cond: Cond {
                            value: 1,
                            negate: false,
                        },
                    },
                    test(vec![goto(9)]),
                ],
            },
            effect(6),
            Node::Label(9),
        ];
        let before = nodes.clone();
        let mut label_used = vec![true; 10];
        assert_eq!(exits(&mut nodes, &mut label_used, &[false; 10]), 0);
        assert_eq!(nodes, before);
    }

    #[test]
    fn a_label_an_indirect_jump_reaches_stays_named() {
        let mut nodes = vec![
            Node::Loop {
                header: 2,
                body: vec![test(vec![goto(9)])],
            },
            Node::Label(9),
        ];
        let mut label_used = vec![true; 10];
        let mut kept = [false; 10];
        kept[9] = true;
        assert_eq!(exits(&mut nodes, &mut label_used, &kept), 1);
        assert!(label_used[9]);
    }

    #[test]
    fn a_jump_to_the_label_after_it_goes() {
        let mut nodes = vec![
            test(vec![goto(9)]),
            effect(3),
            goto(9),
            Node::Stmt(Stmt::MemJoin { phi: 5 }),
            Node::Label(9),
            effect(4),
        ];
        let mut label_used = vec![true; 10];
        assert_eq!(exits(&mut nodes, &mut label_used, &[false; 10]), 1);
        assert_eq!(nodes.len(), 5);
        assert!(!nodes.iter().any(|node| *node == goto(9)));
        // The jump from the `if` still names the label.
        assert!(label_used[9]);
    }
}
