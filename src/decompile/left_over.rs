//! Whether RAX at a Microsoft x64 function's returns looks left over from
//! other work, not set as a result (docs/pseudocode-semantics.md "Return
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

use super::calls::{CallTable, CalleeSource, RecoveredCall, entry_stack_offset};
use super::hir::{BlockId, Function, Op, Pred, RetLoc, Terminator, ValueId, VarId};
use super::return_uses::DirectReads;
use crate::ir::{BinaryOp, FunctionIr};
use crate::ssa::Variable;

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

/// Whether every value RAX may hold at a return of `function` is a leftover
/// of other work and at least one is known to be, or what the last call left
/// with more evidence ([`Exits::left_over`]), and no call reads the result.
/// False past the limits.
pub(crate) fn rax_left_over(
    function: &Function,
    ir: &FunctionIr,
    table: &CallTable,
    callees: &dyn CalleeSource,
) -> bool {
    let sp = function
        .vars
        .iter()
        .position(|var| matches!(&var.variable, Variable::Register { root } if root == "rsp"))
        .and_then(|at| VarId::try_from(at).ok());
    let read = read_values(function);
    let mut exits = Exits {
        only_jumps: true,
        ..Exits::default()
    };
    let mut jumped: Vec<Option<u64>> = Vec::new();
    let mut float = false;
    for (at, block) in function.blocks.iter().enumerate() {
        let at = at as BlockId;
        let values = match &block.term {
            Terminator::Return { values, .. } => values,
            Terminator::TailCall { .. } => {
                exits.last_call = true;
                let call = table.of_block(at);
                float |= call.is_some_and(returns_float);
                jumped.push(call.and_then(known_target));
                continue;
            }
            Terminator::Unrecovered { .. } | Terminator::IndirectJump { .. } => return false,
            _ => continue,
        };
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
                    return false;
                }
                seen.push(id);
                if let Op::Phi { inputs, .. } = &function.value(id).op {
                    let join = (function.blocks.iter())
                        .position(|block| block.phis.contains(&id))
                        .and_then(|join| BlockId::try_from(join).ok());
                    exits.join_read |= read[id as usize];
                    work.extend(inputs.iter().map(|&(from, input)| (input, from, join)));
                    continue;
                }
                let leaf = leaf(function, table, id, read[id as usize], sp);
                if leaf == Leaf::MayBeResult {
                    return false;
                }
                let op = &function.value(id).op;
                let tested = tested(function, id, from, to);
                let small = matches!(op, Op::Const(number) if matches!(number.get(), 0 | 1));
                exits.left_over |= leaf == Leaf::LeftOver && !small;
                exits.zero_or_one |= leaf == Leaf::LeftOver && small;
                exits.plain_left_over |=
                    leaf == Leaf::LeftOver && tested.is_none() && !matches!(op, Op::Const(_));
                if let (Leaf::LastCall, Op::CallResult { call, .. }) = (leaf, op) {
                    exits.last_call = true;
                    float |= table.of_value(*call).is_some_and(returns_float);
                    exits.dropped |= dropped(function, table, *call);
                }
                exits.tested_result |= tested == Some(Tested::Otherwise)
                    || leaf == Leaf::Neutral
                        && tested.is_none()
                        && matches!(op, Op::CallResult { .. });
            }
        }
    }
    let calls = callees.direct_reads(function.entry);
    let all_unread = || {
        jumped.iter().all(|target| {
            target.is_some_and(|target| callees.direct_reads(target) == DirectReads::Unread)
        })
    };
    calls != DirectReads::Read
        && exits.left_over(
            !float && calls != DirectReads::Unknown,
            calls == DirectReads::Unread,
            all_unread,
        )
        && !super::return_uses::writes_dedicated_result(ir)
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

/// Whether the function stores a value computed from `loaded` where it
/// loaded it from.
fn old_value(function: &Function, loaded: ValueId, address: ValueId) -> bool {
    let place = |id: ValueId| match function.value(id).op {
        Op::Bin(BinaryOp::Add, base, offset) => match function.value(offset).op {
            Op::Const(offset) => (base, offset.get()),
            _ => (id, 0),
        },
        _ => (id, 0),
    };
    let stores = function
        .blocks
        .iter()
        .flat_map(|block| &block.body)
        .filter_map(|&id| match function.value(id).op {
            Op::Store { addr, v, .. } if place(addr) == place(address) => Some(v),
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
