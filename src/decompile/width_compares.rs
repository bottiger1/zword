//! Comparisons the width of an operand decides.
//!
//! `x > 0xffffffffffffffff` holds for no 64-bit `x`, and neither does
//! `(uint64_t)(uint32_t)x > 0xffffffff` or an unsigned `x < 0`. A compiler
//! that is not asked to optimise, or whose own bound on a size was a constant
//! of a template, leaves such a comparison in the code with a branch nothing
//! can take. The comparison is replaced by its answer; simplification then
//! drops the branch and records its instructions as never executed.
//!
//! A comparison stays where a load or an instruction that may trap would have
//! no reader without it, because it is the only one or because its answer
//! discards what the others compute: the text would not show that the program
//! makes that access. A load that is then left to a register at a call or a
//! return, which the text need not show, becomes a statement.
//!
//! A comparison also stays whose operand an indirect jump is computed from:
//! `(x & 3) > 3` before a jump table says how long the table is, and
//! recognising the `switch` reads it there.

use std::collections::{BTreeSet, HashSet};

use super::hir::{
    CallSite, Class, Function, IntrinsicId, Op, Pred, Target, Terminator, Value, ValueId,
};
use super::origin::InsnIx;
use super::rules::{const_compare, low_mask};
use super::{simplify, unread_loads};
use crate::ir::BinaryOp;

/// How many operations a bound is looked for through.
const DEPTH: u32 = 6;

/// How many comparisons of a function are tried one by one where replacing
/// all of them loses an access.
const MAX_SINGLE: usize = 16;

/// How many operands are followed to find what reads the accesses of a
/// function. Past it the comparisons stay.
const MAX_READERS: usize = 1 << 22;

/// The greatest number the bits of `id` can hold, read as unsigned.
fn highest(function: &Function, id: ValueId, depth: u32) -> u128 {
    let value = function.value(id);
    let all = low_mask(value.bits);
    if depth == 0 {
        return all;
    }
    let of = |id| highest(function, id, depth - 1);
    let bound = match value.op {
        Op::Const(constant) => constant.get(),
        Op::Ext { signed: false, v } => of(v),
        Op::Extract { lo, v } => of(v).checked_shr(u32::from(lo)).unwrap_or(0),
        Op::Bin(BinaryOp::And, a, b) => of(a).min(of(b)),
        Op::Bin(BinaryOp::ShiftRight, a, count) => match function.value(count).op {
            Op::Const(count) if count.get() < u128::from(value.bits) => of(a) >> count.get() as u32,
            _ => all,
        },
        Op::Select { t, f, .. } => of(t).max(of(f)),
        _ => all,
    };
    bound.min(all)
}

/// The answer of the comparison `value`, if every number its left operand
/// can hold gives the same one.
fn decided(function: &Function, value: &Value) -> Option<bool> {
    let Op::Cmp { pred, a, b } = value.op else {
        return None;
    };
    let (left, right) = (function.value(a), function.value(b));
    let Op::Const(bound) = right.op else {
        return None;
    };
    // Where the image is loaded decides an address.
    if left.class != Class::Int || !(1..=64).contains(&left.bits) || right.address != 0 {
        return None;
    }
    let (bits, bound) = (left.bits, bound.get() & low_mask(left.bits));
    if matches!(left.op, Op::Const(_)) {
        return None;
    }
    let high = highest(function, a, DEPTH);
    let (least, most) = match pred {
        Pred::Eq | Pred::Ne => return (bound > high).then_some(pred == Pred::Ne),
        Pred::Ult | Pred::Ule | Pred::Ugt | Pred::Uge => (0, high),
        Pred::Slt | Pred::Sle | Pred::Sgt | Pred::Sge => {
            let sign = 1u128 << (bits - 1);
            if high < sign {
                (0, high)
            } else {
                (sign, sign - 1)
            }
        }
    };
    // An order relation with a constant changes its answer at most once from
    // the least number to the greatest.
    let first = const_compare(pred, least, bound, bits);
    (first == const_compare(pred, most, bound, bits)).then_some(first)
}

/// The values an indirect jump finds its target with. A comparison of one is
/// the guard that says how many entries a jump table has.
pub(super) fn jump_values(function: &Function) -> HashSet<ValueId> {
    let mut found = HashSet::new();
    let mut pending = Vec::new();
    for block in &function.blocks {
        if matches!(
            block.term,
            Terminator::IndirectJump { .. } | Terminator::Unrecovered { .. }
        ) {
            block.term.for_each_operand(|id| pending.push(id));
        }
    }
    while let Some(id) = pending.pop() {
        if found.insert(id) {
            let op = &function.value(id).op;
            op.for_each_operand(|operand| pending.push(operand));
        }
    }
    found
}

/// `id` without the conversions that keep its number or a part of it.
pub(super) fn converted(function: &Function, mut id: ValueId) -> ValueId {
    while let Op::Ext { v, .. } | Op::Extract { v, .. } = function.value(id).op {
        id = v;
    }
    id
}

/// The answer `answered` has for the comparison `id`.
fn answer(answered: &[(ValueId, bool)], id: ValueId) -> Option<bool> {
    answered
        .iter()
        .find(|&&(compare, _)| compare == id)
        .map(|&(_, holds)| holds)
}

/// The blocks something still reaches with the comparisons `answered`
/// replaced.
fn reached(function: &Function, answered: &[(ValueId, bool)]) -> Vec<bool> {
    let mut reached = vec![false; function.blocks.len()];
    let mut blocks = vec![0];
    while let Some(block) = blocks.pop() {
        if std::mem::replace(&mut reached[block as usize], true) {
            continue;
        }
        let term = &function.blocks[block as usize].term;
        match *term {
            Terminator::Branch { cond, then_, else_ } => match answer(answered, cond) {
                Some(true) => blocks.push(then_),
                Some(false) => blocks.push(else_),
                None => blocks.extend([then_, else_]),
            },
            _ => blocks.extend(term.successors()),
        }
    }
    reached
}

/// The values the function still computes with the comparisons `answered`
/// replaced, without the blocks nothing then reaches.
fn read(function: &Function, answered: &[(ValueId, bool)]) -> HashSet<ValueId> {
    let reached = reached(function, answered);
    let mut pending = Vec::new();
    for (block, _) in function.blocks.iter().zip(&reached).filter(|(_, on)| **on) {
        let placed = block.phis.iter().chain(&block.body);
        pending.extend(placed.copied().filter(|&id| function.is_root(id)));
        block.term.for_each_operand(|id| pending.push(id));
    }
    let mut live = HashSet::new();
    while let Some(id) = pending.pop() {
        if answer(answered, id).is_some() || !live.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Phi { inputs, .. } => pending.extend(
                inputs
                    .iter()
                    .filter(|(from, _)| reached[*from as usize])
                    .map(|&(_, input)| input),
            ),
            op => op.for_each_operand(|operand| pending.push(operand)),
        }
    }
    live
}

/// A place that reads a value at the end of the operations between them,
/// named by its instruction: simplification numbers values and blocks anew.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Reader {
    /// The text always shows it: a condition, a store, the target of a call.
    Shown,
    /// A register or a stack slot at the call `.0`, its argument `.1`, which
    /// the callee may not take.
    Argument(InsnIx, usize),
    /// Register `.1` where instruction `.0` leaves the function: one of them
    /// holds the result, if there is one.
    Left(InsnIx, usize),
    /// A store to the function's own frame.
    Spilled(InsnIx),
}

/// The first instruction the value `id` cites.
fn cited(function: &Function, id: ValueId) -> InsnIx {
    let cited = function.origins.members(function.value(id).origin);
    cited.first().copied().unwrap_or(InsnIx::MAX)
}

/// What reads each value, in the blocks `reached`.
struct Readers {
    /// The operations a value is an operand of.
    users: Vec<Vec<ValueId>>,
    /// The places that read it.
    places: Vec<Vec<Reader>>,
}

impl Readers {
    fn new(function: &Function, reached: &[bool], frame: &[bool]) -> Self {
        let count = function.values.len();
        let mut found = Self {
            users: vec![Vec::new(); count],
            places: vec![Vec::new(); count],
        };
        for (at, block) in function.blocks.iter().enumerate() {
            if !reached[at] {
                continue;
            }
            for &id in block.phis.iter().chain(&block.body) {
                found.operation(function, id, reached, frame);
            }
            let last = (block.first_insn + block.insn_count).saturating_sub(1);
            found.leaving(last, &block.term);
        }
        found
    }

    fn operation(&mut self, function: &Function, id: ValueId, reached: &[bool], frame: &[bool]) {
        match &function.value(id).op {
            Op::Phi { inputs, .. } => {
                for &(from, input) in inputs {
                    if reached[from as usize] {
                        self.users[input as usize].push(id);
                    }
                }
            }
            Op::Call(site) => self.call(cited(function, id), site),
            Op::Store { mem_in, addr, v } if frame[*addr as usize] => {
                self.places[*mem_in as usize].push(Reader::Shown);
                self.places[*addr as usize].push(Reader::Shown);
                self.places[*v as usize].push(Reader::Spilled(cited(function, id)));
            }
            op if function.is_root(id) => {
                op.for_each_operand(|operand| self.places[operand as usize].push(Reader::Shown));
            }
            op => op.for_each_operand(|operand| self.users[operand as usize].push(id)),
        }
    }

    fn call(&mut self, at: InsnIx, site: &CallSite) {
        if let Target::Indirect { value } = site.target {
            self.places[value as usize].push(Reader::Shown);
        }
        self.places[site.mem as usize].push(Reader::Shown);
        let args = site.args.iter().map(|arg| arg.value);
        for (nth, value) in args.chain(site.stack.iter().copied()).enumerate() {
            self.places[value as usize].push(Reader::Argument(at, nth));
        }
    }

    fn leaving(&mut self, last: InsnIx, term: &Terminator) {
        let left = match term {
            Terminator::Return { values, target, .. } => {
                if let Some(target) = target {
                    self.places[*target as usize].push(Reader::Shown);
                }
                values
            }
            Terminator::TailCall { site, values } => {
                self.call(last, site);
                values
            }
            Terminator::IndirectJump { target, values, .. } => {
                self.places[*target as usize].push(Reader::Shown);
                values
            }
            Terminator::Unrecovered { values, .. } => values,
            term => {
                term.for_each_operand(|id| self.places[id as usize].push(Reader::Shown));
                return;
            }
        };
        for (nth, &(_, value)) in left.iter().enumerate() {
            self.places[value as usize].push(Reader::Left(last, nth));
        }
    }

    /// The places that read what `id` computes, through any operations.
    /// `None` when `work` is spent.
    fn of(&self, id: ValueId, work: &mut usize) -> Option<BTreeSet<Reader>> {
        let mut found = BTreeSet::new();
        let mut seen = HashSet::from([id]);
        let mut pending = vec![id];
        while let Some(id) = pending.pop() {
            found.extend(&self.places[id as usize]);
            let users = &self.users[id as usize];
            *work = work.checked_sub(1 + users.len())?;
            pending.extend(users.iter().copied().filter(|&user| seen.insert(user)));
        }
        Some(found)
    }
}

/// Whether `op` is a load, but for one from the function's own `frame`, or an
/// operation that may trap.
fn accesses(op: &Op, frame: &[bool]) -> bool {
    match op {
        Op::Load { addr, .. } => !frame[*addr as usize],
        Op::Intrinsic { .. } => true,
        _ => false,
    }
}

/// An access of the program.
struct Access {
    value: ValueId,
    bits: u16,
    /// What it does; `None` for a load.
    operation: Option<IntrinsicId>,
    /// The instructions it cites.
    cites: Vec<InsnIx>,
}

/// The accesses among the values `live`, in the blocks `reached`, in the
/// order of their numbers.
fn accessing(
    function: &Function,
    live: &HashSet<ValueId>,
    reached: &[bool],
    frame: &[bool],
) -> Vec<Access> {
    let mut found = Vec::new();
    for (block, _) in function.blocks.iter().zip(reached).filter(|(_, on)| **on) {
        for &id in block.body.iter().filter(|id| live.contains(id)) {
            let value = function.value(id);
            if accesses(&value.op, frame) {
                found.push(Access {
                    value: id,
                    bits: value.bits,
                    operation: match value.op {
                        Op::Intrinsic { name, .. } => Some(name),
                        _ => None,
                    },
                    cites: function.origins.members(value.origin).to_vec(),
                });
            }
        }
    }
    found.sort_unstable_by_key(|access| access.value);
    found
}

/// Whether `after` are the accesses `before`, one for one. Simplification
/// makes no load, and it numbers the values that are left anew in their
/// order: where none is missing, the nth is the nth. A value may cite more
/// instructions than before, so what it cites alone does not tell that
/// another one is still there.
fn same_accesses(before: &[Access], after: &[Access]) -> bool {
    before.len() == after.len()
        && before.iter().zip(after).all(|(before, after)| {
            before.bits == after.bits
                && before.operation == after.operation
                && before.cites.iter().all(|at| after.cites.contains(at))
        })
}

/// Whether `compare` reads, through whatever computes its operands, an
/// access that is not among the values `live`. A load from the function's own
/// `frame` is none, as in `unread_loads`.
fn sole_reader(
    function: &Function,
    compare: ValueId,
    live: &HashSet<ValueId>,
    frame: &[bool],
) -> bool {
    let mut seen = HashSet::new();
    let mut pending = Vec::new();
    function
        .value(compare)
        .op
        .for_each_operand(|operand| pending.push(operand));
    while let Some(id) = pending.pop() {
        if live.contains(&id) || !seen.insert(id) {
            continue;
        }
        let op = &function.value(id).op;
        if accesses(op, frame) {
            return true;
        }
        op.for_each_operand(|operand| pending.push(operand));
    }
    false
}

/// The comparisons a width decides, with their answers.
fn found(function: &Function) -> Vec<(ValueId, bool)> {
    let mut answered: Vec<(ValueId, bool)> = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            if let Some(holds) = decided(function, function.value(id)) {
                answered.push((id, holds));
            }
        }
    }
    if !answered.is_empty() {
        let guards = jump_values(function);
        answered.retain(|&(id, _)| match function.value(id).op {
            Op::Cmp { a, .. } => !guards.contains(&a) && !guards.contains(&converted(function, a)),
            _ => false,
        });
    }
    let frame = match answered.is_empty() {
        true => Vec::new(),
        false => unread_loads::frame_addresses(function),
    };
    // One that stays keeps what it reads, and the blocks behind it.
    while !answered.is_empty() {
        let live = read(function, &answered);
        let before = answered.len();
        answered.retain(|&(id, _)| !sole_reader(function, id, &live, &frame));
        if answered.len() == before {
            break;
        }
    }
    answered
}

/// The function with the comparisons `answered` replaced, simplified again,
/// and the totals; `None` where it does not make the same accesses then. One
/// is gone with a value the answers leave unread: `x > max ? x : 7` reads `x`
/// twice.
///
/// One may also be left to a register only that a call or a return finds
/// something in, and that the text need not show: `x > max ? x : y` leaves
/// `x` where it was loaded. Where the places that read an access are other
/// ones than before and none is always shown, a load becomes a statement
/// (`Value::for_effect`). An operation that may trap cannot, and the
/// comparisons stay.
pub(super) fn folded(
    function: &Function,
    answered: &[(ValueId, bool)],
    options: &simplify::Options,
    stats: &simplify::Stats,
) -> Option<(Function, simplify::Stats)> {
    let frame = unread_loads::frame_addresses(function);
    let on = reached(function, answered);
    let before = accessing(function, &read(function, &[]), &on, &frame);
    // Also in the blocks the answers cut off: the text shows those now.
    let readers = Readers::new(function, &reached(function, &[]), &frame);
    let mut function = function.clone();
    for &(id, holds) in answered {
        function.values[id as usize].op = Op::constant(u128::from(holds));
    }
    let stats = simplify::run_again(&mut function, options, stats.clone());
    if stats.limit.is_some() {
        return None;
    }
    let frame = unread_loads::frame_addresses(&function);
    let on = reached(&function, &[]);
    let after = accessing(&function, &read(&function, &[]), &on, &frame);
    if !same_accesses(&before, &after) {
        return None;
    }
    let left = Readers::new(&function, &on, &frame);
    let mut work = MAX_READERS;
    for (before, after) in before.iter().zip(&after) {
        let id = after.value;
        let now = left.of(id, &mut work)?;
        if now.contains(&Reader::Shown) || function.is_root(id) {
            continue;
        }
        if now != readers.of(before.value, &mut work)? {
            if after.operation.is_some() {
                return None;
            }
            function.values[id as usize].for_effect = true;
        }
    }
    Some((function, stats))
}

/// Replaces the comparisons a width decides and simplifies again where there
/// were any.
pub fn run_and_simplify(
    function: &mut Function,
    options: &simplify::Options,
    stats: simplify::Stats,
) -> simplify::Stats {
    if stats.limit.is_some() {
        return stats;
    }
    let mut answered = found(function);
    if answered.is_empty() {
        return stats;
    }
    let mut result = folded(function, &answered, options, &stats);
    if result.is_none() && (2..=MAX_SINGLE).contains(&answered.len()) {
        answered.retain(|&one| folded(function, &[one], options, &stats).is_some());
        if !answered.is_empty() {
            result = folded(function, &answered, options, &stats);
        }
    }
    let Some((changed, stats)) = result else {
        return stats;
    };
    *function = changed;
    stats
}
