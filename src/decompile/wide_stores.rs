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
//! A store that writes two stack argument slots of a call
//! (`calls::wide_argument_stores`) is split whatever its value: the slots
//! are 8 bytes by the convention, each the callee's argument. A zero or
//! another constant gives its two halves, a 16-byte copy the loads of its
//! two halves, and any other value its two 64-bit lanes.
//!
//! The new stores carry the origins of the store and of every value the
//! joined form consisted of, so each instruction stays cited.
//!
//! The other way round, a 128-bit load read only one lane at a time is the
//! loads of those lanes (`split_loads`).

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
    /// A constant, and `Value::address` of it.
    Const(u64, u8),
    /// A 64-bit value.
    Value(ValueId),
    /// The 8 bytes at `addr` plus `offset` (0 or 8), in memory state `mem`.
    Load {
        mem: ValueId,
        addr: ValueId,
        offset: u64,
    },
    /// Bits `lo .. lo + 64` of a 128-bit value.
    Lane { v: ValueId, lo: u8 },
}

/// The halves of a value stored into two stack argument slots: as
/// [`halves`] reads them, else the loads of a 16-byte copy's halves, else
/// the two lanes.
fn slot_halves(function: &Function, id: ValueId, parts: &mut Vec<ValueId>) -> [Half; 2] {
    if let Some(pair) = halves(function, id, 0, parts) {
        return pair;
    }
    parts.clear();
    if let Op::Load { mem, addr } = function.values[id as usize].op
        && function.values[addr as usize].bits == 64
    {
        parts.push(id);
        return [0, 8].map(|offset| Half::Load { mem, addr, offset });
    }
    [0, 64].map(|lo| Half::Lane { v: id, lo })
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
                Half::Const(constant as u64, value.address & 1),
                Half::Const((constant >> 64) as u64, value.address >> 1 & 1),
            ]
        }
        Op::Ext { signed: false, v } if sixty_four(*v) => [Half::Value(*v), Half::Const(0, 0)],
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
            [
                Half::Const(0, 0),
                halves(function, *a, depth + 1, parts)?[0],
            ]
        }
        Op::Bin(BinaryOp::Or, a, b) => {
            let a = halves(function, *a, depth + 1, parts)?;
            let b = halves(function, *b, depth + 1, parts)?;
            let mut joined = [Half::Const(0, 0); 2];
            for lane in 0..2 {
                joined[lane] = match (a[lane], b[lane]) {
                    (Half::Const(0, _), other) | (other, Half::Const(0, _)) => other,
                    (Half::Const(x, 0), Half::Const(y, 0)) => Half::Const(x | y, 0),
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
    let slots = super::calls::wide_argument_stores(function);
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
            let slot = slots.contains(&id);
            let pair = if slot {
                slot_halves(function, v, &mut parts)
            } else {
                let Some(pair) = halves(function, v, 0, &mut parts) else {
                    continue;
                };
                pair
            };
            // A value another operation also reads whole, or a half
            // computed from a wider value, is a vector.
            let joined = readers[v as usize] == 1
                && pair.iter().any(|half| matches!(half, Half::Value(_)))
                && pair.iter().all(|half| match *half {
                    Half::Value(value) => !from_wider(function, value, 0),
                    Half::Const(..) => true,
                    Half::Load { .. } | Half::Lane { .. } => false,
                });
            let named = !slot
                && !joined
                && pair.iter().all(|half| matches!(half, Half::Const(..)))
                && {
                    let targets = rip_targets(function, ir, v);
                    pair.iter().any(
                        |half| matches!(half, Half::Const(constant, _) if targets.contains(constant)),
                    )
                };
            // Nor may the text have the number of an address the loader moves.
            let moved = function.address_model.moves()
                && pair
                    .iter()
                    .any(|half| matches!(half, Half::Const(_, address) if *address != 0));
            if !slot && !joined && !named && !moved {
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
            let high_address = new.plus_eight(function, addr);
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
            // The stored value is no longer an operand, but the store
            // read it whole.
            if !function.split_reads.contains(&v) {
                function.split_reads.push(v);
            }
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
            address: 0,
            for_effect: false,
            pinned: false,
            rule: None,
        });
        self.values.push(id);
        id
    }

    /// A constant is a leaf, outside every block, as the lifter's are.
    fn constant(&mut self, function: &mut Function, constant: u64) -> ValueId {
        let id = self.push(function, Op::constant(u128::from(constant)), 64);
        self.values.pop();
        id
    }

    fn half(&mut self, function: &mut Function, half: Half) -> ValueId {
        match half {
            Half::Value(value) => value,
            Half::Const(constant, address) => {
                let id = self.constant(function, constant);
                function.values[id as usize].address = address;
                id
            }
            Half::Load { mem, addr, offset } => {
                let addr = if offset == 0 {
                    addr
                } else {
                    self.plus_eight(function, addr)
                };
                self.push(function, Op::Load { mem, addr }, 64)
            }
            Half::Lane { v, lo } => self.push(function, Op::Extract { lo, v }, 64),
        }
    }

    /// `address + 8`, a constant offset folded into the address's own.
    fn plus_eight(&mut self, function: &mut Function, addr: ValueId) -> ValueId {
        match function.values[addr as usize].op {
            Op::Const(constant) => {
                let address = function.values[addr as usize].address;
                let id = self.constant(function, (constant.get() as u64).wrapping_add(8));
                function.values[id as usize].address = address;
                id
            }
            Op::Bin(BinaryOp::Add, base, offset) => match function.values[offset as usize].op {
                Op::Const(constant) => {
                    let address = function.values[offset as usize].address;
                    let offset = self.constant(function, (constant.get() as u64).wrapping_add(8));
                    function.values[offset as usize].address = address;
                    self.push(function, Op::Bin(BinaryOp::Add, base, offset), 64)
                }
                _ => self.offset(function, addr),
            },
            _ => self.offset(function, addr),
        }
    }

    /// `address + 8`.
    fn offset(&mut self, function: &mut Function, address: ValueId) -> ValueId {
        let eight = self.constant(function, 8);
        self.push(function, Op::Bin(BinaryOp::Add, address, eight), 64)
    }
}

/// Split the 128-bit loads whose every reader takes one aligned lane of
/// 8 to 64 bits (`(uint64_t)(*(uint128_t*)p >> 64)`): each lane read
/// becomes a load of that lane at the address plus the lane's byte offset,
/// on the same memory state, placed where the wide load was. Memory is
/// little-endian, so each load reads the bytes the lane held. The bytes of
/// lanes nothing reads are no longer loaded; the text describes accesses
/// that succeed, so a load that could fault on them says no less. A load a
/// terminator or any other operation reads whole stays one load, and so
/// does one with a lane that goes into a wider value again (a vector
/// shuffle spelled as lanes) or that more than one operation reads (the
/// rewrites after this one would give each its own load). Returns how
/// many loads were split.
pub(crate) fn split_loads(function: &mut Function) -> usize {
    let mut readers: Vec<Vec<ValueId>> = vec![Vec::new(); function.values.len()];
    for (index, value) in function.values.iter().enumerate() {
        value
            .op
            .for_each_operand(|operand| readers[operand as usize].push(index as ValueId));
    }
    let mut whole = vec![false; function.values.len()];
    for block in &function.blocks {
        block
            .term
            .for_each_operand(|operand| whole[operand as usize] = true);
    }
    // The replacement of each lane read.
    let mut replaced: Vec<(ValueId, ValueId)> = Vec::new();
    let mut split = 0;
    for block in 0..function.blocks.len() {
        let mut index = 0;
        while index < function.blocks[block].body.len() {
            let id = function.blocks[block].body[index];
            index += 1;
            let load = &function.values[id as usize];
            let Op::Load { mem, addr } = load.op else {
                continue;
            };
            if load.bits != 128
                || load.class != Class::Int
                || whole[id as usize]
                || function.values[addr as usize].bits != 64
                || readers[id as usize].is_empty()
            {
                continue;
            }
            let lanes: Option<Vec<(ValueId, u8, u16)>> = readers[id as usize]
                .iter()
                .map(|&reader| {
                    let value = &function.values[reader as usize];
                    match value.op {
                        // A lane that goes into a vector again (a shuffle
                        // spelled as lanes) or is read twice keeps the load
                        // whole.
                        Op::Extract { lo, v } if v == id => {
                            let bits = value.bits;
                            (matches!(bits, 8 | 16 | 32 | 64)
                                && value.class == Class::Int
                                && u16::from(lo) % bits == 0
                                && readers[reader as usize].len() == 1
                                && readers[reader as usize]
                                    .iter()
                                    .all(|&user| function.values[user as usize].bits <= 64))
                            .then_some((reader, lo, bits))
                        }
                        _ => None,
                    }
                })
                .collect();
            let Some(lanes) = lanes else {
                continue;
            };
            let load = function.values[id as usize].clone();
            let mut new = Added {
                values: Vec::new(),
                origin: load.origin,
                basis: load.basis,
            };
            // One load per lane, however many reads take it.
            let mut loaded: Vec<(u8, u16, ValueId)> = Vec::new();
            for &(reader, lo, bits) in &lanes {
                if let Some(&(.., lane)) = loaded
                    .iter()
                    .find(|&&(at, width, _)| at == lo && width == bits)
                {
                    replaced.push((reader, lane));
                    continue;
                }
                let offset = u64::from(lo / 8);
                // A constant offset folds into the address's own.
                let constant = |id: ValueId| match function.values[id as usize].op {
                    Op::Const(constant) => Some(constant.get() as u64),
                    _ => None,
                };
                let based = match function.values[addr as usize].op {
                    Op::Bin(BinaryOp::Add, base, step) => constant(step).map(|step| (base, step)),
                    _ => None,
                };
                let proven = match function.values[addr as usize].op {
                    Op::Bin(BinaryOp::Add, _, step) => function.values[step as usize].address,
                    _ => function.values[addr as usize].address,
                };
                let address = match (offset, constant(addr), based) {
                    (0, ..) => addr,
                    (_, Some(address), _) => {
                        let sum = new.constant(function, address.wrapping_add(offset));
                        function.values[sum as usize].address = proven;
                        sum
                    }
                    (_, None, Some((base, step))) => {
                        let sum = new.constant(function, step.wrapping_add(offset));
                        function.values[sum as usize].address = proven;
                        new.push(function, Op::Bin(BinaryOp::Add, base, sum), 64)
                    }
                    (_, None, None) => {
                        let offset = new.constant(function, offset);
                        new.push(function, Op::Bin(BinaryOp::Add, addr, offset), 64)
                    }
                };
                let lane = new.push(function, Op::Load { mem, addr: address }, bits);
                function.values[lane as usize].class = Class::Int;
                loaded.push((lo, bits, lane));
                replaced.push((reader, lane));
            }
            let added = new.values;
            let at = index - 1;
            function.blocks[block]
                .body
                .splice(at..at, added.iter().copied());
            index += added.len();
            split += 1;
        }
    }
    if split == 0 {
        return 0;
    }
    let map: std::collections::HashMap<ValueId, ValueId> = replaced.into_iter().collect();
    let substitute = |value: ValueId| map.get(&value).copied().unwrap_or(value);
    for value in &mut function.values {
        value.op.map_operands(substitute);
    }
    for block in &mut function.blocks {
        block.term.map_operands(substitute);
    }
    function.recount();
    split
}
