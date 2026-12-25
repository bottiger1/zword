//! Tests of a constant the text has just assigned.
//!
//! The layout copies a short tail to every place that reaches it. Where the
//! tail starts with a test of a join variable, a place that assigns that
//! variable a constant reads
//!
//! ```c
//! v1 = 0;
//! if (v1 == 0) A else B
//! ```
//!
//! which runs `A`. The arm the test takes stands in its place, and the
//! assignment stays: whether anything still reads it is for
//! `unread_text` to tell.
//!
//! What a variable holds is followed through the lists of the tree, in the
//! order they run. It is forgotten where another assignment gives it a value
//! that is no constant, at a label some jump names or an indirect jump may
//! reach, at the start of a loop's body and behind the loop, in the cases of
//! a `switch` and behind it; behind an `if`, what both arms that run on leave
//! alike is known. A test is only decided where everything it reads is a
//! number or such a variable. An address of the image counts as no constant:
//! its value is where the image is loaded.
//!
//! An arm that holds a label some jump names, or the landing of an indirect
//! jump, is never left out. The labels no jump names yet between the
//! assignment and the test go: what follows them is no longer the code of
//! their blocks, and `structure_merge` must not send another copy there.

use std::collections::HashMap;

use super::dom::NONE;
use super::emit::{Cond, MAX_NESTING, Node, Stmt, VarIx};
use super::eval;
use super::hir::{BlockId, Class, Function, Op, ValueId};
use super::structure_merge::names_labels;

/// Values of a test looked at.
const MAX_READS: u32 = 16;
/// Set on the number of a label while the tree is walked.
const SEEN: BlockId = 1 << 30;

/// The constants the variables hold, and the labels passed since.
type Known = HashMap<VarIx, Held>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    number: u128,
    labels: Vec<usize>,
}

struct State<'a> {
    function: &'a Function,
    var_of: &'a [VarIx],
    label_used: &'a [bool],
    /// Labels an indirect jump may reach.
    kept: &'a [bool],
    /// The labels no jump names, in the order they are met, and whether
    /// each still heads the code of its block.
    labels: Vec<(BlockId, bool)>,
    folded: u32,
}

/// Leave out the tests of the tree that a constant assigned before them
/// decides; how many there were.
pub(super) fn folded(
    function: &Function,
    var_of: &[VarIx],
    nodes: &mut Vec<Node>,
    label_used: &[bool],
    kept: &[bool],
) -> u32 {
    let mut state = State {
        function,
        var_of,
        label_used,
        kept,
        labels: Vec::new(),
        folded: 0,
    };
    state.list(nodes, Some(Known::new()), 0);
    restore(nodes, &state.labels);
    state.folded
}

/// Put the labels back that still head the code of their blocks.
fn restore(nodes: &mut Vec<Node>, labels: &[(BlockId, bool)]) {
    nodes.retain_mut(|node| {
        if let Node::Label(label) = node
            && *label & SEEN != 0
            && let Some(&(block, whole)) = labels.get((*label & !SEEN) as usize)
        {
            *label = block;
            return whole;
        }
        super::structure_merge::for_each_list(node, |_, list| restore(list, labels));
        true
    });
}

/// Whether the landing of an indirect jump is in the list.
fn lands(nodes: &mut [Node]) -> bool {
    nodes.iter_mut().any(|node| {
        let mut found = matches!(node, Node::Landing { .. });
        super::structure_merge::for_each_list(node, |_, list| found |= lands(list));
        found
    })
}

/// What is known where two ways meet, of which one may not run on.
fn meet(a: Option<Known>, b: Option<Known>) -> Option<Known> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            a.retain(|var, held| match b.get(var) {
                Some(other) if other.number == held.number => {
                    let missing = |label: &&usize| !held.labels.contains(label);
                    let more: Vec<usize> = other.labels.iter().filter(missing).copied().collect();
                    held.labels.extend(more);
                    true
                }
                _ => false,
            });
            Some(a)
        }
        (a, b) => a.or(b),
    }
}

impl State<'_> {
    /// Walk a list that starts with `known`, or that nothing runs into. What
    /// is known at its end, `None` where control never gets there.
    fn list(
        &mut self,
        nodes: &mut Vec<Node>,
        mut known: Option<Known>,
        depth: usize,
    ) -> Option<Known> {
        if depth > MAX_NESTING * 2 {
            return Some(Known::new());
        }
        let before = self.folded;
        let mut index = 0;
        while index < nodes.len() {
            // Behind an arm that leaves, what only the other one ran on to.
            if known.is_none()
                && self.folded > before
                && !names_labels(&nodes[index..=index], self.label_used)
                && !lands(&mut nodes[index..=index])
            {
                nodes.remove(index);
                continue;
            }
            if let Node::If {
                cond, then_, else_, ..
            } = &mut nodes[index]
                && let Some(known) = known.as_ref()
                && let Some((taken, reads)) = self.decided(cond, known)
            {
                let (arm, other) = if taken {
                    (then_, else_)
                } else {
                    (else_, then_)
                };
                if !names_labels(other, self.label_used) && !lands(other) {
                    let arm = std::mem::take(arm);
                    nodes.splice(index..=index, arm);
                    for label in reads {
                        self.labels[label].1 = false;
                    }
                    self.folded += 1;
                    continue;
                }
            }
            self.node(&mut nodes[index], &mut known, depth);
            index += 1;
        }
        known
    }

    fn node(&mut self, node: &mut Node, known: &mut Option<Known>, depth: usize) {
        match node {
            Node::Stmt(statement) => {
                if let Some(known) = known {
                    self.statement(statement, known);
                }
            }
            Node::Label(label) => {
                let block = *label;
                let slot = (block & !super::structure_merge::COPY_MARK) as usize;
                let copy = block & super::structure_merge::COPY_MARK != 0;
                let reached = |labels: &[bool]| labels.get(slot).copied().unwrap_or(true);
                if !copy && (reached(self.label_used) || reached(self.kept)) {
                    *known = Some(Known::new());
                    return;
                }
                let number = self.labels.len();
                if number >= SEEN as usize {
                    return;
                }
                self.labels.push((block, true));
                *label = SEEN | number as BlockId;
                for held in known.iter_mut().flat_map(HashMap::values_mut) {
                    held.labels.push(number);
                }
            }
            Node::If { then_, else_, .. } => {
                let (at_then, at_else) = (known.clone(), known.take());
                let behind_then = self.list(then_, at_then, depth + 1);
                let behind_else = self.list(else_, at_else, depth + 1);
                *known = meet(behind_then, behind_else);
            }
            Node::Break { .. } | Node::Continue { .. } | Node::Goto { .. } | Node::Exit { .. } => {
                *known = None
            }
            // An indirect jump comes in here.
            Node::Landing { .. } => *known = Some(Known::new()),
            Node::While { .. }
            | Node::DoWhile { .. }
            | Node::Loop { .. }
            | Node::Once { .. }
            | Node::Switch { .. } => {
                super::structure_merge::for_each_list(node, |_, list| {
                    self.list(list, Some(Known::new()), depth + 1);
                });
                *known = Some(Known::new());
            }
        }
    }

    fn statement(&self, statement: &Stmt, known: &mut Known) {
        let (var, held) = match *statement {
            Stmt::Assign { var, value } => (var, self.own_number(value)),
            Stmt::Copy { var, source } => (
                var,
                self.variable(source).map_or_else(
                    || self.own_number(source),
                    |source| known.get(&source).cloned(),
                ),
            ),
            Stmt::Move { dst, src } => (dst, known.get(&src).cloned()),
            Stmt::Effect { value, ref binds } => {
                for &value in binds.iter().chain([&value]) {
                    if let Some(var) = self.variable(value) {
                        known.remove(&var);
                    }
                }
                return;
            }
            Stmt::MemJoin { .. } | Stmt::HiddenSave { .. } => return,
        };
        match held {
            Some(held) => known.insert(var, held),
            None => known.remove(&var),
        };
    }

    fn variable(&self, value: ValueId) -> Option<VarIx> {
        (self.var_of.get(value as usize).copied()).filter(|&var| var != NONE)
    }

    /// The number a constant is.
    fn number(&self, value: ValueId) -> Option<u128> {
        let value = self.function.value(value);
        match value.op {
            Op::Const(number) if value.class == Class::Int && value.address == 0 => {
                Some(number.get() & eval::mask(value.bits))
            }
            _ => None,
        }
    }

    fn own_number(&self, value: ValueId) -> Option<Held> {
        Some(Held {
            number: self.number(value)?,
            labels: Vec::new(),
        })
    }

    /// Whether the condition holds, and the labels passed since what it
    /// reads was assigned. None where it is not decided, or reads no
    /// variable.
    fn decided(&self, cond: &Cond, known: &Known) -> Option<(bool, Vec<usize>)> {
        let mut reads = Vec::new();
        let mut left = MAX_READS;
        let holds = self.evaluated(cond.value, known, &mut reads, &mut left)? & 1 == 1;
        if reads.is_empty() {
            return None;
        }
        let mut labels: Vec<usize> = (reads.iter())
            .flat_map(|var| known[var].labels.iter().copied())
            .collect();
        labels.sort_unstable();
        labels.dedup();
        Some((holds != cond.negate, labels))
    }

    /// The number the text prints `id` as has here.
    fn evaluated(
        &self,
        id: ValueId,
        known: &Known,
        reads: &mut Vec<VarIx>,
        left: &mut u32,
    ) -> Option<u128> {
        *left = left.checked_sub(1)?;
        let value = self.function.value(id);
        if let Some(var) = self.variable(id) {
            let held = known.get(&var)?;
            reads.push(var);
            return Some(held.number & eval::mask(value.bits));
        }
        if let Some(number) = self.number(id) {
            return Some(number);
        }
        if value.class != Class::Int || value.bits == 0 || value.bits > 64 {
            return None;
        }
        let mut operand = |id: ValueId| {
            let number = self.evaluated(id, known, reads, left)?;
            Some((number, self.function.value(id).bits))
        };
        let number = match value.op {
            Op::Cmp { pred, a, b } => {
                let ((a, bits), (b, _)) = (operand(a)?, operand(b)?);
                u128::from(eval::compare(pred, a, b, bits))
            }
            Op::Bin(op, a, b) if !eval::right_is_count(op) => {
                let ((a, _), (b, _)) = (operand(a)?, operand(b)?);
                eval::binary(op, a, b, value.bits)
            }
            Op::Not(a) => !operand(a)?.0,
            Op::Neg(a) => operand(a)?.0.wrapping_neg(),
            Op::Ext { signed: false, v } => operand(v)?.0,
            Op::Extract { lo, v } => operand(v)?.0 >> lo,
            _ => return None,
        };
        Some(number & eval::mask(value.bits))
    }
}

#[cfg(test)]
mod tests {
    use super::super::structure_merge::{COPY_MARK, for_each_list};
    use super::*;
    use crate::decompile::emit::tests::{check_traces, run_profile, side, text};
    use crate::decompile::pipeline::Output;
    use crate::decompile::profile::current;
    use crate::decompile::ssa_build::tests::{
        add, based, block, branch, compare, constant, function, load, read, store, write,
    };
    use crate::decompile::structure_check::{TextCheck, check};
    use crate::ir::{BinaryOp, Effect, FunctionIr, Value};

    /// The text, which must run as the IR does.
    fn checked(name: &str, ir: &FunctionIr) -> String {
        let output = run_profile(ir, Some(side("pe", "x86_64")), current());
        assert_eq!(check_traces(name, ir, &output), 6, "{name}: tree seeds");
        match check(ir, &output, 1..9) {
            TextCheck::Passed { compared } => assert_eq!(compared, 8, "{name}: text seeds"),
            other => panic!("{name}: {other:?}\n{}", text(&output)),
        }
        text(&output)
    }

    /// `if (root == value) goto target;`
    fn when(root: &str, value: u64, target: u64) -> Vec<Effect> {
        vec![
            compare(read(root), constant(value)),
            branch(target, Some("e")),
        ]
    }

    fn masked(root: &str, mask: u64) -> Effect {
        write(
            root,
            Value::Binary {
                op: BinaryOp::And,
                left: Box::new(read(root)),
                right: Box::new(constant(mask)),
                bits: 64,
            },
        )
    }

    /// ```c
    /// rcx &= 3; rdx &= 1; rdi = 0;
    /// do {
    ///     r11 = 0;                                         // 0x8
    ///     if (r8[3] == 0) goto nothing;
    ///     do {
    ///         r11++;                                       // 0x10
    ///         if (r11 == rcx) {
    ///             if (rdx == 0) { found = none; goto test; }   // 0x20, 0x50
    ///             if (r8[2] == 0) { found = 0; goto test; }    // 0x22, 0x60
    ///             found = r8[1];                               // 0x25
    /// test:       if (found == 0) goto nothing;                // 0x70
    ///             rax = found + 5; goto end;                   // 0x72
    ///         }
    ///     } while (r11 != 3);
    /// nothing:                                             // 0x78
    ///     rax = 7;
    /// end:                                                 // 0x90
    ///     *r8 = rax; rdi++;
    /// } while (rdi != 2);
    /// ```
    fn searched(none: Value) -> FunctionIr {
        let to = |target: u64| branch(target, None);
        let plus = |root: &str, value: u64| add(read(root), constant(value));
        let zero = |from: i64, target: u64| {
            vec![
                write("rsi", load(based("r8", from))),
                compare(read("rsi"), constant(0)),
                branch(target, Some("e")),
            ]
        };
        let mut head = vec![write("r11", constant(0))];
        head.extend(zero(24, 0x78));
        function(vec![
            block(
                0,
                &[8],
                vec![
                    masked("rcx", 3),
                    masked("rdx", 1),
                    write("rdi", constant(0)),
                    to(8),
                ],
            ),
            block(8, &[0x78, 0xc], head),
            block(0xc, &[0x10], vec![to(0x10)]),
            block(
                0x10,
                &[0x20, 0x13],
                vec![
                    write("r11", plus("r11", 1)),
                    compare(read("r11"), read("rcx")),
                    branch(0x20, Some("e")),
                ],
            ),
            block(0x13, &[0x78, 0x15], when("r11", 3, 0x78)),
            block(0x15, &[0x10], vec![to(0x10)]),
            block(0x20, &[0x50, 0x22], when("rdx", 0, 0x50)),
            block(0x22, &[0x60, 0x25], zero(16, 0x60)),
            block(
                0x25,
                &[0x70],
                vec![write("r9", load(based("r8", 8))), to(0x70)],
            ),
            block(0x50, &[0x70], vec![write("r9", none), to(0x70)]),
            block(0x60, &[0x70], vec![write("r9", constant(0)), to(0x70)]),
            block(0x70, &[0x78, 0x72], when("r9", 0, 0x78)),
            block(0x72, &[0x90], vec![write("rax", plus("r9", 5)), to(0x90)]),
            block(0x78, &[0x90], vec![write("rax", constant(7)), to(0x90)]),
            block(
                0x90,
                &[8, 0x94],
                vec![
                    store(based("r8", 0), read("rax")),
                    write("rdi", plus("rdi", 1)),
                    compare(read("rdi"), constant(2)),
                    branch(8, Some("ne")),
                ],
            ),
            block(0x94, &[], vec![Effect::Return { stack_pop_bytes: 0 }]),
        ])
    }

    /// Whether some line tests the variable the line before it assigns.
    fn tests_what_it_assigns(text: &str, assigned: impl Fn(&str) -> bool) -> bool {
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        lines.windows(2).any(|pair| {
            (pair[0]
                .strip_suffix(';')
                .and_then(|line| line.split_once(" = ")))
            .is_some_and(|(var, value)| {
                var.starts_with('v')
                    && assigned(value)
                    && pair[1].starts_with(&format!("if ({var} "))
            })
        })
    }

    #[test]
    fn a_constant_assigned_before_a_copied_test_decides_it() {
        let number = |value: &str| value.starts_with(|c: char| c.is_ascii_digit());
        for (name, none) in [("zero", constant(0)), ("eight", constant(8))] {
            let text = checked(name, &searched(none));
            assert!(!tests_what_it_assigns(&text, number), "{name}:\n{text}");
            // The value loaded is still tested.
            assert!(tests_what_it_assigns(&text, |_| true), "{name}:\n{text}");
        }
        // What r10 holds is not known.
        let text = checked("unknown", &searched(read("r10")));
        assert!(!tests_what_it_assigns(&text, number), "{text}");
        let name = (text.lines())
            .find_map(|line| line.trim().strip_suffix(" = r10;"))
            .expect("what r10 holds goes to a variable");
        assert!(text.contains(&format!("if ({name} == 0)")), "{text}");
    }

    /// The trees of the next tests: `test` runs its first arm where `var`
    /// is `zero`.
    struct Parts {
        output: Output,
        var: VarIx,
        zero: ValueId,
        eight: ValueId,
        cond: Cond,
    }

    fn parts() -> Parts {
        let output = run_profile(
            &searched(constant(8)),
            Some(side("pe", "x86_64")),
            current(),
        );
        let function = output.ssa.hir().expect("the HIR is kept");
        let tree = &output.emitted.as_ref().expect("a tree").tree;
        let constant = |number: u128| {
            (function.values.iter())
                .position(|value| {
                    matches!(value.op, Op::Const(own) if own.get() == number) && value.bits == 64
                })
                .expect("the constant") as ValueId
        };
        let mut conds = Vec::new();
        fn tests(nodes: &[Node], conds: &mut Vec<Cond>) {
            let mut nodes = nodes.to_vec();
            for node in &mut nodes {
                if let Node::If { cond, .. } = node {
                    conds.push(*cond);
                }
                for_each_list(node, |_, list| tests(list, conds));
            }
        }
        tests(&tree.nodes, &mut conds);
        let found = conds.iter().find_map(|cond| {
            let Op::Cmp { a, .. } = function.value(cond.value).op else {
                return None;
            };
            let phi = matches!(function.value(a).op, Op::Phi { .. });
            let var = tree.var_of[a as usize];
            (phi && var != NONE).then_some((*cond, var))
        });
        let (mut cond, var) = found.expect("a test of a join");
        let mut nodes = vec![
            copy(var, constant(0)),
            choice(cond, vec![leave(1)], vec![leave(2)]),
        ];
        assert_eq!(folded(function, &tree.var_of, &mut nodes, &[], &[]), 1);
        cond.negate ^= nodes[1] == leave(2);
        let (zero, eight) = (constant(0), constant(8));
        Parts {
            var,
            zero,
            eight,
            cond,
            output,
        }
    }

    fn copy(var: VarIx, source: ValueId) -> Node {
        Node::Stmt(Stmt::Copy { var, source })
    }

    fn leave(block: BlockId) -> Node {
        Node::Break { block }
    }

    fn choice(cond: Cond, then_: Vec<Node>, else_: Vec<Node>) -> Node {
        Node::If {
            block: 3,
            cond,
            then_,
            else_,
        }
    }

    impl Parts {
        /// The tree `nodes` becomes, with label 5 named by a jump.
        fn folded(&self, mut nodes: Vec<Node>) -> Vec<Node> {
            let function = self.output.ssa.hir().expect("the HIR is kept");
            let tree = &self.output.emitted.as_ref().expect("a tree").tree;
            let named = [false, false, false, false, false, true, false, false];
            folded(function, &tree.var_of, &mut nodes, &named, &[false; 8]);
            nodes
        }

        fn test(&self) -> Node {
            choice(self.cond, vec![leave(1)], vec![leave(2)])
        }
    }

    #[test]
    fn the_arm_the_constant_takes_stands_for_the_test() {
        let p = parts();
        for (source, arm) in [(p.zero, 1), (p.eight, 2)] {
            let set = copy(p.var, source);
            // Labels between the two go, the others stay.
            assert_eq!(
                p.folded(vec![
                    Node::Label(1),
                    set.clone(),
                    Node::Label(2 | COPY_MARK),
                    p.test()
                ]),
                vec![Node::Label(1), set, leave(arm)]
            );
        }
        // Both arms before it leave the same number, and nothing runs on
        // behind an arm that leaves.
        let zero = copy(p.var, p.zero);
        let both = choice(p.cond, vec![zero.clone()], vec![zero.clone()]);
        assert_eq!(
            p.folded(vec![both.clone(), p.test(), leave(4)]),
            vec![both, leave(1)]
        );
    }

    #[test]
    fn a_test_stays_where_another_value_may_be_there() {
        let p = parts();
        let (zero, eight) = (copy(p.var, p.zero), copy(p.var, p.eight));
        let one_way = choice(p.cond, vec![eight.clone()], vec![]);
        let leaves = choice(p.cond, vec![zero.clone()], vec![leave(4)]);
        for kept in [
            // Nothing is assigned.
            vec![p.test()],
            // A jump comes in behind the assignment.
            vec![zero.clone(), Node::Label(5), p.test()],
            // One of the arms before it assigns something else.
            vec![
                Node::Label(5),
                choice(p.cond, vec![zero.clone()], vec![eight.clone()]),
                p.test(),
            ],
            // A loop's next round comes with another value, and behind the
            // loop its last round's stands.
            vec![
                zero.clone(),
                Node::Loop {
                    header: 1,
                    body: vec![p.test(), eight.clone()],
                },
            ],
            vec![
                zero.clone(),
                Node::Loop {
                    header: 1,
                    body: vec![eight.clone(), leave(4)],
                },
                p.test(),
            ],
            // The arm left out holds a label a jump names.
            vec![
                zero.clone(),
                choice(p.cond, vec![leave(1)], vec![Node::Label(5), leave(2)]),
            ],
        ] {
            assert_eq!(p.folded(kept.clone()), kept);
        }
        // Behind an `if` that may give it 8, and behind one whose other arm
        // leaves.
        let nodes = vec![Node::Label(5), one_way, p.test()];
        assert_eq!(p.folded(nodes.clone()), nodes);
        assert_eq!(
            p.folded(vec![leaves.clone(), p.test()]),
            vec![leaves, leave(1)]
        );
    }
}
