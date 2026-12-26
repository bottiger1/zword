//! Shifts of every lane of an XMM register by one constant count, as the
//! one operation they are.
//!
//! PSLLD, PSRLW, PSRAD and the like with an immediate lift as the shifts of
//! the separate lanes joined again: a lane that is read alone is then a
//! plain shift. What still joins them all is the packed operation,
//! `_mm_slli_epi32(v, 31)` (Intel SDM: every lane is shifted by the
//! immediate, zeros or sign bits shifted in).
//!
//! The lanes of a register loaded for the shift alone are loads of their own
//! by then. Where they are the one load of 16 bytes the instruction made, the
//! source is that load again.
//!
//! The operation is that of the instruction whose count is in a register
//! (`PackedBinaryOp::ShiftLeftByCount`), of a constant count below the width
//! of a lane.

use super::hir::{Class, Function, IntrinsicDef, Op, Value, ValueId, ValueOp};
use crate::ir::{BinaryOp, PackedBinaryOp};

/// Nested operations looked through for the lanes of one join: three of
/// `|` for the eight lanes of PSLLW, a shift to its place each.
const MAX_DEPTH: u32 = 12;

/// The constant `id` is.
fn constant(function: &Function, id: ValueId) -> Option<u128> {
    match function.value(id).op {
        Op::Const(constant) => Some(constant.get()),
        _ => None,
    }
}

/// The parts the 128-bit value `id`, shifted left by `at` bits, joins: each
/// value with the bit it is put at. `None` for what is no such join.
fn parts(
    function: &Function,
    id: ValueId,
    at: u128,
    depth: u32,
    out: &mut Vec<(u128, ValueId)>,
) -> Option<()> {
    let value = function.value(id);
    if value.bits != 128 || value.class != Class::Int || depth > MAX_DEPTH {
        return None;
    }
    match value.op {
        Op::Bin(BinaryOp::Or, a, b) => {
            parts(function, a, at, depth + 1, out)?;
            parts(function, b, at, depth + 1, out)
        }
        Op::Bin(BinaryOp::ShiftLeft, a, count) => {
            let at = at.checked_add(constant(function, count)?)?;
            parts(function, a, at, depth + 1, out)
        }
        Op::Ext { signed: false, v } => {
            out.push((at, v));
            (out.len() <= 8).then_some(())
        }
        _ => None,
    }
}

/// The register whose lanes are shifted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Value(ValueId),
    /// The 16 bytes the load of the lowest lane starts at.
    Loaded(ValueId),
}

/// An address as a value and the constant added to it.
fn address(function: &Function, id: ValueId) -> (Option<ValueId>, u64) {
    match function.value(id).op {
        Op::Const(constant) => (None, constant.get() as u64),
        Op::Bin(BinaryOp::Add, base, offset) => match constant(function, offset) {
            Some(offset) => (Some(base), offset as u64),
            None => (Some(id), 0),
        },
        _ => (Some(id), 0),
    }
}

/// Whether the loads `first` and `lane` are the lowest lane and the one at
/// bit `at` of one load: the same instructions read both, from the
/// same memory.
fn one_load(function: &Function, first: ValueId, lane: ValueId, at: u128) -> bool {
    let (low, high) = (function.value(first), function.value(lane));
    let (
        Op::Load { mem, addr },
        Op::Load {
            mem: other,
            addr: to,
        },
    ) = (&low.op, &high.op)
    else {
        return false;
    };
    let ((base, from), (same, to)) = (address(function, *addr), address(function, *to));
    mem == other
        && base == same
        && u128::from(to.wrapping_sub(from)) * 8 == at
        && !function.origins.members(low.origin).is_empty()
        && function.origins.members(low.origin) == function.origins.members(high.origin)
}

/// The shift of every lane of one 128-bit value by one count that `id` is:
/// the operation, the width of the lanes, the value and the count.
fn packed_shift(function: &Function, id: ValueId) -> Option<(PackedBinaryOp, u16, Source, u128)> {
    if !matches!(function.value(id).op, Op::Bin(BinaryOp::Or, ..)) {
        return None;
    }
    let mut lanes = Vec::new();
    parts(function, id, 0, 0, &mut lanes)?;
    lanes.sort_unstable();
    let bits = function.value(lanes.first()?.1).bits;
    let (16 | 32 | 64) = bits else {
        return None;
    };
    if lanes.len() != usize::from(128 / bits) {
        return None;
    }
    let mut found = None;
    for (index, &(at, lane)) in (0u128..).zip(&lanes) {
        let value = function.value(lane);
        let Op::Bin(op, source, count) = value.op else {
            return None;
        };
        let op = match op {
            BinaryOp::ShiftLeft => PackedBinaryOp::ShiftLeftByCount,
            BinaryOp::ShiftRight => PackedBinaryOp::ShiftRightByCount,
            BinaryOp::ShiftArithmeticRight if bits < 64 => {
                PackedBinaryOp::ShiftRightArithmeticByCount
            }
            _ => return None,
        };
        let count = constant(function, count).filter(|&count| count < u128::from(bits))?;
        let width = function.value(source).bits;
        // The lane goes back where it came from.
        let source = match function.value(source).op {
            Op::Extract { lo, v }
                if u128::from(lo) == at
                    && function.value(v).bits == 128
                    && function.value(v).class == Class::Int =>
            {
                Source::Value(v)
            }
            Op::Load { .. } if function.value(source).class == Class::Int => {
                let first = match found {
                    Some((_, _, Source::Loaded(first), _)) => first,
                    _ => source,
                };
                if !one_load(function, first, source, at) {
                    return None;
                }
                Source::Loaded(first)
            }
            _ => return None,
        };
        if value.bits != bits
            || width != bits
            || at != index * u128::from(bits)
            || *found.get_or_insert((op, bits, source, count)) != (op, bits, source, count)
        {
            return None;
        }
    }
    found
}

/// The shift of every lane by a constant count [`run`] made `id`: the
/// operation of one lane, the width of the lanes, the value and the count.
pub(super) fn shift(function: &Function, id: ValueId) -> Option<(BinaryOp, u16, ValueId, u128)> {
    let Op::Intrinsic { name, args } = &function.value(id).op else {
        return None;
    };
    let IntrinsicDef::Value {
        op: ValueOp::PackedBinary { op, lane_bits },
    } = function.intrinsics.get(*name as usize)?
    else {
        return None;
    };
    let op = match op {
        PackedBinaryOp::ShiftLeftByCount => BinaryOp::ShiftLeft,
        PackedBinaryOp::ShiftRightByCount => BinaryOp::ShiftRight,
        PackedBinaryOp::ShiftRightArithmeticByCount => BinaryOp::ShiftArithmeticRight,
        _ => return None,
    };
    let [source, count] = **args else {
        return None;
    };
    let count = constant(function, count).filter(|&count| count < u128::from(*lane_bits))?;
    Some((op, *lane_bits, source, count))
}

/// A load of 16 bytes where the load `lowest` of its lowest lane is.
fn whole_load(function: &mut Function, lowest: ValueId) -> Option<ValueId> {
    let (block, at) = function
        .blocks
        .iter()
        .enumerate()
        .find_map(|(index, block)| {
            let at = block.body.iter().position(|&id| id == lowest)?;
            Some((index, at))
        })?;
    let load = Value {
        bits: 128,
        uses: 0,
        rule: None,
        ..function.value(lowest).clone()
    };
    let id = function.values.len() as ValueId;
    function.values.push(load);
    function.blocks[block].body.insert(at, id);
    Some(id)
}

/// Make the joins of shifted lanes packed shifts. Whether any was one.
pub(crate) fn run(function: &mut Function) -> bool {
    let found: Vec<_> = function
        .blocks
        .iter()
        .flat_map(|block| block.body.iter().copied())
        .filter_map(|id| Some((id, packed_shift(function, id)?)))
        .collect();
    for &(id, (op, lane_bits, source, count)) in &found {
        let source = match source {
            Source::Value(v) => v,
            Source::Loaded(lowest) => match whole_load(function, lowest) {
                Some(load) => load,
                None => continue,
            },
        };
        let op = ValueOp::PackedBinary { op, lane_bits };
        let known = function
            .intrinsics
            .iter()
            .position(|def| matches!(def, IntrinsicDef::Value { op: own } if *own == op));
        let name = known.unwrap_or_else(|| {
            function.intrinsics.push(IntrinsicDef::Value { op });
            function.intrinsics.len() - 1
        }) as u32;
        let (origin, basis) = {
            let value = function.value(id);
            (value.origin, value.basis)
        };
        let amount = function.values.len() as ValueId;
        function.values.push(Value {
            op: Op::constant(count),
            bits: 128,
            class: Class::Int,
            origin,
            basis,
            uses: 0,
            tainted: false,
            address: 0,
            for_effect: false,
            pinned: false,
            rule: None,
        });
        function.values[id as usize].op = Op::Intrinsic {
            name,
            args: Box::new([source, amount]),
        };
    }
    if found.is_empty() {
        return false;
    }
    function.recount();
    true
}

#[cfg(test)]
#[path = "packed_shifts_tests.rs"]
mod tests;
