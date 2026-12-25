//! x86 atomic read-modify-writes printed as atomic operations.
//!
//! A LOCK-prefixed instruction and an XCHG with memory read and write
//! their memory operand as one indivisible step. The IR lifts each as the
//! load and store it performs in one thread, which is what the text runs
//! and checks; this pass finds the store of each such instruction and the
//! load whose value it updates, and the text prints the pair as what the
//! image's compiler turns into that instruction. In an ELF image that is
//! the GNU C builtin: `__atomic_fetch_add(p, x, __ATOMIC_SEQ_CST)` for
//! LOCK ADD or XADD (likewise SUB, AND, OR and XOR), `__atomic_exchange_n`
//! for XCHG and `__atomic_store_n` where nothing reads the old value, and
//! `__sync_val_compare_and_swap(p, expected, new)` for LOCK CMPXCHG. In a
//! PE image it is the Microsoft x64 intrinsic of the operand's width:
//! `_InterlockedExchangeAdd{8,16,,64}(p, x)` (of `-x` for a subtraction),
//! `_InterlockedAnd`, `_InterlockedOr`, `_InterlockedXor`,
//! `_InterlockedExchange` and `_InterlockedCompareExchange(p, new,
//! expected)`, with `p` cast to the intrinsic's pointer type
//! (`(long volatile *)&p[1]`), since C++ converts no other pointer to it.
//! Each returns the old value: the load is the operation's
//! result. Where anything besides the operation reads that value or one
//! computed from it (the new value, the flags of the result), the result
//! is assigned to a variable and those readers compute from it
//! (`v1 = __atomic_fetch_add(p, n, ...); v2 = v1 + n;`): the destination
//! is never read again for them. A LOCK OR or ADD of zero at the stack pointer is the full
//! barrier compilers emit for a sequentially consistent fence, and prints
//! as `__atomic_thread_fence(__ATOMIC_SEQ_CST)` or `__faststorefence()`.
//! Every x86 locked operation is sequentially consistent.
//!
//! An operation that writes back what it read (OR of zero) or whose operand
//! is the instruction's own (NOT) prints with that constant. Nothing leaves
//! an operation out: not a later store of the same bytes, not the frame it
//! may lie in. One this pass has no form for is still in the text as its
//! load and store, and the function is partial (`unshown`).
//!
//! Plain loads and stores stay plain: an aligned x86 load or store is
//! atomic whatever the source said, so nothing in a MOV tells.

use serde::{Deserialize, Serialize};

use crate::ir::{BinaryOp, Effect, FunctionIr, InstructionIr, Location, Value as IrValue};
use crate::ssa::Variable;

use super::hir::{Class, Fate, Function, Op, Pred, ValueId};

/// The operation an atomic store prints as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rmw {
    Add,
    Sub,
    And,
    Or,
    Xor,
    /// The old value replaced by the operand.
    Exchange,
    /// The operand stored where it equals `expected`.
    CompareExchange,
    /// The old value stored back at the stack pointer: a full barrier.
    Fence,
}

impl Rmw {
    /// The builtin's name: GNU C's, or with `msvc` the Microsoft x64
    /// intrinsic for an operand of `bits`. A GNU exchange whose old value
    /// nothing reads is a store.
    pub fn builtin(self, old_read: bool, msvc: bool, bits: u16) -> String {
        if msvc {
            let width = match bits {
                8 => "8",
                16 => "16",
                64 => "64",
                _ => "",
            };
            let name = match self {
                Self::Add | Self::Sub => "_InterlockedExchangeAdd",
                Self::And => "_InterlockedAnd",
                Self::Or => "_InterlockedOr",
                Self::Xor => "_InterlockedXor",
                Self::Exchange => "_InterlockedExchange",
                Self::CompareExchange => "_InterlockedCompareExchange",
                Self::Fence => return "__faststorefence".to_owned(),
            };
            return format!("{name}{width}");
        }
        match self {
            Self::Add => "__atomic_fetch_add",
            Self::Sub => "__atomic_fetch_sub",
            Self::And => "__atomic_fetch_and",
            Self::Or => "__atomic_fetch_or",
            Self::Xor => "__atomic_fetch_xor",
            Self::Exchange if old_read => "__atomic_exchange_n",
            Self::Exchange => "__atomic_store_n",
            Self::CompareExchange => "__sync_val_compare_and_swap",
            Self::Fence => "__atomic_thread_fence",
        }
        .to_owned()
    }
}

/// The pointer type a Microsoft x64 intrinsic takes for an operand of
/// `bits`: `char`, `short`, `long` (32 bits there) or `__int64`, which is
/// `long long`.
pub fn msvc_pointer(bits: u16) -> Option<&'static str> {
    match bits {
        8 => Some("char volatile *"),
        16 => Some("short volatile *"),
        32 => Some("long volatile *"),
        64 => Some("long long volatile *"),
        _ => None,
    }
}

/// An atomic store and what the text prints it from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Form {
    pub store: ValueId,
    pub rmw: Rmw,
    /// The load of the old value, read in the same instruction.
    pub old: Option<ValueId>,
    /// The second operand: the addend, mask, new value or replacement.
    pub operand: Option<ValueId>,
    /// The second operand where no value holds it: zero for an operation
    /// that writes back what it read, all ones for NOT.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub literal: Option<i8>,
    /// The value CMPXCHG compares the old value with.
    pub expected: Option<ValueId>,
    /// The values between the old value and the stored one, in the order
    /// they are computed: what the store runs besides its printed
    /// operands.
    pub chain: Vec<ValueId>,
}

/// Whether a lifted instruction is an atomic read-modify-write: LOCK
/// (`Effect::X86Lock`), or an exchange of a register with memory, whose
/// two writes each read the other's location.
pub fn read_modify_write(instruction: &InstructionIr) -> bool {
    if instruction.effects.contains(&Effect::X86Lock) {
        return true;
    }
    exchanges(&instruction.effects)
}

/// Whether the effects are those of an exchange of a register with memory.
fn exchanges(effects: &[Effect]) -> bool {
    let effects = match effects {
        [Effect::X86Lock, rest @ ..] => rest,
        effects => effects,
    };
    let [
        Effect::Write {
            destination: first,
            value: IrValue::Read {
                location: second_read,
            },
            ..
        },
        Effect::Write {
            destination: second,
            value: IrValue::Read {
                location: first_read,
            },
            ..
        },
    ] = effects
    else {
        return false;
    };
    let memory = |location: &Location| matches!(location, Location::Memory { .. });
    first == first_read.as_ref()
        && second == second_read.as_ref()
        && memory(first) != memory(second)
}

/// Record the atomic stores the text prints as atomic operations. Where
/// the old value is the operation's result, the statements between its
/// load and the store are ordered so that the operation is one statement:
/// what does not read the old value before the load, what the store
/// computes from it between, and its other readers after the store.
pub fn mark(function: &mut Function, ir: &FunctionIr) {
    function.atomics.clear();
    if !function.insns.iter().any(|insn| insn.atomic) {
        return;
    }
    let mut copies = std::collections::HashMap::new();
    for block in 0..function.blocks.len() {
        let body = function.blocks[block].body.clone();
        for &store in &body {
            let Some(mut form) = form(function, ir, store) else {
                continue;
            };
            if let Some(old) = form.old {
                let Some((order, chain)) =
                    one_statement(function, &function.blocks[block].body, &form, old)
                else {
                    continue;
                };
                function.blocks[block].body = order;
                form.chain = chain;
                let bits = function.value(old).bits;
                copies.extend(
                    (form.chain.iter())
                        .filter(|&&id| function.value(id).bits == bits)
                        .filter(|&&id| copied(function, id, bits) == old)
                        .map(|&id| (id, old)),
                );
            }
            function.atomics.push(form);
        }
    }
    if copies.is_empty() {
        return;
    }
    // The old value taken back out of the register it went to is the old
    // value.
    let target = |id: ValueId| copies.get(&id).copied().unwrap_or(id);
    for value in &mut function.values {
        value.op.map_operands(target);
    }
    for block in &mut function.blocks {
        block.term.map_operands(target);
    }
    for form in &mut function.atomics {
        form.chain.retain(|id| !copies.contains_key(id));
    }
    function.recount();
}

/// Whether an instruction that updates memory as one step made `id`.
pub(super) fn made(function: &Function, id: ValueId) -> bool {
    let origin = function.value(id).origin;
    function.origins.members(origin).iter().any(|&insn| {
        let insn = function.insns.get(insn as usize);
        insn.is_some_and(|insn| insn.atomic)
    })
}

/// The atomic instructions the text prints no operation for: neither quiet
/// nor hidden nor shown as a plain load and store may one pass as shown.
/// `printed` holds the stores whose operation the text has.
pub(super) fn unshown(function: &Function, printed: &[ValueId]) -> Vec<u32> {
    let mut left: Vec<u32> = (0_u32..)
        .zip(&function.insns)
        .filter(|(_, insn)| {
            insn.atomic
                && !matches!(
                    insn.fate,
                    Fate::Unreachable
                        | Fate::Eliminated {
                            reason: super::hir::Elimination::NeverExecuted
                        }
                )
        })
        .map(|(index, _)| index)
        .collect();
    if !left.is_empty() {
        for &store in printed {
            let members = function.origins.members(function.value(store).origin);
            left.retain(|index| !members.contains(index));
        }
    }
    left
}

/// The values the atomic instructions of a function compute from what they
/// read and store there, and the comparison that decides a CMPXCHG. The
/// simplifier leaves them as the instruction states them: `(old + n) + 5`
/// for an addend `n + 5` no longer shows what the operation adds.
pub(super) fn updates(function: &Function) -> std::collections::HashSet<ValueId> {
    let mut found = std::collections::HashSet::new();
    if !function.insns.iter().any(|insn| insn.atomic) {
        return found;
    }
    for &store in function.blocks.iter().flat_map(|block| &block.body) {
        let Op::Store { v, .. } = function.value(store).op else {
            continue;
        };
        if !made(function, store) || !made(function, v) {
            continue;
        }
        match function.value(v).op {
            Op::Bin(..) => {
                found.insert(v);
            }
            Op::Select { c, .. } => found.extend([v, c]),
            _ => {}
        }
    }
    found
}

/// Whether `v` is its first or second operand for the other being zero.
pub(super) fn writes_back(function: &Function, v: ValueId) -> bool {
    let zero =
        |id: ValueId| matches!(function.value(id).op, Op::Const(constant) if constant.get() == 0);
    match function.value(v).op {
        Op::Bin(BinaryOp::Add | BinaryOp::Or | BinaryOp::Xor, a, b) => zero(a) || zero(b),
        Op::Bin(BinaryOp::Subtract, _, b) => zero(b),
        _ => false,
    }
}

/// Whether `a` and `b` are the same address: one value, or two values that
/// compute the same from the same ones. A constant is a value of its own at
/// each use, so an object at a fixed address, or a table indexed there, has
/// one for the load of an instruction and one for its store.
fn same_address(function: &Function, a: ValueId, b: ValueId) -> bool {
    fn same(function: &Function, a: ValueId, b: ValueId, depth: usize) -> bool {
        let (left, right) = (function.value(a), function.value(b));
        a == b
            || left.bits == right.bits
                && match (&left.op, &right.op) {
                    (Op::Const(left), Op::Const(right)) => left.get() == right.get(),
                    (Op::SlotAddr(left), Op::SlotAddr(right)) => left == right,
                    (&Op::Bin(op, a, b), &Op::Bin(other, c, d)) => {
                        op == other
                            && depth < 4
                            && same(function, a, c, depth + 1)
                            && same(function, b, d, depth + 1)
                    }
                    _ => false,
                }
    }
    same(function, a, b, 0)
}

/// The value `id` is a copy of, through widenings and back: the low bits
/// alone count, and at least `bits` of them are kept on the way.
fn copied(function: &Function, id: ValueId, bits: u16) -> ValueId {
    let mut at = id;
    while let Op::Extract { lo: 0, v } | Op::Ext { v, .. } = function.value(at).op
        && function.value(v).bits >= bits
        && function.value(v).class == Class::Int
    {
        at = v;
    }
    at
}

/// The block's body with the load of `old`, the values the store computes
/// from it, and the store together, and those values in order; None where that is not possible: the
/// store is not after the load, another effect stands between them, or a
/// printed operand is computed from the old value.
fn one_statement(
    function: &Function,
    body: &[ValueId],
    form: &Form,
    old: ValueId,
) -> Option<(Vec<ValueId>, Vec<ValueId>)> {
    let load = body.iter().position(|&id| id == old)?;
    let store = body.iter().position(|&id| id == form.store)?;
    if store < load {
        return None;
    }
    let between = &body[load + 1..store];
    let mut reads_old = std::collections::HashSet::from([old]);
    for &id in between {
        let value = function.value(id);
        if matches!(value.class, Class::Mem | Class::Tuple) {
            return None;
        }
        let mut reads = false;
        value
            .op
            .for_each_operand(|operand| reads |= reads_old.contains(&operand));
        if reads {
            reads_old.insert(id);
        }
    }
    let printed = [form.operand, form.expected];
    if printed.iter().flatten().any(|id| reads_old.contains(id)) {
        return None;
    }
    // What the stored value is computed from, among the values that read
    // the old one.
    let Op::Store { v, .. } = function.value(form.store).op else {
        return None;
    };
    let mut needed = std::collections::HashSet::new();
    let mut pending = vec![v];
    while let Some(id) = pending.pop() {
        if reads_old.contains(&id) && id != old && needed.insert(id) {
            function
                .value(id)
                .op
                .for_each_operand(|operand| pending.push(operand));
        }
    }
    let mut order = body[..load].to_vec();
    order.extend(between.iter().filter(|id| !reads_old.contains(id)));
    order.push(old);
    let chain: Vec<ValueId> = between
        .iter()
        .copied()
        .filter(|id| needed.contains(id))
        .collect();
    order.extend(&chain);
    order.push(form.store);
    order.extend(
        between
            .iter()
            .filter(|id| reads_old.contains(id) && !needed.contains(id)),
    );
    order.extend(&body[store + 1..]);
    Some((order, chain))
}

fn form(function: &Function, ir: &FunctionIr, store: ValueId) -> Option<Form> {
    let value = function.value(store);
    let Op::Store { mem_in, addr, v } = value.op else {
        return None;
    };
    let insn = *function
        .origins
        .members(value.origin)
        .iter()
        .find(|&&insn| {
            function
                .insns
                .get(insn as usize)
                .is_some_and(|insn| insn.atomic)
        })?;
    let bits = function.value(v).bits;
    // The load of the destination in the same memory state; its value is
    // the old value where the instruction itself read it.
    let load_of = |id: ValueId| {
        let id = copied(function, id, bits);
        let load = function.value(id);
        (matches!(load.op, Op::Load { mem, addr: from }
            if mem == mem_in && same_address(function, from, addr))
            && load.bits == bits)
            .then_some(id)
    };
    let loaded = |id: ValueId| function.value(id).bits == bits && load_of(id).is_some();
    let own = |id: ValueId| {
        function
            .origins
            .members(function.value(id).origin)
            .contains(&insn)
    };
    let old = |id: ValueId| load_of(id).filter(|&id| own(id));
    let mut found = Form {
        store,
        rmw: Rmw::Add,
        old: None,
        operand: None,
        literal: None,
        expected: None,
        chain: Vec::new(),
    };
    // An exchange stores its register, whatever that was computed from: a
    // load of the same place before it is another read.
    let insn = &function.insns[insn as usize];
    let exchanged = (ir.blocks.get(insn.ir_block as usize))
        .and_then(|block| block.instructions.get(insn.ir_index as usize))
        .is_some_and(|lifted| lifted.address == insn.address && exchanges(&lifted.effects));
    if exchanged {
        return Some(exchange(function, found, v, &old));
    }
    if loaded(v) {
        // The old value stored back: an addition or OR of zero, a barrier
        // where it is the stack pointer's.
        found.chain = vec![v];
        if stack_top(function, addr) {
            found.rmw = Rmw::Fence;
        } else {
            found.rmw = Rmw::Or;
            found.literal = Some(0);
            found.old = old(v);
        }
        return Some(found);
    }
    match function.value(v).op {
        Op::Bin(op, a, b) => {
            let commutes = matches!(
                op,
                BinaryOp::Add | BinaryOp::And | BinaryOp::Or | BinaryOp::Xor
            );
            let (load, operand) = if loaded(a) {
                (a, b)
            } else if commutes && loaded(b) {
                (b, a)
            } else {
                return replaced(function, found, v, addr, mem_in, &old);
            };
            found.rmw = match op {
                BinaryOp::Add => Rmw::Add,
                BinaryOp::Subtract => Rmw::Sub,
                BinaryOp::And => Rmw::And,
                BinaryOp::Or => Rmw::Or,
                BinaryOp::Xor => Rmw::Xor,
                _ => return None,
            };
            found.old = old(load);
            found.operand = Some(operand);
            found.chain = vec![load, v];
            Some(found)
        }
        Op::Not(load) if loaded(load) => {
            found.rmw = Rmw::Xor;
            found.literal = Some(-1);
            found.old = old(load);
            found.chain = vec![load, v];
            Some(found)
        }
        Op::Select { c, t, f } if loaded(f) => {
            let Op::Cmp {
                pred: Pred::Eq,
                a,
                b,
            } = function.value(c).op
            else {
                return replaced(function, found, v, addr, mem_in, &old);
            };
            let expected = if loaded(a) {
                b
            } else if loaded(b) {
                a
            } else {
                return None;
            };
            found.rmw = Rmw::CompareExchange;
            found.old = old(f);
            found.operand = Some(t);
            found.expected = Some(expected);
            found.chain = vec![f, c, v];
            Some(found)
        }
        _ => replaced(function, found, v, addr, mem_in, &old),
    }
}

/// A store of a value computed without the old one is an exchange (`lock
/// and [p], 0`).
fn replaced(
    function: &Function,
    found: Form,
    v: ValueId,
    addr: ValueId,
    mem_in: ValueId,
    old: &dyn Fn(ValueId) -> Option<ValueId>,
) -> Option<Form> {
    (!reads_load(function, v, addr, mem_in)).then(|| exchange(function, found, v, old))
}

/// The exchange of the value at the destination for `v`; the old value is
/// the instruction's load of the destination if it kept one.
fn exchange(
    function: &Function,
    mut found: Form,
    v: ValueId,
    old: &dyn Fn(ValueId) -> Option<ValueId>,
) -> Form {
    found.rmw = Rmw::Exchange;
    found.operand = Some(v);
    found.old = function
        .values
        .iter()
        .enumerate()
        .find_map(|(id, _)| old(id as ValueId));
    found.chain = found.old.into_iter().collect();
    found
}

/// Whether `v` reads a load of `addr` in `mem`, or may: an update of the
/// old value this pass does not name.
fn reads_load(function: &Function, v: ValueId, addr: ValueId, mem: ValueId) -> bool {
    let mut pending = vec![(v, 0)];
    let mut operands = Vec::new();
    while let Some((id, depth)) = pending.pop() {
        let value = function.value(id);
        if matches!(value.op, Op::Load { mem: from_mem, addr: from }
            if from_mem == mem && same_address(function, from, addr))
        {
            return true;
        }
        if matches!(value.op, Op::Load { .. } | Op::Phi { .. }) {
            continue;
        }
        if depth == 8 && !value.op.is_leaf() {
            return true;
        }
        operands.clear();
        value.op.for_each_operand(|operand| operands.push(operand));
        pending.extend(operands.iter().map(|&operand| (operand, depth + 1)));
    }
    false
}

/// Whether `addr` is the stack pointer as some instruction left it, with
/// no offset.
fn stack_top(function: &Function, addr: ValueId) -> bool {
    let mut id = addr;
    loop {
        match function.value(id).op {
            Op::LiveIn(var) | Op::Phi { var, .. } | Op::Unknown { var, .. } => {
                return matches!(
                    &function.vars.get(usize::from(var)).map(|var| &var.variable),
                    Some(Variable::Register { root }) if root == "rsp"
                );
            }
            Op::SlotAddr(_) => return true,
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract, base, offset)
                if matches!(function.value(offset).op, Op::Const(_)) =>
            {
                id = base;
            }
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Rmw;

    /// The GNU C builtins in an ELF image, the Microsoft intrinsic of the
    /// operand's width in a PE image.
    #[test]
    fn each_operation_has_the_builtin_of_its_compiler() {
        for (rmw, old_read, bits, gnu, microsoft) in [
            (
                Rmw::Add,
                true,
                32,
                "__atomic_fetch_add",
                "_InterlockedExchangeAdd",
            ),
            (
                Rmw::Sub,
                true,
                64,
                "__atomic_fetch_sub",
                "_InterlockedExchangeAdd64",
            ),
            (
                Rmw::And,
                false,
                16,
                "__atomic_fetch_and",
                "_InterlockedAnd16",
            ),
            (Rmw::Or, false, 8, "__atomic_fetch_or", "_InterlockedOr8"),
            (Rmw::Xor, true, 32, "__atomic_fetch_xor", "_InterlockedXor"),
            (
                Rmw::Exchange,
                true,
                64,
                "__atomic_exchange_n",
                "_InterlockedExchange64",
            ),
            (
                Rmw::Exchange,
                false,
                8,
                "__atomic_store_n",
                "_InterlockedExchange8",
            ),
            (
                Rmw::CompareExchange,
                true,
                32,
                "__sync_val_compare_and_swap",
                "_InterlockedCompareExchange",
            ),
            (
                Rmw::Fence,
                false,
                64,
                "__atomic_thread_fence",
                "__faststorefence",
            ),
        ] {
            assert_eq!(rmw.builtin(old_read, false, bits), gnu);
            assert_eq!(rmw.builtin(old_read, true, bits), microsoft);
        }
    }
}
