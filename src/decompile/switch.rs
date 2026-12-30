//! Switch statements from recovered jump tables.
//!
//! The graph records a jump table as evidence: the table's address, the
//! bytes of every entry and the destination each entry decodes to. The
//! HIR keeps the dispatch as an indirect jump through a computed address
//! with the destinations as its inferred successors. A dispatch becomes a
//! `switch` on a selector value when two things are shown:
//!
//! * The only way into the dispatch block is the in-range arm of a guard
//!   that compares the selector with a constant, so that on entry the
//!   selector is one of `0 ..= high` (unsigned). With the reloaded-selector
//!   rule the arm may also lead to the dispatch through other blocks, when
//!   it enters a block that dominates the dispatch (`dominating_guard`).
//!   A selector the dispatch loads again must then still be read in the
//!   guard's memory state, which no store between them allows.
//! * For each of those selector values, the dispatch's target expression,
//!   evaluated with the selector set to that value and every load served
//!   from the table's recorded bytes, is the destination the evidence
//!   records for that entry, and that destination starts one of the
//!   jump's inferred successors.
//!
//! With the reloaded-selector rule (`PassSet::RELOADED_SELECTOR`), a load
//! in the target expression counts as the selector when the guard compared
//! a load of the same width from an address with the same expression, read
//! in the same memory state: no store, call or other memory effect lies
//! between the two, so they read the same bytes. Compilers emit this for
//! `switch (p->field)`: `cmp dword [rdi + 0xe8], 6; ja ...; mov eax, dword
//! [rdi + 0xe8]`.
//!
//! A reload past stores counts too when every store between the two memory
//! states is a plain store that writes none of the selector's bytes by the
//! aliasing rules the emitter folds loads with (`condense_alias`): the same
//! base at other offsets, or a slot of the function's own frame, below every
//! frame address it lets go of, against an address not computed from the
//! stack pointer. A slot of the frame below the entry stack pointer also
//! misses a selector read through the entry value of another register plus
//! a constant, which the caller computed before the frame existed. The
//! frame cases rest on an assumption, which the function's `// assumes:`
//! line states (`Switch::frame_reload`): nothing reaches a frame slot
//! through a pointer the function did not make from the frame address. Compilers emit this for a `switch (p->field)` whose
//! spills fall between the test and the dispatch.
//!
//! A dispatch without a default tests its index instead: a value masked to
//! the table's size (`masked_selector`), or one rounded up from a value that
//! a guard on every way into the dispatch bounds (`joined_selector`).
//!
//! The case labels are then exactly the values the guard admits, so the
//! switch needs no default: no other value reaches it. What the switch
//! takes for granted is what the jump table evidence does: memory at the
//! table holds the file's bytes when the jump runs. The bytes it read are
//! kept with the switch, so that evaluators can serve them as read-only
//! image memory.

use std::collections::{BTreeMap, HashMap};

use crate::ir::{BinaryOp, CallConvention};
use crate::jump_table::{JumpTableEvidence, SelectorProof};

use super::condense_alias::Aliasing;
use super::hir::{BlockId, Function, Op, Pred, Terminator, ValueId};

/// Most selector values one recovered switch covers.
pub const MAX_CASES: u64 = 1024;
/// Most operations of a target expression evaluated per selector value.
const MAX_EXPRESSION_NODES: usize = 64;
/// Most bytes one load of a table entry reads.
const MAX_LOAD_BYTES: u64 = 16;
/// Most operations of an address expression compared with another.
const MAX_SAME_NODES: usize = 32;

/// A dispatch recovered as a switch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switch {
    /// The value compared at the guard, which the switch tests.
    pub sel: ValueId,
    /// The guard block whose in-range arm is the dispatch, or (with the
    /// reloaded-selector rule) leads to it as `dominating_guard` finds.
    pub guard: BlockId,
    /// Each selector value with the block it continues in, by value.
    pub cases: Vec<(u64, BlockId)>,
    /// Table bytes the target expression read, by address.
    pub image: Vec<(u64, u8)>,
    /// The evidence takes something beyond its bytes for granted.
    pub assumed: bool,
    /// The selector the dispatch loads again is taken to be the compared
    /// one past stores to the function's own frame (see above).
    pub frame_reload: bool,
}

/// The switches of a function, by dispatch block.
pub type Switches = HashMap<BlockId, Switch>;

fn mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

/// The values of the selector's width for which the guard sends control to
/// the dispatch, as `0 ..= high`, when they are such an interval.
fn admitted(function: &Function, guard: BlockId, dispatch: BlockId) -> Option<(ValueId, u64)> {
    let Terminator::Branch { cond, then_, else_ } = &function.blocks.get(guard as usize)?.term
    else {
        return None;
    };
    if then_ == else_ {
        return None;
    }
    // Whether the dispatch is reached when the condition holds.
    let when = if *then_ == dispatch {
        true
    } else if *else_ == dispatch {
        false
    } else {
        return None;
    };
    let Op::Cmp { pred, a, b } = function.values.get(*cond as usize)?.op else {
        return None;
    };
    let constant = |id: ValueId| super::address_constants::number(function, id);
    // `x pred c`, with the constant on the right.
    let (x, c, pred) = match (constant(a), constant(b)) {
        (None, Some(c)) => (a, c, pred),
        (Some(c), None) => (
            b,
            c,
            match pred {
                Pred::Ult => Pred::Ugt,
                Pred::Ule => Pred::Uge,
                Pred::Ugt => Pred::Ult,
                Pred::Uge => Pred::Ule,
                _ => return None,
            },
        ),
        _ => return None,
    };
    let bits = function.value(x).bits;
    if bits == 0 || bits > 64 {
        return None;
    }
    let c = c & mask(bits);
    // The predicate that holds exactly where the dispatch is reached.
    let pred = if when {
        pred
    } else {
        match pred {
            Pred::Ult => Pred::Uge,
            Pred::Ule => Pred::Ugt,
            Pred::Ugt => Pred::Ule,
            Pred::Uge => Pred::Ult,
            _ => return None,
        }
    };
    let high = match pred {
        // x < c: 0 ..= c - 1, empty for c = 0.
        Pred::Ult => c.checked_sub(1)?,
        // x <= c: 0 ..= c.
        Pred::Ule => c,
        _ => return None,
    };
    Some((x, u64::try_from(high).ok()?))
}

/// The table bytes, by address, from the evidence.
fn table_bytes(evidence: &JumpTableEvidence) -> Option<HashMap<u64, u8>> {
    let mut bytes = HashMap::new();
    if let Some(remap) = &evidence.index_remap {
        if remap.bytes.len() != evidence.entries.len().checked_mul(2)?
            || evidence.entries.len() > MAX_CASES as usize
        {
            return None;
        }
        insert_bytes(&mut bytes, remap.address, &remap.bytes, true)?;
    }
    for entry in &evidence.entries {
        if entry.bytes.len() > 32 {
            return None;
        }
        insert_bytes(
            &mut bytes,
            entry.entry_address,
            &entry.bytes,
            evidence.index_remap.is_some(),
        )?;
    }
    Some(bytes)
}

fn insert_bytes(
    image: &mut HashMap<u64, u8>,
    address: u64,
    text: &str,
    reject_conflicts: bool,
) -> Option<()> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    for (index, pair) in text.as_bytes().chunks_exact(2).enumerate() {
        let byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
        let address = address.checked_add(index as u64)?;
        if image.insert(address, byte).is_some_and(|old| old != byte) && reject_conflicts {
            return None;
        }
    }
    Some(())
}

/// Evaluates a target expression with the selector fixed and loads served
/// from the table.
struct Evaluate<'a> {
    function: &'a Function,
    sel: ValueId,
    /// Values whose bits are the low bits of the selector (`narrower`).
    narrower: &'a [ValueId],
    /// The value the selector is the low bits of, when its other bits are
    /// zero (`wider`).
    wide: Option<ValueId>,
    /// A load that reads the same bytes as the selector also is it.
    reloaded: bool,
    /// Decides which stores leave the selector's bytes alone, for a load
    /// in a later memory state (`reloaded_past_stores`).
    aliasing: &'a Aliasing,
    /// A load counted as the selector past a store to the frame.
    frame_reload: bool,
    value: u128,
    table: &'a HashMap<u64, u8>,
    /// The table bytes read so far, by address.
    read: BTreeMap<u64, u8>,
    nodes: usize,
    memo: HashMap<ValueId, u128>,
}

impl Evaluate<'_> {
    fn eval(&mut self, id: ValueId) -> Option<u128> {
        if id == self.sel
            || self.wide == Some(id)
            || (self.reloaded && same_load(self.function, id, self.sel))
            || self
                .narrower
                .iter()
                .any(|&low| id == low || (self.reloaded && same_load(self.function, id, low)))
        {
            return Some(self.value & mask(self.function.value(id).bits));
        }
        if self.reloaded {
            for &earlier in std::iter::once(&self.sel).chain(self.narrower) {
                if let Some(frame) = reloaded_past_stores(self.function, self.aliasing, id, earlier)
                {
                    self.frame_reload |= frame;
                    return Some(self.value & mask(self.function.value(id).bits));
                }
            }
        }
        if let Some(&known) = self.memo.get(&id) {
            return Some(known);
        }
        self.nodes += 1;
        if self.nodes > MAX_EXPRESSION_NODES {
            return None;
        }
        let value = self.function.values.get(id as usize)?;
        let bits = value.bits;
        if bits == 0 || bits > 64 {
            return None;
        }
        let result = match &value.op {
            Op::Const(constant) => constant.get(),
            Op::Bin(op, a, b) => {
                let (a, b) = (self.eval(*a)?, self.eval(*b)?);
                match op {
                    BinaryOp::Add => a.wrapping_add(b),
                    BinaryOp::Subtract => a.wrapping_sub(b),
                    BinaryOp::Multiply => a.wrapping_mul(b),
                    BinaryOp::Xor => a ^ b,
                    BinaryOp::And => a & b,
                    BinaryOp::Or => a | b,
                    BinaryOp::ShiftLeft => {
                        if b >= u128::from(bits) {
                            0
                        } else {
                            a << b
                        }
                    }
                    BinaryOp::ShiftRight => {
                        if b >= u128::from(bits) {
                            0
                        } else {
                            a >> b
                        }
                    }
                    _ => return None,
                }
            }
            Op::Not(a) => !self.eval(*a)?,
            Op::Neg(a) => self.eval(*a)?.wrapping_neg(),
            Op::Ext { signed, v } => {
                let from = self.function.value(*v).bits;
                let operand = self.eval(*v)?;
                if *signed && from > 0 && from < 128 && (operand >> (from - 1)) & 1 == 1 {
                    operand | !mask(from)
                } else {
                    operand
                }
            }
            Op::Extract { lo, v } => self.eval(*v)?.checked_shr(u32::from(*lo))?,
            Op::Load { addr, .. } => {
                let address = u64::try_from(self.eval(*addr)?).ok()?;
                let size = u64::from(bits / 8);
                if bits % 8 != 0 || size == 0 || size > MAX_LOAD_BYTES {
                    return None;
                }
                let mut loaded = 0u128;
                for index in 0..size {
                    let at = address.checked_add(index)?;
                    let byte = *self.table.get(&at)?;
                    self.read.insert(at, byte);
                    loaded |= u128::from(byte) << (8 * index);
                }
                loaded
            }
            _ => return None,
        };
        let result = result & mask(bits);
        self.memo.insert(id, result);
        Some(result)
    }
}

/// Whether `a` and `b` are loads of one width, in one memory state, from
/// addresses with the same expression.
fn same_load(function: &Function, a: ValueId, b: ValueId) -> bool {
    let (Some(left), Some(right)) = (
        function.values.get(a as usize),
        function.values.get(b as usize),
    ) else {
        return false;
    };
    match (&left.op, &right.op) {
        (
            Op::Load {
                mem: left_mem,
                addr: left_addr,
            },
            Op::Load {
                mem: right_mem,
                addr: right_addr,
            },
        ) => {
            left.bits == right.bits
                && left_mem == right_mem
                && same_expression(function, *left_addr, *right_addr, &mut 0)
        }
        _ => false,
    }
}

/// Most memory states `reloaded_past_stores` follows back.
const MAX_STORES_PAST: usize = 64;

/// Whether the load `later` reads the bytes the load `earlier` read: one
/// width, an address with the same expression, and between the two
/// memory states only plain stores `aliasing` shows write none of those
/// bytes (`Aliasing::store_misses_load`), through joins whose every input
/// leads back that way. `Some(true)` when one of the stores is to the
/// function's own frame, which rests on an assumption.
fn reloaded_past_stores(
    function: &Function,
    aliasing: &Aliasing,
    later: ValueId,
    earlier: ValueId,
) -> Option<bool> {
    let (Some(left), Some(right)) = (
        function.values.get(later as usize),
        function.values.get(earlier as usize),
    ) else {
        return None;
    };
    let (
        Op::Load {
            mem: later_mem,
            addr: later_addr,
        },
        Op::Load {
            mem: earlier_mem,
            addr: earlier_addr,
        },
    ) = (&left.op, &right.op)
    else {
        return None;
    };
    if left.bits != right.bits
        || later_mem == earlier_mem
        || !same_expression(function, *later_addr, *earlier_addr, &mut 0)
    {
        return None;
    }
    let mut frame = false;
    let mut work = vec![*later_mem];
    let mut seen = vec![*later_mem];
    while let Some(mem) = work.pop() {
        if mem == *earlier_mem {
            continue;
        }
        if seen.len() > MAX_STORES_PAST {
            return None;
        }
        let next: Vec<ValueId> = match &function.values.get(mem as usize)?.op {
            Op::Store { mem_in, .. } if aliasing.store_misses_load(function, mem, earlier) => {
                frame |= aliasing.private_stack_access(function, mem);
                vec![*mem_in]
            }
            Op::Store { mem_in, .. }
                if aliasing.frame_store_misses_entry_load(function, mem, earlier) =>
            {
                frame = true;
                vec![*mem_in]
            }
            Op::Phi { inputs, .. } => inputs.iter().map(|&(_, input)| input).collect(),
            _ => return None,
        };
        for input in next {
            if !seen.contains(&input) {
                seen.push(input);
                work.push(input);
            }
        }
    }
    Some(frame)
}

/// Whether two values compute the same thing from the same inputs: equal
/// constants, one entry value, or one operation on operands that are.
fn same_expression(function: &Function, a: ValueId, b: ValueId, nodes: &mut usize) -> bool {
    if a == b {
        return true;
    }
    *nodes += 1;
    if *nodes > MAX_SAME_NODES {
        return false;
    }
    let (Some(left), Some(right)) = (
        function.values.get(a as usize),
        function.values.get(b as usize),
    ) else {
        return false;
    };
    if left.bits != right.bits {
        return false;
    }
    match (&left.op, &right.op) {
        (Op::Const(x), Op::Const(y)) => x == y && left.address == right.address,
        (Op::LiveIn(x), Op::LiveIn(y)) => x == y,
        (Op::Bin(op, x1, y1), Op::Bin(other, x2, y2)) => {
            op == other
                && same_expression(function, *x1, *x2, nodes)
                && same_expression(function, *y1, *y2, nodes)
        }
        (
            Op::Ext { signed, v: x },
            Op::Ext {
                signed: other,
                v: y,
            },
        ) => signed == other && same_expression(function, *x, *y, nodes),
        (Op::Extract { lo, v: x }, Op::Extract { lo: other, v: y }) => {
            lo == other && same_expression(function, *x, *y, nodes)
        }
        (Op::SlotAddr(x), Op::SlotAddr(y)) => x == y,
        _ => false,
    }
}

/// Why a dispatch with jump table evidence is not a switch: the first
/// condition of the rule above that it does not meet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// No jump table evidence is recorded for the jump.
    NoEvidence,
    /// The evidence names no out-of-range destination, so no guard of the
    /// selector was found.
    NoGuard,
    /// The dispatch is entered from more than one block.
    Predecessors(usize),
    /// The dispatch's predecessor does not branch on an unsigned compare
    /// of a value with a constant, with the dispatch on one arm.
    Compare,
    /// The guard admits more values than one switch covers.
    TooManyCases,
    /// The guard admits other values than the table has rows for.
    Bound,
    /// The table bytes recorded with the evidence cannot be read.
    Table,
    /// For some admitted value the target expression does not evaluate
    /// to the destination the table records.
    Destination,
}

impl Refusal {
    /// The reason, as a clause after "not a switch:".
    pub fn reason(self) -> String {
        match self {
            Self::NoEvidence => "no jump table evidence".into(),
            Self::NoGuard => "no guard of the index was found".into(),
            Self::Predecessors(count) => format!("the dispatch is entered from {count} blocks"),
            Self::Compare => {
                "the block before the dispatch does not compare the index with a constant".into()
            }
            Self::TooManyCases => format!("the guard admits more than {MAX_CASES} values"),
            Self::Bound => "the guard's bound differs from the table's rows".into(),
            Self::Table => "the table bytes cannot be read".into(),
            Self::Destination => {
                "the target computed for some index is not the table's destination".into()
            }
        }
    }
}

/// Most values `narrower` follows down from a selector.
const MAX_NARROWER: usize = 4;

/// Values no wider than the selector whose bits are its low bits, with the
/// reloaded-selector rule: what an extension of the selector extends, and
/// what an extension truncated to the selector's width extends when it is
/// no wider (`movsxd rax, dword [p]; cmp eax, 7` compares the loaded dword
/// itself, whatever form the lifter gave the sign extension). The target expression may index the table with an extension
/// of such a value, which the selector's value then gives exactly.
fn narrower(function: &Function, sel: ValueId, reloaded: bool) -> Vec<ValueId> {
    let mut found = Vec::new();
    if !reloaded {
        return found;
    }
    let bits = function.value(sel).bits;
    // What an extension, or the lifter's `(zext(x) ^ 2^(n-1)) - 2^(n-1)`
    // form of a sign extension (`readable_text::sign_extension`), extends,
    // when that is the whole value extended.
    let extended = |id: ValueId| match &function.value(id).op {
        Op::Ext { v, .. } => Some(*v),
        _ => super::readable_text::sign_extension(function, id, |_| false)
            .filter(|&(x, from)| function.value(x).bits == from)
            .map(|(x, _)| x),
    };
    let mut at = sel;
    while found.len() < MAX_NARROWER {
        let next = match &function.value(at).op {
            Op::Extract { lo: 0, v } => match extended(*v) {
                Some(inner) if function.value(inner).bits <= bits => inner,
                _ => break,
            },
            _ => match extended(at) {
                Some(inner) => inner,
                None => break,
            },
        };
        if function.value(next).bits == 0 || function.value(next).bits > bits {
            break;
        }
        found.push(next);
        at = next;
    }
    found
}

/// Most values `upper_zero` looks at.
const MAX_UPPER_ZERO: usize = 32;

/// The value a selector is the low bits of (`Extract` at bit 0) when every
/// bit above the selector's is zero on every path, so the value is the
/// selector itself: a join of zero-extended values shifted right, say,
/// which the dispatch indexes the table with while the guard compares its
/// low half.
fn wider(function: &Function, sel: ValueId) -> Option<ValueId> {
    let Op::Extract { lo: 0, v } = function.value(sel).op else {
        return None;
    };
    let bits = function.value(sel).bits;
    let mut known = Vec::new();
    upper_zero(function, v, bits, &mut known).then_some(v)
}

/// Whether `id` is below `2^bits` on every path: a narrower value, a
/// constant below it, a zero extension of a value no wider, a right shift
/// by a constant of a value below `2^(bits + shift)`, an AND with such a
/// value, or a join of such values. A join met again while its inputs are
/// looked at adds no value of its own. `known` holds what was looked at,
/// with the answer once it is known.
fn upper_zero(
    function: &Function,
    id: ValueId,
    bits: u16,
    known: &mut Vec<(ValueId, u16, Option<bool>)>,
) -> bool {
    let value = function.value(id);
    if value.bits <= bits {
        return true;
    }
    if let Some(&(_, _, answer)) = known
        .iter()
        .find(|&&(at, wide, _)| at == id && wide == bits)
    {
        return answer.unwrap_or(matches!(value.op, Op::Phi { .. }));
    }
    if known.len() >= MAX_UPPER_ZERO {
        return false;
    }
    let slot = known.len();
    known.push((id, bits, None));
    let constant = |id: ValueId| super::address_constants::number(function, id);
    let answer = match &value.op {
        Op::Const(_) => constant(id).is_some_and(|constant| constant < (1u128 << bits)),
        Op::Ext { signed: false, v } => function.value(*v).bits <= bits,
        Op::Bin(BinaryOp::ShiftRight, x, by) => constant(*by)
            .and_then(|by| u16::try_from(by).ok())
            .and_then(|by| bits.checked_add(by))
            .is_some_and(|wider| upper_zero(function, *x, wider, known)),
        Op::Bin(BinaryOp::And, x, y) => {
            upper_zero(function, *x, bits, known) || upper_zero(function, *y, bits, known)
        }
        Op::Phi { inputs, .. } => inputs
            .iter()
            .all(|&(_, input)| upper_zero(function, input, bits, known)),
        _ => false,
    };
    // A join that turned out unbounded may have been taken as bounded by
    // an input that leads back to it: the answers given since are not
    // kept.
    if !answer {
        known.truncate(slot + 1);
    }
    known[slot].2 = Some(answer);
    answer
}

/// Blocks of the dominator chain above a dispatch searched for a guard.
const MAX_GUARD_WALK: usize = 64;
/// Work given to the dominators of a function searched for a guard.
const GUARD_DOMINATOR_STEPS: u64 = 1 << 20;

/// A guard farther up than the dispatch's predecessor: the nearest block
/// on the dispatch's dominator chain that is entered only from the
/// in-range arm of a guard (`admitted`), with that guard and what it
/// admits. Every path into the dispatch passes that arm last before it
/// reaches the dispatch, and the selector is one value, so on entry to
/// the dispatch it is one of the values the guard admitted, however many
/// blocks enter the dispatch.
fn dominating_guard(function: &Function, dispatch: BlockId) -> Option<(BlockId, ValueId, u64)> {
    let succs: Vec<Vec<u32>> = function.blocks.iter().map(|b| b.succs.clone()).collect();
    let preds: Vec<Vec<u32>> = function.blocks.iter().map(|b| b.preds.clone()).collect();
    let mut budget = super::limits::Budget::new(GUARD_DOMINATOR_STEPS);
    let dom = super::dom::dominators(&succs, &preds, 0, &mut budget).ok()?;
    let mut entered = dispatch;
    for _ in 0..MAX_GUARD_WALK {
        let up = *dom.idom.get(entered as usize)?;
        if up == super::dom::NONE || up == entered {
            return None;
        }
        entered = up;
        if let &[guard] = function.blocks[entered as usize].preds.as_slice()
            && guard != entered
            && let Some((sel, high)) = admitted(function, guard, entered)
        {
            return Some((guard, sel, high));
        }
    }
    None
}

/// The value `x & (n - 1)` the target expression of a dispatch with `n`
/// rows and no guard indexes its table with: the one AND with that constant
/// among the values the address is computed from (not through memory).
fn masked_selector(function: &Function, target: ValueId, rows: u64) -> Option<ValueId> {
    let mask = rows.checked_sub(1)?;
    let constant = |id: ValueId| match function.values.get(id as usize)?.op {
        Op::Const(constant) => Some(constant.get() == u128::from(mask)),
        _ => None,
    };
    found_once(function, target, |id| match function.value(id).op {
        Op::Bin(BinaryOp::And, a, b) => {
            (constant(a) == Some(true) || constant(b) == Some(true)).then_some(id)
        }
        _ => None,
    })
}

/// What `wanted` finds among the values an address is computed from, not
/// through what it finds. None when it finds two different things.
fn found_once<T: PartialEq>(
    function: &Function,
    target: ValueId,
    wanted: impl Fn(ValueId) -> Option<T>,
) -> Option<T> {
    let mut found = None;
    let mut work = vec![target];
    let mut seen = 0;
    while let Some(id) = work.pop() {
        seen += 1;
        if seen > MAX_EXPRESSION_NODES {
            return None;
        }
        let value = function.values.get(id as usize)?;
        if let Some(this) = wanted(id) {
            if found.as_ref().is_some_and(|known| *known != this) {
                return None;
            }
            found = Some(this);
            continue;
        }
        match &value.op {
            Op::Bin(_, a, b) => work.extend([*a, *b]),
            Op::Not(v) | Op::Neg(v) | Op::Ext { v, .. } | Op::Extract { v, .. } => work.push(*v),
            Op::Load { addr, .. } => work.push(*addr),
            _ => {}
        }
    }
    found
}

/// The index `((x + addend) & mask) >> shift` of a dispatch block that
/// several guards lead to: each block in front of it compares the `x` it
/// brings and lets in none above the recorded bound.
fn joined_selector(
    function: &Function,
    dispatch: BlockId,
    target: ValueId,
    evidence: &JumpTableEvidence,
) -> Option<ValueId> {
    let Some(SelectorProof::JoinedUnsigned {
        input_upper_bound,
        addend,
        mask,
        shift,
        ..
    }) = &evidence.selector_proof
    else {
        return None;
    };
    let last = (input_upper_bound.checked_add(*addend)? & mask).checked_shr((*shift).into())?;
    if last.checked_add(1)? != evidence.entries.len() as u64 {
        return None;
    }
    let by = |id: ValueId, number: u64| {
        super::address_constants::number(function, id) == Some(u128::from(number))
    };
    let source = |id: ValueId| {
        let op = |id: ValueId| function.values.get(id as usize).map(|value| &value.op);
        let Op::Bin(BinaryOp::ShiftRight, rounded, by_shift) = *op(id)? else {
            return None;
        };
        let Op::Bin(BinaryOp::And, sum, by_mask) = *op(rounded)? else {
            return None;
        };
        let Op::Bin(BinaryOp::Add, x, by_addend) = *op(sum)? else {
            return None;
        };
        (function.value(id).bits == 64
            && by(by_shift, (*shift).into())
            && by(by_mask, *mask)
            && by(by_addend, *addend))
        .then_some(x)
    };
    let (index, x) = found_once(function, target, |id| source(id).map(|x| (id, x)))?;
    let inputs = match &function.value(x).op {
        Op::Phi { inputs, .. } if function.blocks[dispatch as usize].phis.contains(&x) => {
            Some(inputs)
        }
        _ => None,
    };
    let preds = &function.blocks[dispatch as usize].preds;
    let bounded = preds.iter().all(|&pred| {
        let brought = match inputs {
            Some(inputs) => inputs
                .iter()
                .find(|(block, _)| *block == pred)
                .map(|&(_, value)| value),
            None => Some(x),
        };
        pred != dispatch
            && admitted(function, pred, dispatch)
                .is_some_and(|(sel, high)| brought == Some(sel) && high <= *input_upper_bound)
    });
    (bounded && !preds.is_empty()).then_some(index)
}

/// The switch of a dispatch whose table index is bounded by a mask
/// (`switch (x & 7)`), or by a guard on each way in: no default, a case for
/// every value the index can take, each evaluated to its row's destination.
fn masked(
    function: &Function,
    dispatch: BlockId,
    evidence: &JumpTableEvidence,
    aliasing: &Aliasing,
) -> Result<Switch, Refusal> {
    if !evidence.encoding.starts_with("x86_64_") || evidence.index_remap.is_some() {
        return Err(Refusal::NoGuard);
    }
    let block = function
        .blocks
        .get(dispatch as usize)
        .ok_or(Refusal::NoEvidence)?;
    let Terminator::IndirectJump {
        target, targets, ..
    } = &block.term
    else {
        return Err(Refusal::NoEvidence);
    };
    let rows = evidence.entries.len() as u64;
    if rows > MAX_CASES {
        return Err(Refusal::TooManyCases);
    }
    let sel = match &evidence.selector_proof {
        None => masked_selector(function, *target, rows),
        Some(_) => joined_selector(function, dispatch, *target, evidence),
    }
    .ok_or(Refusal::NoGuard)?;
    let destination: HashMap<u64, u64> = evidence
        .entries
        .iter()
        .map(|entry| (u64::from(entry.index), entry.target_address))
        .collect();
    let table = table_bytes(evidence).ok_or(Refusal::Table)?;
    let mut read = BTreeMap::new();
    let mut cases = Vec::new();
    for value in 0..rows {
        let expected = *destination.get(&value).ok_or(Refusal::Bound)?;
        let mut evaluate = Evaluate {
            function,
            sel,
            narrower: &[],
            wide: None,
            reloaded: false,
            aliasing,
            frame_reload: false,
            value: u128::from(value),
            table: &table,
            read: std::mem::take(&mut read),
            nodes: 0,
            memo: HashMap::new(),
        };
        let address = evaluate.eval(*target).ok_or(Refusal::Destination)?;
        read = evaluate.read;
        if address != u128::from(expected) {
            return Err(Refusal::Destination);
        }
        let next = targets
            .iter()
            .copied()
            .find(|&next| function.blocks[next as usize].start == expected)
            .ok_or(Refusal::Destination)?;
        cases.push((value, next));
    }
    Ok(Switch {
        sel,
        // No guard: the dispatch stands for itself.
        guard: dispatch,
        cases,
        image: read.into_iter().collect(),
        assumed: evidence.assumes_beyond(true),
        frame_reload: false,
    })
}

/// The switch of one dispatch block, if it is shown as described above.
fn recover_one(
    function: &Function,
    dispatch: BlockId,
    evidence: &JumpTableEvidence,
    reloaded: bool,
    aliasing: &Aliasing,
) -> Result<Switch, Refusal> {
    if evidence.default_address.is_none() {
        return masked(function, dispatch, evidence, aliasing);
    }
    let block = function
        .blocks
        .get(dispatch as usize)
        .ok_or(Refusal::NoEvidence)?;
    let Terminator::IndirectJump {
        target, targets, ..
    } = &block.term
    else {
        return Err(Refusal::NoEvidence);
    };
    let direct = match block.preds.as_slice() {
        &[guard] if guard != dispatch => {
            admitted(function, guard, dispatch).map(|(sel, high)| (guard, sel, high))
        }
        _ => None,
    };
    let (guard, sel, high) = match direct {
        Some(found) => found,
        None => reloaded
            .then(|| dominating_guard(function, dispatch))
            .flatten()
            .ok_or(match block.preds.len() {
                1 => Refusal::Compare,
                count => Refusal::Predecessors(count),
            })?,
    };
    if high >= MAX_CASES {
        return Err(Refusal::TooManyCases);
    }
    let rounded = match &evidence.selector_proof {
        Some(SelectorProof::RoundedUnsigned {
            input_upper_bound,
            addend,
            mask,
            shift,
            ..
        }) => {
            if *input_upper_bound != high {
                return Err(Refusal::Bound);
            }
            Some((*addend, *mask, u32::from(*shift)))
        }
        _ if high.checked_add(1).ok_or(Refusal::Bound)? > evidence.entries.len() as u64 => {
            return Err(Refusal::Bound);
        }
        _ => None,
    };
    let destination: HashMap<u64, u64> = evidence
        .entries
        .iter()
        .map(|entry| (u64::from(entry.index), entry.target_address))
        .collect();
    let table = table_bytes(evidence).ok_or(Refusal::Table)?;
    let narrower = narrower(function, sel, reloaded);
    let wide = wider(function, sel);
    let mut read = BTreeMap::new();
    let mut frame_reload = false;
    let mut cases = Vec::new();
    for value in 0..=high {
        let row = match rounded {
            Some((addend, mask, shift)) => (value.checked_add(addend).ok_or(Refusal::Bound)?
                & mask)
                .checked_shr(shift)
                .ok_or(Refusal::Bound)?,
            None => value,
        };
        let expected = *destination.get(&row).ok_or(Refusal::Bound)?;
        let mut evaluate = Evaluate {
            function,
            sel,
            narrower: &narrower,
            wide,
            reloaded,
            aliasing,
            frame_reload: false,
            value: u128::from(value),
            table: &table,
            read: std::mem::take(&mut read),
            nodes: 0,
            memo: HashMap::new(),
        };
        let address = evaluate.eval(*target).ok_or(Refusal::Destination)?;
        read = evaluate.read;
        frame_reload |= evaluate.frame_reload;
        if address != u128::from(expected) {
            return Err(Refusal::Destination);
        }
        let next = targets
            .iter()
            .copied()
            .find(|&next| function.blocks[next as usize].start == expected)
            .ok_or(Refusal::Destination)?;
        cases.push((value, next));
    }
    Ok(Switch {
        sel,
        guard,
        cases,
        image: read.into_iter().collect(),
        // Every case was evaluated from the compared value itself, or from
        // a load of the same bytes in the same memory state or past stores
        // that miss them, so a reloaded selector is shown; a register kept
        // across a call is assumed of every call the text shows.
        assumed: evidence.assumes_beyond(true),
        frame_reload,
    })
}

/// The switches of a function from the jump tables of its graph.
/// `reloaded` admits a selector the dispatch loads again (see above).
pub fn recover(
    function: &Function,
    jump_tables: &[(u64, JumpTableEvidence)],
    reloaded: bool,
    convention: Option<CallConvention>,
) -> Switches {
    recover_with_refusals(function, jump_tables, reloaded, convention).0
}

/// As `recover`, with the reason each other indirect jump that has
/// inferred destinations is not a switch, by block.
pub fn recover_with_refusals(
    function: &Function,
    jump_tables: &[(u64, JumpTableEvidence)],
    reloaded: bool,
    convention: Option<CallConvention>,
) -> (Switches, HashMap<BlockId, Refusal>) {
    let mut switches = Switches::new();
    let mut aliasing = None;
    let mut refusals = HashMap::new();
    for (index, block) in function.blocks.iter().enumerate() {
        if !matches!(&block.term, Terminator::IndirectJump { targets, .. } if !targets.is_empty())
            || block.insn_count == 0
        {
            continue;
        }
        let last = block.first_insn + block.insn_count - 1;
        let evidence = function
            .insns
            .get(last as usize)
            .map(|insn| insn.address)
            .and_then(|address| jump_tables.iter().find(|(jump, _)| *jump == address));
        let Some((_, evidence)) = evidence else {
            refusals.insert(index as BlockId, Refusal::NoEvidence);
            continue;
        };
        let aliasing = aliasing.get_or_insert_with(|| Aliasing::new(function, convention));
        match recover_one(function, index as BlockId, evidence, reloaded, aliasing) {
            Ok(switch) => {
                switches.insert(index as BlockId, switch);
            }
            Err(refusal) => {
                refusals.insert(index as BlockId, refusal);
            }
        }
    }
    for (&dispatch, switch) in &mut switches {
        unbias(function, dispatch, switch);
    }
    (switches, refusals)
}

/// Name the value a switch tests before the compiler moved its lowest case
/// to row 0: `switch (x) { case 5: .. case 9: }` compiles to `sub x, 5; cmp
/// x, 4`, and `x - 5` is row `r` exactly where `x` is `r + 5`, modulo the
/// width. Only where nothing but the guard and the table lookup reads the
/// difference; one the function computes with is a value of its own.
fn unbias(function: &Function, dispatch: BlockId, switch: &mut Switch) {
    let value = function.value(switch.sel);
    let constant = |id: ValueId| super::address_constants::number(function, id);
    // `x + c` and `x - c` with a constant `c`, as `x` and what makes a row the
    // value of `x`.
    let moved = |op: &Op| match *op {
        Op::Bin(BinaryOp::Subtract, x, by) => Some((x, constant(by)?)),
        Op::Bin(BinaryOp::Add, x, by) => Some((x, constant(by)?.wrapping_neg())),
        _ => None,
    };
    let found = match value.op {
        // `lea eax, [rbx - 5]`: the low half of the sum in 64 bits is the sum
        // of the low halves.
        Op::Extract { lo: 0, v } => {
            moved(&function.value(v).op).and_then(|(wide, bias)| match function.value(wide).op {
                Op::Ext { v: x, .. } => Some((x, bias)),
                _ => None,
            })
        }
        _ => moved(&value.op),
    };
    let Some((origin, bias)) = found else {
        return;
    };
    if function.value(origin).bits != value.bits
        || constant(origin).is_some()
        || !read_for_dispatch_only(function, dispatch, switch)
    {
        return;
    }
    let mut cases = Vec::with_capacity(switch.cases.len());
    for &(row, target) in &switch.cases {
        let label = u128::from(row).wrapping_add(bias) & mask(value.bits);
        let Ok(label) = u64::try_from(label) else {
            return;
        };
        cases.push((label, target));
    }
    cases.sort_unstable();
    switch.sel = origin;
    switch.cases = cases;
}

/// Whether every read of the selector is part of the guard's test or of the
/// target the dispatch computes.
fn read_for_dispatch_only(function: &Function, dispatch: BlockId, switch: &Switch) -> bool {
    let mut work = Vec::new();
    if let Terminator::IndirectJump { target, .. } = &function.blocks[dispatch as usize].term {
        work.push(*target);
    }
    if let Terminator::Branch { cond, .. } = &function.blocks[switch.guard as usize].term {
        work.push(*cond);
    }
    let mut seen: Vec<ValueId> = Vec::new();
    let mut reads = 0u32;
    while let Some(id) = work.pop() {
        if id == switch.sel || seen.contains(&id) {
            continue;
        }
        if seen.len() > MAX_EXPRESSION_NODES {
            return false;
        }
        seen.push(id);
        let op = &function.value(id).op;
        if matches!(op, Op::Phi { .. } | Op::Call(_) | Op::Store { .. }) {
            continue;
        }
        op.for_each_operand(|operand| {
            reads += u32::from(operand == switch.sel);
            if function.value(operand).class != super::hir::Class::Mem {
                work.push(operand);
            }
        });
    }
    reads == function.value(switch.sel).uses
}

#[cfg(test)]
#[path = "switch_tests.rs"]
pub(crate) mod tests;
