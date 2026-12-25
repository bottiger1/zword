//! Tests of tails written once.
//!
//! The expected trees are worked out by hand; [`traces`] runs a tree on
//! every outcome of its tests, so that what a rewrite must keep is told by
//! the tree it came from.

use super::*;
use crate::decompile::emit::{Cond, SwitchCase};
use crate::decompile::origin::Evidence;
use crate::decompile::rules::tests::Sketch;

/// Blocks below this end in no jump table.
const TABLES: u32 = 50;
const VALUES: u64 = 4;

fn function() -> Function {
    let mut sketch = Sketch::new();
    for _ in 1..60 {
        sketch.block();
    }
    for block in TABLES..60 {
        sketch.function.blocks[block as usize].term = Terminator::Switch {
            sel: 0,
            cases: (0..VALUES).map(|value| (value, 1)).collect(),
            default: None,
            evidence: Evidence::Insn { instruction: 0 },
        };
    }
    sketch.function
}

fn effect(value: u32) -> Node {
    Node::Stmt(Stmt::Effect {
        value,
        binds: Vec::new(),
    })
}

fn branch(block: u32, then_: Vec<Node>, else_: Vec<Node>) -> Node {
    Node::If {
        block,
        cond: Cond {
            value: block,
            negate: false,
        },
        then_,
        else_,
    }
}

fn negated(mut node: Node) -> Node {
    if let Node::If { cond, .. } = &mut node {
        cond.negate = !cond.negate;
    }
    node
}

fn select(block: u32, cases: Vec<(Vec<u64>, Vec<Node>)>, default: Option<Vec<Node>>) -> Node {
    Node::Switch {
        block,
        sel: 0,
        cases: cases
            .into_iter()
            .map(|(values, body)| SwitchCase {
                values,
                target: 1,
                body,
            })
            .collect(),
        default,
    }
}

/// Block 5's tail: an effect and its exit.
fn tail() -> Vec<Node> {
    vec![effect(1), Node::Exit { block: 5 }]
}

fn with(mut before: Vec<Node>, after: Vec<Node>) -> Vec<Node> {
    before.extend(after);
    before
}

fn run(nodes: &mut Vec<Node>, used: &[bool]) -> u32 {
    let function = function();
    let ends = Ends {
        function: &function,
        used,
        lines: &Lines {
            silent: &|_| false,
            folds: &|_| false,
            rides: &|_, _| false,
            returned: &|_, _| false,
        },
        tests: Cell::new(0),
        gone: Cell::new(0),
    };
    ends.shared(nodes)
}

enum End {
    On,
    Break,
    Continue,
    Done,
}

/// Steps after which a run is cut off: its loops may never end.
const STEPS: usize = 150;

/// Run a list: each statement, test and exit goes into `trace`. `outcome`
/// gives a test's by its block and the steps made, and a selector's value,
/// which for a jump table is one of its rows.
fn walk(nodes: &[Node], outcome: &dyn Fn(u32, usize) -> u64, trace: &mut Vec<String>) -> End {
    for node in nodes {
        if trace.len() >= STEPS {
            return End::Done;
        }
        let end = match node {
            Node::Stmt(Stmt::Effect { value, .. }) => {
                trace.push(format!("effect {value}"));
                End::On
            }
            Node::Label(_) => End::On,
            Node::If {
                block,
                cond,
                then_,
                else_,
            } => {
                trace.push(format!("test {block}"));
                let holds = (outcome(*block, trace.len()) & 1 == 1) != cond.negate;
                walk(if holds { then_ } else { else_ }, outcome, trace)
            }
            Node::Switch {
                block,
                cases,
                default,
                ..
            } => {
                trace.push(format!("switch {block}"));
                let rows = if *block >= TABLES { VALUES } else { VALUES + 2 };
                let value = outcome(*block, trace.len()) % rows;
                let from = cases.iter().position(|case| case.values.contains(&value));
                assert!(
                    *block < TABLES || from.is_some() || default.is_some(),
                    "a value the table has no row for"
                );
                let mut bodies: Vec<&[Node]> = Vec::new();
                if let Some(from) = from {
                    bodies.extend(cases[from..].iter().map(|case| &case.body[..]));
                }
                bodies.extend(default.as_deref());
                let mut end = End::On;
                for body in bodies {
                    end = walk(body, outcome, trace);
                    if !matches!(end, End::On) {
                        break;
                    }
                }
                match end {
                    End::Break => End::On,
                    end => end,
                }
            }
            Node::Loop { header, body } => loop {
                trace.push(format!("again {header}"));
                match walk(body, outcome, trace) {
                    End::On | End::Continue if trace.len() >= STEPS => break End::Done,
                    End::On | End::Continue => {}
                    End::Break => break End::On,
                    End::Done => break End::Done,
                }
            },
            Node::DoWhile { latch, body, cond } => loop {
                match walk(body, outcome, trace) {
                    End::On | End::Continue if trace.len() >= STEPS => break End::Done,
                    End::On | End::Continue => {}
                    End::Break => break End::On,
                    End::Done => break End::Done,
                }
                trace.push(format!("test {latch}"));
                if (outcome(*latch, trace.len()) & 1 == 1) == cond.negate {
                    break End::On;
                }
            },
            Node::Break { .. } => End::Break,
            Node::Continue { .. } => End::Continue,
            Node::Exit { block } => {
                trace.push(format!("exit {block}"));
                End::Done
            }
            other => panic!("{other:?}"),
        };
        if !matches!(end, End::On) {
            return end;
        }
    }
    End::On
}

/// The traces of a tree whose blocks are below 60, for 64 ways its tests
/// may come out.
fn traces(nodes: &[Node]) -> Vec<Vec<String>> {
    (0..64u64)
        .map(|seed| {
            let mut trace = Vec::new();
            let outcome = |block: u32, step: usize| {
                let mixed = (seed + 1 + 64 * step as u64)
                    .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                    .wrapping_add(u64::from(block).wrapping_mul(0xbf58_476d_1ce4_e5b9));
                (mixed ^ (mixed >> 31)).wrapping_mul(0x94d0_49bb_1331_11eb) >> 40
            };
            let end = walk(nodes, &outcome, &mut trace);
            assert!(matches!(end, End::Done), "runs off the end: {nodes:?}");
            trace
        })
        .collect()
}

#[test]
fn the_calls_every_case_ends_in_stand_once_behind_the_switch() {
    // switch (x) { case 0: A T  case 1: B T  default: T }
    let mut nodes = vec![select(
        7,
        vec![
            (vec![0], with(vec![effect(20)], tail())),
            (vec![1], with(vec![effect(30)], tail())),
        ],
        Some(tail()),
    )];
    let before = traces(&nodes);
    assert_eq!(run(&mut nodes, &[false; 60]), 2);
    let expected = with(
        vec![select(
            7,
            vec![
                (vec![0], vec![effect(20), Node::Break { block: 7 }]),
                (vec![1], vec![effect(30), Node::Break { block: 7 }]),
            ],
            None,
        )],
        tail(),
    );
    assert_eq!(nodes, expected);
    assert_eq!(traces(&nodes), before);
}

fn leave() -> Node {
    Node::Break { block: 9 }
}

fn next() -> Node {
    Node::Continue { block: 9 }
}

fn forever(body: Vec<Node>) -> Vec<Node> {
    vec![
        Node::Loop { header: 8, body },
        effect(90),
        Node::Exit { block: 5 },
    ]
}

#[test]
fn a_tail_before_break_in_two_arms_of_a_loop_stands_once() {
    // while (1) { A if (a) { B T break; } else { C T break; } }
    // where the block a `break` leaves from says only where it came from.
    let ends = |own: u32, block: u32| vec![effect(own), effect(1), Node::Break { block }];
    let mut nodes = forever(vec![
        effect(20),
        branch(10, ends(21, 12), vec![effect(30), effect(1), leave()]),
    ]);
    let before = traces(&nodes);
    assert!(run(&mut nodes, &[false; 60]) > 0);
    assert_eq!(
        nodes,
        forever(vec![
            effect(20),
            branch(10, vec![effect(21)], vec![effect(30)]),
            effect(1),
            Node::Break { block: 12 },
        ])
    );
    assert_eq!(traces(&nodes), before);
}

#[test]
fn a_break_and_a_continue_behind_the_same_calls_stay_apart() {
    let mut nodes = forever(vec![branch(
        10,
        vec![effect(21), effect(1), leave()],
        vec![effect(30), effect(1), next()],
    )]);
    let before = traces(&nodes);
    run(&mut nodes, &[false; 60]);
    assert_eq!(traces(&nodes), before);
    let shown = format!("{nodes:?}");
    assert_eq!(shown.matches("Break").count(), 1, "{shown}");
    assert_eq!(shown.matches("Continue").count(), 1, "{shown}");
}

#[test]
fn the_break_of_a_switch_is_not_that_of_the_loop_around_it() {
    // while (1) { if (a) { A T break; } switch (x) { case 0: B T break; .. } C }
    let case = |own: u32| vec![effect(own), effect(1), Node::Break { block: 7 }];
    let mut nodes = forever(vec![
        branch(10, vec![effect(21), effect(1), leave()], vec![]),
        select(7, vec![(vec![0], case(31)), (vec![1], case(32))], None),
        effect(40),
        branch(11, vec![effect(1), leave()], vec![]),
        effect(1),
        next(),
    ]);
    let before = traces(&nodes);
    run(&mut nodes, &[false; 60]);
    assert_eq!(traces(&nodes), before, "{nodes:#?}");
}

#[test]
fn a_continue_in_a_switch_stands_behind_it_with_its_tail() {
    // while (1) { switch (x) { case 0: A T continue; case 1: B T continue;
    //                          default: T continue; } }
    let ends = |own: &[u32]| {
        with(
            own.iter().map(|&value| effect(value)).collect(),
            vec![effect(1), next()],
        )
    };
    let mut nodes = forever(vec![select(
        7,
        vec![(vec![0], ends(&[20])), (vec![1], ends(&[30]))],
        Some(ends(&[])),
    )]);
    let before = traces(&nodes);
    run(&mut nodes, &[false; 60]);
    assert_eq!(
        nodes,
        forever(vec![
            select(
                7,
                vec![
                    (vec![0], vec![effect(20), Node::Break { block: 7 }]),
                    (vec![1], vec![effect(30), Node::Break { block: 7 }]),
                ],
                None,
            ),
            effect(1),
            next(),
        ])
    );
    assert_eq!(traces(&nodes), before);
}

#[test]
fn an_early_copy_takes_what_follows_into_the_other_arm() {
    // if (a) { if (b) { A T } R } T'  where T' = T
    let mut nodes = with(
        vec![
            branch(2, with(vec![effect(20)], tail()), vec![]),
            effect(30),
        ],
        tail(),
    );
    let before = traces(&nodes);
    assert_eq!(run(&mut nodes, &[false; 60]), 1);
    assert_eq!(
        nodes,
        with(vec![branch(2, vec![effect(20)], vec![effect(30)])], tail())
    );
    assert_eq!(traces(&nodes), before);
    // if (a) T; R; T  is  if (!a) R; T.
    let mut nodes = with(vec![branch(2, tail(), vec![]), effect(30)], tail());
    run(&mut nodes, &[false; 60]);
    assert_eq!(
        nodes,
        with(vec![negated(branch(2, vec![effect(30)], vec![]))], tail())
    );
}

#[test]
fn tails_that_differ_stay_apart() {
    // The same exit behind another statement: a leftover argument, say.
    let other = vec![effect(2), Node::Exit { block: 5 }];
    let mut nodes = vec![branch(
        2,
        with(vec![effect(20)], tail()),
        with(vec![effect(30)], other),
    )];
    let before = traces(&nodes);
    run(&mut nodes, &[false; 60]);
    assert_eq!(traces(&nodes), before);
    let shown = format!("{nodes:?}");
    assert_eq!(shown.matches("value: 1,").count(), 1, "{shown}");
    assert_eq!(shown.matches("value: 2, binds").count(), 1, "{shown}");
}

#[test]
fn a_label_some_jump_names_keeps_its_copy() {
    let mut used = [false; 60];
    used[5] = true;
    // A label needs a statement of its list behind it.
    let exit = || vec![Node::Exit { block: 5 }];
    let labelled = with(vec![effect(20), Node::Label(5)], exit());
    let mut nodes = vec![branch(2, labelled, with(vec![effect(30)], exit()))];
    let before = nodes.clone();
    assert_eq!(run(&mut nodes, &used), 0);
    assert_eq!(nodes, before);
}

#[test]
fn a_case_that_runs_into_the_next_keeps_doing_so() {
    // case 0: A  case 1: B T  default: C T
    let mut nodes = vec![select(
        7,
        vec![
            (vec![0], vec![effect(20)]),
            (vec![1], with(vec![effect(30)], tail())),
        ],
        Some(with(vec![effect(40)], tail())),
    )];
    let before = traces(&nodes);
    assert_eq!(run(&mut nodes, &[false; 60]), 1);
    assert_eq!(traces(&nodes), before);
}

#[test]
fn a_switch_made_of_tests_runs_on_for_the_other_values() {
    // if (a) { switch (x) { case 0: A T  case 1: B T } } R; T
    // Where the `switch` stands for a chain of tests, another value of x
    // comes to R; the rows of a jump table are all there are.
    for block in [7, TABLES] {
        let cases = (0..VALUES)
            .map(|value| (vec![value], with(vec![effect(20 + value as u32)], tail())))
            .collect();
        let mut nodes = with(
            vec![
                branch(2, vec![select(block, cases, None)], vec![]),
                effect(30),
            ],
            tail(),
        );
        let before = traces(&nodes);
        run(&mut nodes, &[false; 60]);
        assert_eq!(traces(&nodes), before, "{nodes:?}");
    }
}

/// Trees of `if`s, `switch`es and loops whose lists end in one of two tails,
/// in another exit, in a `break` or `continue`, with or without the calls of
/// a tail before it, or run on.
#[test]
fn every_tree_runs_the_same_after_it() {
    struct Made {
        state: u64,
        blocks: u32,
        tables: u32,
    }
    impl Made {
        fn next(&mut self, below: u64) -> u64 {
            self.state ^= self.state << 13;
            self.state ^= self.state >> 7;
            self.state ^= self.state << 17;
            self.state % below
        }

        fn list(&mut self, depth: u32, switch: Option<u32>, in_loop: bool) -> Vec<Node> {
            let mut nodes = Vec::new();
            for _ in 0..self.next(3) {
                let node = match self.next(if depth == 0 { 1 } else { 6 }) {
                    0 | 1 => effect(10 + self.next(4) as u32),
                    2 | 3 => {
                        self.blocks += 1;
                        let block = self.blocks;
                        let then_ = self.list(depth - 1, switch, in_loop);
                        let else_ = self.list(depth - 1, switch, in_loop);
                        branch(block, then_, else_)
                    }
                    4 => {
                        self.blocks += 1;
                        let block = self.blocks;
                        let body = self.list(depth - 1, Some(block), true);
                        if self.next(2) == 0 {
                            Node::Loop {
                                header: block,
                                body,
                            }
                        } else {
                            Node::DoWhile {
                                latch: block,
                                body,
                                cond: Cond {
                                    value: block,
                                    negate: false,
                                },
                            }
                        }
                    }
                    _ => {
                        let table = self.next(2) == 0 && self.tables < 59;
                        let block = if table {
                            self.tables += 1;
                            self.tables
                        } else {
                            self.blocks += 1;
                            self.blocks
                        };
                        let mut cases = Vec::new();
                        let rows = if table { VALUES } else { 1 + self.next(VALUES) };
                        for value in 0..rows {
                            cases.push((vec![value], self.list(depth - 1, Some(block), in_loop)));
                        }
                        let default = (!table && self.next(2) == 0)
                            .then(|| self.list(depth - 1, Some(block), in_loop));
                        select(block, cases, default)
                    }
                };
                nodes.push(node);
            }
            match self.next(9) {
                0 | 1 => nodes.extend(tail()),
                2 => nodes.extend([effect(1), effect(2), Node::Exit { block: 6 }]),
                3 if self.next(3) == 0 => nodes.push(Node::Exit { block: 4 }),
                4 | 6 | 7 if switch.is_some() || in_loop => {
                    if self.next(3) > 0 {
                        nodes.push(effect(1));
                    }
                    let leaves = switch.filter(|_| !in_loop || self.next(2) == 0);
                    nodes.push(match leaves {
                        Some(block) => Node::Break { block },
                        None => Node::Continue { block: 9 },
                    });
                }
                _ => {}
            }
            nodes
        }
    }
    let mut changed = 0;
    for seed in 1..=4000u64 {
        let mut made = Made {
            state: seed.wrapping_mul(0x9e37_79b9_7f4a_7c15),
            blocks: 6,
            tables: TABLES - 1,
        };
        let mut nodes = with(made.list(3, None, false), tail());
        if made.blocks >= TABLES {
            continue;
        }
        let source = nodes.clone();
        let before = traces(&nodes);
        changed += u32::from(run(&mut nodes, &[false; 60]) > 0);
        assert_eq!(
            traces(&nodes),
            before,
            "seed {seed}: {source:#?}\n{nodes:#?}"
        );
    }
    assert!(changed > 400, "{changed}");
}
