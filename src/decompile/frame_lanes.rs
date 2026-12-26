//! Sixteen bytes of the frame that hold separate numbers, as those numbers.
//!
//! A `float` spilled by MSVC lives in a slot of 16 bytes: `movss` clears the
//! lanes above it in the register and `movaps` stores all of them. Where the
//! low lane is later written alone, the register is loaded, one lane set and
//! all four stored again. Printed as such, one number is a `uint128_t` read
//! through casts, and three of the four stores write back what is there.
//!
//! Two rewrites, neither of which changes a byte of memory:
//!
//! * A store to the frame of what a load of the same bytes read, with only
//!   stores to other bytes of the frame between the two, is left out. The
//!   frame is an object of this call alone, so no one sees the write. A store
//!   through any other address, a call or a join between them keeps it. A
//!   slot whose own address the function uses as a value is an object of the
//!   source, no register the compiler spilled: a store there by an
//!   instruction that writes back all it stores stays too (`x = x` of a
//!   volatile). MSVC makes such stores itself, for a structure passed on
//!   that already lies there, so this is for System V code alone.
//! * A store of a 32- or 64-bit value with zeros above it is one store for
//!   each lane, low lane first, where the function also reads or writes a
//!   lane of the slot and never reads the slot whole.

use std::collections::{HashMap, HashSet};

use super::hir::{Class, Function, Op, Value, ValueId, VarId};
use crate::ir::BinaryOp;

/// Stores followed back from one to the load it may repeat.
const MAX_STEPS: usize = 256;

/// The bytes `[at, at + size)` from the entry stack pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bytes {
    at: i64,
    size: i64,
}

impl Bytes {
    fn apart(self, other: Self) -> bool {
        self.at + self.size <= other.at || other.at + other.size <= self.at
    }
}

/// The frame bytes an access of `bits` at `address` is, below the return
/// address.
fn frame_bytes(function: &Function, sp: VarId, address: ValueId, bits: u16) -> Option<Bytes> {
    let at = super::calls::entry_stack_offset(function, address, sp)?;
    let bytes = Bytes {
        at,
        size: i64::from(bits.div_ceil(8)),
    };
    (function.value(address).bits == 64 && at < 0 && at + bytes.size <= 0).then_some(bytes)
}

/// The frame bytes the store `id` writes, with its memory state and value.
/// None for a part of an atomic instruction, which is a barrier too
/// (`lock or [rsp-8], 0`).
fn stored(function: &Function, sp: VarId, id: ValueId) -> Option<(Bytes, ValueId, ValueId)> {
    let Op::Store { mem_in, addr, v } = function.value(id).op else {
        return None;
    };
    let bytes = frame_bytes(function, sp, addr, function.value(v).bits)?;
    (!super::x86_atomic::made(function, id)).then_some((bytes, mem_in, v))
}

/// Whether the store `id` writes back what its slot holds.
fn repeats(function: &Function, sp: VarId, id: ValueId) -> bool {
    let Some((bytes, mut memory, v)) = stored(function, sp, id) else {
        return false;
    };
    let Op::Load { mem, addr } = function.value(v).op else {
        return false;
    };
    if frame_bytes(function, sp, addr, function.value(v).bits) != Some(bytes) {
        return false;
    }
    for _ in 0..MAX_STEPS {
        if memory == mem {
            return true;
        }
        match stored(function, sp, memory) {
            Some((other, before, _)) if other.apart(bytes) => memory = before,
            _ => return false,
        }
    }
    false
}

/// Take out of `gone` the stores to slots whose address is taken by instructions
/// that change no byte.
fn keep_asked_for(function: &Function, sp: VarId, gone: &mut HashMap<ValueId, ValueId>) {
    let mut known = Vec::new();
    let mut frame = None;
    for &id in gone.keys() {
        let frame = frame.get_or_insert_with(|| super::calls::Frame::new(function, sp));
        if let Some((bytes, ..)) = stored(function, sp, id)
            && frame.taken(bytes.at, bytes.size)
        {
            known.push(id);
        }
    }
    if known.is_empty() {
        return;
    }
    let members = |id: ValueId| function.origins.members(function.value(id).origin);
    // The instructions that store something else too: one lane of four.
    let mut changing: HashSet<u32> = HashSet::new();
    for &id in function.blocks.iter().flat_map(|block| &block.body) {
        if matches!(function.value(id).op, Op::Store { .. }) && !gone.contains_key(&id) {
            changing.extend(members(id));
        }
    }
    for id in known {
        if !members(id).iter().any(|insn| changing.contains(insn)) {
            gone.remove(&id);
        }
    }
}

/// Leave out the stores that write back what is there. Whether any did.
fn drop_repeats(function: &mut Function, sp: VarId, gnu: bool) -> bool {
    let mut gone: HashMap<ValueId, ValueId> = HashMap::new();
    for block in &function.blocks {
        for &id in &block.body {
            if let Op::Store { mem_in, .. } = function.value(id).op
                && repeats(function, sp, id)
            {
                gone.insert(id, mem_in);
            }
        }
    }
    if gone.is_empty() {
        return false;
    }
    if gnu {
        keep_asked_for(function, sp, &mut gone);
    }
    if gone.is_empty() {
        return false;
    }
    let target = |mut id: ValueId| {
        while let Some(&before) = gone.get(&id) {
            id = before;
        }
        id
    };
    for value in &mut function.values {
        value.op.map_operands(target);
    }
    for block in &mut function.blocks {
        block.term.map_operands(target);
        block.body.retain(|id| !gone.contains_key(id));
    }
    function.recount();
    true
}

/// The value with zeros above it that a 128-bit store writes.
fn scalar(function: &Function, v: ValueId) -> Option<ValueId> {
    match function.value(v).op {
        Op::Ext {
            signed: false,
            v: low,
        } if function.value(v).bits == 128 && matches!(function.value(low).bits, 32 | 64) => {
            Some(low)
        }
        _ => None,
    }
}

/// The 128-bit stores to write lane by lane, with the value of the low one.
fn scalar_stores(function: &Function, sp: VarId) -> Vec<(ValueId, ValueId)> {
    let mut slots: Vec<(i64, Vec<(ValueId, ValueId)>)> = Vec::new();
    let mut others: Vec<Bytes> = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            let value = function.value(id);
            match value.op {
                Op::Store { v, .. } => {
                    let Some((bytes, ..)) = stored(function, sp, id) else {
                        continue;
                    };
                    match scalar(function, v) {
                        Some(low) => match slots.iter_mut().find(|slot| slot.0 == bytes.at) {
                            Some(slot) => slot.1.push((id, low)),
                            None => slots.push((bytes.at, vec![(id, low)])),
                        },
                        None => others.push(bytes),
                    }
                }
                Op::Load { addr, .. } => {
                    others.extend(frame_bytes(function, sp, addr, value.bits));
                }
                _ => {}
            }
        }
    }
    let starts: Vec<i64> = slots.iter().map(|slot| slot.0).collect();
    slots.retain(|&(at, ref stores)| {
        let slot = Bytes { at, size: 16 };
        let lane = i64::from(function.value(stores[0].1).bits / 8);
        let mut inside = others.iter().filter(|other| !other.apart(slot)).peekable();
        stores
            .iter()
            .all(|&(_, low)| i64::from(function.value(low).bits / 8) == lane)
            && starts.iter().all(|&start| {
                start == at
                    || slot.apart(Bytes {
                        at: start,
                        size: 16,
                    })
            })
            && inside.peek().is_some()
            && inside.all(|other| other.size == lane && (other.at - at).rem_euclid(lane) == 0)
    });
    slots.into_iter().flat_map(|slot| slot.1).collect()
}

/// Write the lanes of the scalars spilled to slots read by lanes one by one.
/// Whether any was.
fn split_scalars(function: &mut Function, sp: VarId) -> bool {
    let stores = scalar_stores(function, sp);
    if stores.is_empty() {
        return false;
    }
    let mut before: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    for (id, low) in stores {
        let store = function.value(id).clone();
        let Op::Store { mem_in, addr, .. } = store.op else {
            continue;
        };
        let Some(at) = super::calls::entry_stack_offset(function, addr, sp) else {
            continue;
        };
        let Some(entry) = entry_pointer(function, addr) else {
            continue;
        };
        let bits = function.value(low).bits;
        let mut added = Vec::new();
        let mut push = |function: &mut Function, op: Op, bits: u16, class: Class| {
            let made = function.values.len() as ValueId;
            let placed = !op.is_leaf();
            function.values.push(Value {
                op,
                bits,
                class,
                uses: 0,
                tainted: false,
                address: 0,
                for_effect: false,
                pinned: false,
                rule: None,
                ..store.clone()
            });
            if placed {
                added.push(made);
            }
            made
        };
        let mut memory = push(
            function,
            Op::Store {
                mem_in,
                addr,
                v: low,
            },
            store.bits,
            store.class,
        );
        let lanes = 128 / bits;
        for lane in 1..lanes {
            let step = at + i64::from(lane * bits / 8);
            let step = Op::constant(u128::from(step as u64));
            let step = push(function, step, 64, Class::Int);
            let address = Op::Bin(BinaryOp::Add, entry, step);
            let address = push(function, address, 64, Class::Int);
            let zero = push(function, Op::constant(0), bits, Class::Int);
            let op = Op::Store {
                mem_in: memory,
                addr: address,
                v: zero,
            };
            if lane + 1 == lanes {
                // The store keeps its identity as the last: its memory state
                // is the one later reads see.
                function.values[id as usize].op = op;
            } else {
                memory = push(function, op, store.bits, store.class);
            }
        }
        before.insert(id, added);
    }
    for block in &mut function.blocks {
        let body = std::mem::take(&mut block.body);
        for id in body {
            block.body.extend(before.remove(&id).unwrap_or_default());
            block.body.push(id);
        }
    }
    function.recount();
    true
}

/// The entry stack pointer the frame address `address` is computed from.
fn entry_pointer(function: &Function, address: ValueId) -> Option<ValueId> {
    match function.value(address).op {
        Op::LiveIn(_) => Some(address),
        Op::Bin(_, a, b) => [a, b]
            .into_iter()
            .find(|&id| matches!(function.value(id).op, Op::LiveIn(_))),
        _ => None,
    }
}

/// Rewrite the stores of whole registers to the frame; `gnu` where GCC's
/// convention is the function's. Whether any changed.
pub(crate) fn run(function: &mut Function, gnu: bool) -> bool {
    let sp = (0..function.vars.len() as VarId).find(|&var| function.var_name(var) == "rsp");
    let Some(sp) = sp else {
        return false;
    };
    let dropped = drop_repeats(function, sp, gnu);
    split_scalars(function, sp) || dropped
}

#[cfg(test)]
#[path = "frame_lanes_tests.rs"]
mod tests;
