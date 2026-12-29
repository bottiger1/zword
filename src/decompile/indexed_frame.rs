//! Frame addresses with an index added, and the slots the text shows apart
//! from the frame.
//!
//! The text prints an access with an index as arithmetic on a frame address
//! (`*(rsp + 0x20 + i * 4)`, `(&frame + 8) + i * 4`), and other slots as
//! variables of their own: a parameter in its home slot or on the stack, a
//! named slot, or a value put in the place of a slot's loads. Both can be
//! right only while the access reaches none of those slots. Nothing in the code
//! says which object an index belongs to: for `table[c - 'A']` the compiler
//! takes the bias from the frame address, and the constant that is left may
//! lie in another object or in none.
//!
//! An address whose bytes are bounded and miss every such slot is proven.
//! For the others the header says what the text takes for granted
//! ([`WITHIN_OBJECT`]). One that starts where no object of the function can
//! be, on the return address where a return or a tail call shows it, on a register's save,
//! below the frame, or in the space Microsoft x64 leaves its callees, has a
//! bias for certain, unless what the index adds itself leads into the frame.
//! The object it belongs to is unknown: that leaves the function partial.
//!
//! An address a join chooses or a loop steps counts where memory is accessed
//! through it or a call is handed it ([`joined`]). One read back from memory,
//! returned by a call or masked is not followed.

use std::collections::BTreeMap;

use super::calls::entry_stack_offset;
use super::hir::{ArgLoc, Function, Op, RetLoc, Terminator, Value, ValueId, VarId};
use crate::ir::BinaryOp;

/// The `// assumes:` clause.
pub(crate) const WITHIN_OBJECT: &str =
    "an index added to the address of a stack object stays inside that object, not proven";

/// The most terms of one sum that are followed.
const MAX_TERMS: usize = 64;
/// The red zone of System V below the stack pointer.
const RED_ZONE: i64 = 128;
/// The space a Microsoft x64 caller leaves its callee above the stack pointer.
/// MSVC keeps it free where the only call became a jump too.
const SHADOW: i64 = 0x20;

/// Bytes `[start, start + size)` from the entry stack pointer.
pub type Slot = (i64, i64);

/// A frame address with an index the function accesses or uses as a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Indexed {
    /// The constant part, from the entry stack pointer. An address a join
    /// chooses or a loop steps has one for each start.
    pub bases: Vec<i64>,
    /// The bytes it may be used for, `[low, high)`: `None` without a bound.
    pub reach: Option<(i128, i128)>,
    /// Nothing but stores use it.
    pub stored_only: bool,
    /// No object of the function can start at the one base, and the constants
    /// of the index lead to no place of the function's own frame where one can.
    pub outside: bool,
}

impl Indexed {
    /// Whether it may reach a byte of `slot`.
    pub fn reaches(&self, (start, size): Slot) -> bool {
        self.reach.is_none_or(|(low, high)| {
            low < i128::from(start) + i128::from(size) && i128::from(start) < high
        })
    }
}

/// What one function has of both.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IndexedFrame {
    pub addresses: Vec<Indexed>,
    /// The slots above the return address the function accesses at a
    /// constant offset, other than for saves, and those whose loads the text
    /// shows as the value they hold.
    pub apart: Vec<Slot>,
}

impl IndexedFrame {
    /// The addresses that may reach a slot shown apart, or one of `named` that
    /// they do not start in.
    pub fn unproven<'a>(&'a self, named: &'a [Slot]) -> impl Iterator<Item = &'a Indexed> {
        self.addresses.iter().filter(move |address| {
            self.apart.iter().any(|&slot| address.reaches(slot))
                || named.iter().any(|&(start, size)| {
                    let own = |base| (start..start.saturating_add(size)).contains(base);
                    !address.bases.iter().all(own) && address.reaches((start, size))
                })
        })
    }
}

/// What [`indexed_frame`] is told of the function.
pub struct Facts<'a> {
    pub sp: VarId,
    pub microsoft: bool,
    /// The slots of the saves of preserved registers.
    pub saves: &'a [Slot],
    /// The loads and stores the text prints or shows as a value.
    pub printed: &'a [bool],
    /// The arguments the text shows calls take.
    pub handed: &'a [ValueId],
    /// The calls that check the stack cookie, which MSVC makes without
    /// leaving the callee its 32 bytes.
    pub checks: &'a [ValueId],
}

/// The frame addresses with an index of `function`. `reach` bounds the bytes an
/// address may be, given how many are accessed there.
pub fn indexed_frame(
    function: &Function,
    facts: &Facts<'_>,
    reach: impl Fn(ValueId, i128) -> Option<(i128, i128)>,
) -> IndexedFrame {
    let sp = facts.sp;
    let sums: Vec<Option<Sum>> = (0..function.values.len())
        .map(|id| sum(function, id as ValueId, sp))
        .collect();
    let mut frame = IndexedFrame {
        addresses: joined(function, facts, &reach),
        apart: Vec::new(),
    };
    if frame.addresses.is_empty() && sums.iter().all(Option::is_none) {
        return frame;
    }
    // What each sum is used for: the widest load and store there, and
    // whether anything but an access and a larger sum uses it.
    #[derive(Clone, Default)]
    struct Uses {
        load: i64,
        store: i64,
        value: bool,
    }
    let mut uses = vec![Uses::default(); sums.len()];
    let mut stack_pointers: Vec<Option<i64>> = Vec::new();
    // The stack pointers of the calls that leave their callee the space of
    // `SHADOW`, and the offsets the function itself accesses.
    let mut reserving: Vec<Option<i64>> = Vec::new();
    let mut accessed: Vec<i64> = Vec::new();
    for (id, value) in function.values.iter().enumerate() {
        let bytes = |id: ValueId| i64::from(function.value(id).bits.div_ceil(8));
        match &value.op {
            Op::Load { addr, .. } => {
                if facts.printed.get(id).copied().unwrap_or(true) {
                    let load = &mut uses[*addr as usize].load;
                    *load = (*load).max(bytes(id as ValueId));
                }
                accessed.extend(entry_stack_offset(function, *addr, sp));
            }
            Op::Store { addr, v, .. } => {
                let store = &mut uses[*addr as usize].store;
                *store = (*store).max(bytes(*v));
                uses[*v as usize].value = true;
                accessed.extend(entry_stack_offset(function, *addr, sp));
            }
            Op::Call(site) => {
                let at = (site.args.iter())
                    .find(|arg| arg.loc == ArgLoc::Register(sp))
                    .map(|arg| entry_stack_offset(function, arg.value, sp));
                stack_pointers.extend(at);
                if !facts.checks.contains(&(id as ValueId)) {
                    reserving.push(at.flatten());
                }
                value.op.for_each_operand(|operand| {
                    let is_sp = (site.args.iter())
                        .any(|arg| arg.value == operand && arg.loc == ArgLoc::Register(sp));
                    uses[operand as usize].value |= !is_sp;
                });
            }
            // A part of the larger sum.
            Op::Bin(..) if sums[id].is_some() => {}
            op => op.for_each_operand(|operand| uses[operand as usize].value = true),
        }
    }
    let mut tail = false;
    for block in &function.blocks {
        tail |= matches!(block.term, Terminator::TailCall { .. });
        block
            .term
            .for_each_operand(|operand| uses[operand as usize].value = true);
    }
    // The lowest byte of the frame, where the stack pointer is known: that of
    // a leaf function may use the red zone below it.
    let calls = !stack_pointers.is_empty();
    let lowest = function
        .lowest_stack_pointer
        .filter(|_| stack_pointers.iter().all(Option::is_some));
    let floor = lowest.map(|low| {
        if facts.microsoft || calls {
            low
        } else {
            low - RED_ZONE
        }
    });
    let bottom = (stack_pointers.iter().flatten().chain(&accessed)).fold(0, |low, &at| low.min(at));
    // The space is above the stack pointer of the call: at the bottom of the
    // frame only for a call made with the whole frame allocated. The stack
    // probe (`mov eax, 5016; call __chkstk; sub rsp, rax`) is called before.
    // Where the function keeps something there itself, it left no such space.
    let shadow = lowest.filter(|&low| {
        facts.microsoft
            && (tail || reserving.iter().any(|&at| at.is_none_or(|at| at == low)))
            && !(accessed.iter()).any(|at| (low..low + SHADOW).contains(at))
    });
    // A part of another function, or a landing pad's code read as a function,
    // is entered in a frame: what shows the return address is a return, or a
    // jump that took its place, with the stack pointer where it was at entry.
    let returns = function.blocks.iter().any(|block| {
        let (Terminator::Return { values, .. } | Terminator::TailCall { values, .. }) = &block.term
        else {
            return false;
        };
        (values.iter()).any(|&(loc, value)| {
            loc == RetLoc::Preserved(sp) && entry_stack_offset(function, value, sp) == Some(0)
        })
    });
    let outside = |base: i64| {
        returns && (0..8).contains(&base)
            || (facts.saves.iter()).any(|&(at, size)| (at..at + size).contains(&base))
            || floor.is_some_and(|floor| base < floor)
            || shadow.is_some_and(|low| (low..low + SHADOW).contains(&base))
    };
    for (id, sum) in sums.iter().enumerate() {
        // A sum that does not count the stack pointer once is the distance of
        // two frame addresses, or an address made from a pointer that is not
        // followed (from memory or a call).
        let Some(sum) = sum.as_ref().filter(|sum| sum.bases == 1) else {
            continue;
        };
        let Uses { load, store, value } = uses[id];
        // `rsp - n` from the bottom of the frame allocates `n` bytes there.
        if load == 0 && store == 0 && (!value || sum.subtracted && sum.constant <= bottom) {
            continue;
        }
        frame.addresses.push(Indexed {
            bases: vec![sum.constant],
            reach: reach(id as ValueId, i128::from(load.max(store).max(1))),
            stored_only: load == 0 && !value,
            // Where the stack pointer is not known everywhere, `rsp - n + 8` may
            // be in an allocation of `n` bytes. A loop that steps its index
            // before the accesses has the step in both constants
            // (`rsp - 0x40 + (i + 16) * 4`), one that counts from 2 starts there.
            // A start above the frame is in a slot the text may show apart,
            // which the address below it does not name.
            outside: outside(sum.constant)
                && (sum.start >= 0 || outside(sum.start))
                && !(sum.subtracted && floor.is_none()),
        });
    }
    if !frame.addresses.is_empty() {
        frame.apart = apart(function, facts);
    }
    frame
}

/// The addresses the function loads from, stores to or hands to a call that
/// are made from one a join chooses or a loop steps (`(c ? a : b)[i]`,
/// `*p++`): these are no sums of the stack pointer.
fn joined(
    function: &Function,
    facts: &Facts<'_>,
    reach: impl Fn(ValueId, i128) -> Option<(i128, i128)>,
) -> Vec<Indexed> {
    // The widest access at each address, and whether only stores use it.
    let mut accessed: BTreeMap<ValueId, (i64, bool)> = BTreeMap::new();
    let mut add = |addr: ValueId, bytes: i64, stored: bool| {
        let known = accessed.entry(addr).or_insert((bytes, stored));
        *known = (known.0.max(bytes), known.1 && stored);
    };
    for (id, value) in function.values.iter().enumerate() {
        match value.op {
            Op::Load { addr, .. } if facts.printed.get(id).copied().unwrap_or(true) => {
                add(addr, i64::from(value.bits.div_ceil(8)), false);
            }
            Op::Store { addr, v, .. } => {
                add(addr, i64::from(function.value(v).bits.div_ceil(8)), true);
            }
            _ => {}
        }
    }
    for &value in facts.handed {
        add(value, 1, false);
    }
    let mut found = Vec::new();
    for (addr, (bytes, stored_only)) in accessed {
        let mut walk = Walk {
            function,
            sp: facts.sp,
            open: Vec::new(),
            joins: false,
            left: MAX_NODES,
            read: BTreeMap::new(),
        };
        let start = walk.start(addr);
        if walk.joins && start.moved && !start.bases.is_empty() {
            found.push(Indexed {
                bases: start.bases,
                reach: reach(addr, i128::from(bytes)),
                stored_only,
                outside: false,
            });
        }
    }
    found
}

/// The most values read for one address of [`joined`].
const MAX_NODES: usize = 4096;

/// What an address is made from.
#[derive(Clone, Default)]
struct Start {
    /// Frame addresses, from the entry stack pointer.
    bases: Vec<i64>,
    /// More than a constant is added on some way, or a constant each time
    /// round a loop.
    moved: bool,
    /// The outermost join still open that it leads back to.
    cycle: Option<usize>,
}

impl Start {
    fn is_none(&self) -> bool {
        self.bases.is_empty() && self.cycle.is_none()
    }

    fn join(&mut self, other: Self) {
        for base in other.bases {
            if !self.bases.contains(&base) {
                self.bases.push(base);
            }
        }
        self.moved |= other.moved;
        self.cycle = match (self.cycle, other.cycle) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
    }
}

struct Walk<'a> {
    function: &'a Function,
    sp: VarId,
    /// The joins being read.
    open: Vec<ValueId>,
    /// A frame address went through a join.
    joins: bool,
    left: usize,
    /// What was found for values that lead back to no open join.
    read: BTreeMap<ValueId, Start>,
}

impl Walk<'_> {
    fn start(&mut self, id: ValueId) -> Start {
        if let Some(known) = self.read.get(&id) {
            return known.clone();
        }
        let start = self.follow(id);
        if start.cycle.is_none() {
            self.read.insert(id, start.clone());
        }
        start
    }

    fn follow(&mut self, id: ValueId) -> Start {
        if self.left == 0 {
            // Not all was read: what was found counts as moved.
            return Start {
                moved: true,
                ..Start::default()
            };
        }
        self.left -= 1;
        match &self.function.value(id).op {
            Op::LiveIn(var) if *var == self.sp => Start {
                bases: vec![0],
                ..Start::default()
            },
            Op::Bin(op @ (BinaryOp::Add | BinaryOp::Subtract), a, b) => {
                let mut start = self.start(*a);
                let subtract = *op == BinaryOp::Subtract;
                if let Op::Const(value) = self.function.value(*b).op {
                    let value = value.get() as u64 as i64;
                    let value = if subtract {
                        value.wrapping_neg()
                    } else {
                        value
                    };
                    for base in &mut start.bases {
                        *base = base.wrapping_add(value);
                    }
                    start.moved |= start.cycle.is_some() && value != 0;
                    return start;
                }
                if !subtract {
                    start.join(self.start(*b));
                }
                start.moved |= !start.is_none();
                start
            }
            Op::Phi { inputs, .. } => {
                if let Some(at) = self.open.iter().position(|&open| open == id) {
                    return Start {
                        cycle: Some(at),
                        ..Start::default()
                    };
                }
                let at = self.open.len();
                self.open.push(id);
                let start = self.choice(inputs.iter().map(|&(_, input)| input));
                self.open.truncate(at);
                Start {
                    cycle: start.cycle.filter(|&cycle| cycle < at),
                    ..start
                }
            }
            Op::Select { t, f, .. } => self.choice([*t, *f].into_iter()),
            _ => Start::default(),
        }
    }

    fn choice(&mut self, ways: impl Iterator<Item = ValueId>) -> Start {
        let mut start = Start::default();
        for way in ways {
            start.join(self.start(way));
        }
        self.joins |= !start.bases.is_empty();
        start
    }
}

/// The slots of [`IndexedFrame::apart`].
fn apart(function: &Function, facts: &Facts<'_>) -> Vec<Slot> {
    let slot = |addr: ValueId, of: ValueId| {
        Some((
            entry_stack_offset(function, addr, facts.sp)?,
            i64::from(function.value(of).bits.div_ceil(8)),
        ))
    };
    let mut slots: Vec<Slot> = function.forwarded_slots.clone();
    slots.extend(function.parked_in.iter().map(|&(_, at, size)| (at, size)));
    for (id, value) in function.values.iter().enumerate() {
        let id = id as ValueId;
        let (found, parked) = match value.op {
            Op::Load { addr, .. } => (slot(addr, id), false),
            Op::Store { addr, v, .. } => (slot(addr, v), function.parked_stores.contains(&id)),
            _ => continue,
        };
        slots.extend(found.filter(|&(at, size)| {
            parked
                || at >= 8
                    && !(facts.saves.iter())
                        .any(|&(save, bytes)| save < at + size && at < save + bytes)
        }));
    }
    slots.sort_unstable();
    slots.dedup();
    slots
}

/// A sum with the entry stack pointer, constants and at least one more term.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sum {
    /// How often the entry stack pointer is added, less how often it is
    /// subtracted: one in an address, none in the distance of two.
    bases: i64,
    constant: i64,
    /// The constant with what the index itself adds ([`index_start`]).
    start: i64,
    /// A term that is no constant is subtracted.
    subtracted: bool,
}

/// The constant part of the index `id`: what it adds itself, and the first
/// constant a join gives it, as a loop that starts it with one does.
fn index_start(function: &Function, id: ValueId) -> i64 {
    let constant = |id: ValueId| match function.value(id) {
        value @ Value {
            op: Op::Const(constant),
            ..
        } if (1..=64).contains(&value.bits) => {
            let unused = 64 - u32::from(value.bits);
            Some((constant.get() as u64 as i64) << unused >> unused)
        }
        _ => None,
    };
    let mut work = vec![(id, 1i64)];
    let mut start = 0i64;
    for _ in 0..MAX_TERMS {
        let Some((term, scale)) = work.pop() else {
            break;
        };
        if let Some(value) = constant(term) {
            start = start.wrapping_add(value.wrapping_mul(scale));
            continue;
        }
        match &function.value(term).op {
            &Op::Bin(BinaryOp::Add, a, b) => work.extend([(a, scale), (b, scale)]),
            &Op::Bin(BinaryOp::Subtract, a, b) => {
                work.extend([(a, scale), (b, scale.wrapping_neg())]);
            }
            &Op::Bin(BinaryOp::ShiftLeft, a, b) => {
                if let Some(count @ 0..64) = constant(b) {
                    work.push((a, scale << count));
                }
            }
            &Op::Bin(BinaryOp::Multiply, a, b) => {
                if let Some(factor) = constant(b) {
                    work.push((a, scale.wrapping_mul(factor)));
                }
            }
            &Op::Ext { v, .. } | &Op::Extract { lo: 0, v } => work.push((v, scale)),
            Op::Phi { inputs, .. } => {
                let mut constants = inputs.iter().filter_map(|&(_, input)| constant(input));
                if let Some(first) = constants.next() {
                    start = start.wrapping_add(first.wrapping_mul(scale));
                }
            }
            _ => {}
        }
    }
    start
}

/// `id` as such a sum. One with more than [`MAX_TERMS`] terms counts for what
/// was read of it.
fn sum(function: &Function, id: ValueId, sp: VarId) -> Option<Sum> {
    if !matches!(
        function.value(id).op,
        Op::Bin(BinaryOp::Add | BinaryOp::Subtract, ..)
    ) {
        return None;
    }
    let mut work = vec![(id, false)];
    let (mut found, mut index) = (false, false);
    let mut sum = Sum {
        bases: 0,
        constant: 0,
        start: 0,
        subtracted: false,
    };
    for _ in 0..MAX_TERMS {
        let Some((term, negative)) = work.pop() else {
            break;
        };
        match function.value(term).op {
            Op::LiveIn(var) if var == sp => {
                found |= !negative;
                sum.bases += if negative { -1 } else { 1 };
            }
            Op::Const(value) => {
                let value = value.get() as u64 as i64;
                sum.constant = if negative {
                    sum.constant.wrapping_sub(value)
                } else {
                    sum.constant.wrapping_add(value)
                };
            }
            Op::Bin(BinaryOp::Add, a, b) => work.extend([(b, negative), (a, negative)]),
            Op::Bin(BinaryOp::Subtract, a, b) => work.extend([(b, !negative), (a, negative)]),
            _ => {
                index = true;
                sum.subtracted |= negative;
                let start = index_start(function, term);
                sum.start = if negative {
                    sum.start.wrapping_sub(start)
                } else {
                    sum.start.wrapping_add(start)
                };
            }
        }
    }
    sum.start = sum.start.wrapping_add(sum.constant);
    (found && (index || !work.is_empty())).then_some(sum)
}
