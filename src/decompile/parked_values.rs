//! Values the compiler only parks on the stack, as the values.
//!
//! An optimising compiler that runs out of registers stores a value in a
//! slot of its frame (Microsoft x64 also in the home space above the return
//! address) and loads it back where it is needed. No object of the source
//! lies there. Printed as memory, every such value is a variable of its own
//! with an assignment to it and a copy from it.
//!
//! A load is replaced by the value the slot holds where that is proven: on
//! every path from the entry to the load the last store to the slot is
//! known, nothing between the two can write the slot, and all these stores
//! store one value, or the values one register joins at the same place. The
//! stores of the slot that only replaced loads read are left out.
//!
//! What can write a slot below the return address:
//!
//! * a store through a known frame address, where the bytes overlap;
//! * a store through a computed address that may be one of the stack
//!   (`condense_alias`); one that only reaches upward from a frame address
//!   used as a value, where the slot does not end below every such address;
//! * a call, once any frame address below the return address was used as a
//!   value: the callee may step down from the member of an object it is given
//!   to the object (`static_cast` to a derived class), so a slot below the
//!   address is no safer than one above. The bytes below the stack pointer of
//!   the call, and the home space above it, belong to the callee.
//!
//! A home slot of this function may hold an object too: MSVC keeps a structure
//! of up to eight bytes there and indexes it (`[rsp + reg*4 + 48h]`). So a home
//! slot is left alone unless every address the function computes from its
//! stack pointer is proven to miss it (`reached_above`): one with an index of
//! unknown size may be anywhere, whatever object it seems to start from. What
//! is left are pointers to objects below the return address, given to callees or
//! kept in memory, and no object spans the return address.
//!
//! A store stays, and with it every load that may read it, when the slot is
//! read before it is written on some path, when loads or stores name parts of
//! it that overlap in another way, or when a register's entry value is stored
//! that the function has to restore. A constant is no parked value: a
//! compiler loads it again instead, so a stored one is a variable of the
//! source (`volatile int x = 1`). But for one only scalar floating-point
//! operations read: MSVC gives `std::max(x, 0.0f)` a temporary for the
//! reference and reads it back. In the home space such a constant is the value
//! of a load right after its store whatever becomes of the slot later
//! (`constants_read_back`). Nor is what `pop` loads after a call: that
//! gives back the stack of an argument, which its callee may have changed.
//! A slot that may be a stack argument of a call is one unless its loads tell
//! otherwise, so those of one read only before the call stay
//! (`mark_arguments`); so do loads that other rules go by (`told_by_loads`).
//!
//! When a frame address is used as a value, code that holds it may read any
//! slot: the loads are replaced, and the stores below the return address stay
//! in the text (`Function::parked_stores`). The readable view leaves them out
//! and says so (`private_stores`). That is for slots below the lowest such
//! address. A slot above it may be a part of an object of the source: a load
//! that nothing between can have written is replaced there too, and its store
//! is one like any other. Not in a function that uses a frame address as more
//! than an address or an argument in a register (`frame_addresses_in_sight`).
//!
//! Functions left as they are: one whose exception tables show code that runs
//! in the frame (a landing pad, a filter, a `__finally` or `catch`; for the
//! clean-up of an unwinding alone, `__CxxFrameHandler3` tables do not count, and
//! a store only that clean-up reads is not shown), a part of another function,
//! one that calls a function that returns twice (`setjmp`: a variable changed
//! after it holds the new value at the second return, which no path of the
//! code shows; by its name here, by its code in `crate::libid::returns_twice`),
//! and one with an instruction whose effect on memory is not modeled.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use super::calls::{
    CalleeSource, MAX_STACK_ARGUMENTS, PAST_STACK_ARGUMENTS, STACK_ARGUMENT_SLOTS,
    entry_stack_offset_through as entry_stack_offset,
};
use super::condense_alias::Aliasing;
use super::hir::{
    ArgLoc, CallSite, Class, Function, Insn, IntrinsicDef, Op, RetLoc, Target, Terminator, ValueId,
    ValueOp, VarId,
};
use crate::ir::{BinaryOp, CallConvention, FunctionIr, X86FloatOp};

/// Memory states followed in one function, over all slots.
const MAX_STEPS: usize = 400_000;
/// Loads looked at in one slot.
const MAX_LOADS: usize = 512;

/// The end of the home space, from the entry stack pointer.
const HOME_END: i64 = 0x28;

/// A load or store of a slot.
#[derive(Debug, Clone, Copy)]
struct Access {
    id: ValueId,
    at: i64,
    bytes: i64,
    store: bool,
}

/// Bytes that some accesses name, apart from all others.
struct Slot {
    at: i64,
    end: i64,
    accesses: Vec<Access>,
    /// The calls it may be a stack argument of.
    argument_of: Vec<(ValueId, Taken)>,
}

/// Whether a callee takes a stack argument slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Taken {
    /// Its code loads it.
    Read,
    Unknown,
}

/// What a memory state is to a slot.
#[derive(Debug, Clone, Copy)]
enum Step {
    /// A store to a known frame address, and the state before it.
    Frame(ValueId, i64, i64),
    /// A store elsewhere: the state before it.
    Past(ValueId),
    /// A store through a computed address that may be one of the frame.
    MayWrite(ValueId),
    /// A store through a frame address used as a value and an index that is
    /// never negative.
    Above(ValueId),
    /// A call: the state before it, the call, and the stack pointer it is
    /// made with.
    Call(ValueId, ValueId, Option<i64>),
    Join,
    /// The entry.
    Entry,
    /// An effect that is not followed: what it reads is not known.
    Lost,
}

/// What a slot holds at a place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Held {
    Value(ValueId),
    /// What the join of memory states joins.
    Joined(ValueId),
}

/// The names of functions that return more than once.
fn returns_twice(name: &str) -> bool {
    let name = name.rsplit(['!', ':']).next().unwrap_or(name);
    let name = name.split('@').next().unwrap_or(name).trim_matches('_');
    matches!(
        name.trim_start_matches("imp_").trim_start_matches('_'),
        "setjmp"
            | "sigsetjmp"
            | "setjmpex"
            | "intrinsic_setjmp"
            | "intrinsic_setjmpex"
            | "savectx"
            | "vfork"
            | "getcontext"
    )
}

/// Whether RDX is the stack pointer of the call `site`, where the callee's own
/// home space is and so no object of the caller: what MSVC gives `setjmp` for
/// the unwinder, and nothing else. An image may not name the function.
fn handed_its_frame(function: &Function, site: &CallSite, sp: VarId) -> bool {
    let at = |root: &str| {
        site.args
            .iter()
            .find(|arg| matches!(arg.loc, ArgLoc::Register(var) if function.var_name(var) == root))
            .and_then(|arg| entry_stack_offset(function, arg.value, sp))
    };
    at("rdx").is_some_and(|rdx| at("rsp") == Some(rdx))
}

struct Search<'a> {
    function: &'a Function,
    sp: VarId,
    convention: CallConvention,
    /// The lowest frame address below the return address used as a value.
    lowest: Option<i64>,
    /// The bytes from the entry stack pointer up that more than the loads and
    /// stores at constant offsets may reach.
    reached: Vec<Span>,
    aliasing: Aliasing,
    /// The state each memory state follows, past those that are nothing to
    /// any slot below the return address, and past those to a home slot.
    steps: HashMap<ValueId, Step>,
    spent: usize,
    /// A call was met since this was cleared.
    called: bool,
    /// A state that is not followed was met since this was cleared: which
    /// stores the load reads is not known.
    lost: bool,
    /// Loads that stay, and those that stay where they read a register's
    /// entry value (`told_by_loads`).
    kept: HashSet<ValueId>,
    passed: HashSet<ValueId>,
    popped: HashSet<ValueId>,
    /// What the addresses of loads and stores are sums of.
    addresses: HashSet<ValueId>,
    /// The loads calls may take in an XMM register.
    in_xmm: HashSet<ValueId>,
    /// [`frame_addresses_in_sight`].
    in_sight: bool,
}

/// The loads whose being loads tells other rules something: what a function
/// stores as a stack argument, passes through a pointer or in a tail call, or
/// leaves in XMM0, is untouched unless it loaded it; and
/// what it loaded into RAX for other work is no result beside a number in
/// XMM0. First those left in result registers, then those handed on.
fn told_by_loads(function: &Function, sp: VarId) -> (HashSet<ValueId>, HashSet<ValueId>) {
    let mut stored: Vec<ValueId> = Vec::new();
    let mut returned: Vec<ValueId> = Vec::new();
    for value in &function.values {
        if let Op::Store { addr, v, .. } = value.op
            && entry_stack_offset(function, addr, sp).is_some()
        {
            stored.push(v);
        }
        if let Op::Call(site) = &value.op
            && matches!(site.target, Target::Indirect { .. })
        {
            stored.extend(
                site.args
                    .iter()
                    .filter(|arg| arg.loc != ArgLoc::Register(sp))
                    .map(|arg| arg.value),
            );
        }
    }
    let number = |value: ValueId| {
        !matches!(
            function.value(value).op,
            Op::LiveIn(_) | Op::Unknown { .. } | Op::CallResult { .. }
        )
    };
    for block in &function.blocks {
        if let Terminator::TailCall { site, .. } = &block.term {
            stored.extend(
                site.args
                    .iter()
                    .filter(|arg| arg.loc != ArgLoc::Register(sp))
                    .map(|arg| arg.value),
            );
        }
        if let Terminator::Return { values, .. } | Terminator::TailCall { values, .. } = &block.term
        {
            let beside = values
                .iter()
                .any(|&(at, value)| matches!(at, RetLoc::Vector(_)) && number(value));
            returned.extend(
                values
                    .iter()
                    .filter(|(at, _)| match at {
                        RetLoc::Vector(_) => true,
                        RetLoc::Integer(_) => beside,
                        _ => false,
                    })
                    .map(|&(_, value)| value),
            );
        }
    }
    (loads_in(function, returned), loads_in(function, stored))
}

/// The loads the values `work` are, or are made of by moves and joins.
fn loads_in(function: &Function, mut work: Vec<ValueId>) -> HashSet<ValueId> {
    let mut seen = HashSet::new();
    let mut loads = HashSet::new();
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Load { .. } => {
                loads.insert(id);
            }
            Op::Ext { v, .. } | Op::Extract { v, .. } => work.push(*v),
            Op::Insert { into, v, .. } => work.extend([*into, *v]),
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            _ => {}
        }
    }
    loads
}

/// The lowest frame address below the return address that `function` uses as
/// a value: as anything but the address of a load or store, or a part of
/// another constant frame address.
fn lowest_used_address(function: &Function, sp: VarId) -> Option<i64> {
    lowest_used(function, sp, i64::MIN..0)
}

/// The lowest frame address in `among` that `function` uses as a value.
fn lowest_used(function: &Function, sp: VarId, among: std::ops::Range<i64>) -> Option<i64> {
    let mut lowest: Option<i64> = None;
    let mut escape = |id: ValueId| {
        if let Some(offset) = entry_stack_offset(function, id, sp).filter(|at| among.contains(at)) {
            lowest = Some(lowest.map_or(offset, |low| low.min(offset)));
        }
    };
    let site_uses = |site: &CallSite, escape: &mut dyn FnMut(ValueId)| {
        for arg in &site.args {
            if arg.loc != ArgLoc::Register(sp) {
                escape(arg.value);
            }
        }
        site.stack.iter().for_each(|&value| escape(value));
        if let Target::Indirect { value } = site.target {
            escape(value);
        }
    };
    for value in &function.values {
        match &value.op {
            Op::Load { .. } => {}
            Op::Store { v, .. } => escape(*v),
            Op::Call(site) => site_uses(site, &mut escape),
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b)
                if matches!(function.value(*b).op, Op::Const(_))
                    || matches!(function.value(*a).op, Op::Const(_)) => {}
            op => op.for_each_operand(&mut escape),
        }
    }
    for block in &function.blocks {
        match &block.term {
            Terminator::TailCall { site, .. } => site_uses(site, &mut escape),
            // The registers an exit observes hold what the caller finds.
            Terminator::Return { .. } => {}
            term => term.for_each_operand(&mut escape),
        }
    }
    lowest
}

/// Bytes from the entry stack pointer an address may be at, both ends
/// included. The ends of `i64` stand for no bound.
type Span = (i64, i64);

const ANYWHERE: Span = (i64::MIN, i64::MAX);
/// Passes over the values in which spans may grow step by step.
const EXACT_PASSES: usize = 4;
const MAX_PASSES: usize = 64;

fn hull(a: Option<Span>, b: Option<Span>) -> Option<Span> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.max(b.1))),
        (a, None) => a,
        (None, b) => b,
    }
}

/// The sum of two spans; an end without a bound stays without one.
fn moved(span: Span, by: Span) -> Span {
    let low = if span.0 == i64::MIN || by.0 == i64::MIN {
        i64::MIN
    } else {
        span.0.saturating_add(by.0)
    };
    let high = if span.1 == i64::MAX || by.1 == i64::MAX {
        i64::MAX
    } else {
        span.1.saturating_add(by.1)
    };
    (low, high)
}

/// The least and greatest value `id` has as an unsigned number, where its
/// operators bound it below 2^63.
fn bounds(function: &Function, id: ValueId, depth: u32) -> Option<Span> {
    let value = function.value(id);
    let bits = u32::from(value.bits);
    if value.class != Class::Int || bits == 0 || bits > 64 {
        return None;
    }
    let largest = (1_u128 << bits) - 1;
    let whole = (bits < 63).then_some((0, largest as i64));
    if depth == 0 {
        return whole;
    }
    let of = |id: ValueId| bounds(function, id, depth - 1);
    let count = |id: ValueId, masked: bool| {
        match function.value(id).op {
            Op::Const(count) if masked => {
                Some((count.get() as u32) & if bits == 64 { 63 } else { 31 })
            }
            Op::Const(count) => u32::try_from(count.get()).ok(),
            _ => None,
        }
        .filter(|&count| count < bits)
    };
    let scaled = |span: Span, by: i64| {
        let high = span.1.checked_mul(by)?;
        (high as u128 <= largest).then_some((span.0 * by, high))
    };
    let found = match value.op {
        Op::Const(constant) => i64::try_from(constant.get()).ok().map(|c| (c, c)),
        Op::Bin(BinaryOp::And, a, b) => match (of(a), of(b)) {
            (Some(a), Some(b)) => Some((0, a.1.min(b.1))),
            (Some(one), None) | (None, Some(one)) => Some((0, one.1)),
            (None, None) => None,
        },
        Op::Bin(op @ (BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft), a, by) => {
            let by = count(by, op == BinaryOp::X86ShiftLeft).filter(|&by| by < 63);
            of(a).zip(by).and_then(|(a, by)| scaled(a, 1 << by))
        }
        Op::Bin(op @ (BinaryOp::ShiftRight | BinaryOp::X86ShiftRight), a, by) => {
            count(by, op == BinaryOp::X86ShiftRight).and_then(|by| {
                of(a).map(|a| (a.0 >> by, a.1 >> by)).or_else(|| {
                    i64::try_from(largest >> by)
                        .ok()
                        .map(|largest| (0, largest))
                })
            })
        }
        Op::Bin(BinaryOp::Multiply, a, b) => of(a).zip(of(b)).and_then(|(a, b)| {
            let high = a.1.checked_mul(b.1)?;
            (high as u128 <= largest).then_some((a.0 * b.0, high))
        }),
        Op::Bin(BinaryOp::Add, a, b) => of(a).zip(of(b)).and_then(|(a, b)| {
            let high = a.1.checked_add(b.1)?;
            (high as u128 <= largest).then_some((a.0 + b.0, high))
        }),
        Op::Ext { signed, v } => {
            let inner = u32::from(function.value(v).bits);
            of(v).filter(|&(_, high)| {
                !signed || (inner <= 64 && (high as u128) < 1_u128 << (inner - 1))
            })
        }
        Op::Extract { lo: 0, v } => of(v).filter(|&(_, high)| high as u128 <= largest),
        Op::Select { t, f, .. } => of(t).zip(of(f)).and_then(|(t, f)| hull(Some(t), Some(f))),
        _ => None,
    };
    found.or(whole)
}

/// Where in the frame each value that is computed from the stack pointer may
/// point, through moves, joins, sums and the slots it is kept in. `None` when
/// no end was found. With `cookies`, a loaded value mixed with a known frame
/// address by exclusive or counts as no address, as the stack cookie is none:
/// the caller answers for those addresses itself.
pub(super) fn frame_spans(
    function: &Function,
    sp: VarId,
    cookies: bool,
) -> Option<Vec<Option<Span>>> {
    let cookie = |loaded: ValueId, address: ValueId, spans: &[Option<Span>]| {
        matches!(function.value(loaded).op, Op::Load { .. })
            && spans[loaded as usize].is_none()
            && entry_stack_offset(function, address, sp).is_some()
    };
    let mut spans: Vec<Option<Span>> = vec![None; function.values.len()];
    let index = |id: ValueId| {
        let value = function.value(id);
        match value.op {
            Op::Const(c) if value.bits == 64 => {
                let c = c.get() as u64 as i64;
                (c, c)
            }
            _ => bounds(function, id, 12).unwrap_or(ANYWHERE),
        }
    };
    let slot = |addr: ValueId, bits: u16| {
        entry_stack_offset(function, addr, sp).map(|at| (at, at + i64::from(bits.div_ceil(8))))
    };
    for pass in 0..MAX_PASSES {
        let mut changed = false;
        let mut kept: Vec<((i64, i64), Span)> = Vec::new();
        for value in &function.values {
            if let Op::Store { addr, v, .. } = value.op
                && let Some(span) = spans[v as usize]
                && let Some(at) = slot(addr, function.value(v).bits)
            {
                kept.push((at, span));
            }
        }
        for (id, value) in function.values.iter().enumerate() {
            let get = |id: ValueId| spans[id as usize];
            let next = match &value.op {
                Op::LiveIn(var) if *var == sp => Some((0, 0)),
                Op::Bin(BinaryOp::Add, a, b) if value.bits == 64 => match (get(*a), get(*b)) {
                    (Some(span), None) => Some(moved(span, index(*b))),
                    (None, Some(span)) => Some(moved(span, index(*a))),
                    (Some(_), Some(_)) => Some(ANYWHERE),
                    (None, None) => None,
                },
                Op::Bin(BinaryOp::Subtract, a, b) if value.bits == 64 => match (get(*a), get(*b)) {
                    (Some(span), None) => {
                        let (low, high) = index(*b);
                        let end = |end: i64, none: i64| end.checked_neg().unwrap_or(none);
                        Some(if (low, high) == ANYWHERE {
                            ANYWHERE
                        } else {
                            moved(span, (end(high, i64::MAX), end(low, i64::MAX)))
                        })
                    }
                    (None, Some(_)) => Some(ANYWHERE),
                    // A distance: a number, of unknown size as an index.
                    (Some(_), Some(_)) | (None, None) => None,
                },
                // Rounded down.
                Op::Bin(BinaryOp::And, a, b)
                    if value.bits == 64
                        && get(*b).is_none()
                        && matches!(function.value(*b).op, Op::Const(c) if (c.get() as u64 as i64) < 0) =>
                {
                    let (mask, _) = index(*b);
                    get(*a).map(|span| moved(span, (-!mask, 0)))
                }
                Op::Bin(BinaryOp::Xor, a, b)
                    if cookies && (cookie(*a, *b, &spans) || cookie(*b, *a, &spans)) =>
                {
                    None
                }
                Op::Phi { inputs, .. } => inputs
                    .iter()
                    .fold(None, |all, &(_, input)| hull(all, get(input))),
                Op::Select { t, f, .. } => hull(get(*t), get(*f)),
                Op::Cmp { .. }
                | Op::Flags { .. }
                | Op::FlagBit { .. }
                | Op::Cond { .. }
                | Op::FloatCmp { .. }
                | Op::Store { .. }
                | Op::Call(_)
                | Op::CallResult { .. } => None,
                Op::Load { addr, .. } => slot(*addr, value.bits).and_then(|(at, end)| {
                    kept.iter()
                        .filter(|((from, to), _)| *from < end && at < *to)
                        .fold(None, |all, &(_, span)| hull(all, Some(span)))
                }),
                op => {
                    let mut any = false;
                    op.for_each_operand(|operand| any |= get(operand).is_some());
                    any.then_some(ANYWHERE)
                }
            };
            let before = spans[id];
            let next = hull(before, next);
            if next == before {
                continue;
            }
            changed = true;
            spans[id] = match (before, next) {
                (Some(before), Some(next)) if pass >= EXACT_PASSES => Some((
                    if next.0 < before.0 { i64::MIN } else { next.0 },
                    if next.1 > before.1 { i64::MAX } else { next.1 },
                )),
                _ => next,
            };
        }
        if !changed {
            return Some(spans);
        }
    }
    None
}

/// The bytes, from and to, that anything but a load or store at a constant
/// offset may reach from the entry stack pointer up: what a load or store at a
/// computed frame address is not proven to miss, and all once a frame address
/// from the return address up is given to a callee, stored or used in a way
/// that is not followed.
fn reached_above(function: &Function, sp: VarId) -> Vec<Span> {
    let Some(spans) = frame_spans(function, sp, false) else {
        return vec![ANYWHERE];
    };
    let accessed = |addr: ValueId, bits: u16| {
        spans[addr as usize]
            .filter(|_| entry_stack_offset(function, addr, sp).is_none())
            .map(|(low, high)| (low, high.saturating_add(i64::from(bits.div_ceil(8)))))
            .filter(|&(_, end)| end > 0)
    };
    let escapes = |id: ValueId| spans[id as usize].is_some_and(|(_, high)| high >= 0);
    let handed = |site: &CallSite| {
        site.args
            .iter()
            .any(|arg| arg.loc != ArgLoc::Register(sp) && escapes(arg.value))
            || site.stack.iter().any(|&value| escapes(value))
            || matches!(site.target, Target::Indirect { value } if escapes(value))
    };
    let given = function.values.iter().any(|value| match &value.op {
        Op::Load { .. } => false,
        Op::Store { v, .. } => escapes(*v),
        Op::Call(site) => handed(site),
        Op::LiveIn(_)
        | Op::Const(_)
        | Op::Unknown { .. }
        | Op::Phi { .. }
        | Op::Bin(..)
        | Op::Not(_)
        | Op::Neg(_)
        | Op::Ext { .. }
        | Op::Extract { .. }
        | Op::Insert { .. }
        | Op::Flags { .. }
        | Op::FlagBit { .. }
        | Op::Cond { .. }
        | Op::Cmp { .. }
        | Op::FloatCmp { .. }
        | Op::Select { .. }
        | Op::CallResult { .. } => false,
        op => {
            let mut any = false;
            op.for_each_operand(|operand| any |= escapes(operand));
            any
        }
    }) || function
        .blocks
        .iter()
        .any(|block| matches!(&block.term, Terminator::TailCall { site, .. } if handed(site)));
    if given {
        return vec![ANYWHERE];
    }
    function
        .values
        .iter()
        .filter_map(|value| match value.op {
            Op::Load { addr, .. } => accessed(addr, value.bits),
            Op::Store { addr, v, .. } => accessed(addr, function.value(v).bits),
            _ => None,
        })
        .collect()
}

/// The slots `accesses` name, each with those of its bytes.
fn slots(mut accesses: Vec<Access>) -> Vec<Slot> {
    accesses.sort_by_key(|access| (access.at, access.id));
    let mut slots: Vec<Slot> = Vec::new();
    for access in accesses {
        let end = access.at + access.bytes;
        match slots.last_mut() {
            Some(slot) if access.at < slot.end => {
                slot.end = slot.end.max(end);
                slot.accesses.push(access);
            }
            _ => slots.push(Slot {
                at: access.at,
                end,
                accesses: vec![access],
                argument_of: Vec::new(),
            }),
        }
    }
    slots
}

impl Search<'_> {
    fn step(&mut self, memory: ValueId) -> Step {
        if let Some(&step) = self.steps.get(&memory) {
            return step;
        }
        let function = self.function;
        let step = match &function.value(memory).op {
            Op::Store { mem_in, addr, v } => {
                let bytes = i64::from(function.value(*v).bits.div_ceil(8));
                match entry_stack_offset(function, *addr, self.sp) {
                    Some(at) => Step::Frame(*mem_in, at, bytes),
                    None if self.aliasing.may_reach_frame(function, *addr) => {
                        Step::MayWrite(*mem_in)
                    }
                    None if self.aliasing.indexes_frame(function, *addr) => Step::Above(*mem_in),
                    None => Step::Past(*mem_in),
                }
            }
            Op::CallResult { call, .. } => match &function.value(*call).op {
                Op::Call(site) => Step::Call(site.mem, *call, self.stack_at(site)),
                _ => Step::Lost,
            },
            Op::Phi { .. } => Step::Join,
            Op::LiveIn(_) => Step::Entry,
            _ => Step::Lost,
        };
        self.steps.insert(memory, step);
        step
    }

    fn stack_at(&self, site: &CallSite) -> Option<i64> {
        let sp = site
            .args
            .iter()
            .find(|arg| arg.loc == ArgLoc::Register(self.sp))?;
        entry_stack_offset(self.function, sp.value, self.sp)
    }

    /// The store or join that decides what `slot` holds in `memory`, and
    /// whether something between may have written it. `None` for the entry
    /// or a state that is not followed (`Search::lost`).
    fn decided(&mut self, slot: &Slot, mut memory: ValueId, crossed: &mut bool) -> Option<ValueId> {
        let home = slot.at >= 0;
        loop {
            self.spent += 1;
            if self.spent > MAX_STEPS {
                return None;
            }
            memory = match self.step(memory) {
                Step::Frame(_, at, bytes) if at < slot.end && slot.at < at + bytes => {
                    return Some(memory);
                }
                Step::Join => return Some(memory),
                Step::Frame(before, ..) | Step::Past(before) => before,
                Step::MayWrite(before) => {
                    // Not a home slot: no address the function computes
                    // reaches one (`reached_above`), and no pointer to one
                    // was given away.
                    *crossed |= !home;
                    before
                }
                Step::Above(before) => {
                    *crossed |= !home && self.lowest.is_none_or(|lowest| slot.end > lowest);
                    before
                }
                Step::Call(before, call, sp) => {
                    self.called = true;
                    let callee_owned = match self.convention {
                        CallConvention::MicrosoftX64 => 0x20,
                        _ => 0,
                    };
                    *crossed |= sp.is_none_or(|sp| slot.at < sp + callee_owned)
                        || (!home && self.lowest.is_some())
                        || slot.argument_of.contains(&(call, Taken::Read));
                    before
                }
                Step::Entry => return None,
                Step::Lost => {
                    self.lost = true;
                    return None;
                }
            };
        }
    }

    /// Whether the slot may be a part of an object whose address is used as a
    /// value, not one below all of them.
    fn apart(&self, slot: &Slot) -> bool {
        slot.at < 0 && self.lowest.is_some_and(|lowest| slot.end > lowest)
    }

    /// Whether the slot may be the compiler's own.
    fn eligible(&self, slot: &Slot) -> bool {
        if slot.at < 0 {
            // Above an address used as a value too: a call and a store that
            // may reach the frame then end what is known (`decided`).
            slot.end <= 0 && (self.in_sight || !self.apart(slot))
        } else {
            self.convention == CallConvention::MicrosoftX64
                && slot.at >= 8
                && slot.end <= HOME_END
                && !self
                    .reached
                    .iter()
                    .any(|&(from, to)| from < slot.end && slot.at < to)
        }
    }
}

/// The value `v` as `bits` bits from bit `low`, when it is one already.
fn part(function: &Function, v: ValueId, low: i64, bits: u16) -> Option<ValueId> {
    let value = function.value(v);
    if low == 0 && value.bits == bits {
        return Some(v);
    }
    match value.op {
        Op::Ext { v: inner, .. } if low == 0 && function.value(inner).bits == bits => Some(inner),
        _ => None,
    }
}

/// The preserved register or stack pointer whose entry value `v` is.
fn restored_register(function: &Function, convention: CallConvention, v: ValueId) -> bool {
    let var = match function.value(v).op {
        Op::LiveIn(var) => var,
        Op::Extract { v, .. } => match function.value(v).op {
            Op::LiveIn(var) => var,
            _ => return false,
        },
        _ => return false,
    };
    let root = function.var_name(var);
    let root = root.as_str();
    convention.preserves_register(root)
        || root == "rsp"
        || root == "rbp"
        || (convention == CallConvention::MicrosoftX64
            && root
                .strip_prefix("xmm")
                .and_then(|number| number.parse::<u8>().ok())
                .is_some_and(|number| (6..16).contains(&number)))
}

/// Whether `v` is a register's entry value or a part of one.
fn of_entry(function: &Function, mut v: ValueId) -> bool {
    loop {
        match function.value(v).op {
            Op::LiveIn(_) => return true,
            Op::Ext { v: inner, .. } | Op::Extract { v: inner, .. } => v = inner,
            _ => return false,
        }
    }
}

/// What one slot's loads read.
struct Web {
    /// The stores a load may read, by load.
    reached: Vec<(Access, Vec<ValueId>, Option<Held>)>,
    /// The inputs of each join of memory states met.
    joins: HashMap<ValueId, Vec<(ValueId, Option<ValueId>)>>,
}

impl Search<'_> {
    fn web(&mut self, slot: &Slot) -> Option<Web> {
        let mut web = Web {
            reached: Vec::new(),
            joins: HashMap::new(),
        };
        let loads: Vec<Access> = slot.accesses.iter().filter(|a| !a.store).copied().collect();
        if loads.len() > MAX_LOADS {
            return None;
        }
        // Joins past which something may have written the slot.
        let mut spoiled: HashSet<ValueId> = HashSet::new();
        for load in loads {
            let Op::Load { mem, .. } = self.function.value(load.id).op else {
                return None;
            };
            let mut crossed = false;
            let first = self.decided(slot, mem, &mut crossed);
            let mut stores = Vec::new();
            let mut seen = HashSet::new();
            let mut work = Vec::new();
            let mut known = !crossed && first.is_some();
            work.extend(first);
            while let Some(at) = work.pop() {
                if !seen.insert(at) {
                    continue;
                }
                let Op::Phi { inputs, .. } = &self.function.value(at).op else {
                    stores.push(at);
                    continue;
                };
                if let Entry::Vacant(join) = web.joins.entry(at) {
                    let inputs = inputs.clone();
                    let mut crossed = false;
                    let mut from = Vec::with_capacity(inputs.len());
                    for &(pred, memory) in &inputs {
                        let input = self.decided(slot, memory, &mut crossed);
                        crossed |= input.is_none();
                        from.push((pred, input));
                    }
                    if crossed {
                        spoiled.insert(at);
                    }
                    join.insert(from);
                }
                known &= !spoiled.contains(&at);
                work.extend(web.joins[&at].iter().filter_map(|input| input.1));
            }
            if self.spent > MAX_STEPS || self.lost {
                return None;
            }
            web.reached.push((
                load,
                stores,
                known.then_some(()).and(first.map(Held::Joined)),
            ));
        }
        self.settle(&mut web);
        Some(web)
    }

    fn stored(&self, store: ValueId) -> Option<ValueId> {
        match self.function.value(store).op {
            Op::Store { v, .. } => Some(v),
            _ => None,
        }
    }

    /// What each join holds: one value, or what it joins itself. A join
    /// whose inputs, itself and joins found to hold the same aside, are one
    /// value holds that value.
    fn settle(&self, web: &mut Web) {
        let mut held: HashMap<ValueId, Held> = HashMap::new();
        let mut order: Vec<ValueId> = web.joins.keys().copied().collect();
        order.sort_unstable();
        let look = |held: &HashMap<ValueId, Held>, at: ValueId| match self.stored(at) {
            Some(v) => Some(Held::Value(v)),
            None => held.get(&at).copied(),
        };
        loop {
            let mut changed = false;
            for &join in &order {
                if held.get(&join) == Some(&Held::Joined(join)) {
                    continue;
                }
                let mut one: Option<Held> = None;
                for input in web.joins[&join].iter().filter_map(|input| input.1) {
                    let Some(input) = look(&held, input) else {
                        continue;
                    };
                    match one {
                        None => one = Some(input),
                        Some(other) if other == input => {}
                        Some(_) => {
                            one = Some(Held::Joined(join));
                            break;
                        }
                    }
                }
                let Some(one) = one else {
                    continue;
                };
                match held.get(&join) {
                    Some(&before) if before == one => {}
                    before => {
                        // One value first and another now: two paths differ.
                        let next = if before.is_some() {
                            Held::Joined(join)
                        } else {
                            one
                        };
                        held.insert(join, next);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for (_, _, first) in &mut web.reached {
            if let Some(Held::Joined(at)) = *first {
                *first = look(&held, at);
            }
        }
        // The joins that stay joins, by what their inputs hold.
        for join in order {
            let Some(inputs) = web.joins.get_mut(&join) else {
                continue;
            };
            for input in inputs.iter_mut() {
                input.1 = input.1.and_then(|at| match look(&held, at) {
                    Some(Held::Value(v) | Held::Joined(v)) => Some(v),
                    None => None,
                });
            }
        }
    }

    /// For each join of the slot, a register's join at the same place that
    /// joins the same values, itself for itself and one join for another.
    fn register_joins(&self, web: &Web, bits: u16) -> HashMap<ValueId, ValueId> {
        let function = self.function;
        let mut home: HashMap<ValueId, usize> = HashMap::new();
        for (index, block) in function.blocks.iter().enumerate() {
            for &phi in &block.phis {
                if web.joins.contains_key(&phi) {
                    home.insert(phi, index);
                }
            }
        }
        let loaded: HashMap<ValueId, ValueId> = web
            .reached
            .iter()
            .filter(|(load, ..)| function.value(load.id).bits == bits)
            .filter_map(|(load, _, first)| match first {
                Some(Held::Value(v) | Held::Joined(v)) => Some((load.id, *v)),
                None => None,
            })
            .collect();
        let mut pairs: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
        for (&join, &block) in &home {
            let same: Vec<ValueId> = function.blocks[block]
                .phis
                .iter()
                .copied()
                .filter(|&phi| {
                    let value = function.value(phi);
                    value.class == Class::Int && value.bits == bits
                })
                .collect();
            pairs.insert(join, same);
        }
        // What is left once no pair has inputs that differ holds the same
        // values: each step round a loop starts from equal ones.
        loop {
            let mut dropped = false;
            for &join in home.keys() {
                let inputs = &web.joins[&join];
                let left: Vec<ValueId> = pairs[&join]
                    .iter()
                    .copied()
                    .filter(|&phi| {
                        let Op::Phi { inputs: own, .. } = &function.value(phi).op else {
                            return false;
                        };
                        own.len() == inputs.len()
                            && inputs.iter().all(|&(pred, input)| {
                                let Some(input) = input else {
                                    return false;
                                };
                                own.iter()
                                    .filter(|(from, _)| *from == pred)
                                    .all(|&(_, own)| {
                                        own == input
                                            || loaded.get(&own) == Some(&input)
                                            || pairs
                                                .get(&input)
                                                .is_some_and(|same| same.contains(&own))
                                    })
                            })
                    })
                    .collect();
                if left.len() != pairs[&join].len() {
                    pairs.insert(join, left);
                    dropped = true;
                }
            }
            if !dropped {
                break;
            }
        }
        pairs
            .into_iter()
            .filter_map(|(join, same)| Some((join, *same.iter().min()?)))
            .collect()
    }
}

/// What [`run`] found.
#[derive(Debug, Default)]
struct Found {
    /// Each load, with the value it reads.
    loads: HashMap<ValueId, ValueId>,
    /// The stores only those loads read, with the state before each.
    stores: HashMap<ValueId, ValueId>,
}

/// Whether an intrinsic computes with floating-point operands.
fn reads_floats(intrinsic: &IntrinsicDef) -> bool {
    matches!(intrinsic, IntrinsicDef::Value { op: ValueOp::X86Float { op, .. } }
        if *op != X86FloatOp::FromSigned)
}

/// Whether scalar floating-point operations read the value `id`, and nothing
/// reads it as anything else: through moves, joins and selections alone.
fn read_as_number(function: &Function, users: &[Vec<ValueId>], id: ValueId) -> bool {
    let mut work = vec![id];
    let mut seen = HashSet::new();
    let mut computed = false;
    while let Some(id) = work.pop() {
        if !seen.insert(id) {
            continue;
        }
        for &user in &users[id as usize] {
            if user == ValueId::MAX {
                return false;
            }
            match &function.value(user).op {
                Op::Intrinsic { name, .. }
                    if function
                        .intrinsics
                        .get(*name as usize)
                        .is_some_and(reads_floats) =>
                {
                    computed = true;
                }
                Op::Select { c, .. } if *c != id => work.push(user),
                // Left in, or handed on in, a vector register.
                Op::Call(site)
                    if site.stack.iter().all(|&value| value != id)
                        && !matches!(site.target, Target::Indirect { value } if value == id)
                        && site.args.iter().all(|arg| {
                            let ArgLoc::Register(var) = arg.loc;
                            arg.value != id || function.var_name(var).starts_with("xmm")
                        }) => {}
                Op::Phi { .. }
                | Op::Ext { signed: false, .. }
                | Op::Extract { lo: 0, .. }
                | Op::Insert { lo: 0, .. } => work.push(user),
                _ => return false,
            }
        }
    }
    computed
}

/// The values that read each value; `ValueId::MAX` for the end of a block.
fn users(function: &Function) -> Vec<Vec<ValueId>> {
    let mut users: Vec<Vec<ValueId>> = vec![Vec::new(); function.values.len()];
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            function
                .value(id)
                .op
                .for_each_operand(|operand| users[operand as usize].push(id));
        }
        block
            .term
            .for_each_operand(|operand| users[operand as usize].push(ValueId::MAX));
    }
    users
}

/// Loads of the home space that read back the constant stored just before:
/// between the two are only stores to other known frame addresses. A store
/// that is overwritten in its block before anything else may read it is
/// left out.
fn constants_read_back(search: &mut Search, slots: &[Slot], numbers: &HashSet<ValueId>) -> Found {
    let function = search.function;
    let mut found = Found::default();
    if search.convention != CallConvention::MicrosoftX64 {
        return found;
    }
    for slot in slots {
        if slot.at < 8 || slot.end > HOME_END {
            continue;
        }
        for load in slot.accesses.iter().filter(|access| !access.store) {
            let value = function.value(load.id);
            let Op::Load {
                mem: mut memory, ..
            } = value.op
            else {
                continue;
            };
            if value.for_effect || !numbers.contains(&load.id) {
                continue;
            }
            while let Step::Frame(before, at, bytes) = search.step(memory) {
                if (at, bytes) == (load.at, load.bytes) {
                    if let Some(v) = search.stored(memory)
                        && matches!(function.value(v).op, Op::Const(_))
                        && function.value(v).bits == value.bits
                    {
                        found.loads.insert(load.id, v);
                        found.stores.insert(memory, before);
                    }
                    break;
                }
                if at < load.at + load.bytes && load.at < at + bytes {
                    break;
                }
                memory = before;
            }
        }
    }
    let overwritten = |store: ValueId| {
        let Op::Store { addr, v, .. } = function.value(store).op else {
            return false;
        };
        let Some(at) = entry_stack_offset(function, addr, search.sp) else {
            return false;
        };
        let end = at + i64::from(function.value(v).bits.div_ceil(8));
        let Some(body) = function.blocks.iter().find_map(|block| {
            let index = block.body.iter().position(|&id| id == store)?;
            Some(&block.body[index + 1..])
        }) else {
            return false;
        };
        for &id in body {
            let value = function.value(id);
            match &value.op {
                Op::Load { .. } if found.loads.contains_key(&id) => {}
                Op::Load { addr, .. } if matches!(function.value(*addr).op, Op::Const(_)) => {}
                Op::Load { addr, .. } => {
                    let Some(from) = entry_stack_offset(function, *addr, search.sp) else {
                        return false;
                    };
                    if from < end && at < from + i64::from(value.bits.div_ceil(8)) {
                        return false;
                    }
                }
                Op::Store { addr, v, .. } => {
                    if let Some(from) = entry_stack_offset(function, *addr, search.sp)
                        && from <= at
                        && end <= from + i64::from(function.value(*v).bits.div_ceil(8))
                    {
                        return true;
                    }
                }
                op => {
                    // Anything else that takes a memory state may read it.
                    let mut reads = matches!(op, Op::Call(_) | Op::OpaqueEffect { .. });
                    op.for_each_operand(|operand| {
                        reads |= function.value(operand).class == Class::Mem;
                    });
                    if reads {
                        return false;
                    }
                }
            }
        }
        false
    };
    let kept: Vec<ValueId> = found
        .stores
        .keys()
        .copied()
        .filter(|&store| !overwritten(store))
        .collect();
    for store in kept {
        found.stores.remove(&store);
    }
    found
}

/// The constants still stored in slots of the home space all of whose loads
/// were replaced, below every address of that space used as a value: no object
/// starts there, so only code that steps down from the one it is given reads
/// them.
fn unread_constants(function: &Function, sp: VarId, slots: &[Slot], found: &Found) -> Vec<ValueId> {
    let lowest = lowest_used(function, sp, 0..i64::MAX);
    slots
        .iter()
        .filter(|slot| {
            slot.at >= 8
                && slot.end <= HOME_END
                && lowest.is_none_or(|lowest| slot.end <= lowest)
                && slot.accesses.iter().any(|access| !access.store)
                && slot
                    .accesses
                    .iter()
                    .all(|access| access.store || found.loads.contains_key(&access.id))
        })
        .flat_map(|slot| &slot.accesses)
        .filter(|access| {
            access.store
                && !found.stores.contains_key(&access.id)
                && matches!(function.value(access.id).op, Op::Store { v, .. }
                    if matches!(function.value(v).op, Op::Const(_)))
        })
        .map(|access| access.id)
        .collect()
}

fn find(search: &mut Search, slots: &[Slot], numbers: &HashSet<ValueId>) -> Found {
    let function = search.function;
    let mut found = Found::default();
    for slot in slots {
        let mut stores = slot.accesses.iter().filter(|access| access.store);
        let Some(first) = stores.next().copied() else {
            continue;
        };
        // One width for all stores, and every load inside one.
        if stores.any(|store| (store.at, store.bytes) != (first.at, first.bytes))
            || (first.at, first.at + first.bytes) != (slot.at, slot.end)
            || slot.accesses.iter().all(|access| access.store)
            || !search.eligible(slot)
            || own_home(function, slot)
            || slot
                .accesses
                .iter()
                .any(|access| super::x86_atomic::made(function, access.id))
        {
            continue;
        }
        search.called = false;
        search.lost = false;
        let Some(web) = search.web(slot) else {
            continue;
        };
        // A slot next to a call's stack arguments may be one. Nothing is
        // read back from those after the call, whose callee owns them, but
        // to give the stack back (`pop rdx`). One read before the call is a
        // variable, which only its loads tell.
        if !search.called && !slot.argument_of.is_empty() {
            continue;
        }
        let bits = (first.bytes * 8) as u16;
        let joins = if web
            .reached
            .iter()
            .any(|(_, _, held)| matches!(held, Some(Held::Joined(_))))
        {
            search.register_joins(&web, bits)
        } else {
            HashMap::new()
        };
        // What a part of an object holds that is an address stays read from
        // there: other rules ask the object about a frame address, and the
        // type of a pointer is found where it is read. So do the cookie and
        // what a call may take in an XMM register (`handed_in_xmm`).
        let apart = search.apart(slot);
        // The value of each load, and the loads that share a store.
        let values: Vec<Option<ValueId>> = web
            .reached
            .iter()
            .map(|(load, stores, held)| {
                let plain = stores.iter().all(|&store| {
                    search.stored(store).is_some_and(|v| {
                        let constant = matches!(function.value(v).op, Op::Const(_));
                        !matches!(function.value(v).op, Op::Unknown { .. })
                            && (!constant || numbers.contains(&load.id))
                            && !restored_register(function, search.convention, v)
                    })
                });
                let v = match (*held)? {
                    Held::Value(v) => v,
                    Held::Joined(join) => *joins.get(&join)?,
                };
                (plain
                    && !stores.is_empty()
                    && !function.value(load.id).for_effect
                    && !search.popped.contains(&load.id)
                    && !search.kept.contains(&load.id)
                    && !(search.passed.contains(&load.id) && of_entry(function, v))
                    && !(apart
                        && (search.addresses.contains(&load.id)
                            || search.in_xmm.contains(&load.id)
                            || entry_stack_offset(function, v, search.sp).is_some())))
                .then(|| {
                    part(
                        function,
                        v,
                        8 * (load.at - slot.at),
                        function.value(load.id).bits,
                    )
                })?
            })
            .collect();
        // Stores a load that stays may read stay, and so do the loads that
        // share one: a slot is a variable or it is not.
        let mut kept: HashSet<ValueId> = HashSet::new();
        loop {
            let before = kept.len();
            for ((_, stores, _), value) in web.reached.iter().zip(&values) {
                if value.is_none() || stores.iter().any(|store| kept.contains(store)) {
                    kept.extend(stores);
                }
            }
            if kept.len() == before {
                break;
            }
        }
        // A constant was read back, and a store no load reads is overwritten or
        // left behind.
        if kept.is_empty()
            && slot.argument_of.is_empty()
            && web.reached.iter().zip(&values).any(|(_, value)| {
                value.is_some_and(|v| matches!(function.value(v).op, Op::Const(_)))
            })
        {
            for access in slot.accesses.iter().filter(|access| access.store) {
                if let Op::Store { mem_in, v, .. } = function.value(access.id).op
                    && !of_entry(function, v)
                {
                    found.stores.insert(access.id, mem_in);
                }
            }
        }
        for ((load, stores, _), value) in web.reached.iter().zip(&values) {
            if let Some(value) = value.filter(|_| !stores.iter().any(|store| kept.contains(store)))
            {
                found.loads.insert(load.id, value);
                for &store in stores {
                    if let Op::Store { mem_in, .. } = function.value(store).op {
                        found.stores.insert(store, mem_in);
                    }
                }
            }
        }
    }
    found
}

/// Note at each slot below the return address the calls that may take it as
/// a stack argument: the function stores in every slot from the call's first
/// to it. Not one of a direct call whose callee's code is known and does not
/// load it.
fn mark_arguments(search: &Search, slots: &mut [Slot], callees: &dyn CalleeSource) {
    let function = search.function;
    let Some(base) = super::calls::outgoing_stack_base(search.convention) else {
        return;
    };
    let stored: HashSet<i64> = slots
        .iter()
        .filter(|slot| slot.at < 0 && slot.accesses.iter().any(|access| access.store))
        .flat_map(|slot| slot.at.div_euclid(8)..=(slot.end - 1).div_euclid(8))
        .collect();
    for (id, value) in function.values.iter().enumerate() {
        let Op::Call(site) = &value.op else {
            continue;
        };
        let Some(first) = search
            .stack_at(site)
            .map(|sp| sp + base)
            .filter(|first| first % 8 == 0)
        else {
            continue;
        };
        let cells = (first / 8..)
            .take_while(|cell| stored.contains(cell))
            .count() as i64;
        if cells == 0 {
            continue;
        }
        let reads = match site.target {
            Target::Direct { address } => callees
                .stack_argument_reads(address, search.convention)
                .map(|reads| (reads, callees.hands_on_stack(address, search.convention))),
            Target::Indirect { .. } => None,
        };
        for slot in slots.iter_mut() {
            if slot.at < first || slot.at >= first + 8 * cells {
                continue;
            }
            let index = ((slot.at - first) / 8) as u32;
            let taken = match reads {
                Some((reads, _))
                    if index as usize >= MAX_STACK_ARGUMENTS
                        && reads & PAST_STACK_ARGUMENTS != 0 =>
                {
                    Taken::Unknown
                }
                Some((reads, _)) if index < 32 && reads & (1 << index) != 0 => Taken::Read,
                Some((reads, _)) if reads & !STACK_ARGUMENT_SLOTS != 0 => Taken::Unknown,
                Some((_, false)) if index < 32 => continue,
                _ => Taken::Unknown,
            };
            slot.argument_of.push((id as ValueId, taken));
        }
    }
}

/// The values the addresses of loads and stores are, or are sums of, through
/// joins and moves, and those mixed with a frame address by exclusive or: the
/// check of a stack cookie is known by its load.
fn address_parts(function: &Function, sp: VarId) -> HashSet<ValueId> {
    let mut work: Vec<ValueId> = (function.values.iter())
        .filter_map(|value| match value.op {
            Op::Load { addr, .. } | Op::Store { addr, .. } => Some(addr),
            _ => None,
        })
        .collect();
    let mut parts = HashSet::new();
    while let Some(id) = work.pop() {
        if !parts.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, a, b) => work.extend([*a, *b]),
            Op::Phi { inputs, .. } => work.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Select { t, f, .. } => work.extend([*t, *f]),
            _ => {}
        }
    }
    let of_frame = |id: ValueId| entry_stack_offset(function, id, sp).is_some();
    for value in &function.values {
        match value.op {
            Op::Bin(BinaryOp::Xor, a, b) if of_frame(b) => parts.insert(a),
            Op::Bin(BinaryOp::Xor, a, b) if of_frame(a) => parts.insert(b),
            _ => false,
        };
    }
    parts
}

/// The loads calls may take in an XMM register: a value the function uses
/// elsewhere too may be left there from that, and is no argument then.
fn handed_in_xmm(function: &Function) -> HashSet<ValueId> {
    let given = (function.values.iter())
        .filter_map(|value| match &value.op {
            Op::Call(site) => Some(&site.args),
            _ => None,
        })
        .flatten()
        .filter(|arg| {
            matches!(arg.loc, ArgLoc::Register(var) if function.var_name(var).starts_with("xmm"))
        })
        .map(|arg| arg.value)
        .collect();
    loads_in(function, given)
}

/// Whether the function uses every address it makes from the stack pointer, a
/// constant one or one with an index, only as the address of loads and stores,
/// to compare it, or, a constant one, to give it to a call in a register. One
/// stored in memory (an argument on the stack, a stack cookie), copied by a
/// vector move or a string instruction, joined with another or computed with
/// in any other way is not followed: a store through a pointer read back may
/// be to a slot above every address the code names.
fn frame_addresses_in_sight(function: &Function, sp: VarId) -> bool {
    let constant = |id: ValueId| matches!(function.value(id).op, Op::Const(_));
    let fixed = |id: ValueId| entry_stack_offset(function, id, sp).is_some();
    // To a fixed point: a value may stand before what it is made from.
    let mut made = vec![false; function.values.len()];
    loop {
        let mut changed = false;
        for (id, value) in function.values.iter().enumerate() {
            let is = |id: ValueId| made.get(id as usize).copied().unwrap_or(false);
            let new = match &value.op {
                Op::LiveIn(var) => *var == sp,
                Op::SlotAddr(_) => return false,
                // What memory or a callee gives back is asked by `Aliasing`.
                Op::Load { .. } => false,
                Op::Store { v, .. } if is(*v) => return false,
                Op::Store { .. } => false,
                Op::Call(site) => {
                    if !given_in_registers(site, sp, &is, &fixed) {
                        return false;
                    }
                    false
                }
                Op::CallResult { .. }
                | Op::Cmp { .. }
                | Op::Flags { .. }
                | Op::FlagBit { .. }
                | Op::Cond { .. } => false,
                Op::Bin(BinaryOp::Add, a, b) => {
                    if is(*a) && is(*b) {
                        return false;
                    }
                    is(*a) || is(*b)
                }
                Op::Bin(BinaryOp::Subtract, a, b) if constant(*b) => is(*a),
                op => {
                    let mut any = false;
                    op.for_each_operand(|operand| any |= is(operand));
                    if any {
                        return false;
                    }
                    false
                }
            };
            if new && !made[id] {
                made[id] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let is = |id: ValueId| made.get(id as usize).copied().unwrap_or(false);
    function.blocks.iter().all(|block| match &block.term {
        Terminator::TailCall { site, .. } => given_in_registers(site, sp, &is, &fixed),
        // What the registers hold for the caller is no address it may use.
        Terminator::Return { .. } => true,
        term => {
            let mut any = false;
            term.for_each_operand(|operand| any |= is(operand));
            !any
        }
    })
}

/// Whether the call is given addresses made from the stack pointer (`is`)
/// only in registers, and only constant ones (`fixed`).
fn given_in_registers(
    site: &CallSite,
    sp: VarId,
    is: &dyn Fn(ValueId) -> bool,
    fixed: &dyn Fn(ValueId) -> bool,
) -> bool {
    site.args
        .iter()
        .all(|arg| arg.loc == ArgLoc::Register(sp) || !is(arg.value) || fixed(arg.value))
        && !site.stack.iter().any(|&value| is(value))
        && !matches!(site.target, Target::Indirect { value } if is(value))
}

/// The loads of the instructions that pop them.
fn popped(function: &Function, ir: &FunctionIr) -> HashSet<ValueId> {
    let pops = |insn: &Insn| {
        ir.blocks
            .get(insn.ir_block as usize)
            .and_then(|block| block.instructions.get(insn.ir_index as usize))
            .is_some_and(|instruction| {
                let bytes = instruction.bytes.as_str().as_bytes();
                let code = match bytes {
                    [b'4', _, rest @ ..] => rest,
                    bytes => bytes,
                };
                matches!(code, [b'5', b'8'..=b'9' | b'a'..=b'f'] | [b'8', b'f', ..])
            })
    };
    function
        .values
        .iter()
        .enumerate()
        .filter(|(_, value)| {
            matches!(value.op, Op::Load { .. })
                && function
                    .origins
                    .members(value.origin)
                    .iter()
                    .filter_map(|&insn| function.insns.get(insn as usize))
                    .any(pops)
        })
        .map(|(id, _)| id as ValueId)
        .collect()
}

/// Whether all a home slot holds is its own register's entry value, which
/// `home_space` leaves out and says so.
fn own_home(function: &Function, slot: &Slot) -> bool {
    let root = match slot.at {
        8 => "rcx",
        0x10 => "rdx",
        0x18 => "r8",
        0x20 => "r9",
        _ => return false,
    };
    slot.accesses.iter().all(|access| {
        !access.store
            || matches!(function.value(access.id).op, Op::Store { v, .. }
                if matches!(function.value(v).op, Op::LiveIn(var) if function.var_name(var) == root))
    })
}

/// Replace the loads of parked values. Whether any was.
pub(crate) fn run(
    function: &mut Function,
    convention: Option<CallConvention>,
    ir: &FunctionIr,
    callees: &dyn CalleeSource,
) -> bool {
    let Some(convention @ (CallConvention::SysvAmd64 | CallConvention::MicrosoftX64)) = convention
    else {
        return false;
    };
    let Some(sp) = (0..function.vars.len() as VarId).find(|&var| function.var_name(var) == "rsp")
    else {
        return false;
    };
    let mut accesses = Vec::new();
    let (mut loads, mut stores) = (false, false);
    let mut unplaced = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            let value = function.value(id);
            let (addr, bits, store) = match &value.op {
                Op::Load { addr, .. } => (*addr, value.bits, false),
                Op::Store { addr, v, .. } => (*addr, function.value(*v).bits, true),
                Op::SlotAddr(_) | Op::OpaqueEffect { memory: true, .. } => return false,
                _ => continue,
            };
            if let Some(at) = entry_stack_offset(function, addr, sp) {
                loads |= !store;
                stores |= store;
                accesses.push(Access {
                    id,
                    at,
                    bytes: i64::from(bits.div_ceil(8)),
                    store,
                });
            } else if !store {
                unplaced.push(addr);
            }
        }
        // Code past such an exit runs in the frame.
        if matches!(
            block.term,
            Terminator::Unrecovered { .. } | Terminator::IndirectJump { .. }
        ) {
            return false;
        }
    }
    if !loads || !stores {
        return false;
    }
    let mut slots = slots(accesses);
    // Slots worth the analysis: something but a saved register is stored.
    let worth = slots.iter().any(|slot| {
        slot.accesses.iter().any(|access| !access.store)
            && slot.accesses.iter().any(|access| {
                matches!(function.value(access.id).op, Op::Store { v, .. }
                    if !restored_register(function, convention, v)
                        && !matches!(function.value(v).op, Op::Const(_)))
            })
    });
    // Loads of constants as numbers.
    let mut numbers: HashSet<ValueId> = HashSet::new();
    let mut readers = None;
    let computes = function.intrinsics.iter().any(reads_floats);
    for slot in slots.iter().filter(|_| computes) {
        if !slot.accesses.iter().any(|access| {
            matches!(function.value(access.id).op, Op::Store { v, .. }
                if matches!(function.value(v).op, Op::Const(_)))
        }) {
            continue;
        }
        for load in slot.accesses.iter().filter(|access| !access.store) {
            if matches!(function.value(load.id).bits, 32 | 64)
                && read_as_number(
                    function,
                    readers.get_or_insert_with(|| users(function)),
                    load.id,
                )
            {
                numbers.insert(load.id);
            }
        }
    }
    let worth = worth || !numbers.is_empty();
    if !worth {
        return false;
    }
    let twice = function.values.iter().any(|value| match &value.op {
        Op::Call(site) => {
            let name = match site.target {
                Target::Direct { address } => callees.name(address),
                Target::Indirect { value } => super::calls::loaded_slot(function, value)
                    .and_then(|slot| callees.slot_name(slot)),
            };
            name.is_some_and(|name| returns_twice(&name))
                || (convention == CallConvention::MicrosoftX64
                    && handed_its_frame(function, site, sp))
        }
        _ => false,
    });
    if twice {
        return false;
    }
    let lowest = lowest_used_address(function, sp);
    let aliasing = Aliasing::new(function, Some(convention));
    // A load that may read any byte of the frame may read the slots.
    let lowest = if unplaced
        .iter()
        .any(|&addr| aliasing.may_reach_frame(function, addr))
    {
        Some(i64::MIN)
    } else {
        lowest
    };
    let reached =
        if convention == CallConvention::MicrosoftX64 && slots.iter().any(|slot| slot.at >= 0) {
            reached_above(function, sp)
        } else {
            Vec::new()
        };
    let (kept, passed) = told_by_loads(function, sp);
    let mut search = Search {
        function,
        sp,
        convention,
        lowest,
        reached,
        aliasing,
        steps: HashMap::new(),
        spent: 0,
        called: false,
        lost: false,
        kept,
        passed,
        popped: popped(function, ir),
        addresses: address_parts(function, sp),
        in_xmm: handed_in_xmm(function),
        in_sight: frame_addresses_in_sight(function, sp),
    };
    // With an address of the frame handed on, the slots may be read there.
    let handed = lowest.is_some();
    mark_arguments(&search, &mut slots, callees);
    let mut found = find(&mut search, &slots, &numbers);
    let mut unread = Vec::new();
    if !numbers.is_empty() {
        let back = constants_read_back(&mut search, &slots, &numbers);
        for (load, value) in back.loads {
            found.loads.entry(load).or_insert(value);
        }
        found.stores.extend(back.stores);
        unread = unread_constants(function, sp, &slots, &found);
    }
    if found.loads.is_empty() {
        return false;
    }
    // A slot that ends above the lowest frame address used as a value may be
    // a part of the object there: its stores are the object's, whatever loads
    // were replaced.
    found.stores.retain(|&store, _| {
        let Op::Store { addr, v, .. } = function.value(store).op else {
            return true;
        };
        let bytes = i64::from(function.value(v).bits.div_ceil(8));
        entry_stack_offset(function, addr, sp)
            .is_none_or(|at| at >= 0 || lowest.is_none_or(|lowest| at + bytes <= lowest))
    });
    // A callee handed an address of the frame may still read a slot below the
    // return address: the store stays, and the text says what it is.
    let removed: HashMap<ValueId, ValueId> = found
        .stores
        .iter()
        .filter(|&(&store, _)| {
            !handed
                || matches!(function.value(store).op, Op::Store { addr, .. }
                    if entry_stack_offset(function, addr, sp).is_some_and(|at| at >= 0))
        })
        .map(|(&store, &before)| (store, before))
        .collect();
    let mut stays: Vec<ValueId> = found
        .stores
        .keys()
        .copied()
        .filter(|store| !removed.contains_key(store))
        .collect();
    stays.append(&mut unread);
    stays.sort_unstable();
    let target = |mut id: ValueId| {
        while let Some(&value) = found.loads.get(&id).or_else(|| removed.get(&id)) {
            id = value;
        }
        id
    };
    for value in &mut function.values {
        value.op.map_operands(target);
    }
    for block in &mut function.blocks {
        block.term.map_operands(target);
        block
            .body
            .retain(|id| !found.loads.contains_key(id) && !removed.contains_key(id));
    }
    let slots: Vec<(i64, i64)> = removed
        .keys()
        .filter_map(|&store| {
            let Op::Store { addr, v, .. } = function.value(store).op else {
                return None;
            };
            let at = entry_stack_offset(function, addr, sp)?;
            Some((at, i64::from(function.value(v).bits.div_ceil(8))))
        })
        .collect();
    let mut held = Vec::new();
    for &store in found.stores.keys() {
        let Op::Store { addr, v, .. } = function.value(store).op else {
            continue;
        };
        let Some(at) = entry_stack_offset(function, addr, sp) else {
            continue;
        };
        let size = i64::from(function.value(v).bits.div_ceil(8));
        held.push((v, at, size));
        // The text may give the variable the whole register (a call's
        // result) and declare it no wider than what is read of it.
        if let Op::Extract {
            v: whole, lo: 0, ..
        } = function.value(v).op
        {
            held.push((whole, at, size));
        }
    }
    held.sort_unstable();
    function.parked_in.extend(held);
    function.forwarded_slots.extend(slots);
    function.parked_stores.extend(stays);
    function.recount();
    true
}
