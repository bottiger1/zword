//! Loop tests out of `while (true)`.
//!
//! A loop the layout could not give a test of its own leaves by `break`.
//! Two shapes of it are a tested loop as they stand:
//!
//! ```c
//! while (true) { if (c) break; B }      // while (!c) { B }
//! while (true) { B if (c) break; }      // do { B } while (!c);
//! ```
//!
//! The first holds when nothing but labels and statements that print
//! nothing come before the test: they form the `while`'s prelude, which
//! runs before each test as it did at the top of each iteration, and a
//! `continue` reaches the test either way. Once the printer's plan is
//! known ([`tested_with`]), a call folded into the test prints nothing of
//! its own either: `v = f(); if (!v) break;` is `while (f())`, the call
//! running in the prelude; a fold the test does not print fails, and the
//! text is printed again from the tree as it was. An `else` arm of the test, or
//! the other arm when the `break` is in the `else`, goes first in the body.
//!
//! The second holds when no `continue` of the loop is in `B`: in a
//! `do`/`while` it would run the test, in `while (true)` it skips it. When
//! the `break` follows copies into the variables of what comes after the
//! loop (`if (c) { v = x; break; }`) and no other `break` leaves the loop,
//! the copies run after the loop instead: the test failing is then the
//! only way out that reaches them, and nothing runs in between.
//!
//! The tree is rewritten, so the evaluator runs what is printed.

use super::emit::{Cond, MAX_NESTING, Node, Stmt};

/// Rewrite every `while (true)` of the tree that has one of the shapes.
pub(super) fn tested(nodes: &mut Vec<Node>) {
    rewrite(nodes, &|_| false, 0);
}

/// [`tested`] once the printer's plan is known: a statement `quiet` says
/// prints nothing of its own (a call folded into the test that reads it,
/// or one left out) may stand before the test too. It runs in the
/// prelude, before each test, as it did at the top of each iteration.
pub(super) fn tested_with(nodes: &mut Vec<Node>, quiet: &dyn Fn(&Stmt) -> bool) {
    rewrite(nodes, quiet, 0);
}

/// Whether [`tested_with`] would rewrite a loop of the tree into a
/// `while`.
pub(super) fn testable(nodes: &[Node], quiet: &dyn Fn(&Stmt) -> bool) -> bool {
    testable_in(nodes, quiet, 0)
}

fn testable_in(nodes: &[Node], quiet: &dyn Fn(&Stmt) -> bool, depth: usize) -> bool {
    if depth > MAX_NESTING {
        return false;
    }
    nodes.iter().any(|node| match node {
        Node::Loop { body, .. } => {
            body.iter()
                .find(|node| !silent(node, quiet))
                .is_some_and(|node| {
                    matches!(node, Node::If { then_, else_, .. }
                        if is_break(then_) || is_break(else_))
                })
                || testable_in(body, quiet, depth + 1)
        }
        Node::If { then_, else_, .. } => {
            testable_in(then_, quiet, depth + 1) || testable_in(else_, quiet, depth + 1)
        }
        Node::While { prelude, body, .. } => {
            testable_in(prelude, quiet, depth + 1) || testable_in(body, quiet, depth + 1)
        }
        Node::DoWhile { body, .. } | Node::Once { body } => testable_in(body, quiet, depth + 1),
        Node::Switch { cases, default, .. } => {
            cases
                .iter()
                .any(|case| testable_in(&case.body, quiet, depth + 1))
                || default
                    .as_deref()
                    .is_some_and(|default| testable_in(default, quiet, depth + 1))
        }
        _ => false,
    })
}

fn rewrite(nodes: &mut Vec<Node>, quiet: &dyn Fn(&Stmt) -> bool, depth: usize) {
    if depth > MAX_NESTING {
        return;
    }
    let mut index = 0;
    while index < nodes.len() {
        let mut after = Vec::new();
        if let Node::Loop { header, body } = &mut nodes[index] {
            if let Some(replaced) = top_tested(*header, body, quiet) {
                nodes[index] = replaced;
            } else if let Some((replaced, copies)) = bottom_tested(body) {
                nodes[index] = replaced;
                after = copies;
            }
        }
        match &mut nodes[index] {
            Node::If { then_, else_, .. } => {
                rewrite(then_, quiet, depth + 1);
                rewrite(else_, quiet, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                rewrite(prelude, quiet, depth + 1);
                rewrite(body, quiet, depth + 1);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                rewrite(body, quiet, depth + 1)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    rewrite(&mut case.body, quiet, depth + 1);
                }
                if let Some(default) = default {
                    rewrite(default, quiet, depth + 1);
                }
            }
            _ => {}
        }
        index += 1;
        let count = after.len();
        nodes.splice(index..index, after);
        index += count;
    }
}

/// Whether a node prints nothing and passes control straight on.
fn silent(node: &Node, quiet: &dyn Fn(&Stmt) -> bool) -> bool {
    match node {
        Node::Label(_) | Node::Stmt(Stmt::MemJoin { .. } | Stmt::HiddenSave { .. }) => true,
        Node::Stmt(statement) => quiet(statement),
        _ => false,
    }
}

fn is_break(nodes: &[Node]) -> bool {
    matches!(nodes, [Node::Break { .. }])
}

/// `while (true) { prelude; if (c) break; B }` as `prelude; while (!c) { B }`.
fn top_tested(header: u32, body: &mut Vec<Node>, quiet: &dyn Fn(&Stmt) -> bool) -> Option<Node> {
    let at = body.iter().position(|node| !silent(node, quiet))?;
    let Node::If {
        cond, then_, else_, ..
    } = &body[at]
    else {
        return None;
    };
    let (cond, first) = if is_break(then_) {
        (
            Cond {
                value: cond.value,
                negate: !cond.negate,
            },
            else_,
        )
    } else if is_break(else_) {
        (*cond, then_)
    } else {
        return None;
    };
    let first = first.clone();
    let rest = body.split_off(at + 1);
    body.truncate(at);
    let prelude = std::mem::take(body);
    let mut inner = first;
    inner.extend(rest);
    Some(Node::While {
        header,
        prelude,
        cond,
        body: inner,
    })
}

/// `while (true) { B if (c) { copies; break; } }` as
/// `do { B } while (!c); copies`.
fn bottom_tested(body: &mut Vec<Node>) -> Option<(Node, Vec<Node>)> {
    let (last, rest) = body.split_last()?;
    let Node::If {
        block,
        cond,
        then_,
        else_,
    } = last
    else {
        return None;
    };
    if !else_.is_empty() || continues(rest) {
        return None;
    }
    let (Node::Break { .. }, copies) = then_.split_last()? else {
        return None;
    };
    if !copies.iter().all(|node| {
        matches!(
            node,
            Node::Stmt(
                Stmt::Copy { .. }
                    | Stmt::Move { .. }
                    | Stmt::MemJoin { .. }
                    | Stmt::HiddenSave { .. }
            )
        )
    }) {
        return None;
    }
    if !copies.is_empty() && breaks(rest) {
        return None;
    }
    let copies = copies.to_vec();
    let latch = *block;
    let cond = Cond {
        value: cond.value,
        negate: !cond.negate,
    };
    body.pop();
    let body = std::mem::take(body);
    Some((Node::DoWhile { latch, body, cond }, copies))
}

/// Whether `nodes` hold a `continue` of the loop they are the body of:
/// one not inside a loop nested in it.
fn continues(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Continue { .. } => true,
        Node::If { then_, else_, .. } => continues(then_) || continues(else_),
        Node::Once { body } => continues(body),
        Node::Switch { cases, default, .. } => {
            cases.iter().any(|case| continues(&case.body))
                || default.as_deref().is_some_and(continues)
        }
        _ => false,
    })
}

/// Whether `nodes` hold a `break` of the loop they are the body of: one
/// not inside a loop, switch or once block nested in it.
fn breaks(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Break { .. } => true,
        Node::If { then_, else_, .. } => breaks(then_) || breaks(else_),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test(value: u32, then_: Vec<Node>, else_: Vec<Node>) -> Node {
        Node::If {
            block: 7,
            cond: Cond {
                value,
                negate: false,
            },
            then_,
            else_,
        }
    }

    fn effect(value: u32) -> Node {
        Node::Stmt(Stmt::Effect {
            value,
            binds: Vec::new(),
        })
    }

    fn copy(var: u32) -> Node {
        Node::Stmt(Stmt::Copy { var, source: 9 })
    }

    #[test]
    fn a_break_first_makes_a_while_with_the_test_inverted() {
        let mut nodes = vec![Node::Loop {
            header: 1,
            body: vec![
                Node::Label(1),
                test(3, vec![Node::Break { block: 1 }], vec![effect(4)]),
                effect(5),
            ],
        }];
        tested(&mut nodes);
        assert_eq!(
            nodes,
            vec![Node::While {
                header: 1,
                prelude: vec![Node::Label(1)],
                cond: Cond {
                    value: 3,
                    negate: true
                },
                body: vec![effect(4), effect(5)],
            }]
        );
    }

    #[test]
    fn a_statement_before_the_test_keeps_the_loop() {
        let body = vec![effect(2), test(3, vec![Node::Break { block: 1 }], vec![])];
        let mut nodes = vec![Node::Loop {
            header: 1,
            body: body.clone(),
        }];
        // The trailing test still makes a do/while.
        tested(&mut nodes);
        assert!(matches!(&nodes[..], [Node::DoWhile { body: b, .. }] if b == &body[..1]));
        let mut nodes = vec![Node::Loop {
            header: 1,
            body: vec![
                effect(2),
                test(3, vec![Node::Break { block: 1 }], vec![]),
                effect(4),
            ],
        }];
        tested(&mut nodes);
        assert!(matches!(&nodes[..], [Node::Loop { .. }]));
    }

    #[test]
    fn a_break_last_makes_a_do_while_and_its_copies_follow_the_loop() {
        let mut nodes = vec![
            Node::Loop {
                header: 1,
                body: vec![
                    Node::Label(1),
                    effect(2),
                    test(3, vec![copy(0), Node::Break { block: 7 }], vec![]),
                ],
            },
            effect(8),
        ];
        tested(&mut nodes);
        assert_eq!(
            nodes,
            vec![
                Node::DoWhile {
                    latch: 7,
                    body: vec![Node::Label(1), effect(2)],
                    cond: Cond {
                        value: 3,
                        negate: true
                    },
                },
                copy(0),
                effect(8),
            ]
        );
    }

    #[test]
    fn a_continue_or_another_break_keeps_the_loop() {
        for (inner, copies) in [
            (Node::Continue { block: 2 }, vec![]),
            (Node::Break { block: 2 }, vec![copy(0)]),
        ] {
            let mut then_ = copies;
            then_.push(Node::Break { block: 7 });
            let mut nodes = vec![Node::Loop {
                header: 1,
                body: vec![
                    effect(2),
                    test(4, vec![inner.clone()], vec![]),
                    test(3, then_, vec![]),
                ],
            }];
            tested(&mut nodes);
            assert!(matches!(&nodes[..], [Node::Loop { .. }]), "{inner:?}");
        }
        // A continue inside a once block still continues the loop.
        let mut nodes = vec![Node::Loop {
            header: 1,
            body: vec![
                Node::Once {
                    body: vec![test(4, vec![Node::Continue { block: 2 }], vec![])],
                },
                test(3, vec![Node::Break { block: 7 }], vec![]),
            ],
        }];
        tested(&mut nodes);
        assert!(matches!(&nodes[..], [Node::Loop { .. }]));
    }

    #[test]
    fn a_call_the_test_folds_goes_into_the_prelude() {
        let loop_ = || Node::Loop {
            header: 1,
            body: vec![
                Node::Label(1),
                effect(2),
                test(3, vec![Node::Break { block: 1 }], vec![]),
                effect(5),
            ],
        };
        let folded = |statement: &Stmt| matches!(statement, Stmt::Effect { value: 2, .. });
        let mut nodes = vec![loop_()];
        tested(&mut nodes);
        assert!(!testable(&nodes, &|_| false));
        assert!(matches!(&nodes[..], [Node::Loop { .. }]));
        assert!(testable(&nodes, &folded));
        tested_with(&mut nodes, &folded);
        assert_eq!(
            nodes,
            vec![Node::While {
                header: 1,
                prelude: vec![Node::Label(1), effect(2)],
                cond: Cond {
                    value: 3,
                    negate: true
                },
                body: vec![effect(5)],
            }]
        );
    }
}
