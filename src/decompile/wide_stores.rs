//! 128-bit stores of two 64-bit values, split into the two stores.
//!
//! Compilers merge two adjacent 8-byte stores into one SSE store: they join
//! the values in an XMM register (`movq`, `punpcklqdq`, `movhps`) or load
//! a 16-byte constant, then write all 16 bytes at once. Printed whole, the
//! values hide inside one 128-bit expression (`(uint128_t)a | (uint128_t)b
//! << 0x40`, `__u128(hi, lo)`), where no constant can print as the string,
//! data or function it points at and no structure sees two 8-byte fields.
//!
//! A store is split only when its value is, exactly, two 64-bit halves:
//! a constant, a zero extension of a 64-bit value, a 64-bit value shifted
//! into the upper half, an insertion of a 64-bit value into either half,
//! or an OR of such parts whose halves do not overlap. It then becomes a
//! store of the low half at the address and one of the high half at the
//! address plus 8, in that order, on the same memory state; memory is
//! little-endian, so the bytes written are the same. The store is split
//! when one half is a 64-bit value, no half is computed from a wider value
//! (a vector lane, an intrinsic's result) and no other operation reads the
//! joined value (a value joined from two registers), or, for a constant,
//! when an instruction it comes from computes a half relative to the
//! instruction pointer (the half is an address by construction).
//! Everything else stays one 128-bit store: a zero or another constant
//! (whether the source's fields were 8 bytes wide the code does not say),
//! a vector result, a 32-bit or narrower value, a copy of 16 bytes.
//!
//! The new stores carry the origins of the store and of every value the
//! joined form consisted of, so each instruction stays cited.

use std::collections::HashSet;

use super::hir::{Class, Function, Op, Value, ValueId};
use crate::ir::{BinaryOp, FunctionIr};

/// Operations followed down from one stored value.
const MAX_DEPTH: u32 = 6;
/// Constants below this are not taken for addresses (as in `literals`).
const MIN_ADDRESS: u64 = 0x1000;

/// One half of a stored value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Half {
    Const(u64),
    /// A 64-bit value.
    Value(ValueId),
}

/// The two halves of `id`, low first, and the values the joined form
/// consisted of.
fn halves(
    function: &Function,
    id: ValueId,
    depth: u32,
    parts: &mut Vec<ValueId>,
) -> Option<[Half; 2]> {
    if depth > MAX_DEPTH {
        return None;
    }
    let value = function.values.get(id as usize)?;
    if value.bits != 128 || value.class != Class::Int {
        return None;
    }
    let sixty_four = |v: ValueId| {
        function
            .values
            .get(v as usize)
            .is_some_and(|v| v.bits == 64 && v.class == Class::Int)
    };
    let result = match &value.op {
        Op::Const(constant) => {
            let constant = constant.get();
            [
                Half::Const(constant as u64),
                Half::Const((constant >> 64) as u64),
            ]
        }
        Op::Ext { signed: false, v } if sixty_four(*v) => [Half::Value(*v), Half::Const(0)],
        Op::Insert { lo: 0, into, v } if sixty_four(*v) => [
            Half::Value(*v),
            halves(function, *into, depth + 1, parts)?[1],
        ],
        Op::Insert { lo: 64, into, v } if sixty_four(*v) => [
            halves(function, *into, depth + 1, parts)?[0],
            Half::Value(*v),
        ],
        Op::Bin(BinaryOp::ShiftLeft, a, count)
            if matches!(function.values.get(*count as usize).map(|c| &c.op),
                Some(Op::Const(c)) if c.get() == 64) =>
        {
            [Half::Const(0), halves(function, *a, depth + 1, parts)?[0]]
        }
        Op::Bin(BinaryOp::Or, a, b) => {
            let a = halves(function, *a, depth + 1, parts)?;
            let b = halves(function, *b, depth + 1, parts)?;
            let mut joined = [Half::Const(0); 2];
            for lane in 0..2 {
                joined[lane] = match (a[lane], b[lane]) {
                    (Half::Const(x), Half::Const(y)) => Half::Const(x | y),
                    (Half::Const(0), other) | (other, Half::Const(0)) => other,
                    _ => return None,
                };
            }
            joined
        }
        _ => return None,
    };
    parts.push(id);
    Some(result)
}

/// Whether a 64-bit half is computed from a wider value (a lane of a
/// vector, shifted or masked): the joined value is then a vector too.
fn from_wider(function: &Function, id: ValueId, depth: u32) -> bool {
    let value = &function.values[id as usize];
    if value.bits > 64 {
        return true;
    }
    if depth > MAX_DEPTH {
        return true;
    }
    match &value.op {
        Op::Bin(_, a, b) => {
            from_wider(function, *a, depth + 1) || from_wider(function, *b, depth + 1)
        }
        Op::Not(v) | Op::Neg(v) | Op::Ext { v, .. } | Op::Extract { v, .. } => {
            from_wider(function, *v, depth + 1)
        }
        Op::Insert { into, v, .. } => {
            from_wider(function, *into, depth + 1) || from_wider(function, *v, depth + 1)
        }
        Op::Select { t, f, .. } => {
            from_wider(function, *t, depth + 1) || from_wider(function, *f, depth + 1)
        }
        Op::Result { of, .. } => matches!(function.values[*of as usize].op, Op::Intrinsic { .. }),
        _ => false,
    }
}

/// The addresses the instructions `id` comes from address relative to the
/// instruction pointer (`lea reg, [rip + disp]`, a load through one): a
/// ModRM byte of mode 0 and base 5 and the 32-bit displacement after it. A
/// constant half equal to one is an address by the way the code computes
/// it, not a number that happens to look like one.
fn rip_targets(function: &Function, ir: &FunctionIr, id: ValueId) -> HashSet<u64> {
    let mut targets = HashSet::new();
    for &index in function
        .origins
        .members(function.values[id as usize].origin)
    {
        let Some(instruction) = function.insns.get(index as usize).and_then(|insn| {
            ir.blocks
                .get(insn.ir_block as usize)
                .and_then(|block| block.instructions.get(insn.ir_index as usize))
        }) else {
            continue;
        };
        let Some(bytes) = super::names::decode_hex(instruction.bytes.as_str()) else {
            continue;
        };
        let next = instruction
            .address
            .wrapping_add(u64::from(instruction.size));
        for at in 1..bytes.len().saturating_sub(3) {
            if bytes[at - 1] & 0xc7 != 0x05 {
                continue;
            }
            let displacement =
                i32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
            let target = next.wrapping_add(i64::from(displacement) as u64);
            if target >= MIN_ADDRESS {
                targets.insert(target);
            }
        }
    }
    targets
}

/// Split the 128-bit stores of two 64-bit halves. Returns how many.
pub(crate) fn split(function: &mut Function, ir: &FunctionIr) -> usize {
    let mut split = 0;
    // The values that read each value (a return that observes a register
    // the text does not print is no reader).
    let mut readers = vec![0u32; function.values.len()];
    for value in &function.values {
        value
            .op
            .for_each_operand(|operand| readers[operand as usize] += 1);
    }
    for block in 0..function.blocks.len() {
        let mut index = 0;
        while index < function.blocks[block].body.len() {
            let id = function.blocks[block].body[index];
            index += 1;
            let Op::Store { mem_in, addr, v } = function.values[id as usize].op else {
                continue;
            };
            let address_bits = function.values[addr as usize].bits;
            if address_bits != 64 {
                continue;
            }
            let mut parts = Vec::new();
            let Some(pair) = halves(function, v, 0, &mut parts) else {
                continue;
            };
            // A value another operation also reads whole, or a half
            // computed from a wider value, is a vector.
            let joined = readers[v as usize] == 1
                && pair.iter().any(|half| matches!(half, Half::Value(_)))
                && pair.iter().all(|half| match *half {
                    Half::Value(value) => !from_wider(function, value, 0),
                    Half::Const(_) => true,
                });
            let named = !joined && pair.iter().all(|half| matches!(half, Half::Const(_))) && {
                let targets = rip_targets(function, ir, v);
                pair.iter()
                    .any(|half| matches!(half, Half::Const(constant) if targets.contains(constant)))
            };
            if !joined && !named {
                continue;
            }
            let store = function.values[id as usize].clone();
            let mut origin = store.origin;
            for &part in &parts {
                let part = function.values[part as usize].origin;
                origin = function.origins.union(origin, part);
            }
            let mut new = Added {
                values: Vec::new(),
                origin,
                basis: store.basis,
            };
            let low = new.half(function, pair[0]);
            let high = new.half(function, pair[1]);
            // The address of the high half: a constant offset folds into
            // the address's own.
            let high_address = match function.values[addr as usize].op {
                Op::Const(address) => {
                    new.constant(function, (address.get() as u64).wrapping_add(8))
                }
                Op::Bin(BinaryOp::Add, base, offset) => match function.values[offset as usize].op {
                    Op::Const(offset) => {
                        let offset = new.constant(function, (offset.get() as u64).wrapping_add(8));
                        new.push(function, Op::Bin(BinaryOp::Add, base, offset), 64)
                    }
                    _ => new.offset(function, addr),
                },
                _ => new.offset(function, addr),
            };
            let first = new.push(
                function,
                Op::Store {
                    mem_in,
                    addr,
                    v: low,
                },
                store.bits,
            );
            function.values[first as usize].class = store.class;
            // The store keeps its identity as the second: its memory state
            // is the one the readers of the old store see.
            let value = &mut function.values[id as usize];
            value.op = Op::Store {
                mem_in: first,
                addr: high_address,
                v: high,
            };
            value.origin = origin;
            let added = new.values;
            let at = index - 1;
            function.blocks[block]
                .body
                .splice(at..at, added.iter().copied());
            index += added.len();
            split += 1;
        }
    }
    if split > 0 {
        function.recount();
    }
    split
}

/// The values one split adds, placed before the store.
struct Added {
    values: Vec<ValueId>,
    origin: super::origin::OriginId,
    basis: super::origin::Basis,
}

impl Added {
    fn push(&mut self, function: &mut Function, op: Op, bits: u16) -> ValueId {
        let id = function.values.len() as ValueId;
        function.values.push(Value {
            op,
            bits,
            class: Class::Int,
            origin: self.origin,
            basis: self.basis,
            uses: 0,
            tainted: false,
            rule: None,
        });
        self.values.push(id);
        id
    }

    fn constant(&mut self, function: &mut Function, constant: u64) -> ValueId {
        self.push(function, Op::constant(u128::from(constant)), 64)
    }

    fn half(&mut self, function: &mut Function, half: Half) -> ValueId {
        match half {
            Half::Value(value) => value,
            Half::Const(constant) => self.constant(function, constant),
        }
    }

    /// `address + 8`.
    fn offset(&mut self, function: &mut Function, address: ValueId) -> ValueId {
        let eight = self.constant(function, 8);
        self.push(function, Op::Bin(BinaryOp::Add, address, eight), 64)
    }
}
