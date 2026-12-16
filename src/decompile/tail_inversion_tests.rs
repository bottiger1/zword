use super::*;
use crate::decompile::emit::Stmt;

fn effect(value: u32) -> Node {
    Node::Stmt(Stmt::Effect {
        value,
        binds: Vec::new(),
    })
}

/// Block 5's tail: two effects and its exit.
fn tail() -> Vec<Node> {
    vec![effect(1), effect(2), Node::Exit { block: 5 }]
}

fn branch(block: u32, value: u32, negate: bool, then_: Vec<Node>) -> Node {
    Node::If {
        block,
        cond: Cond { value, negate },
        then_,
        else_: Vec::new(),
    }
}

fn run(nodes: &mut Vec<Node>, pure: bool) {
    let tests = Tests {
        pure: &|_| pure,
        silent: &|_| false,
    };
    rewrite(&tests, nodes, &[false; 8], 0);
}

#[test]
fn a_tail_that_prints_one_line_keeps_its_copy() {
    // `v1 = f(x); return v1;` prints as `return f(x);`.
    let one_line = vec![
        Node::Stmt(Stmt::Assign { var: 0, value: 1 }),
        Node::Exit { block: 5 },
    ];
    let mut nodes = vec![branch(0, 10, false, one_line.clone()), effect(30)];
    nodes.extend(one_line);
    let before = nodes.clone();
    run(&mut nodes, true);
    assert_eq!(nodes, before);
}

#[test]
fn an_early_copy_of_the_tail_inverts_its_test_around_the_rest() {
    // if (c) { T } R; T  ==  if (!c) { R } T
    let mut nodes = vec![
        effect(20),
        branch(0, 10, false, tail()),
        effect(30),
        effect(31),
    ];
    nodes.extend(tail());
    run(&mut nodes, false);
    let mut expected = vec![
        effect(20),
        branch(0, 10, true, vec![effect(30), effect(31)]),
    ];
    expected.extend(tail());
    assert_eq!(nodes, expected);
}

#[test]
fn an_arm_ending_in_the_tail_that_follows_drops_its_copy() {
    // if (c) { R; T } T  ==  if (c) { R } T
    let mut arm = vec![effect(30)];
    arm.extend(tail());
    let mut nodes = vec![branch(0, 10, false, arm)];
    nodes.extend(tail());
    run(&mut nodes, false);
    let mut expected = vec![branch(0, 10, false, vec![effect(30)])];
    expected.extend(tail());
    assert_eq!(nodes, expected);
}

#[test]
fn a_rest_that_leaves_or_is_long_keeps_the_copy() {
    // R returns on a path of its own.
    let mut nodes = vec![
        branch(0, 10, false, tail()),
        branch(1, 11, false, vec![effect(40), Node::Exit { block: 6 }]),
        effect(30),
    ];
    nodes.extend(tail());
    let before = nodes.clone();
    run(&mut nodes, true);
    assert_eq!(nodes, before);
    // R prints more than `MAX_REST_COST` lines.
    let mut nodes = vec![branch(0, 10, false, tail())];
    nodes.extend((100..100 + MAX_REST_COST + 1).map(effect));
    nodes.extend(tail());
    let before = nodes.clone();
    run(&mut nodes, true);
    assert_eq!(nodes, before);
    // A one-line tail stays where it is.
    let one = vec![Node::Exit { block: 5 }];
    let mut nodes = vec![branch(0, 10, false, one.clone()), effect(30)];
    nodes.extend(one);
    let before = nodes.clone();
    run(&mut nodes, true);
    assert_eq!(nodes, before);
}

#[test]
fn a_test_whose_arm_is_the_tail_that_follows_goes_only_when_it_does_nothing() {
    // if (c) { T } T
    let mut nodes = vec![branch(0, 10, false, tail())];
    nodes.extend(tail());
    let before = nodes.clone();
    run(&mut nodes, false);
    assert_eq!(nodes, before);
    run(&mut nodes, true);
    assert_eq!(nodes, tail());
}
