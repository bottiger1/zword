use super::*;
use crate::decompile::emit::Cond;

fn effect(value: u32) -> Node {
    Node::Stmt(Stmt::Effect {
        value,
        binds: Vec::new(),
    })
}

/// The copy of block 5's tail: seven effects and its exit, long enough
/// for each jump to save six lines.
fn tail_copy() -> Vec<Node> {
    let mut copy = vec![Node::Label(5)];
    copy.extend((1..=7).map(effect));
    copy.push(Node::Exit { block: 5 });
    copy
}

fn branch(block: u32, value: u32, then_: Vec<Node>) -> Node {
    Node::If {
        block,
        cond: Cond {
            value,
            negate: false,
        },
        then_,
        else_: Vec::new(),
    }
}

#[test]
fn repeated_tail_copies_become_jumps_to_the_least_nested_one() {
    let mut nodes = vec![
        Node::Label(0),
        branch(0, 10, tail_copy()),
        effect(20),
        branch(1, 11, tail_copy()),
        effect(21),
    ];
    nodes.extend(tail_copy());
    let mut used = vec![false; 8];
    let copied = vec![false; 8];
    let merged = merge_tails(
        &mut nodes,
        &mut used,
        &copied,
        &mut Vec::new(),
        &mut Chains::new(&|_| false, &|_| false, &|_, _| false),
    );
    assert_eq!(merged, 2);
    assert!(used[5]);
    // The top-level copy is kept with its label; both arms jump to it.
    assert_eq!(
        nodes[1],
        branch(
            0,
            10,
            vec![Node::Goto {
                block: 0,
                target: 5
            }]
        )
    );
    assert_eq!(
        nodes[3],
        branch(
            1,
            11,
            vec![Node::Goto {
                block: 1,
                target: 5
            }]
        )
    );
    assert_eq!(&nodes[5..], &tail_copy()[..]);
}

#[test]
fn short_tails_and_copies_that_fall_through_stay() {
    let short = vec![Node::Label(5), effect(1), Node::Exit { block: 5 }];
    let mut nodes = vec![branch(0, 10, short.clone()), branch(1, 11, short.clone())];
    nodes.extend(short);
    let mut used = vec![false; 8];
    let before = nodes.clone();
    assert_eq!(
        merge_tails(
            &mut nodes,
            &mut used,
            &[false; 8],
            &mut Vec::new(),
            &mut Chains::new(&|_| false, &|_| false, &|_, _| false),
        ),
        0
    );
    assert_eq!(nodes, before);
    // Without its exit the copy falls through: no jump may replace it.
    let open = vec![Node::Label(5), effect(1), effect(2), effect(3)];
    let mut nodes = vec![branch(0, 10, open.clone()), branch(1, 11, open)];
    assert_eq!(
        merge_tails(
            &mut nodes,
            &mut used,
            &[false; 8],
            &mut Vec::new(),
            &mut Chains::new(&|_| false, &|_| false, &|_, _| false),
        ),
        0
    );
}

#[test]
fn a_short_tail_printed_three_times_is_a_cleanup_chain() {
    // Two lines, three copies apart from one another: one label, two
    // jumps, a line saved.
    let short = vec![Node::Label(5), effect(1), Node::Exit { block: 5 }];
    let mut nodes = vec![
        branch(0, 10, short.clone()),
        effect(20),
        branch(1, 11, short.clone()),
        effect(21),
    ];
    nodes.extend(short.clone());
    let mut used = vec![false; 8];
    let merged = merge_tails(
        &mut nodes,
        &mut used,
        &[false; 8],
        &mut Vec::new(),
        &mut Chains::new(&|_| false, &|_| false, &|_, _| false),
    );
    assert_eq!(merged, 2);
    assert!(used[5]);
    assert_eq!(&nodes[4..], &short[..]);
    // A value and the exit that returns it print as one line
    // (`return f(x);`), as does a check the text leaves out before an exit.
    for one_line in [
        vec![
            Node::Label(5),
            Node::Stmt(Stmt::Assign { var: 0, value: 1 }),
            Node::Exit { block: 5 },
        ],
        vec![Node::Label(5), effect(30), Node::Exit { block: 5 }],
    ] {
        let mut nodes = vec![
            branch(0, 10, one_line.clone()),
            effect(20),
            branch(1, 11, one_line.clone()),
            effect(21),
        ];
        nodes.extend(one_line);
        let mut used = vec![false; 8];
        assert_eq!(
            merge_tails(
                &mut nodes,
                &mut used,
                &[false; 8],
                &mut Vec::new(),
                &mut Chains::new(&|value| value == 30, &|_| false, &|_, _| false),
            ),
            0
        );
    }
    // Two copies only: each is read more easily than a jump.
    let mut nodes = vec![branch(0, 10, short.clone()), effect(20)];
    nodes.extend(short);
    let mut used = vec![false; 8];
    assert_eq!(
        merge_tails(
            &mut nodes,
            &mut used,
            &[false; 8],
            &mut Vec::new(),
            &mut Chains::new(&|_| false, &|_| false, &|_, _| false),
        ),
        0
    );
}

#[test]
fn arms_printed_as_one_condition_are_not_replaced() {
    // `if (a) T; if (b) T;` prints as `if (a || b) T;`.
    let mut nodes = vec![branch(0, 10, tail_copy()), branch(1, 11, tail_copy())];
    let mut used = vec![false; 8];
    assert_eq!(
        merge_tails(
            &mut nodes,
            &mut used,
            &[false; 8],
            &mut Vec::new(),
            &mut Chains::new(&|_| false, &|_| false, &|_, _| false),
        ),
        0
    );
}

#[test]
fn jumps_to_the_following_label_become_else_arms() {
    // if (a) { X; goto L; } if (!b) goto L; Y; L: T
    let mut nodes = vec![
        branch(
            0,
            10,
            vec![
                effect(1),
                Node::Goto {
                    block: 0,
                    target: 5,
                },
            ],
        ),
        branch(
            1,
            11,
            vec![Node::Goto {
                block: 1,
                target: 5,
            }],
        ),
        effect(2),
        Node::Label(5),
        Node::Exit { block: 5 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    assert_eq!(
        fold_forward_jumps(&mut nodes, &mut used, &[false; 8], true),
        2
    );
    // if (a) { X; } else { if (b) { Y; } } T, and L names nothing.
    let inner = Node::If {
        block: 1,
        cond: Cond {
            value: 11,
            negate: true,
        },
        then_: vec![effect(2)],
        else_: Vec::new(),
    };
    assert_eq!(
        nodes,
        vec![
            Node::If {
                block: 0,
                cond: Cond {
                    value: 10,
                    negate: false,
                },
                then_: vec![effect(1)],
                else_: vec![inner],
            },
            Node::Label(5),
            Node::Exit { block: 5 },
        ]
    );
    assert!(!used[5]);
    // A label an indirect jump may reach stays named.
    let mut nodes = vec![
        branch(
            1,
            11,
            vec![Node::Goto {
                block: 1,
                target: 5,
            }],
        ),
        effect(2),
        Node::Label(5),
        Node::Exit { block: 5 },
    ];
    used[5] = true;
    let mut kept = [false; 8];
    kept[5] = true;
    assert_eq!(fold_forward_jumps(&mut nodes, &mut used, &kept, true), 1);
    assert!(used[5]);
}

#[test]
fn a_jump_out_of_a_nested_arm_takes_the_rest_as_else() {
    // if (a) { X; if (c) goto L; Y; return; } R; L: T
    let mut nodes = vec![
        branch(
            0,
            10,
            vec![
                effect(1),
                branch(
                    1,
                    11,
                    vec![Node::Goto {
                        block: 1,
                        target: 5,
                    }],
                ),
                effect(2),
                Node::Exit { block: 2 },
            ],
        ),
        effect(3),
        Node::Label(5),
        Node::Exit { block: 5 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    assert_eq!(
        fold_forward_jumps(&mut nodes, &mut used, &[false; 8], true),
        1
    );
    // if (a) { X; if (!c) { Y; return; } } else { R; } T
    let expected = Node::If {
        block: 0,
        cond: Cond {
            value: 10,
            negate: false,
        },
        then_: vec![
            effect(1),
            Node::If {
                block: 1,
                cond: Cond {
                    value: 11,
                    negate: true,
                },
                then_: vec![effect(2), Node::Exit { block: 2 }],
                else_: Vec::new(),
            },
        ],
        else_: vec![effect(3)],
    };
    assert_eq!(
        nodes,
        vec![expected, Node::Label(5), Node::Exit { block: 5 }]
    );
    assert!(!used[5]);
}

#[test]
fn a_tail_one_jump_reaches_moves_to_the_jump() {
    // if (a) { if (b) goto L; } return; L: Y; return;
    let mut nodes = vec![
        branch(
            0,
            10,
            vec![branch(
                1,
                11,
                vec![Node::Goto {
                    block: 1,
                    target: 5,
                }],
            )],
        ),
        Node::Exit { block: 0 },
        Node::Label(5),
        effect(2),
        Node::Exit { block: 5 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    assert_eq!(
        fold_forward_jumps(&mut nodes, &mut used, &[false; 8], true),
        1
    );
    assert_eq!(
        nodes,
        vec![
            branch(
                0,
                10,
                vec![branch(
                    1,
                    11,
                    vec![Node::Label(5), effect(2), Node::Exit { block: 5 }]
                )]
            ),
            Node::Exit { block: 0 },
        ]
    );
    assert!(!used[5]);
}

fn goto(block: u32, target: u32) -> Node {
    Node::Goto { block, target }
}

#[test]
fn a_jump_to_where_an_outer_arm_ends_takes_the_rest_as_else() {
    // if (a) { X; } else { Y; if (b) { Z; goto L; } W; } L: T
    let mut nodes = vec![
        Node::If {
            block: 0,
            cond: Cond {
                value: 10,
                negate: false,
            },
            then_: vec![effect(1)],
            else_: vec![
                effect(2),
                branch(1, 11, vec![effect(3), goto(1, 5)]),
                effect(4),
            ],
        },
        Node::Label(5),
        effect(9),
        Node::Exit { block: 5 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    assert_eq!(
        fold_forward_jumps(&mut nodes, &mut used, &[false; 8], true),
        1
    );
    assert!(!used[5]);
    let Node::If { else_, .. } = &nodes[0] else {
        panic!("{nodes:?}");
    };
    assert_eq!(
        else_[1],
        Node::If {
            block: 1,
            cond: Cond {
                value: 11,
                negate: false,
            },
            then_: vec![effect(3)],
            else_: vec![effect(4)],
        }
    );
    assert!(!jumps_to(&nodes, 5));
}

#[test]
fn forward_jumps_from_nested_arms_become_breaks() {
    // if (a) { if (b) { X; goto L; } Y; return; } Z; return; L: T
    let mut nodes = vec![
        branch(
            0,
            10,
            vec![
                branch(1, 11, vec![effect(1), goto(1, 5)]),
                effect(2),
                Node::Exit { block: 2 },
            ],
        ),
        effect(3),
        Node::Exit { block: 3 },
        Node::Label(5),
        effect(9),
        Node::Exit { block: 5 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    let mut once = nodes.clone();
    assert_eq!(break_forward_jumps(&mut once, &mut used, &[false; 8]), 1);
    assert!(!used[5]);
    let Node::Once { body } = &once[0] else {
        panic!("{once:?}");
    };
    assert_eq!(body.len(), 3);
    assert_eq!(
        body[0],
        branch(
            0,
            10,
            vec![
                branch(1, 11, vec![effect(1), Node::Break { block: 1 }]),
                effect(2),
                Node::Exit { block: 2 },
            ],
        )
    );
    assert_eq!(&once[1..], &nodes[3..]);
    // A label an indirect jump may reach stays named.
    let mut used = vec![false; 8];
    used[5] = true;
    let mut kept = [false; 8];
    kept[5] = true;
    assert_eq!(break_forward_jumps(&mut nodes, &mut used, &kept), 1);
    assert!(used[5]);
}

#[test]
fn a_range_holding_a_break_or_continue_keeps_its_jumps() {
    // while (true) { if (a) { if (b) goto L; Y; return; } if (c) break; Z; L: T }
    for leave in [Node::Break { block: 3 }, Node::Continue { block: 3 }] {
        let body = vec![
            Node::Label(7),
            branch(
                0,
                10,
                vec![
                    branch(1, 11, vec![goto(1, 5)]),
                    effect(2),
                    Node::Exit { block: 2 },
                ],
            ),
            branch(3, 12, vec![leave.clone()]),
            effect(3),
            Node::Label(5),
            effect(9),
        ];
        let mut nodes = vec![Node::Loop { header: 7, body }];
        let before = nodes.clone();
        let mut used = vec![false; 8];
        used[5] = true;
        assert_eq!(break_forward_jumps(&mut nodes, &mut used, &[false; 8]), 0);
        assert_eq!(nodes, before);
        assert!(used[5]);
    }
}

#[test]
fn a_label_heading_a_loop_body_is_the_loop() {
    // if (a) { if (b) { X; goto L; } Y; return; } Z; return; do { L: W } while (c);
    let mut nodes = vec![
        branch(
            0,
            10,
            vec![
                branch(1, 11, vec![effect(1), goto(1, 5)]),
                effect(2),
                Node::Exit { block: 2 },
            ],
        ),
        effect(3),
        Node::Exit { block: 3 },
        Node::DoWhile {
            latch: 5,
            body: vec![Node::Label(5), effect(4)],
            cond: Cond {
                value: 12,
                negate: false,
            },
        },
        Node::Exit { block: 6 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    assert_eq!(break_forward_jumps(&mut nodes, &mut used, &[false; 8]), 1);
    assert!(matches!(&nodes[0], Node::Once { body } if body.len() == 3));
    assert!(matches!(nodes[1], Node::DoWhile { .. }));
    assert!(!jumps_to(&nodes, 5));
}

#[test]
fn nested_cleanup_jumps_nest_their_blocks() {
    // if (a) { X; goto F1; } Y; if (b) { if (c) { Z; goto F2; } W; return; }
    // if (d) { if (e) { V; goto F2; } return; } return; F2: free; F1: return;
    let mut nodes = vec![
        branch(0, 10, vec![effect(1), goto(0, 6)]),
        effect(2),
        branch(
            1,
            11,
            vec![
                branch(2, 12, vec![effect(3), goto(2, 5)]),
                effect(4),
                Node::Exit { block: 1 },
            ],
        ),
        branch(
            3,
            13,
            vec![
                branch(4, 14, vec![effect(5), goto(4, 5)]),
                Node::Exit { block: 3 },
            ],
        ),
        Node::Exit { block: 7 },
        Node::Label(5),
        effect(8),
        Node::Label(6),
        Node::Exit { block: 6 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    used[6] = true;
    assert_eq!(break_forward_jumps(&mut nodes, &mut used, &[false; 8]), 3);
    assert!(!used[5] && !used[6]);
    // do { if (a) { X; break; } Y; do { ... } while (0); free; } while (0);
    let Node::Once { body } = &nodes[0] else {
        panic!("{nodes:?}");
    };
    assert!(body.iter().any(|node| matches!(node, Node::Once { .. })));
    assert!(!jumps_to(&nodes, 5) && !jumps_to(&nodes, 6));
}

#[test]
fn an_arm_left_only_by_jumps_and_returns_takes_the_rest_as_else() {
    // if (a) { X; if (b) { Y; goto L; } return; } Z;
    // if (c) { V; if (d) { W; goto L; } return; } U; L: T
    let mut nodes = vec![
        branch(
            0,
            10,
            vec![
                effect(1),
                branch(1, 11, vec![effect(2), goto(1, 5)]),
                Node::Exit { block: 1 },
            ],
        ),
        effect(3),
        branch(
            2,
            12,
            vec![
                effect(4),
                branch(3, 13, vec![effect(5), goto(3, 5)]),
                Node::Exit { block: 3 },
            ],
        ),
        effect(6),
        Node::Label(5),
        effect(9),
        Node::Exit { block: 5 },
    ];
    let mut used = vec![false; 8];
    used[5] = true;
    // Without `beyond` the jumps stay.
    let mut plain = nodes.clone();
    assert_eq!(
        fold_forward_jumps(&mut plain, &mut used.clone(), &[false; 8], false),
        0
    );
    assert_eq!(
        fold_forward_jumps(&mut nodes, &mut used, &[false; 8], true),
        2
    );
    assert!(!used[5]);
    assert!(!jumps_to(&nodes, 5));
    // if (a) { X; if (b) { Y; } else { return; } } else { Z; if (c) { V;
    // if (d) { W; } else { return; } } else { U; } } L: T
    let inner = |block, value, first, second| Node::If {
        block,
        cond: Cond {
            value,
            negate: false,
        },
        then_: vec![effect(first)],
        else_: vec![Node::Exit { block: second }],
    };
    let expected = Node::If {
        block: 0,
        cond: Cond {
            value: 10,
            negate: false,
        },
        then_: vec![effect(1), inner(1, 11, 2, 1)],
        else_: vec![
            effect(3),
            Node::If {
                block: 2,
                cond: Cond {
                    value: 12,
                    negate: false,
                },
                then_: vec![effect(4), inner(3, 13, 5, 3)],
                else_: vec![effect(6)],
            },
        ],
    };
    assert_eq!(nodes[0], expected, "{nodes:?}");
    assert_eq!(nodes[1], Node::Label(5));
}

#[test]
fn a_range_of_nothing_but_the_jump_is_left_alone() {
    // if (a) return; goto L; L: T   (L kept for an indirect jump)
    let mut nodes = vec![
        branch(0, 10, vec![Node::Exit { block: 0 }]),
        goto(1, 5),
        Node::Label(5),
        Node::Exit { block: 5 },
    ];
    let before = nodes.clone();
    let mut used = vec![false; 8];
    used[5] = true;
    assert_eq!(break_forward_jumps(&mut nodes, &mut used, &[false; 8]), 0);
    assert_eq!(nodes, before);
}
