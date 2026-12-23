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
//! Plain loads and stores stay plain: an aligned x86 load or store is
//! atomic whatever the source said, so nothing in a MOV tells.

use serde::{Deserialize, Serialize};

use crate::ir::{BinaryOp, Effect, InstructionIr, Location, Value as IrValue};
use crate::ssa::Variable;

use super::hir::{Class, Function, Op, Pred, ValueId};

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
    ] = instruction.effects.as_slice()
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
pub fn mark(function: &mut Function) {
    function.atomics.clear();
    if !function.insns.iter().any(|insn| insn.atomic) {
        return;
    }
    for block in 0..function.blocks.len() {
        let body = function.blocks[block].body.clone();
        for &store in &body {
            let Some(form) = form(function, store) else {
                continue;
            };
            let mut form = form;
            if let Some(old) = form.old {
                let Some((order, chain)) =
                    one_statement(function, &function.blocks[block].body, &form, old)
                else {
                    continue;
                };
                function.blocks[block].body = order;
                form.chain = chain;
            }
            function.atomics.push(form);
        }
    }
}

/// Whether an instruction that updates memory as one step made `id`.
pub(super) fn made(function: &Function, id: ValueId) -> bool {
    let origin = function.value(id).origin;
    function.origins.members(origin).iter().any(|&insn| {
        let insn = function.insns.get(insn as usize);
        insn.is_some_and(|insn| insn.atomic)
    })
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

fn form(function: &Function, store: ValueId) -> Option<Form> {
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
    let loaded = |id: ValueId| {
        let load = function.value(id);
        matches!(load.op, Op::Load { mem, addr: from } if mem == mem_in && from == addr)
            && load.bits == bits
    };
    let own = |id: ValueId| {
        function
            .origins
            .members(function.value(id).origin)
            .contains(&insn)
    };
    let old = |id: ValueId| (loaded(id) && own(id)).then_some(id);
    let mut found = Form {
        store,
        rmw: Rmw::Add,
        old: None,
        operand: None,
        expected: None,
        chain: Vec::new(),
    };
    if loaded(v) {
        // The old value stored back: an addition or OR of zero, a barrier
        // where it is the stack pointer's.
        if !stack_top(function, addr) {
            return None;
        }
        found.rmw = Rmw::Fence;
        found.old = None;
        found.chain = vec![v];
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
                return exchange(function, found, v, addr, mem_in, &old);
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
        Op::Select { c, t, f } if loaded(f) => {
            let Op::Cmp {
                pred: Pred::Eq,
                a,
                b,
            } = function.value(c).op
            else {
                return exchange(function, found, v, addr, mem_in, &old);
            };
            let expected = if a == f {
                b
            } else if b == f {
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
        _ => exchange(function, found, v, addr, mem_in, &old),
    }
}

/// A store of a value computed without the old one: an exchange, whose
/// old value is the instruction's load of the destination if it kept one.
fn exchange(
    function: &Function,
    mut found: Form,
    v: ValueId,
    addr: ValueId,
    mem_in: ValueId,
    old: &dyn Fn(ValueId) -> Option<ValueId>,
) -> Option<Form> {
    if reads_load(function, v, addr, mem_in) {
        return None;
    }
    found.rmw = Rmw::Exchange;
    found.operand = Some(v);
    found.old = function
        .values
        .iter()
        .enumerate()
        .find_map(|(id, _)| old(id as ValueId));
    found.chain = found.old.into_iter().collect();
    Some(found)
}

/// Whether `v` reads a load of `addr` in `mem` within a few operations: an
/// update of the old value this pass does not name.
fn reads_load(function: &Function, v: ValueId, addr: ValueId, mem: ValueId) -> bool {
    let mut pending = vec![(v, 0)];
    let mut operands = Vec::new();
    while let Some((id, depth)) = pending.pop() {
        let value = function.value(id);
        if matches!(value.op, Op::Load { mem: from_mem, addr: from } if from_mem == mem && from == addr)
        {
            return true;
        }
        if depth == 8 || matches!(value.op, Op::Load { .. } | Op::Phi { .. }) {
            continue;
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
