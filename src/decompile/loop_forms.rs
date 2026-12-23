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
//! [`rotated`] turns a `do`/`while` whose first test is proven to hold into
//! `while`: the test is the guard on entry when, read where the loop
//! starts, it reads the same values as the guard does. A variable the test
//! reads that a join of the loop's header owns holds the join's input from
//! outside the loop there; any other variable the test reads must hold a
//! value defined before the loop, which the guard reads too; what the test
//! computes in place must be the guard's computation on those values. No
//! load is compared, so memory cannot differ. Then `do { B } while (c)` and
//! `while (c) { B }` run the same statements.
//!
//! The guard is either a guard clause before the loop (`if (!g) return;`,
//! which leaves), or an `if (g)` whose arm is the loop after copies into
//! the header's variables. In the second case the `if` goes too when the
//! copies may run whether or not `g` holds: they read no memory and
//! nothing outside the loop reads the variables they write.

use std::collections::HashMap;

use super::dom::NONE;
use super::emit::{Cond, Kind, Node, Stmt};
use super::hir::{BlockId, Function, Op, Pred, ValueId};
use crate::ir::BinaryOp;

/// Values compared per condition at most.
const MAX_COMPARED: usize = 64;

/// One loop with a single latch.
pub(super) struct LoopShape<'a> {
    pub header: BlockId,
    /// Sorted blocks of the loop, header included.
    pub members: &'a [u32],
}

pub(super) struct Facts<'a> {
    pub function: &'a Function,
    pub var_of: &'a [u32],
    pub kind: &'a [Kind],
    pub label_used: &'a [bool],
    /// Loops by latch.
    pub loops: HashMap<BlockId, LoopShape<'a>>,
    /// Block of each value defined in a block.
    pub block_of: Vec<u32>,
    /// Work left; at zero nothing more is rewritten.
    pub budget: u64,
}

impl Facts<'_> {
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

    /// The input from outside the loop of each join of the header, by
    /// variable; `None` for a join entered from two places outside.
    fn entry_inputs(&self, shape: &LoopShape<'_>) -> HashMap<u32, Option<ValueId>> {
        let mut inputs = HashMap::new();
        for &phi in &self.function.blocks[shape.header as usize].phis {
            let Some(var) = self.var(phi) else {
                continue;
            };
            let Op::Phi { inputs: list, .. } = &self.function.value(phi).op else {
                continue;
            };
            let mut outside = list
                .iter()
                .filter(|(pred, _)| shape.members.binary_search(pred).is_err())
                .map(|&(_, input)| input);
            let first = outside.next();
            let entry = match (first, outside.next()) {
                (Some(input), None) => Some(input),
                _ => None,
            };
            inputs.insert(var, entry);
        }
        inputs
    }

    /// Whether the guard `g`, read where it is tested, and the loop's test
    /// `c`, read where the loop starts, are the same value.
    fn same_at_entry(&mut self, guard: Cond, test: Cond, shape: &LoopShape<'_>) -> bool {
        let entry = self.entry_inputs(shape);
        let mut count = 0;
        if guard.negate == test.negate
            && self.same(guard.value, test.value, shape, &entry, &mut count)
        {
            return true;
        }
        // Two integer comparisons: the same relation of the same operands
        // once negations and operand order are taken out, or a test that
        // two operands differ where the guard orders them strictly.
        // The test is computed where it is printed.
        if self.var(test.value).is_some() {
            return false;
        }
        let (Some((p, a, b)), Some((q, c, d))) = (
            self.comparison(guard, None),
            self.comparison(test, Some(&entry)),
        ) else {
            return false;
        };
        for (q, c, d) in [(q, c, d), (swapped(q), d, c)] {
            count = 0;
            if p == q
                && self.same(a, c, shape, &entry, &mut count)
                && self.same(b, d, shape, &entry, &mut count)
            {
                return true;
            }
        }
        if q == Pred::Ne && matches!(p, Pred::Ne | Pred::Ult | Pred::Ugt | Pred::Slt | Pred::Sgt) {
            for (c, d) in [(c, d), (d, c)] {
                count = 0;
                if self.same_injected(a, b, c, d, shape, &entry, &mut count) {
                    return true;
                }
            }
        }
        false
    }

    /// An integer comparison with the condition's negation taken into its
    /// relation.
    /// `entry`, for the loop's test, gives what the header's variables
    /// hold where the loop starts.
    fn comparison(
        &self,
        cond: Cond,
        entry: Option<&HashMap<u32, Option<ValueId>>>,
    ) -> Option<(Pred, ValueId, ValueId)> {
        let Op::Cmp { pred, a, b } = self.function.value(cond.value).op else {
            return None;
        };
        let pred = if cond.negate { inverse(pred) } else { pred };
        // `0 < x` and `x > 0` unsigned are `x != 0`.
        let zero = |id: ValueId| {
            let id = match (self.var(id), entry) {
                (None, _) => id,
                (Some(var), Some(entry)) => match entry.get(&var) {
                    Some(Some(input)) => *input,
                    _ => return false,
                },
                (Some(_), None) => return false,
            };
            matches!(self.function.value(id).op, Op::Const(c) if c.get() == 0)
        };
        Some(match pred {
            Pred::Ult if zero(a) => (Pred::Ne, a, b),
            Pred::Ugt if zero(b) => (Pred::Ne, a, b),
            _ => (pred, a, b),
        })
    }

    /// Whether the test's operands `c`, `d` are the guard's `a`, `b`
    /// widened the same way (the same extension of both, or none): then
    /// `a != b` gives `c != d`, extensions being one to one.
    #[allow(clippy::too_many_arguments)]
    fn same_injected(
        &mut self,
        a: ValueId,
        b: ValueId,
        c: ValueId,
        d: ValueId,
        shape: &LoopShape<'_>,
        entry: &HashMap<u32, Option<ValueId>>,
        count: &mut usize,
    ) -> bool {
        let function = self.function;
        let (narrow, wide) = (function.value(a).bits, function.value(c).bits);
        if function.value(b).bits != narrow || function.value(d).bits != wide {
            return false;
        }
        if narrow == wide {
            return self.same(a, c, shape, entry, count) && self.same(b, d, shape, entry, count);
        }
        if narrow > wide {
            return false;
        }
        // The extension each test operand applies, if it is one read in
        // place or a constant.
        let widened = |this: &Self, wide_value: ValueId| -> Option<(Option<bool>, ValueId)> {
            // A header variable holds its entry input where the loop
            // starts: a constant there.
            if let Some(var) = this.var(wide_value) {
                let input = (*entry.get(&var)?)?;
                return matches!(function.value(input).op, Op::Const(_)).then_some((None, input));
            }
            match function.value(wide_value).op {
                Op::Ext { signed, v } if function.value(v).bits == narrow => {
                    Some((Some(signed), v))
                }
                Op::Const(_) => Some((None, wide_value)),
                _ => None,
            }
        };
        let (Some((kind_c, inner_c)), Some((kind_d, inner_d))) =
            (widened(self, c), widened(self, d))
        else {
            return false;
        };
        let signed = match (kind_c, kind_d) {
            (Some(x), Some(y)) if x == y => x,
            (Some(x), None) | (None, Some(x)) => x,
            _ => return false,
        };
        let mut matches = |guard: ValueId, kind: Option<bool>, inner: ValueId| match kind {
            Some(_) => self.same(guard, inner, shape, entry, count),
            None => {
                // A constant of the test: the guard's constant extended.
                let (Op::Const(small), Op::Const(large)) =
                    (&function.value(guard).op, &function.value(inner).op)
                else {
                    return false;
                };
                if super::address_constants::moves(function, guard)
                    || super::address_constants::moves(function, inner)
                {
                    return false;
                }
                let small = small.get() & ((1u128 << narrow) - 1);
                let mask = if wide >= 128 {
                    u128::MAX
                } else {
                    (1u128 << wide) - 1
                };
                let extended = if signed && small >> (narrow - 1) & 1 == 1 {
                    small | (mask & !((1u128 << narrow) - 1))
                } else {
                    small
                };
                large.get() & mask == extended
            }
        };
        matches(a, kind_c, inner_c) && matches(b, kind_d, inner_d)
    }

    fn same(
        &mut self,
        guard: ValueId,
        test: ValueId,
        shape: &LoopShape<'_>,
        entry: &HashMap<u32, Option<ValueId>>,
        count: &mut usize,
    ) -> bool {
        *count += 1;
        if *count > MAX_COMPARED || !self.spend(1) {
            return false;
        }
        let function = self.function;
        // Read from a variable where the loop starts.
        if let Some(var) = self.var(test) {
            return match entry.get(&var) {
                Some(Some(input)) => *input == guard || self.equal_constants(*input, guard),
                Some(None) => false,
                None => {
                    let block = self.block_of.get(test as usize).copied().unwrap_or(NONE);
                    guard == test && (block == NONE || shape.members.binary_search(&block).is_err())
                }
            };
        }
        let value = function.value(test);
        if value.op.is_leaf() {
            return guard == test || self.equal_constants(guard, test);
        }
        if self.kind.get(test as usize) == Some(&Kind::Skip) {
            return false;
        }
        // Computed in place: the guard's operation on the same operands.
        let other = function.value(guard);
        if other.bits != value.bits || other.class != value.class {
            return false;
        }
        let pairs: Vec<(ValueId, ValueId)> = match (&other.op, &value.op) {
            (Op::Bin(x, a, b), Op::Bin(y, c, d)) if x == y => vec![(*a, *c), (*b, *d)],
            (
                Op::Cmp { pred: x, a, b },
                Op::Cmp {
                    pred: y,
                    a: c,
                    b: d,
                },
            ) if x == y => {
                vec![(*a, *c), (*b, *d)]
            }
            (Op::Not(a), Op::Not(c)) | (Op::Neg(a), Op::Neg(c)) => vec![(*a, *c)],
            (Op::Ext { signed: x, v: a }, Op::Ext { signed: y, v: c }) if x == y => {
                vec![(*a, *c)]
            }
            (Op::Extract { lo: x, v: a }, Op::Extract { lo: y, v: c }) if x == y => {
                vec![(*a, *c)]
            }
            (
                Op::Flags {
                    rule: r1,
                    op: o1,
                    a,
                    b,
                    prev: None,
                },
                Op::Flags {
                    rule: r2,
                    op: o2,
                    a: c,
                    b: d,
                    prev: None,
                },
            ) if r1 == r2 && o1 == o2 => vec![(*a, *c), (*b, *d)],
            (Op::Cond { cc: x, flags: a }, Op::Cond { cc: y, flags: c }) if x == y => {
                vec![(*a, *c)]
            }
            (Op::FlagBit { which: x, flags: a }, Op::FlagBit { which: y, flags: c }) if x == y => {
                vec![(*a, *c)]
            }
            _ => return false,
        };
        pairs
            .into_iter()
            .all(|(a, b)| self.same(a, b, shape, entry, count))
    }

    fn equal_constants(&self, a: ValueId, b: ValueId) -> bool {
        let (a, b) = (self.function.value(a), self.function.value(b));
        matches!((&a.op, &b.op), (Op::Const(x), Op::Const(y)) if x == y)
            && a.bits == b.bits
            && a.address == b.address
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
    fn read_outside(&mut self, written: &[u32], shape: &LoopShape<'_>) -> bool {
        let function = self.function;
        let reads = |id: ValueId| {
            let var = self.var_of.get(id as usize).copied().unwrap_or(NONE);
            var != NONE && written.contains(&var)
        };
        let mut steps = 0u64;
        let mut read = false;
        for (index, block) in function.blocks.iter().enumerate() {
            let index = index as BlockId;
            if shape.members.binary_search(&index).is_ok() {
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

/// The `while` a `do`/`while` node is when `guard` holds on entering it.
fn as_while(facts: &mut Facts<'_>, node: &Node, guard: Cond) -> Option<Node> {
    let Node::DoWhile { latch, body, cond } = node else {
        return None;
    };
    let shape = facts.loops.remove(latch)?;
    let same = facts.same_at_entry(guard, *cond, &shape);
    let header = shape.header;
    facts.loops.insert(*latch, shape);
    same.then(|| Node::While {
        header,
        prelude: Vec::new(),
        cond: *cond,
        body: body.clone(),
    })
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
        match &mut nodes[index] {
            Node::If { then_, else_, .. } => {
                rotated(facts, then_, depth + 1);
                rotated(facts, else_, depth + 1);
            }
            Node::While { prelude, body, .. } => {
                rotated(facts, prelude, depth + 1);
                rotated(facts, body, depth + 1);
            }
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                rotated(facts, body, depth + 1)
            }
            Node::Switch { cases, default, .. } => {
                for case in cases {
                    rotated(facts, &mut case.body, depth + 1);
                }
                if let Some(default) = default {
                    rotated(facts, default, depth + 1);
                }
            }
            _ => {}
        }
        // `if (g) { copies; do { } while (c); }`.
        if let Node::If {
            cond, then_, else_, ..
        } = &nodes[index]
            && else_.is_empty()
            && let Some((last, prefix)) = then_.split_last()
            && matches!(last, Node::DoWhile { .. })
            && prefix.iter().all(|node| between(node, facts.label_used))
            && let Some(replaced) = as_while(facts, last, *cond)
            && hoistable(facts, prefix, last)
        {
            let mut spliced: Vec<Node> = prefix.to_vec();
            spliced.push(replaced);
            let count = spliced.len();
            nodes.splice(index..=index, spliced);
            index += count;
            continue;
        }
        // `if (!g) leave; copies; do { } while (c);`.
        if matches!(nodes[index], Node::DoWhile { .. }) {
            let mut at = index;
            while at > 0 && passes(&nodes[at - 1], facts.label_used) {
                at -= 1;
            }
            if at > 0
                && let Node::If {
                    cond, then_, else_, ..
                } = &nodes[at - 1]
                && else_.is_empty()
                && leaves(then_)
            {
                let guard = Cond {
                    value: cond.value,
                    negate: !cond.negate,
                };
                if let Some(replaced) = as_while(facts, &nodes[index], guard) {
                    nodes[index] = replaced;
                }
            }
        }
        index += 1;
    }
}

/// Whether the copies before a guarded loop may run when the guard does
/// not hold: they read no memory, and nothing outside the loop reads the
/// variables they write.
fn hoistable(facts: &mut Facts<'_>, prefix: &[Node], loop_: &Node) -> bool {
    let Node::DoWhile { latch, .. } = loop_ else {
        return false;
    };
    let mut written = Vec::new();
    for node in prefix {
        match node {
            Node::Stmt(Stmt::Copy { var, source }) => {
                if !facts.reads_no_memory(*source, 0) {
                    return false;
                }
                written.push(*var);
            }
            Node::Stmt(Stmt::Move { dst, .. }) => written.push(*dst),
            _ => {}
        }
    }
    if written.is_empty() {
        return true;
    }
    let Some(shape) = facts.loops.remove(latch) else {
        return false;
    };
    let read = facts.read_outside(&written, &shape);
    facts.loops.insert(*latch, shape);
    !read
}

/// The relation that holds exactly when `pred` does not.
fn inverse(pred: Pred) -> Pred {
    match pred {
        Pred::Eq => Pred::Ne,
        Pred::Ne => Pred::Eq,
        Pred::Ult => Pred::Uge,
        Pred::Ule => Pred::Ugt,
        Pred::Ugt => Pred::Ule,
        Pred::Uge => Pred::Ult,
        Pred::Slt => Pred::Sge,
        Pred::Sle => Pred::Sgt,
        Pred::Sgt => Pred::Sle,
        Pred::Sge => Pred::Slt,
    }
}

/// The relation of the operands in the other order.
fn swapped(pred: Pred) -> Pred {
    match pred {
        Pred::Eq => Pred::Eq,
        Pred::Ne => Pred::Ne,
        Pred::Ult => Pred::Ugt,
        Pred::Ule => Pred::Uge,
        Pred::Ugt => Pred::Ult,
        Pred::Uge => Pred::Ule,
        Pred::Slt => Pred::Sgt,
        Pred::Sle => Pred::Sge,
        Pred::Sgt => Pred::Slt,
        Pred::Sge => Pred::Sle,
    }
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

/// Whether the value, printed in place, reads `var`: `None` when the
/// expression is deeper than [`MAX_READ_DEPTH`] and the answer is not
/// known. A caller that would move code past the read takes that as a
/// read.
fn reads_var(facts: &Facts<'_>, id: ValueId, var: u32, depth: usize) -> Option<bool> {
    if depth > MAX_READ_DEPTH {
        return None;
    }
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
        match reads_var(facts, operand, var, depth + 1) {
            Some(true) => found = Some(true),
            Some(false) => {}
            None => found = None,
        }
    });
    found
}

/// Whether `nodes` hold a `continue` of the loop they are the body of.
fn continues(nodes: &[Node]) -> bool {
    nodes.iter().any(|node| match node {
        Node::Continue { .. } => true,
        Node::If { then_, else_, .. } => continues(then_) || continues(else_),
        Node::Switch { cases, default, .. } => {
            cases.iter().any(|case| continues(&case.body))
                || default.as_deref().is_some_and(continues)
        }
        _ => false,
    })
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
/// pass through the body reaches (the body has no `continue` of its own).
/// When other assignments stand between that statement and the loop, it
/// moves past them if none reads the variable and it reads none of theirs.
/// So does the step past the assignments that end the body after it, if
/// none reads or writes the variable. The text regroups those statements; what runs is unchanged.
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
            Node::DoWhile { body, .. } | Node::Loop { body, .. } | Node::Once { body } => {
                counted(facts, body, out, depth + 1)
            }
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
                if let Some((step, var)) = last_step(facts, body, cond.value)
                    && prelude.iter().all(|node| match node {
                        Node::Stmt(Stmt::MemJoin { .. }) => true,
                        Node::Label(block) => !facts.label_used[*block as usize],
                        _ => false,
                    })
                    && reads_var(facts, cond.value, var, 0) == Some(true)
                    && !continues(body)
                {
                    candidate = Some((*header, var, step));
                }
            }
            _ => {}
        }
        if let Some((header, var, step)) = candidate
            && let Some(init) = initialiser(facts, nodes, index, var)
        {
            if init + 1 < index {
                let moved = nodes.remove(init);
                nodes.insert(index - 1, moved);
            }
            if let Node::While { body, .. } = &mut nodes[index]
                && step + 1 < body.len()
            {
                let moved = body.remove(step);
                body.push(moved);
            }
            out.push(header);
        }
        index += 1;
    }
}

/// The step of a variable the condition reads that may run last in the
/// body: the last statement, or one that only assignments neither reading
/// nor writing the variable follow (the step reads nothing else).
fn last_step(facts: &Facts<'_>, body: &[Node], cond: ValueId) -> Option<(usize, u32)> {
    let mut passed: Vec<&Stmt> = Vec::new();
    for (index, node) in body.iter().enumerate().rev().take(MAX_PASSED) {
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
    fn facts<'a>(function: &'a Function, var_of: &'a [u32]) -> Facts<'a> {
        Facts {
            function,
            var_of,
            kind: &[],
            label_used: &[],
            loops: HashMap::new(),
            block_of: Vec::new(),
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
        let facts = facts(&function, &var_of);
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
}
