//! Tests of the layout passes on made-up trees: each rewrite keeps what
//! runs, in order. The oracle is [`trace`], a small reading of a tree as C,
//! which shares nothing with the passes.

use super::block_order::{self, arms_swapped, backward, gotos, inward, jumps_hold, ordered};
use super::early_outs::{deep, flatten, shorter};
use super::emit::{Cond, Node, Stmt, SwitchCase};
use super::hir::BlockId;
use super::structure_merge::Lines;

fn effect(value: u32) -> Node {
    Node::Stmt(Stmt::Effect {
        value,
        binds: Vec::new(),
    })
}

fn goto(target: BlockId) -> Node {
    Node::Goto { block: 0, target }
}

fn exit(block: BlockId) -> Node {
    Node::Exit { block }
}

fn cond(value: u32) -> Cond {
    Cond {
        value,
        negate: false,
    }
}

fn if_(value: u32, then_: Vec<Node>, else_: Vec<Node>) -> Node {
    Node::If {
        block: 0,
        cond: cond(value),
        then_,
        else_,
    }
}

fn loop_(header: BlockId, body: Vec<Node>) -> Node {
    Node::Loop { header, body }
}

const LINES: Lines<'static> = Lines {
    silent: &|_| false,
    folds: &|_| false,
    rides: &|_, _| false,
    returned: &|_, _| true,
};

/// One step of a tree read as C.
#[derive(Clone, Debug)]
enum Op {
    Run(u32),
    /// Go to the label when the value is this.
    Test(u32, bool, usize),
    /// Go to the label where the selector has the case's number.
    Case(u32, usize, usize),
    Jump(usize),
    Exit(u32),
}

/// A tree flattened: labels are numbers, bound to steps.
#[derive(Default)]
struct Code {
    ops: Vec<Op>,
    bound: Vec<Option<usize>>,
    blocks: std::collections::HashMap<BlockId, usize>,
    /// Labels that stand in several places: no jump may name one.
    copied: Vec<usize>,
    /// Headers of the `while` loops whose last statement is a step their
    /// `continue`s run.
    for_loops: Vec<BlockId>,
}

impl Code {
    fn label(&mut self) -> usize {
        self.bound.push(None);
        self.bound.len() - 1
    }

    fn bind(&mut self, label: usize) {
        if self.bound[label].is_some() {
            self.copied.push(label);
        }
        self.bound[label] = Some(self.ops.len());
    }

    fn block(&mut self, block: BlockId) -> usize {
        if let Some(&label) = self.blocks.get(&block) {
            return label;
        }
        let label = self.label();
        self.blocks.insert(block, label);
        label
    }

    /// `leave` and `next` are where `break` and `continue` go.
    fn list(&mut self, nodes: &[Node], leave: Option<usize>, next: Option<usize>) {
        for node in nodes {
            self.node(node, leave, next);
        }
    }

    fn node(&mut self, node: &Node, leave: Option<usize>, next: Option<usize>) {
        match node {
            Node::Stmt(Stmt::Effect { value, .. }) => self.ops.push(Op::Run(*value)),
            Node::Stmt(_) => {}
            Node::Label(block) => {
                let label = self.block(*block);
                self.bind(label);
            }
            Node::If {
                cond, then_, else_, ..
            } => {
                let (other, end) = (self.label(), self.label());
                self.ops.push(Op::Test(cond.value, cond.negate, other));
                self.list(then_, leave, next);
                self.ops.push(Op::Jump(end));
                self.bind(other);
                self.list(else_, leave, next);
                self.bind(end);
            }
            Node::Loop { body, .. } => {
                let (top, end) = (self.label(), self.label());
                self.bind(top);
                self.list(body, Some(end), Some(top));
                self.ops.push(Op::Jump(top));
                self.bind(end);
            }
            Node::DoWhile { body, cond, .. } => {
                let (top, test, end) = (self.label(), self.label(), self.label());
                self.bind(top);
                self.list(body, Some(end), Some(test));
                self.bind(test);
                self.ops.push(Op::Test(cond.value, !cond.negate, top));
                self.bind(end);
            }
            Node::While {
                header,
                prelude,
                cond,
                body,
            } => {
                let (top, step, end) = (self.label(), self.label(), self.label());
                self.bind(top);
                self.list(prelude, None, None);
                self.ops.push(Op::Test(cond.value, cond.negate, end));
                if self.for_loops.contains(header) {
                    let (last, rest) = body.split_last().expect("a step");
                    self.list(rest, Some(end), Some(step));
                    self.bind(step);
                    self.node(last, None, None);
                } else {
                    self.list(body, Some(end), Some(top));
                }
                self.ops.push(Op::Jump(top));
                self.bind(end);
            }
            Node::Once { body } => {
                let end = self.label();
                self.list(body, Some(end), None);
                self.bind(end);
            }
            Node::Switch {
                sel,
                cases,
                default,
                ..
            } => {
                let end = self.label();
                let labels = cases.iter().map(|_| self.label()).collect::<Vec<_>>();
                for (case, &label) in labels.iter().enumerate() {
                    self.ops.push(Op::Case(*sel, case, label));
                }
                let other = self.label();
                self.ops.push(Op::Jump(other));
                for (case, label) in cases.iter().zip(labels) {
                    self.bind(label);
                    self.list(&case.body, Some(end), next);
                }
                self.bind(other);
                self.list(default.as_deref().unwrap_or(&[]), Some(end), next);
                self.bind(end);
            }
            Node::Break { .. } => self
                .ops
                .push(Op::Jump(leave.expect("a `break` in no loop"))),
            Node::Continue { .. } => self
                .ops
                .push(Op::Jump(next.expect("a `continue` in no loop"))),
            Node::Goto { target, .. } => {
                let label = self.block(*target);
                self.ops.push(Op::Jump(label));
            }
            Node::Exit { block } => self.ops.push(Op::Exit(*block)),
            Node::Landing { .. } => panic!("no landing is made here"),
        }
    }
}

/// What a tree does, for tests that come out as `seed` says: each statement
/// and test it runs, up to a number of steps.
fn trace(nodes: &[Node], for_loops: &[BlockId], seed: u64) -> Vec<(char, u32)> {
    let mut code = Code {
        for_loops: for_loops.to_vec(),
        ..Code::default()
    };
    code.list(nodes, None, None);
    code.ops.push(Op::Exit(u32::MAX));
    let mut random = Random(seed);
    let mut out = Vec::new();
    let (mut at, mut quiet) = (0, 0);
    while out.len() < 60 && quiet < 1000 {
        quiet += 1;
        let go = |label: usize| {
            assert!(!code.copied.contains(&label), "a label stands twice");
            code.bound[label].expect("a jump to a label that stands nowhere")
        };
        match code.ops[at] {
            Op::Run(value) => out.push(('r', value)),
            Op::Test(value, taken, label) => {
                let holds = random.below(2) == 1;
                out.push((if holds { 't' } else { 'f' }, value));
                if holds == taken {
                    at = go(label);
                    continue;
                }
            }
            Op::Case(value, case, label) => {
                if case == 0 {
                    out.push(('s', value));
                }
                if random.below(3) == 0 {
                    out.push(('c', case as u32));
                    at = go(label);
                    continue;
                }
            }
            Op::Jump(label) => {
                at = go(label);
                continue;
            }
            Op::Exit(block) => {
                out.push(('x', block));
                break;
            }
        }
        at += 1;
    }
    out
}

struct Random(u64);

impl Random {
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut value = self.0;
        value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (value ^ (value >> 31)) % bound
    }
}

const LABELS: u32 = 8;

/// A random tree. Every label stands once: those left over stand at its end.
struct Maker {
    random: Random,
    next: u32,
    labels: Vec<BlockId>,
}

impl Maker {
    fn list(&mut self, depth: usize, leave: bool, next: bool) -> Vec<Node> {
        let count = self.random.below(4) + u64::from(depth < 2);
        let mut list = Vec::new();
        if self.random.below(2) == 0 {
            // The label of a block that has copies.
            list.push(Node::Label(3000 + self.random.below(12) as u32));
        }
        for _ in 0..count {
            if self.random.below(4) == 0
                && let Some(label) = self.labels.pop()
            {
                list.push(Node::Label(label));
            }
            let node = self.node(depth, leave, next);
            let leaves = matches!(
                node,
                Node::Goto { .. } | Node::Break { .. } | Node::Continue { .. } | Node::Exit { .. }
            );
            list.push(node);
            if leaves && self.random.below(2) == 0 {
                break;
            }
        }
        // Now and then an arm ends in a copy of the code behind its `if`.
        let at = self.random.below(4) as usize;
        if list.len() > at + 1 && self.random.below(2) == 0 {
            let rest = without_labels(&list[at + 1..]);
            if let Node::If { then_, else_, .. } = &mut list[at] {
                if at == 0 { then_ } else { else_ }.extend(rest);
            }
        }
        list
    }

    fn node(&mut self, depth: usize, leave: bool, next: bool) -> Node {
        self.next += 1;
        let id = self.next;
        let deep = depth >= 6;
        match self.random.below(20) {
            0..=6 if !deep => {
                let then_ = self.list(depth + 1, leave, next);
                let else_ = if self.random.below(2) == 0 {
                    self.list(depth + 1, leave, next)
                } else {
                    Vec::new()
                };
                if_(id, then_, else_)
            }
            7 if !deep => loop_(LABELS + id, self.list(depth + 1, true, true)),
            8 if !deep => Node::DoWhile {
                latch: LABELS + id,
                body: self.list(depth + 1, true, true),
                cond: cond(id),
            },
            9 if !deep => Node::While {
                header: LABELS + id,
                prelude: Vec::new(),
                cond: cond(id),
                body: self.list(depth + 1, true, true),
            },
            10 if !deep => Node::Switch {
                block: 0,
                sel: id,
                cases: (0..2)
                    .map(|case| SwitchCase {
                        values: vec![case],
                        target: 0,
                        body: self.list(depth + 1, true, next),
                    })
                    .collect(),
                default: id
                    .is_multiple_of(2)
                    .then(|| self.list(depth + 1, true, next)),
            },
            11 if !deep => Node::Once {
                body: self.list(depth + 1, true, false),
            },
            12..=13 if leave => Node::Break { block: 0 },
            14 if next => Node::Continue { block: 0 },
            15..=17 => goto(self.random.below(u64::from(LABELS)) as u32),
            18 => exit(id),
            _ => effect(id),
        }
    }
}

fn without_labels(nodes: &[Node]) -> Vec<Node> {
    let mut nodes = nodes.to_vec();
    nodes.retain(|node| !matches!(node, Node::Label(_)));
    for node in &mut nodes {
        super::structure_merge::for_each_list(node, |_, inner| *inner = without_labels(inner));
    }
    nodes
}

fn tree(seed: u64) -> Vec<Node> {
    let mut maker = Maker {
        random: Random(seed),
        next: 0,
        labels: (0..LABELS).collect(),
    };
    let mut nodes = maker.list(0, false, false);
    nodes.push(exit(9000));
    for label in std::mem::take(&mut maker.labels) {
        nodes.extend([Node::Label(label), effect(9001 + label), exit(9100 + label)]);
    }
    nodes
}

fn same(before: &[Node], after: &[Node], what: &str) {
    same_with(before, after, &[], what);
}

fn same_with(before: &[Node], after: &[Node], for_loops: &[BlockId], what: &str) {
    assert!(jumps_hold(after), "{what}:\n{after:#?}");
    for seed in 0..12 {
        assert_eq!(
            trace(before, for_loops, seed),
            trace(after, for_loops, seed),
            "{what}, tests {seed}:\n{before:#?}\n--- is now\n{after:#?}"
        );
    }
}

/// Named labels, as the emitter marks them.
fn used(nodes: &mut [Node]) -> Vec<bool> {
    let mut used = vec![false; 4000];
    super::structure_merge::goto_targets(nodes, &mut used);
    used
}

#[test]
fn moved_code_runs_as_before() {
    let kept = vec![false; 4000];
    let mut moved = 0;
    for seed in 0..6000 {
        let before = tree(seed);
        let mut nodes = before.clone();
        let mut label_used = used(&mut nodes);
        moved += u32::from(ordered(&mut nodes, &mut label_used, &kept));
        same(&before, &nodes, &format!("ordered, tree {seed}"));
        arms_swapped(&mut nodes, &label_used, &LINES, 0);
        same(&before, &nodes, &format!("arms swapped, tree {seed}"));
    }
    assert!(moved > 2000, "{moved}");
}

#[test]
fn flattened_code_runs_as_before() {
    let mut changed = 0;
    for seed in 0..6000 {
        let before = tree(seed);
        let mut nodes = before.clone();
        let mut label_used = used(&mut nodes);
        changed += u32::from(flatten(&mut nodes, &mut label_used, &LINES, &[]));
        same(&before, &nodes, &format!("tree {seed}"));
    }
    assert!(changed > 1000, "{changed}");
}

fn in_order(mut nodes: Vec<Node>) -> Vec<Node> {
    let before = nodes.clone();
    let kept = vec![false; 4000];
    let mut label_used = used(&mut nodes);
    ordered(&mut nodes, &mut label_used, &kept);
    same(&before, &nodes, "ordered");
    block_order::unname(&mut nodes, &mut label_used, &kept);
    nodes.retain(|node| !block_order::quiet(node, &label_used));
    nodes
}

/// `if (c) { L: T; return; } R; if (d) goto L; S; return;`: a reader meets
/// `T` after both jumps to it.
#[test]
fn a_tail_stands_after_the_jumps_to_it() {
    let nodes = in_order(vec![
        if_(1, vec![Node::Label(5), effect(2), exit(1)], Vec::new()),
        effect(3),
        if_(4, vec![goto(5)], Vec::new()),
        effect(6),
        exit(2),
    ]);
    assert_eq!(backward(&nodes), 0);
    let at = |node: &Node| nodes.iter().position(|other| other == node);
    assert!(at(&Node::Label(5)) > at(&effect(6)), "{nodes:#?}");
}

/// `if (a) T; else if (!b) { R } T` holds the tail once, as `if (!a && !b) R`
/// does.
#[test]
fn an_arm_runs_on_to_the_code_it_copies() {
    let tail = [effect(7), effect(8), exit(1)];
    let mut nodes = vec![if_(
        1,
        tail.to_vec(),
        vec![if_(2, tail.to_vec(), vec![effect(3), exit(2)])],
    )];
    nodes.extend(tail.clone());
    let nodes = in_order(nodes);
    let mut expected = vec![if_(
        1,
        Vec::new(),
        vec![if_(2, Vec::new(), vec![effect(3), exit(2)])],
    )];
    expected.extend(tail);
    assert_eq!(nodes, expected);
}

/// Code behind the function's end that one jump of a loop reaches, and that
/// goes back into the loop, stands where the jump was. (Its own jump then
/// goes to the end of the `if`, and the fold that follows drops it.)
#[test]
fn code_of_a_loop_does_not_stand_behind_the_function() {
    let nodes = in_order(vec![
        loop_(
            20,
            vec![
                effect(1),
                if_(2, vec![goto(5)], Vec::new()),
                Node::Label(6),
                effect(3),
                if_(4, vec![Node::Break { block: 0 }], Vec::new()),
            ],
        ),
        exit(1),
        Node::Label(5),
        effect(7),
        goto(6),
    ]);
    assert_eq!((backward(&nodes), inward(&nodes)), (0, 0));
    let Node::Loop { body, .. } = &nodes[0] else {
        panic!("{nodes:#?}");
    };
    assert_eq!(
        body[1],
        if_(2, vec![Node::Label(5), effect(7), goto(6)], Vec::new())
    );
}

/// Code with a `break` of its own loop stays in that loop.
#[test]
fn code_that_breaks_out_stays_in_its_loop() {
    let nodes = in_order(vec![
        loop_(
            20,
            vec![
                if_(1, vec![goto(5)], Vec::new()),
                loop_(
                    21,
                    vec![effect(2), if_(3, vec![goto(5)], Vec::new()), effect(4)],
                ),
                exit(3),
                Node::Label(5),
                effect(6),
                if_(7, vec![Node::Break { block: 0 }], Vec::new()),
                effect(8),
            ],
        ),
        exit(1),
    ]);
    let Node::Loop { body, .. } = &nodes[0] else {
        panic!("{nodes:#?}");
    };
    assert!(body.contains(&effect(6)), "{nodes:#?}");
}

fn flat(nodes: Vec<Node>, for_loops: &[BlockId]) -> Vec<Node> {
    let before = nodes.clone();
    let mut nodes = nodes;
    let mut label_used = used(&mut nodes);
    flatten(&mut nodes, &mut label_used, &LINES, for_loops);
    same_with(&before, &nodes, for_loops, "flattened");
    nodes
}

fn nested() -> Vec<Node> {
    vec![if_(
        10,
        vec![
            effect(11),
            if_(12, vec![effect(13), effect(14)], Vec::new()),
        ],
        Vec::new(),
    )]
}

/// The arm that leaves goes first, whichever it was.
#[test]
fn an_arm_that_leaves_goes_first() {
    let mut other = vec![effect(9)];
    other.extend(nested());
    let expected = [
        if_(1, vec![effect(2), exit(3)], Vec::new()),
        effect(9),
        nested().remove(0),
        exit(4),
    ];
    let mut nodes = flat(
        vec![if_(1, vec![effect(2), exit(3)], other.clone()), exit(4)],
        &[],
    );
    assert_eq!(nodes, expected);
    nodes = flat(vec![if_(1, other, vec![effect(2), exit(3)]), exit(4)], &[]);
    let Node::If { cond, .. } = &mut nodes[0] else {
        panic!("{nodes:#?}");
    };
    assert!(std::mem::take(&mut cond.negate));
    assert_eq!(nodes, expected);
}

/// The rest of a loop's body under an `if` is behind a `continue`. In a
/// `for`, whose step is the last statement of the body here, that is what
/// stands before the step: `continue` runs it.
#[test]
fn the_rest_of_a_loop_is_behind_a_continue() {
    let while_ = |body| Node::While {
        header: 20,
        prelude: Vec::new(),
        cond: cond(1),
        body,
    };
    let body = vec![effect(2), if_(3, nested(), Vec::new())];
    let nodes = flat(vec![while_(body.clone()), exit(4)], &[]);
    let Node::While { body: flat_, .. } = &nodes[0] else {
        panic!("{nodes:#?}");
    };
    let Node::If { cond, then_, .. } = &flat_[1] else {
        panic!("{nodes:#?}");
    };
    assert!(cond.negate && matches!(then_[..], [Node::Continue { .. }]));
    let mut stepped = body;
    stepped.push(effect(9));
    // As a `while`, the `continue` would miss what follows the `if`.
    assert_eq!(
        flat(vec![while_(stepped.clone()), exit(4)], &[]),
        [while_(stepped.clone()), exit(4)]
    );
    let nodes = flat(vec![while_(stepped), exit(4)], &[20]);
    let Node::While { body: flat_, .. } = &nodes[0] else {
        panic!("{nodes:#?}");
    };
    let Node::If { cond, then_, .. } = &flat_[1] else {
        panic!("{nodes:#?}");
    };
    assert!(cond.negate && matches!(then_[..], [Node::Continue { .. }]));
    assert_eq!(flat_.last(), Some(&effect(9)));
}

/// What a search loop does with what it found stands behind the loop; the
/// loop's other way out goes where it went.
#[test]
fn what_a_loop_found_stands_behind_it() {
    let mut found = nested();
    found.extend((30..40).map(effect));
    found.push(Node::Break { block: 0 });
    let nodes = flat(
        vec![
            loop_(
                20,
                vec![
                    effect(1),
                    if_(2, found.clone(), Vec::new()),
                    effect(3),
                    if_(4, vec![Node::Break { block: 0 }], Vec::new()),
                ],
            ),
            exit(5),
        ],
        &[],
    );
    let Node::Loop { body, .. } = &nodes[0] else {
        panic!("{nodes:#?}");
    };
    assert_eq!(body[1], if_(2, vec![Node::Break { block: 0 }], Vec::new()));
    assert_eq!(body[3], if_(4, vec![exit(5)], Vec::new()));
    found.pop();
    assert_eq!(nodes[1..nodes.len() - 1], found);
}

/// `else if` stands no deeper than its `if`, and a jump counts as going into
/// an `if` only where it does not come from there.
#[test]
fn depth_and_jumps_are_counted_as_they_print() {
    let chain = (0..40).fold(vec![effect(1)], |rest, value| {
        vec![if_(value, vec![effect(2)], rest)]
    });
    assert_eq!(deep(&chain), 0);
    let nest = (0..40).fold(vec![effect(1)], |rest, value| {
        vec![if_(value, rest, Vec::new())]
    });
    assert!(deep(&nest) > 100);
    let nodes = [
        if_(
            1,
            vec![goto(5), if_(2, vec![goto(5)], Vec::new()), Node::Label(5)],
            Vec::new(),
        ),
        goto(5),
    ];
    assert_eq!((inward(&nodes), backward(&nodes), gotos(&nodes)), (1, 1, 3));
}

/// A test whose outcome a branch above settled goes, unless a jump goes into
/// the arm that never runs.
#[test]
fn a_settled_test_goes_unless_a_jump_enters_it() {
    let nodes = |label| {
        vec![
            effect(1),
            if_(2, vec![effect(3), label], vec![effect(4)]),
            exit(5),
        ]
    };
    let mut settled = vec![Some((2, false))];
    let mut left = nodes(effect(6));
    block_order::undecided(&mut left, &settled, &[false; 10]);
    assert_eq!(left, [effect(1), effect(4), exit(5)]);

    let mut entered = nodes(Node::Label(7));
    block_order::undecided(&mut entered, &settled, &[true; 10]);
    assert_eq!(entered, nodes(Node::Label(7)));

    settled[0] = Some((9, false));
    let mut other = nodes(effect(6));
    block_order::undecided(&mut other, &settled, &[false; 10]);
    assert_eq!(other, nodes(effect(6)), "another value was tested");
}

/// Of two arms that leave, the short and flat one may go first, not the deep
/// one, one as long, one that prints nothing, and none that a jump goes to.
#[test]
fn the_shorter_of_two_arms_goes_first() {
    let unused = vec![false; 4000];
    let mut deep = nested();
    deep.push(exit(8));
    let first = vec![effect(2), exit(3)];
    assert!(shorter(&first, &deep, &unused));
    assert!(!shorter(&deep, &first, &unused));
    assert!(!shorter(&[], &deep, &unused));
    // Nothing nested is no reason to turn a test.
    let flat = vec![effect(5), effect(6), effect(7), exit(8)];
    assert!(!shorter(&first, &flat, &unused));
    let long: Vec<Node> = (20..60).map(effect).chain([exit(3)]).collect();
    assert!(!shorter(&long, &deep, &unused));
    let labelled = vec![effect(2), Node::Label(30), exit(3)];
    assert!(shorter(&labelled, &deep, &unused));
    let mut one = unused;
    one[30] = true;
    assert!(!shorter(&labelled, &deep, &one));
    let inner = vec![if_(1, vec![Node::Label(30)], Vec::new()), exit(3)];
    assert!(!shorter(&inner, &deep, &one));
}
