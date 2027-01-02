//! Whether RAX at an x86-64 function's returns looks left over from other
//! work, not set as a result (docs/pseudocode-semantics.md "Return
//! types").
//!
//! An optimizing compiler writes a result to RAX for the return. Where no
//! instruction does (`return_uses::writes_dedicated_result`) and every
//! value RAX may hold at a return is one the function made for something
//! else, the function most likely returns nothing. That is no proof: `int r
//! = f(); g = 1; return r;` leaves RAX as `f(); g = 1;` does. The evidence
//! line of an unknown type says so and the type stays unknown; only the
//! readable view acts on it (`super::guesses`), with its mark. Checked
//! against the debug information of two images MSVC built, about 5,700
//! functions the rule picks: 98 and 99 in 100 are `void`. In eight C and C++
//! libraries it is 97 in 100: a result of an earlier call or a loaded value
//! that is returned and read elsewhere as well makes most of the rest.
//!
//! What the last call left says nothing on its own (`return f();` and
//! `f(); return;` are the same code), so a function that ends in a call is
//! picked only on more evidence ([`Exits::left_over`]). Whatever the code of
//! the function says, a call in the image that reads RAX says that it
//! returns a value (`CalleeSource::direct_reads`).
//!
//! The evidence most such functions have is the function they end in: `f();`
//! where `f` returns nothing ([`returns_nothing`]). Under System V that is
//! evidence too, and so are calls of the function that do not read what the
//! last call left. Of the functions these two add, by the debug information
//! of two images and of four C and C++ libraries built by MSVC and by GCC, 2
//! of 1,600 return a value or a float under Microsoft x64 and 4 of 1,100 under
//! System V.

use super::calls::{CallTable, CalleeSource, RecoveredCall, entry_stack_offset};
use super::hir::{BlockId, Function, Op, Pred, RetLoc, Terminator, ValueId, VarId};
use super::return_uses::DirectReads;
use crate::ir::{BinaryOp, FunctionIr};
use crate::ssa::Variable;
use std::sync::Arc;

/// What the evidence of an unknown return type adds.
pub(crate) const EVIDENCE: &str = "RAX looks left over from other work";

/// The most values followed from one return, and blocks from one call.
const MAX_FOLLOWED: usize = 256;

/// What a value RAX holds at a return says of the return type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Leaf {
    /// Made for other work: another instruction reads it, a call returned
    /// it and the function went on, or it is an address in the function's
    /// own frame.
    LeftOver,
    /// Says nothing: no value the function made.
    Neutral,
    /// What the last call left, which nothing reads.
    LastCall,
    /// Nothing but the return reads it: it may be the result.
    MayBeResult,
}

/// What the exits of a function leave in RAX.
#[derive(Debug, Default)]
struct Exits {
    /// A leftover ([`Leaf::LeftOver`]) that is not `zero_or_one`.
    left_over: bool,
    /// The same, one that no branch on the way tests and that is no
    /// constant: `return 0;` leaves a zero the function also stored.
    plain_left_over: bool,
    /// The constant 0 or 1, which the function also uses elsewhere: a
    /// compiler takes the register that holds it for `return 0;` too.
    zero_or_one: bool,
    /// What the last call left on some exit, by a jump to it or not.
    last_call: bool,
    /// Every such exit is a jump, and there is no other exit.
    only_jumps: bool,
    /// Some exit leaves a value a branch did not find to be zero, or the
    /// last call's result, which the function also reads:
    /// `if (r != 0) return r;` hands it on.
    tested_result: bool,
    /// The result of a last call that nothing reads, where on another way
    /// more calls follow that call: `f(); if (a) g();`. A function that
    /// returned the result of `f` would keep it over `g`.
    dropped: bool,
    /// Something reads what a join on the way to a return holds: `if (a) r =
    /// f(); else r = g(); if (r != 0) return r;`.
    join_read: bool,
    /// Some exit leaves a value only the return reads ([`Leaf::MayBeResult`]).
    may_be_result: bool,
}

impl Exits {
    /// Whether the function most likely returns nothing, where no call is
    /// known to read the result. `known`: all direct calls of the function
    /// could be followed, and no last call is one of a function that
    /// returns a float or double. `unread`: there are such calls.
    /// `all_unread`: the same is true of each function it ends in a jump to.
    ///
    /// A 0 or 1 is evidence only where calls exist and none reads it: in C
    /// libraries `return 0;` and `return 1;` made a third of the wrong
    /// guesses.
    ///
    /// A function that ends in a call is picked where another exit leaves a
    /// value made for other work, or where nobody reads what the last call
    /// leaves. Among the functions this adds whose debug information gives
    /// a type, 1 in 100 returns a value, in C libraries as in C++ code.
    fn left_over(&self, known: bool, unread: bool, all_unread: impl FnOnce() -> bool) -> bool {
        if self.may_be_result {
            return false;
        }
        if !self.last_call {
            return self.left_over || self.zero_or_one && unread;
        }
        known
            && !self.tested_result
            && (self.plain_left_over
                || self.dropped && !self.join_read && !self.zero_or_one
                || self.only_jumps && unread && all_unread())
    }
}

/// Where the exits of a function go, and what [`Exits`] makes of them.
#[derive(Debug, Default)]
struct Ends {
    exits: Exits,
    /// Some path returns with what RAX held at the entry.
    entry: bool,
    /// The function each jump out of the code goes to, where that is one of
    /// the image.
    jumped: Vec<Option<u64>>,
    /// The function each last call goes to, whose result is returned and read
    /// by nothing else.
    called: Vec<Option<u64>>,
    /// Some of those is known to return a float or double.
    float: bool,
}

/// What the exits of `function` leave in RAX. `tail_jumps`: the jumps out of
/// its code that are not calls yet, by address. `None` past the limits or
/// where an exit is not known.
fn ends(function: &Function, table: &CallTable, tail_jumps: &[u64]) -> Option<Ends> {
    let register = |root: &str| {
        (function.vars.iter())
            .position(
                |var| matches!(&var.variable, Variable::Register { root: name } if name == root),
            )
            .and_then(|at| VarId::try_from(at).ok())
    };
    let (sp, rax) = (register("rsp"), register("rax"));
    let read = read_values(function);
    let mut found = Ends::default();
    found.exits.only_jumps = true;
    let exits = &mut found.exits;
    // The values some exit leaves in RAX.
    let mut left: Vec<ValueId> = Vec::new();
    for (at, block) in function.blocks.iter().enumerate() {
        let values = match &block.term {
            Terminator::Return { values, .. } => values,
            Terminator::TailCall { .. } => {
                exits.last_call = true;
                let call = table.of_block(at as BlockId);
                found.float |= call.is_some_and(returns_float);
                found.jumped.push(call.and_then(known_target));
                continue;
            }
            Terminator::Unrecovered {
                target: Some(target),
                targets,
                ..
            } if targets.is_empty()
                && super::calls::exit_insn(function, at, tail_jumps)
                    .is_some_and(|insn| tail_jumps.contains(&insn.address)) =>
            {
                exits.last_call = true;
                found.jumped.push(Some(*target));
                continue;
            }
            Terminator::Unrecovered { .. } | Terminator::IndirectJump { .. } => return None,
            _ => continue,
        };
        let at = at as BlockId;
        exits.only_jumps = false;
        for &(loc, value) in values {
            if !matches!(loc, RetLoc::Integer(_)) {
                continue;
            }
            let mut seen: Vec<ValueId> = Vec::new();
            // Each value with the edge it comes over: only the return's own
            // block for one no join brings.
            let mut work = vec![(value, at, None)];
            while let Some((id, from, to)) = work.pop() {
                if seen.contains(&id) {
                    continue;
                }
                if seen.len() >= MAX_FOLLOWED {
                    return None;
                }
                seen.push(id);
                let op = &function.value(id).op;
                if let Op::Phi { inputs, .. } = op {
                    let join = (function.blocks.iter())
                        .position(|block| block.phis.contains(&id))
                        .and_then(|join| BlockId::try_from(join).ok());
                    exits.join_read |= read[id as usize];
                    work.extend(inputs.iter().map(|&(from, input)| (input, from, join)));
                    continue;
                }
                left.push(id);
                found.entry |= matches!(op, Op::LiveIn(var) if Some(*var) == rax);
                let leaf = leaf(function, table, id, read[id as usize], sp);
                exits.may_be_result |= leaf == Leaf::MayBeResult;
                let tested = tested(function, id, from, to);
                let small = matches!(op, Op::Const(number) if matches!(number.get(), 0 | 1));
                exits.left_over |= leaf == Leaf::LeftOver && !small;
                exits.zero_or_one |= leaf == Leaf::LeftOver && small;
                exits.plain_left_over |=
                    leaf == Leaf::LeftOver && tested.is_none() && !matches!(op, Op::Const(_));
                if let (Leaf::LastCall, Op::CallResult { call, .. }) = (leaf, op) {
                    exits.last_call = true;
                    let made = table.of_value(*call);
                    found.float |= made.is_some_and(returns_float);
                    found.called.push(made.and_then(known_target));
                    exits.dropped |= dropped(function, table, *call);
                }
                exits.tested_result |= tested == Some(Tested::Otherwise)
                    || leaf == Leaf::Neutral
                        && tested.is_none()
                        && matches!(op, Op::CallResult { .. });
            }
        }
    }
    exits.may_be_result |= made_once(function, &left);
    Some(found)
}

/// Whether one of the values `left` is loaded from where the function stores
/// another: `if (p->x) return p->x; return p->x = make(p);`. A function that
/// returns nothing and makes `p->x` once is the same code.
fn made_once(function: &Function, left: &[ValueId]) -> bool {
    let loaded: Vec<_> = (left.iter())
        .filter_map(|&id| match function.value(id).op {
            Op::Load { addr, .. } => Some(place(function, addr)),
            _ => None,
        })
        .collect();
    !loaded.is_empty()
        && (function.blocks.iter().flat_map(|block| &block.body)).any(|&id| {
            matches!(function.value(id).op, Op::Store { addr, v, .. }
                if left.contains(&v) && loaded.contains(&place(function, addr)))
        })
}

/// Whether the exits of `function` leave in RAX nothing but what other work
/// left ([`Exits::left_over`], under Microsoft x64), what the last call left
/// where calls of the function exist and none reads it (under System V), or
/// what a function that returns nothing did ([`CalleeSource::returns_nothing`]),
/// and no call is known to read the result. False past the limits.
pub(crate) fn rax_left_over(
    function: &Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
    microsoft: bool,
) -> bool {
    let Some(found) = ends(function, table, &[]) else {
        return false;
    };
    let calls = callees.direct_reads(function.entry);
    if calls == DirectReads::Read {
        return false;
    }
    let of_nothing = || {
        let says = |target: &Option<u64>, untouched: bool| {
            target.is_some_and(|target| match callees.returns_nothing(target) {
                Nothing::Returned => true,
                Nothing::Untouched => untouched,
                Nothing::Value | Nothing::Unknown => false,
            })
        };
        found.jumped.iter().any(|target| says(target, true))
            || found.called.iter().any(|target| says(target, false))
    };
    let all_unread = || {
        (found.jumped.iter())
            .all(|target| target.is_some_and(|target| callees.direct_reads(target).none_reads()))
    };
    let exits = &found.exits;
    let known = calls != DirectReads::Unknown;
    let says = if microsoft {
        exits.left_over(known && !found.float, calls.none_reads(), all_unread)
    } else {
        // What a last call left and each call of the function loses, unless
        // the function called is known to return a value.
        !found.float
            && calls == DirectReads::Unread
            && !exits.may_be_result
            && !exits.tested_result
            && !(found.jumped.iter().chain(&found.called))
                .flatten()
                .any(|&target| callees.returns_nothing(target) == Nothing::Value)
    };
    (says || !found.float && !exits.tested_result && of_nothing())
        && !super::return_uses::writes_dedicated_result(ir)
}

/// What the code of a function says of a result in RAX
/// ([`CalleeSource::returns_nothing`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nothing {
    /// It most likely returns none: some path returns with what RAX held when
    /// the function was called, or with what such a function left there, or
    /// RAX looks left over ([`Exits::left_over`]).
    Returned,
    /// As `Returned`, but no instruction of the function writes RAX. GCC
    /// (`-fipa-ra`) keeps a value of its own in RAX over a call of such a
    /// function: what RAX holds after the call may be a result.
    Untouched,
    /// It returns a value: an instruction of it writes RAX for the return
    /// alone, or a call of it reads the result.
    Value,
    /// That is not known.
    Unknown,
}

/// What a function hands on in RAX, as far as the code of its callers asks.
#[derive(Debug)]
pub(crate) struct Handed {
    ends: Ends,
    /// An instruction of the function writes RAX for the return alone.
    sets: bool,
    /// An instruction of the function writes RAX.
    writes: bool,
    convention: crate::ir::CallConvention,
}

/// [`Handed`] of the function `graph`: `None` where an exit is not known.
pub(crate) fn handed(graph: &crate::analysis::FunctionGraph) -> Option<Handed> {
    let ir = crate::ir::lift_function(graph);
    let (mut function, convention) = super::pipeline::values_of(graph)?;
    super::calls::keep_checked_results(&mut function);
    let table = super::calls::recover(&function, &super::calls::NoCallees);
    let tail_jumps = super::pipeline::GraphSideInfo::tail_jumps_of(graph);
    Some(Handed {
        ends: ends(&function, &table, &tail_jumps)?,
        sets: super::return_uses::writes_any_result(&ir)
            || super::return_uses::writes_before_the_check(&ir),
        writes: super::return_uses::writes_rax(&ir),
        convention: convention?,
    })
}

/// How many functions, one handing on what the next leaves, are followed.
const MAX_DEPTH: usize = 8;
/// How many functions one answer looks at.
const MAX_LOOKED_AT: usize = 64;

/// What [`returns_nothing`] asks of the image.
struct Facts<'a> {
    handed: &'a dyn Fn(u64) -> Option<Arc<Handed>>,
    unread: &'a dyn Fn(u64) -> bool,
    reads: &'a dyn Fn(u64) -> DirectReads,
    float: &'a dyn Fn(u64, crate::ir::CallConvention) -> bool,
    seen: Vec<u64>,
}

/// Whether the function at `entry` returns nothing. `handed` gives what each
/// function hands on, `unread` whether all callers of one are known and none
/// reads its result, `reads` what the known direct calls of one do with it,
/// `float` whether one leaves a float or double in XMM0 where it returns.
pub(crate) fn returns_nothing(
    entry: u64,
    handed: &dyn Fn(u64) -> Option<Arc<Handed>>,
    unread: &dyn Fn(u64) -> bool,
    reads: &dyn Fn(u64) -> DirectReads,
    float: &dyn Fn(u64, crate::ir::CallConvention) -> bool,
) -> Nothing {
    let mut facts = Facts {
        handed,
        unread,
        reads,
        float,
        seen: Vec::new(),
    };
    facts.visit(entry, 0)
}

impl Facts<'_> {
    fn visit(&mut self, entry: u64, depth: usize) -> Nothing {
        if depth > MAX_DEPTH || self.seen.len() >= MAX_LOOKED_AT || self.seen.contains(&entry) {
            return Nothing::Unknown;
        }
        self.seen.push(entry);
        let Some(found) = (self.handed)(entry) else {
            return Nothing::Unknown;
        };
        let calls = (self.reads)(entry);
        if calls == DirectReads::Read || found.sets {
            return Nothing::Value;
        }
        let (ends, writes) = (&found.ends, found.writes);
        let leaves = |writes: bool| {
            if writes {
                Nothing::Returned
            } else {
                Nothing::Untouched
            }
        };
        // Its result may be the number in XMM0: RAX says nothing then.
        if (self.float)(entry, found.convention) {
            return Nothing::Unknown;
        }
        if ends.entry {
            return leaves(writes);
        }
        if found.convention == crate::ir::CallConvention::MicrosoftX64
            && ends
                .exits
                .left_over(calls != DirectReads::Unknown, calls.none_reads(), || false)
        {
            return Nothing::Returned;
        }
        if ends.exits.tested_result {
            return Nothing::Unknown;
        }
        let mut value = false;
        for next in ends.called.iter().flatten() {
            match self.visit(*next, depth + 1) {
                Nothing::Returned => return Nothing::Returned,
                left => value |= left == Nothing::Value,
            }
        }
        for next in ends.jumped.iter().flatten() {
            match self.visit(*next, depth + 1) {
                Nothing::Returned => return Nothing::Returned,
                Nothing::Untouched => return leaves(writes || !ends.called.is_empty()),
                left => value |= left == Nothing::Value,
            }
        }
        if !value && (self.unread)(entry) {
            return Nothing::Returned;
        }
        Nothing::Unknown
    }
}

/// Whether `call` is known to leave a float or double in XMM0.
fn returns_float(call: &RecoveredCall) -> bool {
    call.float_result || call.scalar_result.is_some()
}

/// The function in the image `call` goes to.
fn known_target(call: &RecoveredCall) -> Option<u64> {
    call.target.filter(|_| call.import.is_none())
}

/// What a branch on the way to a return says of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tested {
    /// It, or its low byte, is zero.
    Zero,
    /// It is not, or it is compared in another way.
    Otherwise,
}

/// What the branch that leads over the edge `from` to `to` (or on the way
/// to `from`) says of the value `tested`.
fn tested(
    function: &Function,
    tested: ValueId,
    from: BlockId,
    to: Option<BlockId>,
) -> Option<Tested> {
    /// Blocks followed back, each the only one before the next.
    const MOST: usize = 16;
    let (mut from, mut to) = (from, to);
    for _ in 0..MOST {
        let block = &function.blocks[from as usize];
        if let (Some(to), Terminator::Branch { cond, then_, else_ }) = (to, &block.term)
            && then_ != else_
            && let Op::Cmp { pred, a, b } = function.value(*cond).op
            && matches!(function.value(b).op, Op::Const(zero) if zero.get() == 0)
        {
            let mut value = a;
            while let Op::Extract { lo: 0, v } | Op::Ext { v, .. } = function.value(value).op {
                value = v;
            }
            if value == tested {
                let zero = match pred {
                    Pred::Eq => to == *then_,
                    Pred::Ne => to == *else_,
                    _ => return Some(Tested::Otherwise),
                };
                return Some(if zero {
                    Tested::Zero
                } else {
                    Tested::Otherwise
                });
            }
        }
        let [before] = block.preds[..] else {
            return None;
        };
        (from, to) = (before, Some(from));
    }
    None
}

/// For each value, whether something other than a join or a return reads
/// it.
fn read_values(function: &Function) -> Vec<bool> {
    let mut read = vec![false; function.values.len()];
    for block in &function.blocks {
        for &id in &block.body {
            let op = &function.value(id).op;
            if !matches!(op, Op::CallResult { .. }) {
                op.for_each_operand(|operand| read[operand as usize] = true);
            }
        }
        if !matches!(block.term, Terminator::Return { .. }) {
            block
                .term
                .for_each_operand(|operand| read[operand as usize] = true);
        }
    }
    read
}

fn leaf(
    function: &Function,
    table: &CallTable,
    id: ValueId,
    read: bool,
    sp: Option<VarId>,
) -> Leaf {
    let in_frame =
        |id: ValueId| sp.is_some_and(|sp| entry_stack_offset(function, id, sp).is_some());
    let either = |left_over: bool| {
        if left_over {
            Leaf::LeftOver
        } else {
            Leaf::MayBeResult
        }
    };
    match &function.value(id).op {
        // No program returns the address of its own frame, nor one mixed
        // with the stack cookie.
        _ if in_frame(id) => Leaf::LeftOver,
        Op::Bin(BinaryOp::Xor, a, b) if in_frame(*a) || in_frame(*b) => Leaf::LeftOver,
        // `p = f(); if (p) return p;`: a result tested and handed on.
        Op::CallResult { call, .. } if ends_the_function(function, table, *call) => {
            if read {
                Leaf::Neutral
            } else {
                Leaf::LastCall
            }
        }
        Op::CallResult { .. } => Leaf::LeftOver,
        // `x = p->n; p->n = x + 1;` with the old value still in RAX: a
        // function that returns nothing steps the location, or RAX, in
        // place.
        Op::Load { addr, .. } if old_value(function, id, *addr) => Leaf::MayBeResult,
        Op::Load { .. } | Op::Const(_) | Op::Bin(..) => either(read),
        Op::Unknown { .. } => Leaf::Neutral,
        // A widened value is as often a result as not (`return x->flag;`
        // after a test of the flag): it decides nothing.
        Op::Ext { .. } if read => Leaf::Neutral,
        _ => Leaf::MayBeResult,
    }
}

/// The address `id` as a value and a constant added to it.
fn place(function: &Function, id: ValueId) -> (Option<ValueId>, u128) {
    let constant = |id: ValueId| match function.value(id).op {
        Op::Const(number) => Some(number.get()),
        _ => None,
    };
    match function.value(id).op {
        Op::Const(number) => (None, number.get()),
        Op::Bin(BinaryOp::Add, base, offset) => match constant(offset) {
            Some(offset) => (Some(base), offset),
            None => (Some(id), 0),
        },
        _ => (Some(id), 0),
    }
}

/// Whether the function stores a value computed from `loaded` where it
/// loaded it from.
fn old_value(function: &Function, loaded: ValueId, address: ValueId) -> bool {
    let stores = function
        .blocks
        .iter()
        .flat_map(|block| &block.body)
        .filter_map(|&id| match function.value(id).op {
            Op::Store { addr, v, .. } if place(function, addr) == place(function, address) => {
                Some(v)
            }
            _ => None,
        });
    let mut work: Vec<ValueId> = stores.collect();
    let mut seen: Vec<ValueId> = Vec::new();
    while let Some(id) = work.pop() {
        if id == loaded {
            return !seen.is_empty();
        }
        if seen.contains(&id) || seen.len() >= MAX_FOLLOWED {
            continue;
        }
        seen.push(id);
        match function.value(id).op {
            Op::Bin(_, a, b) => work.extend([a, b]),
            Op::Ext { v, .. } | Op::Extract { v, .. } => work.push(v),
            _ => {}
        }
    }
    false
}

/// Whether another call follows `call` on some path.
fn dropped(function: &Function, table: &CallTable, call: ValueId) -> bool {
    let calls = |id: &ValueId| {
        *id != call
            && matches!(function.value(*id).op, Op::Call(_))
            && !table.of_value(*id).is_some_and(|call| call.keeps_result)
    };
    let Some((block, at)) = function.blocks.iter().find_map(|block| {
        let at = block.body.iter().position(|&id| id == call)?;
        Some((block, at))
    }) else {
        return false;
    };
    if block.body[at + 1..].iter().any(calls) {
        return false;
    }
    let mut seen: Vec<BlockId> = Vec::new();
    let mut work = block.term.successors();
    let mut jumps = matches!(block.term, Terminator::TailCall { .. });
    while let Some(next) = work.pop() {
        if seen.contains(&next) || seen.len() >= MAX_FOLLOWED {
            continue;
        }
        seen.push(next);
        let block = &function.blocks[next as usize];
        // (Again in a loop: the same call.)
        if block.body.contains(&call) {
            continue;
        }
        if block.body.iter().any(calls) {
            return true;
        }
        jumps |= matches!(block.term, Terminator::TailCall { .. });
        work.extend(block.term.successors());
    }
    jumps
}

/// Whether some path from `call` reaches a return with no store and no
/// other call on it: `return f();`, after the registers are restored.
fn ends_the_function(function: &Function, table: &CallTable, call: ValueId) -> bool {
    // The check of the frame's cookie before `ret` is no work of the
    // function's.
    let acts = |id: &ValueId| match &function.value(*id).op {
        Op::Store { .. } => true,
        Op::Call(_) => !table.of_value(*id).is_some_and(|call| call.keeps_result),
        _ => false,
    };
    let Some((block, at)) = function.blocks.iter().find_map(|block| {
        let at = block.body.iter().position(|&id| id == call)?;
        Some((block, at))
    }) else {
        return true;
    };
    if block.body[at + 1..].iter().any(acts) {
        return false;
    }
    let mut seen: Vec<BlockId> = Vec::new();
    let mut work = match &block.term {
        Terminator::Return { .. } => return true,
        term => term.successors(),
    };
    while let Some(next) = work.pop() {
        if seen.contains(&next) {
            continue;
        }
        if seen.len() >= MAX_FOLLOWED {
            return true;
        }
        seen.push(next);
        let block = &function.blocks[next as usize];
        if block.body.iter().any(acts) {
            continue;
        }
        if matches!(block.term, Terminator::Return { .. }) {
            return true;
        }
        work.extend(block.term.successors());
    }
    false
}
