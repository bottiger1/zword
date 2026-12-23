//! Loop forms a compiler's rotated loops come from (readable-declarations
//! layer).
//!
//! GCC, Clang and MSVC compile `while (c) body` and `for (init; c; step)
//! body` into a guard that tests the condition on the values the loop
//! starts with and a loop tested at its bottom:
//!
//! ```c
//! if (c(init)) { p = init; do { body } while (c(p)); }
//! ```
//!
//! [`rotated`] and [`counted`] turn a `do`/`while` whose first test is
//! proven to hold into `while` or `for`. The proof ([`Facts::entry_test`])
//! reads the test where the loop starts: a variable a join of the loop's
//! header owns holds the join's input from outside the loop there, any other
//! variable must hold a value defined before the loop, a load reads the
//! memory the loop starts with, and what the test computes in place is
//! computed on those (`loop_entry`). A branch every way into the loop takes
//! the same side of must give that condition, or one it follows from. Then
//! `do { B } while (c)` and `while (c) { B }` run the same statements.
//!
//! The guard goes too when it holds exactly where the test does, nothing
//! else stands in its arm but copies into the header's variables, and these
//! may run whether or not it holds: they read no memory and nothing outside
//! the loop reads the variables they write. A test with a load is moved
//! only then, when the text reads memory as often as the code does.

use std::collections::HashMap;

use super::address_constants::AddressModel;
use super::block_order::quiet;
use super::dom::NONE;
use super::emit::{Cond, Kind, Node, Stmt};
use super::hir::{BlockId, Class, Function, Op, Terminator, ValueId};
use super::loop_entry::{Form, Relation, implies};
use super::loop_tests::{breaks, continues};
use super::structure_merge::{
    cost, escapes, for_each_list, lands, names_labels, never_falls_through, same_code,
};
use crate::ir::BinaryOp;

/// Values a condition's form holds at most.
const MAX_FORM: usize = 64;
/// Branches above a loop looked at for its guard.
const MAX_GUARDS: usize = 32;

/// The loops of one function and what holds where, for every layout of it.
#[derive(Debug, Default)]
pub(super) struct Shapes {
    pub loops: Vec<LoopShape>,
    /// Block of each value defined in a block.
    pub block_of: Vec<u32>,
    pub idom: Vec<u32>,
}

/// One natural loop.
#[derive(Debug)]
pub(super) struct LoopShape {
    pub header: BlockId,
    /// Sorted blocks of the loop, header included.
    pub members: Vec<u32>,
}

impl LoopShape {
    fn contains(&self, block: BlockId) -> bool {
        self.members.binary_search(&block).is_ok()
    }
}

pub(super) struct Facts<'a> {
    pub function: &'a Function,
    pub var_of: &'a [u32],
    pub kind: &'a [Kind],
    pub label_used: &'a [bool],
    pub shapes: &'a Shapes,
    /// The loads in the tests this moved to where a loop starts.
    pub early_loads: Vec<ValueId>,
    /// Headers of the loops the tree holds more than once: none becomes a
    /// `for`, which is said of a header (`Tree::for_loops`).
    pub repeated: Vec<BlockId>,
    /// Work left; at zero nothing more is rewritten.
    pub budget: u64,
}

/// Why a loop's test holds where the loop starts.
#[derive(Clone, Copy)]
struct Proof {
    /// The block whose branch settles it; `NONE` when the variables hold
    /// constants there.
    guard: BlockId,
    /// Whether the branch goes to the loop exactly where the test holds.
    exact: bool,
    /// Whether the test reads memory in place.
    loads: bool,
}

/// What the variables and the memory hold where a loop starts.
struct Entry {
    vars: HashMap<u32, Option<ValueId>>,
    /// The memory state: `None` when the loop does not change it, and an
    /// inner `None` when it is not known.
    memory: Option<Option<ValueId>>,
}

impl<'a> Facts<'a> {
    fn var(&self, id: ValueId) -> Option<u32> {
        self.var_of
            .get(id as usize)
            .copied()
            .filter(|&var| var != NONE)
    }

    fn spend(&mut self, steps: u64) -> bool {
        if self.budget < steps {
            self.budget = 0;
            return false;
        }
        self.budget -= steps;
        true
    }

    /// The loop whose test block `latch` makes at the end of its body.
    fn loop_of(&self, latch: BlockId) -> Option<&'a LoopShape> {
        let shapes = self.shapes;
        let shape = shapes
            .loops
            .iter()
            .filter(|shape| shape.contains(latch))
            .min_by_key(|shape| shape.members.len())?;
        // The branch goes back to the header, over an edge block at most.
        let succs = |block: BlockId| self.function.blocks[block as usize].succs.as_slice();
        succs(latch)
            .iter()
            .any(|&next| next == shape.header || succs(next) == [shape.header])
            .then_some(shape)
    }

    /// The inputs from outside the loop of the joins of its header.
    fn entry(&self, shape: &LoopShape) -> Entry {
        let mut vars = HashMap::new();
        let mut memory = None;
        for &phi in &self.function.blocks[shape.header as usize].phis {
            let value = self.function.value(phi);
            let Op::Phi { inputs, .. } = &value.op else {
                continue;
            };
            let mut outside = inputs
                .iter()
                .filter(|(pred, _)| !shape.contains(*pred))
                .map(|&(_, input)| input);
            let input = match (outside.next(), outside.next()) {
                (Some(input), None) => Some(input),
                _ => None,
            };
            if value.class == Class::Mem {
                memory = Some(if memory.is_none() { input } else { None });
            } else if let Some(var) = self.var(phi) {
                vars.insert(var, input);
            }
        }
        Entry { vars, memory }
    }

    /// The value as the operations that compute it: what it is wherever it
    /// is defined.
    fn value_form(&mut self, id: ValueId, left: &mut usize) -> Option<Form> {
        if !self.spend(1) {
            return None;
        }
        if *left == 0 {
            return Some(Form::Value(id, self.function.value(id).bits));
        }
        *left -= 1;
        self.form(id, left, &mut |this, operand, left| {
            this.value_form(operand, left)
        })
        .or_else(|| {
            let bits = self.function.value(id).bits;
            (self.budget > 0).then_some(Form::Value(id, bits))
        })
    }

    /// The operation of `id` on the forms `of` gives its operands; `None`
    /// for an operation without one.
    fn form(
        &mut self,
        id: ValueId,
        left: &mut usize,
        of: &mut dyn FnMut(&mut Self, ValueId, &mut usize) -> Option<Form>,
    ) -> Option<Form> {
        let value = self.function.value(id);
        let bits = value.bits;
        Some(match value.op {
            Op::Const(c) if !super::address_constants::moves(self.function, id) => {
                Form::constant(c.get(), bits)
            }
            Op::Const(c) => match self.function.address_model {
                AddressModel::Relocated {
                    header: Some(header),
                } if bits == 64 => Form::Address((c.get() as u64).wrapping_sub(header.address)),
                // A part of an address, two of them, or an unknown header.
                _ => Form::Value(id, bits),
            },
            Op::LiveIn(_) | Op::Unknown { .. } => Form::Value(id, bits),
            Op::Bin(op, a, b) => Form::bin(op, bits, of(self, a, left)?, of(self, b, left)?),
            Op::Not(v) => Form::Not(Box::new(of(self, v, left)?)),
            Op::Neg(v) => Form::Neg(Box::new(of(self, v, left)?)),
            Op::Ext { signed, v } => Form::extend(signed, bits, of(self, v, left)?),
            Op::Extract { lo, v } if value.class == Class::Int => {
                Form::extract(lo, bits, of(self, v, left)?)
            }
            Op::Cmp { pred, a, b } => Form::Cmp(
                pred,
                Box::new(of(self, a, left)?),
                Box::new(of(self, b, left)?),
            ),
            Op::Flags {
                rule,
                op,
                a,
                b,
                prev: None,
            } => Form::Flags(
                rule,
                op,
                Box::new(of(self, a, left)?),
                Box::new(of(self, b, left)?),
            ),
            Op::Cond { cc, flags } => Form::Cond(cc, Box::new(of(self, flags, left)?)),
            Op::FlagBit { which, flags } => Form::FlagBit(which, Box::new(of(self, flags, left)?)),
            Op::Load { mem, addr } if value.class == Class::Int => Form::Load {
                bits,
                memory: mem,
                address: Box::new(of(self, addr, left)?),
            },
            _ => return None,
        })
    }

    /// What `id`, printed in the loop's test, reads as where the loop
    /// starts; `loads` tells whether it reads memory there.
    fn entry_form(
        &mut self,
        id: ValueId,
        shape: &LoopShape,
        entry: &Entry,
        left: &mut usize,
        loads: &mut bool,
    ) -> Option<Form> {
        if *left == 0 || !self.spend(1) {
            return None;
        }
        *left -= 1;
        let block = self
            .shapes
            .block_of
            .get(id as usize)
            .copied()
            .unwrap_or(NONE);
        let inside = block != NONE && shape.contains(block);
        // Read from a variable where the loop starts.
        if let Some(var) = self.var(id) {
            return match entry.vars.get(&var) {
                Some(input) => self.value_form((*input)?, left),
                None if inside => None,
                None => self.value_form(id, left),
            };
        }
        if self.kind.get(id as usize) == Some(&Kind::Skip) {
            return None;
        }
        let value = self.function.value(id);
        let mut memory = None;
        if let Op::Load { mem, .. } = value.op {
            *loads = true;
            let from = self.shapes.block_of.get(mem as usize).copied();
            let changed = from.is_some_and(|from| from != NONE && shape.contains(from));
            memory = Some(match entry.memory {
                Some(state) if changed || state == Some(mem) => state?,
                None if !changed => mem,
                _ => return None,
            });
        }
        let form = self.form(id, left, &mut |this, operand, left| {
            this.entry_form(operand, shape, entry, left, loads)
        })?;
        Some(match (form, memory) {
            (Form::Load { bits, address, .. }, Some(memory)) => Form::Load {
                bits,
                memory,
                address,
            },
            (form, _) => form,
        })
    }

    /// Whether the test of the loop holds where the loop starts, and by
    /// what branch: one that every way into the loop leaves by the same
    /// side.
    fn entry_test(&mut self, cond: Cond, shape: &LoopShape) -> Option<Proof> {
        let entry = self.entry(shape);
        let mut loads = false;
        let form = self.entry_form(cond.value, shape, &entry, &mut { MAX_FORM }, &mut loads)?;
        let test = Relation::of(form, cond.negate);
        if test.always() {
            return Some(Proof {
                guard: NONE,
                exact: false,
                loads,
            });
        }
        let function = self.function;
        let mut below = shape.header;
        for _ in 0..MAX_GUARDS {
            let above = self.shapes.idom.get(below as usize).copied()?;
            if above == NONE || above == below {
                return None;
            }
            let preds = &function.blocks[below as usize].preds;
            let from_above = |preds: &mut dyn Iterator<Item = &BlockId>| {
                preds.next() == Some(&above) && preds.next().is_none()
            };
            let alone = if below == shape.header {
                from_above(&mut preds.iter().filter(|&&pred| !shape.contains(pred)))
            } else {
                from_above(&mut preds.iter())
            };
            if let Terminator::Branch { cond, then_, else_ } = function.blocks[above as usize].term
                && alone
                && then_ != else_
                && (below == then_ || below == else_)
            {
                let form = self.value_form(cond, &mut { MAX_FORM })?;
                let guard = Relation::of(form, below == else_);
                if implies(&guard, &test) {
                    return Some(Proof {
                        guard: above,
                        exact: implies(&test, &guard),
                        loads,
                    });
                }
            }
            below = above;
        }
        None
    }

    /// Whether the values of a variable are all joins of one block that is
    /// not above `header`. Then nothing on a way through `header` reads the
    /// variable before that block, whose ways in each write it: a reader is
    /// below the block, and a way to `header` around the block, led on to
    /// the reader, would go around the block too.
    fn joins_of_one_block(&self, var: u32, header: BlockId) -> bool {
        let mut join = NONE;
        for (id, _) in self.var_of.iter().enumerate().filter(|&(_, &of)| of == var) {
            let block = self.shapes.block_of.get(id).copied().unwrap_or(NONE);
            let phi = matches!(self.function.values[id].op, Op::Phi { .. });
            if !phi || block == NONE || (join != NONE && join != block) {
                return false;
            }
            join = block;
        }
        let mut above = header;
        while above != NONE {
            if above == join {
                return false;
            }
            let next = self
                .shapes
                .idom
                .get(above as usize)
                .copied()
                .unwrap_or(NONE);
            if next == above {
                break;
            }
            above = next;
        }
        join != NONE
    }

    /// Note the loads of a test that now also runs where its loop starts.
    fn note_loads(&mut self, id: ValueId, depth: usize) {
        if depth > MAX_READ_DEPTH || !self.spend(1) || self.var(id).is_some() {
            return;
        }
        let function = self.function;
        let value = function.value(id);
        if matches!(value.op, Op::Load { .. }) {
            self.early_loads.push(id);
        }
        value.op.for_each_operand(|operand| {
            if function.value(operand).class != Class::Mem {
                self.note_loads(operand, depth + 1);
            }
        });
    }

    /// Whether every load of a condition is printed in it.
    fn loads_in_place(&mut self, id: ValueId, depth: usize) -> bool {
        if depth > MAX_READ_DEPTH || !self.spend(1) {
            return false;
        }
        let value = self.function.value(id);
        if self.var(id).is_some() {
            return !matches!(value.op, Op::Load { .. });
        }
        let mut all = true;
        value.op.for_each_operand(|operand| {
            all = all
                && (self.function.value(operand).class == Class::Mem
                    || self.loads_in_place(operand, depth + 1));
        });
        all
    }

    /// Whether a value printed in place reads no memory (a constant,
    /// entry value or variable, or operations on those).
    fn reads_no_memory(&mut self, id: ValueId, depth: usize) -> bool {
        if depth > 16 || !self.spend(1) {
            return false;
        }
        if self.var(id).is_some() {
            return true;
        }
        let value = self.function.value(id);
        if value.op.is_leaf() {
            return true;
        }
        let ok = matches!(
            value.op,
            Op::Bin(..) | Op::Not(_) | Op::Neg(_) | Op::Ext { .. } | Op::Extract { .. }
        );
        let mut operands = Vec::new();
        value.op.for_each_operand(|operand| operands.push(operand));
        ok && operands
            .into_iter()
            .all(|operand| self.reads_no_memory(operand, depth + 1))
    }

    /// Whether some value of the variables `written` is read outside the
    /// loop, other than by the header's joins on entering it.
    fn read_outside(&mut self, written: &[u32], shape: &LoopShape) -> bool {
        let function = self.function;
        let reads = |id: ValueId| {
            let var = self.var_of.get(id as usize).copied().unwrap_or(NONE);
            var != NONE && written.contains(&var)
        };
        let mut steps = 0u64;
        let mut read = false;
        for (index, block) in function.blocks.iter().enumerate() {
            let index = index as BlockId;
            if shape.contains(index) {
                continue;
            }
            steps += 1 + block.body.len() as u64;
            for &id in &block.body {
                function
                    .value(id)
                    .op
                    .for_each_operand(|operand| read |= reads(operand));
            }
            block
                .term
                .for_each_operand(|operand| read |= reads(operand));
            for &next in &block.succs {
                if next == shape.header {
                    continue;
                }
                for &phi in &function.blocks[next as usize].phis {
                    if let Op::Phi { inputs, .. } = &function.value(phi).op {
                        read |= inputs
                            .iter()
                            .any(|&(pred, input)| pred == index && reads(input));
                    }
                }
            }
            if read {
                break;
            }
        }
        !self.spend(steps) || read
    }
}

/// Whether `node` may stand between a guard and its loop: a copy into a
/// variable, a memory join, or a label no jump names.
fn between(node: &Node, label_used: &[bool]) -> bool {
    match node {
        Node::Stmt(Stmt::Copy { .. } | Stmt::Move { .. } | Stmt::MemJoin { .. }) => true,
        Node::Label(block) => !label_used[*block as usize],
        _ => false,
    }
}

/// Whether `node` runs straight on to the next node and no jump enters
/// after it: a statement or a label no jump names.
fn passes(node: &Node, label_used: &[bool]) -> bool {
    match node {
        Node::Stmt(_) => true,
        Node::Label(block) => !label_used[*block as usize],
        _ => false,
    }
}

/// Whether control never continues after `nodes`.
fn leaves(nodes: &[Node]) -> bool {
    let last = nodes
        .iter()
        .rev()
        .find(|node| !matches!(node, Node::Stmt(Stmt::MemJoin { .. })));
    match last {
        Some(
            Node::Exit { .. } | Node::Break { .. } | Node::Continue { .. } | Node::Goto { .. },
        ) => true,
        Some(Node::If { then_, else_, .. }) => leaves(then_) && leaves(else_),
        _ => false,
    }
}

/// The `while` a `do`/`while` is whose test holds on entering it.
fn as_while(node: &Node, header: BlockId) -> Node {
    let Node::DoWhile { body, cond, .. } = node else {
        unreachable!("a `do`/`while`");
    };
    Node::While {
        header,
        prelude: Vec::new(),
        cond: *cond,
        body: body.clone(),
    }
}

/// Lines of the code behind a loop that move into the arm that goes there.
const MAX_LED: u32 = 6;

/// Rewrite the `while (true)` loops whose body ends with a test that leaves
/// by more than a `break` (`loop_tests` takes those that only do that):
///
/// ```c
/// while (true) { B; if (c) { S; leave; } }            // do { B } while (!c); S; leave;
/// while (true) { B; if (c) { v = 0; break; } }        // v = 0; do { B } while (!c);
/// while (true) { B; if (c) return; } R                // do { B' } while (!c); return;
/// ```
///
/// The first where `B` has no `break`, which would run `S` too. The second
/// where every `break` of `B` comes after a copy into `v`, and `v` is only
/// the join of what the loop's ways out leave in it. In the third `R`, a
/// few lines that leave the function, stands in `B'` for the one `break` of
/// `B`.
pub(super) fn exits_below(facts: &mut Facts<'_>, nodes: &mut Vec<Node>, depth: usize) {
    if depth > super::emit::MAX_NESTING {
        return;
    }
    let mut index = 0;
    while index < nodes.len() {
        if !facts.spend(1) {
            return;
        }
        if let Some((loop_, before, after, taken)) = exit_below(facts, &nodes[index..]) {
            let count = before.len();
            let place = before.into_iter().chain([loop_]).chain(after);
            nodes.splice(index..=index + taken, place);
            index += count;
        }
        for_each_list(&mut nodes[index], |_, inner| {
            exits_below(facts, inner, depth + 1)
        });
        index += 1;
    }
}

/// What the loop at the start of `nodes` becomes ([`exits_below`]): the
/// `do`/`while`, what stands before and behind it, and how many nodes after
/// the loop it takes.
fn exit_below(facts: &Facts<'_>, nodes: &[Node]) -> Option<(Node, Vec<Node>, Vec<Node>, usize)> {
    let Node::Loop { header, body } = &nodes[0] else {
        return None;
    };
    let at = body
        .iter()
        .rposition(|node| !quiet(node, facts.label_used))?;
    let Node::If {
        block,
        cond,
        then_,
        else_,
    } = &body[at]
    else {
        return None;
    };
    let silent = |list: &[Node]| list.iter().all(|node| quiet(node, facts.label_used));
    let (exit, negate) = if silent(else_) {
        (then_, !cond.negate)
    } else if silent(then_) {
        (else_, cond.negate)
    } else {
        return None;
    };
    // The other arm is empty but for what prints nothing.
    let rest = &body[..at];
    if !leaves(exit) || continues(rest) || facts.loop_of(*block)?.header != *header {
        return None;
    }
    let (code, broken) = match exit.split_last() {
        Some((Node::Break { .. }, code)) => (code, true),
        _ => (exit.as_slice(), false),
    };
    if escapes(code, true, true) {
        return None;
    }
    let mut inner: Vec<Node> = rest.to_vec();
    let mut before = Vec::new();
    let mut after = Vec::new();
    let mut taken = 0;
    if !breaks(rest) {
        after = code.to_vec();
    } else if broken {
        // (No jump goes into the loop past those copies.)
        if names_labels(body, facts.label_used) || !starts_with(facts, code, rest, *header) {
            return None;
        }
        before = code.to_vec();
    } else {
        let led = &nodes[1..];
        if !never_falls_through(led)
            || cost(led) > MAX_LED
            || names_labels(led, facts.label_used)
            || lands(led)
            || escapes(led, true, true)
            || !lead(&mut inner, led)
        {
            return None;
        }
        after = code.to_vec();
        taken = led.len();
    }
    // What stands around the test and prints nothing runs before it.
    let other = if negate == cond.negate { then_ } else { else_ };
    inner.extend(other.iter().chain(&body[at + 1..]).cloned());
    let loop_ = Node::DoWhile {
        latch: *block,
        body: inner,
        cond: Cond {
            value: cond.value,
            negate,
        },
    };
    Some((loop_, before, after, taken))
}

/// Put `code` in the place of the only `break` of the loop whose body is
/// `nodes`.
fn lead(nodes: &mut Vec<Node>, code: &[Node]) -> bool {
    fn count(nodes: &[Node]) -> usize {
        nodes
            .iter()
            .map(|node| match node {
                Node::Break { .. } => 1,
                Node::If { then_, else_, .. } => count(then_) + count(else_),
                _ => 0,
            })
            .sum()
    }
    fn put(nodes: &mut Vec<Node>, code: &[Node]) {
        if let Some(at) = nodes
            .iter()
            .position(|node| matches!(node, Node::Break { .. }))
        {
            nodes.splice(at..=at, code.iter().cloned());
            return;
        }
        for node in nodes {
            if let Node::If { then_, else_, .. } = node {
                put(then_, code);
                put(else_, code);
            }
        }
    }
    let once = count(nodes) == 1;
    if once {
        put(nodes, code);
    }
    once
}

/// Whether the copies a loop's last test leaves with may run before the
/// loop: constants into variables that are only the joins of one block the
/// loop's ways out lead to, and that every `break` in `rest` copies into.
fn starts_with(facts: &Facts<'_>, code: &[Node], rest: &[Node], header: BlockId) -> bool {
    // Whether a copy into `var` stands before each `break`, in its list.
    fn copied(nodes: &[Node], var: u32) -> bool {
        let mut written = false;
        nodes.iter().all(|node| match node {
            Node::Stmt(Stmt::Copy { var: to, .. } | Stmt::Move { dst: to, .. }) => {
                written |= *to == var;
                true
            }
            Node::Break { .. } => written,
            Node::If { then_, else_, .. } => copied(then_, var) && copied(else_, var),
            _ => true,
        })
    }
    let mut any = false;
    code.iter().all(|node| {
        if quiet(node, facts.label_used) {
            return true;
        }
        let Node::Stmt(Stmt::Copy { var, source }) = *node else {
            return false;
        };
        any = true;
        let constant =
            facts.var(source).is_none() && matches!(facts.function.value(source).op, Op::Const(_));
        constant && copied(rest, var) && facts.joins_of_one_block(var, header)
    }) && any
}

/// The headers of the loops `nodes` hold more than once.
pub(super) fn repeated(facts: &Facts<'_>, nodes: &[Node]) -> Vec<BlockId> {
    fn walk(facts: &Facts<'_>, nodes: &[Node], seen: &mut Vec<BlockId>) {
        for node in nodes {
            match node {
                Node::If { then_, else_, .. } => {
                    walk(facts, then_, seen);
                    walk(facts, else_, seen);
                }
                Node::While {
                    header,
                    prelude,
                    body,
                    ..
                } => {
                    seen.push(*header);
                    walk(facts, prelude, seen);
                    walk(facts, body, seen);
                }
                Node::Loop { header, body } => {
                    seen.push(*header);
                    walk(facts, body, seen);
                }
                Node::DoWhile { latch, body, .. } => {
                    seen.extend(facts.loop_of(*latch).map(|shape| shape.header));
                    walk(facts, body, seen);
                }
                Node::Once { body } => walk(facts, body, seen),
                Node::Switch { cases, default, .. } => {
                    for case in cases {
                        walk(facts, &case.body, seen);
                    }
                    walk(facts, default.as_deref().unwrap_or(&[]), seen);
                }
                _ => {}
            }
        }
    }
    let mut seen = Vec::new();
    walk(facts, nodes, &mut seen);
    seen.sort_unstable();
    let mut twice: Vec<BlockId> = seen
        .windows(2)
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| pair[0])
        .collect();
    twice.dedup();
    twice
}

/// Rewrite the rotated loops of `nodes` (see the module documentation).
pub(super) fn rotated(facts: &mut Facts<'_>, nodes: &mut Vec<Node>, depth: usize) {
    if depth > super::emit::MAX_NESTING {
        return;
    }
    let mut index = 0;
    while index < nodes.len() {
        if facts.budget == 0 {
            return;
        }
        // Nested constructs first.
        for_each_list(&mut nodes[index], |_, inner| {
            rotated(facts, inner, depth + 1)
        });
        // `if (g) { copies; do { } while (c); }`.
        if let Some(spliced) = guarded(facts, &nodes[index]) {
            let count = spliced.len();
            nodes.splice(index..=index, spliced);
            index += count;
            continue;
        }
        // `if (!g) leave; else { copies; } do { } while (c);`: the text has
        // no `else` there either.
        unfold_clause(facts, nodes, index);
        // `if (!g) leave; copies; do { } while (c);`.
        if matches!(nodes[index], Node::DoWhile { .. })
            && let Some(at) = clause(nodes, index, facts.label_used)
        {
            let (before, rest) = nodes.split_at_mut(at + 1);
            let Node::If {
                block, cond, then_, ..
            } = &before[at]
            else {
                unreachable!("an `if` stands here");
            };
            if after_clause(facts, *block, *cond, then_, rest, index - at - 1) {
                nodes.remove(at);
                continue;
            }
        }
        index += 1;
    }
}

/// Where the `if` at `index` has one arm that leaves and is the guard of the
/// first loop behind it, put the other arm behind the `if`.
fn unfold_clause(facts: &mut Facts<'_>, nodes: &mut Vec<Node>, index: usize) {
    let Node::If {
        block,
        then_,
        else_,
        ..
    } = &nodes[index]
    else {
        return;
    };
    let (block, first) = (*block, leaves(then_));
    let arm = if first { else_ } else { then_ };
    if arm.is_empty() || !first && !leaves(else_) {
        return;
    }
    let next = arm
        .iter()
        .chain(&nodes[index + 1..])
        .find(|node| !passes(node, facts.label_used));
    let Some(&Node::DoWhile { latch, cond, .. }) = next else {
        return;
    };
    let guards = facts
        .loop_of(latch)
        .and_then(|shape| facts.entry_test(cond, shape))
        .is_some_and(|proof| proof.guard == block);
    if !guards {
        return;
    }
    let Node::If {
        cond, then_, else_, ..
    } = &mut nodes[index]
    else {
        unreachable!("an `if` stands here");
    };
    if !first {
        std::mem::swap(then_, else_);
        cond.negate = !cond.negate;
    }
    let arm = std::mem::take(else_);
    nodes.splice(index + 1..index + 1, arm);
}

/// Write the first loop of `rest` that is a `do`/`while`, at `from` or
/// behind it, as a `while` when `clause`, which runs instead of `rest` when
/// `guard` holds the other way, proves its test on entry. Whether the
/// clause is only the loop's own test failing at once: it runs what follows
/// the loop.
fn after_clause(
    facts: &mut Facts<'_>,
    block: BlockId,
    guard: Cond,
    clause: &[Node],
    rest: &mut [Node],
    from: usize,
) -> bool {
    let Some(at) = (from..rest.len()).find(|&at| matches!(rest[at], Node::DoWhile { .. })) else {
        return false;
    };
    let Node::DoWhile { latch, cond, .. } = rest[at] else {
        return false;
    };
    let Some(shape) = facts.loop_of(latch) else {
        return false;
    };
    let Some(proof) = facts.entry_test(cond, shape) else {
        return false;
    };
    if proof.guard != block {
        return false;
    }
    let (before, after) = (&rest[..at], &rest[at + 1..]);
    let own = proof.exact
        && before.iter().all(|node| between(node, facts.label_used))
        && !names_labels(clause, facts.label_used)
        && (!proof.loads || facts.loads_in_place(guard.value, 0))
        && way_out(facts, clause, before, after)
            .is_some_and(|other| hoistable(facts, before, &other, shape));
    if own || !proof.loads {
        if proof.loads {
            facts.note_loads(cond.value, 0);
        }
        rest[at] = as_while(&rest[at], shape.header);
    }
    own
}

/// Whether what runs `then_` may run `prefix` and `after` instead, for all
/// that `prefix` writes of what is read later: the copies of `prefix` that
/// it needs for that. `then_` may start with some of them, or give a
/// constant where `after` gives the variable `prefix` puts it into
/// (`return 0;` and `return n;`).
fn way_out(
    facts: &Facts<'_>,
    then_: &[Node],
    prefix: &[Node],
    after: &[Node],
) -> Option<Vec<Node>> {
    let shown = |nodes: &[Node]| -> Vec<Node> {
        nodes
            .iter()
            .filter(|node| !quiet(node, facts.label_used))
            .cloned()
            .collect()
    };
    let (mut then_, mut after) = (shown(then_), shown(after));
    if same_code(&then_, &after) {
        return Some(Vec::new());
    }
    let function = facts.function;
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(c) if facts.var(id).is_none() => {
            let value = function.value(id);
            Some((c.get(), value.bits, value.address))
        }
        _ => None,
    };
    // Two copies of one constant may be two values.
    let same_copy = |a: &Node, b: &Node| match (a, b) {
        (
            &Node::Stmt(Stmt::Copy { var, source }),
            &Node::Stmt(Stmt::Copy {
                var: to,
                source: other,
            }),
        ) => {
            var == to
                && (source == other
                    || constant(source).is_some() && constant(source) == constant(other))
        }
        _ => false,
    };
    let mut needed = Vec::new();
    while let Some(first) = then_.first()
        && after.first().is_none_or(|next| !same_copy(first, next))
        && let Some(copy) = prefix.iter().find(|copy| same_copy(first, copy))
    {
        needed.push(copy.clone());
        then_.remove(0);
    }
    if same_code(&then_, &after) {
        return Some(needed);
    }
    // What follows only leaves the function: nothing else reads the
    // variables there.
    // The copy of `prefix` that puts what `given` is into the variable
    // `read` reads.
    let starts = |given: ValueId, read: ValueId| {
        let var = facts.var(read)?;
        let given = constant(given)?;
        let mut copies = prefix.iter().filter(|node| {
            matches!(node, Node::Stmt(Stmt::Copy { var: to, .. } | Stmt::Move { dst: to, .. }) if *to == var)
        });
        let copy = copies.next()?;
        let Node::Stmt(Stmt::Copy { source, .. }) = copy else {
            return None;
        };
        (copies.next().is_none()
            && constant(*source) == Some(given)
            && function.value(read).bits == given.1)
            .then(|| copy.clone())
    };
    let mut written = Vec::new();
    while let (
        Some(&Node::Stmt(Stmt::Copy { var, source })),
        Some(&Node::Stmt(Stmt::Copy {
            var: to,
            source: read,
        })),
    ) = (then_.first(), after.first())
        && var == to
        && facts.var(read).is_some_and(|read| !written.contains(&read))
        && let Some(copy) = starts(source, read)
    {
        written.push(var);
        needed.push(copy);
        then_.remove(0);
        after.remove(0);
    }
    if let ([Node::Exit { block: a }], [Node::Exit { block: b }]) = (&then_[..], &after[..]) {
        if a == b {
            return Some(needed);
        }
        let of = |block: BlockId| match &function.blocks[block as usize].term {
            Terminator::Return {
                target,
                values,
                stack_pop_bytes,
                ..
            } if super::emit::pac_lr_return_target(function, *target).is_none()
                && super::emit::pair_returned(function, values).is_none()
                && super::emit::float_returned(function, values).is_none() =>
            {
                let (place, value) = super::emit::returned_at(function, values)?;
                Some(((*stack_pop_bytes, place), value))
            }
            _ => None,
        };
        let ((left, given), (left_with, read)) = (of(*a)?, of(*b)?);
        if left == left_with
            && facts.var(read).is_some_and(|read| !written.contains(&read))
            && let Some(copy) = starts(given, read)
        {
            needed.push(copy);
            return Some(needed);
        }
    }
    None
}

/// The guard clause before the loop at `index`, with only statements
/// between them.
fn clause(nodes: &[Node], index: usize, label_used: &[bool]) -> Option<usize> {
    let passed = nodes[..index]
        .iter()
        .rev()
        .take_while(|node| passes(node, label_used))
        .count();
    let at = (index - passed).checked_sub(1)?;
    matches!(&nodes[at], Node::If { then_, else_, .. } if else_.is_empty() && leaves(then_))
        .then_some(at)
}

/// What stands for an `if` that only guards a loop: the copies before the
/// loop, and the loop as `while`. The other arm may hold some of the same
/// copies.
fn guarded(facts: &mut Facts<'_>, node: &Node) -> Option<Vec<Node>> {
    let Node::If {
        block,
        cond: guard,
        then_,
        else_,
    } = node
    else {
        return None;
    };
    for (arm, other) in [(then_, else_), (else_, then_)] {
        if !other.iter().all(|node| between(node, facts.label_used)) {
            continue;
        }
        let at = arm.iter().position(|node| !between(node, facts.label_used));
        let Some(at) = at else {
            continue;
        };
        let Node::DoWhile { latch, cond, .. } = arm[at] else {
            continue;
        };
        if !arm[at + 1..]
            .iter()
            .all(|node| quiet(node, facts.label_used))
        {
            continue;
        }
        if let Some(shape) = facts.loop_of(latch)
            && let Some(proof) = facts.entry_test(cond, shape)
            && proof.guard == *block
            && proof.exact
            && (!proof.loads || facts.loads_in_place(guard.value, 0))
            && hoistable(facts, &arm[..at], other, shape)
        {
            if proof.loads {
                facts.note_loads(cond.value, 0);
            }
            let mut spliced: Vec<Node> = arm[..at].to_vec();
            spliced.push(as_while(&arm[at], shape.header));
            spliced.extend_from_slice(&arm[at + 1..]);
            return Some(spliced);
        }
    }
    None
}

/// Whether the copies before a guarded loop may run when the guard does
/// not hold and `other` runs: they read no memory, and nothing outside the
/// loop reads the variables they write that `other` does not write the same
/// way.
fn hoistable(facts: &mut Facts<'_>, prefix: &[Node], other: &[Node], shape: &LoopShape) -> bool {
    let copies = |nodes: &[Node]| -> Vec<Stmt> {
        nodes
            .iter()
            .filter_map(|node| match node {
                Node::Stmt(statement @ (Stmt::Copy { .. } | Stmt::Move { .. })) => {
                    Some(statement.clone())
                }
                _ => None,
            })
            .collect()
    };
    let (prefix, other) = (copies(prefix), copies(other));
    let mut written = Vec::new();
    for statement in &prefix {
        match *statement {
            Stmt::Copy { var, source } => {
                if !facts.reads_no_memory(source, 0) {
                    return false;
                }
                written.push(var);
            }
            Stmt::Move { dst, .. } => written.push(dst),
            _ => {}
        }
    }
    // What the other arm copies must be the same copies, each of a value
    // no copy here changes.
    for statement in &other {
        let Stmt::Copy { var, source } = *statement else {
            return false;
        };
        let twice = |list: &[Stmt]| {
            list.iter()
                .filter(|other| matches!(other, Stmt::Copy { var: v, .. } | Stmt::Move { dst: v, .. } if *v == var))
                .count()
                != 1
        };
        if !prefix.contains(statement)
            || twice(&prefix)
            || twice(&other)
            || written
                .iter()
                .any(|&written| reads_var(facts, source, written, 0) != Some(false))
        {
            return false;
        }
    }
    written.retain(|var| {
        !other
            .iter()
            .any(|statement| matches!(statement, Stmt::Copy { var: v, .. } if v == var))
    });
    written.is_empty() || !facts.read_outside(&written, shape)
}

/// The variable a `for` loop's step writes: `v = v + c` or `v = v - c` of
/// the variable itself and a constant.
pub(super) fn step_var(facts: &Facts<'_>, statement: &Stmt) -> Option<u32> {
    let (var, value) = match *statement {
        Stmt::Assign { var, value } => (var, value),
        Stmt::Copy { var, source } if facts.var(source).is_none() => (var, source),
        _ => return None,
    };
    let Op::Bin(BinaryOp::Add | BinaryOp::Subtract, read, constant) =
        facts.function.value(value).op
    else {
        return None;
    };
    (facts.var(read) == Some(var)
        && matches!(facts.function.value(constant).op, Op::Const(_))
        && facts.var(constant).is_none())
    .then_some(var)
}

/// Statements at the end of a loop's body its step may move past.
const MAX_PASSED: usize = 8;

/// Depth of the expressions [`reads_var`] follows.
const MAX_READ_DEPTH: usize = 16;

/// Values one walk of a printed expression visits at most: one that shares
/// operands is visited once per way to it.
const MAX_READS: usize = 1024;

/// Whether the value, printed in place, reads `var`: `None` when the
/// expression is deeper than [`MAX_READ_DEPTH`] or larger than
/// [`MAX_READS`] and the answer is not known. A caller that would move code
/// past the read takes that as a read.
fn reads_var(facts: &Facts<'_>, id: ValueId, var: u32, depth: usize) -> Option<bool> {
    reads_var_in(facts, id, var, depth, &mut { MAX_READS })
}

fn reads_var_in(
    facts: &Facts<'_>,
    id: ValueId,
    var: u32,
    depth: usize,
    left: &mut usize,
) -> Option<bool> {
    if depth > MAX_READ_DEPTH || *left == 0 {
        return None;
    }
    *left -= 1;
    if let Some(read) = facts.var(id) {
        return Some(read == var);
    }
    let value = facts.function.value(id);
    if value.op.is_leaf() {
        return Some(false);
    }
    let mut found = Some(false);
    value.op.for_each_operand(|operand| {
        if found == Some(true) {
            return;
        }
        match reads_var_in(facts, operand, var, depth + 1, left) {
            Some(true) => found = Some(true),
            Some(false) => {}
            None => found = None,
        }
    });
    found
}

/// The variable a statement writes and whether what it computes reads
/// `var`: an assignment prints its operation, a copy its source.
fn assigns(facts: &Facts<'_>, statement: &Stmt, var: u32) -> Option<(u32, bool)> {
    match *statement {
        Stmt::Assign {
            var: written,
            value,
        } => {
            let mut read = false;
            facts.function.value(value).op.for_each_operand(|operand| {
                read = read || reads_var(facts, operand, var, 1) != Some(false);
            });
            Some((written, read))
        }
        Stmt::Copy {
            var: written,
            source,
        } => Some((written, reads_var(facts, source, var, 0) != Some(false))),
        _ => None,
    }
}

/// Mark the `while` loops of `nodes` that print as `for` loops: a
/// statement before the loop writes a variable the condition reads, and
/// the body ends with a step of that variable by a constant that every
/// pass through the body runs: a `continue` of the loop stands right behind
/// the same step, which is then left out before it (a `for` runs it there).
/// A `do`/`while` whose test holds on entry becomes a `while` for it.
/// When other assignments stand between that statement and the loop, it
/// moves past them if none reads the variable and it reads none of theirs.
/// So does the step past the assignments that end the body after it, if
/// none reads or writes the variable. The text regroups those statements;
/// what runs is unchanged.
pub(super) fn counted(
    facts: &mut Facts<'_>,
    nodes: &mut Vec<Node>,
    out: &mut Vec<BlockId>,
    depth: usize,
) {
    if depth > super::emit::MAX_NESTING {
        return;
    }
    let mut index = 0;
    while index < nodes.len() {
        if !facts.spend(1) {
            return;
        }
        let mut candidate = None;
        match &mut nodes[index] {
            Node::If { then_, else_, .. } => {
                counted(facts, then_, out, depth + 1);
                counted(facts, else_, out, depth + 1);
            }
            Node::Loop { body, .. } | Node::Once { body } => counted(facts, body, out, depth + 1),
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    counted(facts, &mut case.body, out, depth + 1);
                }
                if let Some(default) = default {
                    counted(facts, default, out, depth + 1);
                }
            }
            Node::While {
                header,
                prelude,
                cond,
                body,
            } => {
                counted(facts, prelude, out, depth + 1);
                counted(facts, body, out, depth + 1);
                if !out.contains(header)
                    && let Some((step, var)) = last_step(facts, body, cond.value)
                    && prelude.iter().all(|node| match node {
                        Node::Stmt(Stmt::MemJoin { .. }) => true,
                        Node::Label(block) => !facts.label_used[*block as usize],
                        _ => false,
                    })
                {
                    candidate = Some((*header, var, step, None));
                }
            }
            Node::DoWhile { latch, body, cond } => {
                counted(facts, body, out, depth + 1);
                // The test a loop starts with, where nothing else needs it.
                if let Some((step, var)) = last_step(facts, body, cond.value)
                    && let Some(shape) = facts.loop_of(*latch)
                {
                    candidate = Some((shape.header, var, step, Some((*cond, shape))));
                }
            }
            _ => {}
        }
        if let Some((header, var, step, first)) = candidate
            && !facts.repeated.contains(&header)
            && let Some(init) = initialiser(facts, nodes, index, var)
            && steps_before_continues(facts, &nodes[index], step)
            && first.is_none_or(|(cond, shape)| {
                facts
                    .entry_test(cond, shape)
                    .is_some_and(|proof| !proof.loads)
            })
        {
            if first.is_some() {
                nodes[index] = as_while(&nodes[index], header);
            }
            if init + 1 < index {
                let moved = nodes.remove(init);
                nodes.insert(index - 1, moved);
            }
            if let Node::While { body, .. } = &mut nodes[index] {
                let moved = body.remove(step);
                drop_steps(body);
                body.push(moved);
            }
            out.push(header);
        }
        index += 1;
    }
}

/// Whether every `continue` of the loop comes right after the loop's step,
/// the statement at `step` of its body: `for` runs it there.
fn steps_before_continues(facts: &Facts<'_>, node: &Node, step: usize) -> bool {
    let (Node::While { body, .. } | Node::DoWhile { body, .. }) = node else {
        return false;
    };
    let Node::Stmt(step) = &body[step] else {
        return false;
    };
    fn all(facts: &Facts<'_>, nodes: &[Node], step: &Stmt) -> bool {
        nodes.iter().enumerate().all(|(at, node)| match node {
            Node::Continue { .. } => {
                at > 0
                    && matches!(&nodes[at - 1], Node::Stmt(before) if same_step(facts, before, step))
            }
            Node::If { then_, else_, .. } => all(facts, then_, step) && all(facts, else_, step),
            Node::Switch { cases, default, .. } => {
                cases.iter().all(|case| all(facts, &case.body, step))
                    && default.as_deref().is_none_or(|body| all(facts, body, step))
            }
            Node::Once { body } => !continues(body),
            _ => true,
        })
    }
    all(facts, body, step)
}

/// Whether two steps add the same constant to the same variable.
fn same_step(facts: &Facts<'_>, a: &Stmt, b: &Stmt) -> bool {
    let value = |statement: &Stmt| match *statement {
        Stmt::Assign { value, .. } => Some(value),
        Stmt::Copy { source, .. } => Some(source),
        _ => None,
    };
    let (Some(x), Some(y)) = (value(a), value(b)) else {
        return false;
    };
    let (x, y) = (facts.function.value(x), facts.function.value(y));
    let (Op::Bin(p, _, c), Op::Bin(q, _, d)) = (&x.op, &y.op) else {
        return false;
    };
    step_var(facts, a).is_some()
        && step_var(facts, a) == step_var(facts, b)
        && p == q
        && x.bits == y.bits
        && matches!(
            (&facts.function.value(*c).op, &facts.function.value(*d).op),
            (Op::Const(c), Op::Const(d)) if c.get() == d.get()
        )
        && facts.function.value(*c).address == facts.function.value(*d).address
}

/// Take out the statement before each `continue` of the loop.
fn drop_steps(nodes: &mut Vec<Node>) {
    let mut at = 0;
    while at < nodes.len() {
        match &mut nodes[at] {
            Node::Continue { .. } if at > 0 => {
                nodes.remove(at - 1);
                continue;
            }
            Node::If { then_, else_, .. } => {
                drop_steps(then_);
                drop_steps(else_);
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    drop_steps(&mut case.body);
                }
                if let Some(body) = default {
                    drop_steps(body);
                }
            }
            _ => {}
        }
        at += 1;
    }
}

/// The step of a variable the condition reads that may run last in the
/// body: the last statement, or one that only assignments neither reading
/// nor writing the variable follow (the step reads nothing else).
fn last_step(facts: &Facts<'_>, body: &[Node], cond: ValueId) -> Option<(usize, u32)> {
    let mut passed: Vec<&Stmt> = Vec::new();
    for (index, node) in body.iter().enumerate().rev().take(MAX_PASSED) {
        if quiet(node, facts.label_used) {
            continue;
        }
        let Node::Stmt(statement) = node else {
            return None;
        };
        if let Some(var) = step_var(facts, statement)
            && reads_var(facts, cond, var, 0) == Some(true)
            && passed.iter().all(|after| {
                assigns(facts, after, var).is_some_and(|(written, read)| written != var && !read)
            })
        {
            return Some((index, var));
        }
        passed.push(statement);
    }
    None
}

/// Where the statement that gives `var` its first value before the loop
/// at `index` stands, among the assignments just before the loop, if it
/// may run last of them.
fn initialiser(facts: &Facts<'_>, nodes: &[Node], index: usize, var: u32) -> Option<usize> {
    let mut at = index;
    let mut found = None;
    while at > 0 {
        let Node::Stmt(statement) = &nodes[at - 1] else {
            break;
        };
        let Some((written, _)) = assigns(facts, statement, var) else {
            break;
        };
        if written == var {
            found = Some(at - 1);
            break;
        }
        at -= 1;
    }
    let found = found?;
    let Node::Stmt(init) = &nodes[found] else {
        return None;
    };
    for node in &nodes[found + 1..index] {
        let Node::Stmt(statement) = node else {
            return None;
        };
        let (written, reads) = assigns(facts, statement, var)?;
        if reads || assigns(facts, init, written)?.1 {
            return None;
        }
    }
    Some(found)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decompile::rules::tests::Sketch;

    /// The facts of `function`, whose values print as `var_of` says.
    fn facts<'a>(function: &'a Function, var_of: &'a [u32], shapes: &'a Shapes) -> Facts<'a> {
        Facts {
            function,
            var_of,
            kind: &[],
            label_used: &[],
            shapes,
            early_loads: Vec::new(),
            repeated: Vec::new(),
            budget: 1000,
        }
    }

    #[test]
    fn a_read_too_deep_to_follow_counts_as_a_read() {
        let mut sketch = Sketch::new();
        let x = sketch.int(64);
        let one = sketch.k(1, 64);
        let mut shallow = x;
        for _ in 0..3 {
            shallow = sketch.bin(BinaryOp::Add, shallow, one, 64);
        }
        let mut deep = x;
        for _ in 0..(MAX_READ_DEPTH + 4) {
            deep = sketch.bin(BinaryOp::Add, deep, one, 64);
        }
        let other = sketch.int(64);
        let function = sketch.finish();
        let mut var_of = vec![NONE; function.values.len()];
        var_of[x as usize] = 7;
        var_of[other as usize] = 8;
        let shapes = Shapes::default();
        let facts = facts(&function, &var_of, &shapes);
        assert_eq!(reads_var(&facts, shallow, 7, 0), Some(true));
        assert_eq!(reads_var(&facts, other, 7, 0), Some(false));
        // Given up: not known, and an initialiser is not moved past it.
        assert_eq!(reads_var(&facts, deep, 7, 0), None);
        let statement = Stmt::Assign {
            var: 3,
            value: deep,
        };
        assert_eq!(assigns(&facts, &statement, 7), Some((3, true)));
        // The same expression reads no other variable either way.
        assert_eq!(reads_var(&facts, deep, 9, 0), None);
    }

    /// Each value reads the one before twice: a walk along every way to `x`
    /// would take 2^15 steps.
    #[test]
    fn a_walk_ends_where_an_expression_shares_its_operands() {
        let mut sketch = Sketch::new();
        let x = sketch.int(64);
        let mut twice = x;
        for _ in 0..(MAX_READ_DEPTH - 1) {
            twice = sketch.bin(BinaryOp::Add, twice, twice, 64);
        }
        let function = sketch.finish();
        let mut var_of = vec![NONE; function.values.len()];
        var_of[x as usize] = 7;
        let shapes = Shapes::default();
        let facts = facts(&function, &var_of, &shapes);
        assert_eq!(reads_var(&facts, twice, 9, 0), None);
    }
}
