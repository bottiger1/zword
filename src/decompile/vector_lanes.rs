//! Packed SSE values that hold separate numbers, as those numbers.
//!
//! Compilers keep the x, y, z (and w) of a small vector in one XMM
//! register: they load 16 bytes, multiply all lanes at once and add the
//! products with shuffles (`movhlps`, `shufps`, `haddps`), or store the
//! lanes of a sum. Printed as the instructions compute it, a dot product
//! is a chain of `_mm_mul_ps`, `_mm_movehl_ps` and shifts.
//!
//! A packed operation computes every lane exactly as the scalar one does
//! (Intel SDM: ADDPS, MINPS and CVTPS2PD are defined lane by lane, NaN and
//! zero rules included), so a lane that is read is the scalar operation of
//! the operands' lanes. This pass rewrites the reads: an `Extract` of a lane
//! becomes the scalar value of that lane, and a store of such a register
//! the stores of its lanes, in ascending order at the same place. A lane of
//! a 16-byte load is a load of that lane where the wide load was, on the
//! same memory state. What nothing reads any more is then removed.
//!
//! Only the reads change, so what stays whole stays exact, whichever values
//! this pass picks. It picks a value only where all that reads it reads known
//! lanes, so that no operation shows twice: a value that a call, a return,
//! a copy or an operation this pass does not know reads as a register stays
//! packed, and its lanes are read from it. A shuffle is looked through in
//! any case: lane 0 of `_mm_movehl_ps(v, v)` is lane 2 of `v`.
//!
//! What only the candidate arguments of a call read in a vector register an
//! instruction read before, or a return in one it is not known to return a
//! result in ([`left_over`]), is no such reader: the register
//! still holds what the computation left there. The call and the return
//! keep the value as it is, and the text decides as before what of it it can show.
//!
//! Vector code stays vector code: a group of packed values none of whose
//! lanes is ever read, written or moved alone keeps its intrinsics, and so
//! does a loop over an array of vectors whose body moves no lane.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::hir::{
    Arg, ArgLoc, BlockId, CallSite, Class, FloatPred, Function, IntrinsicDef, Op, Pred, RetLoc,
    Target, Terminator, Value, ValueId, ValueOp,
};
use super::origin::{Basis, OriginId};
use super::packed_shifts;
use crate::ir::{BinaryOp, X86ComparePredicate, X86FloatOp};

/// Lanes computed for one function at most; above it nothing changes.
const MAX_LANES: usize = 8192;
/// Shuffles looked through for one lane.
const MAX_DEPTH: u32 = 200;
/// Rounds of the search for the values to split.
const MAX_ROUNDS: usize = 256;

/// Bits `lo .. lo + bits` of a value.
type Lane = (ValueId, u8, u16);

fn mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1u128 << bits) - 1
    }
}

/// What a lane of a value is.
#[derive(Debug, Clone, PartialEq)]
enum Step {
    /// That many bits of the value itself: nothing is known below it.
    Leaf,
    /// The value cannot be split into lanes of this width.
    Fail,
    Const(u128),
    /// The same bits as this lane.
    Same(ValueId, u8),
    /// A scalar operation of lanes.
    Scalar(X86FloatOp, Option<u16>, Vec<Lane>),
    Bitwise(BinaryOp, Lane, Lane),
    /// A bitwise operation of a lane and a constant.
    Masked(BinaryOp, Lane, u128),
    Not(Lane),
    /// A lane shifted by a constant count below its width.
    Shifted(BinaryOp, Lane, u128),
    /// The lane of the inputs, by path.
    Phi,
    /// Every bit set where the relation holds, and none otherwise.
    Mask(FloatPred, Lane, Lane),
    /// The lane where the value was loaded.
    Load,
    /// `compare ? t : f` of a lane-wide compare mask; no `f` is zero.
    Choose {
        pred: FloatPred,
        a: Lane,
        b: Lane,
        t: Lane,
        f: Option<Lane>,
    },
}

/// The relation a compare mask is all ones for.
fn relation(predicate: X86ComparePredicate) -> FloatPred {
    match predicate {
        X86ComparePredicate::Equal => FloatPred::Oeq,
        X86ComparePredicate::Less => FloatPred::Olt,
        X86ComparePredicate::LessEqual => FloatPred::Ole,
        X86ComparePredicate::Unordered => FloatPred::Uno,
        X86ComparePredicate::NotEqual => FloatPred::Une,
        X86ComparePredicate::NotLess => FloatPred::Uge,
        X86ComparePredicate::NotLessEqual => FloatPred::Ugt,
        X86ComparePredicate::Ordered => FloatPred::Ord,
    }
}

/// Whether a mask takes, leaves or changes whole lanes or their signs.
fn lane_mask(constant: u128, bits: u16) -> bool {
    let of = |constant: u128, bits: u16| {
        let sign = 1u128 << (bits - 1);
        [0, mask(bits), sign, sign - 1].contains(&constant)
    };
    of(constant, bits)
        || bits == 64 && of(constant & mask(32), 32) && of((constant >> 32) & mask(32), 32)
}

struct Lanes<'a> {
    function: &'a Function,
    /// The values whose every reader reads known lanes, as far as known.
    split: Vec<bool>,
    /// The final lane each lane is, through shuffles.
    known: HashMap<Lane, (Lane, Step)>,
    /// The values a 128-bit value reads.
    joined: Vec<bool>,
    /// The values a return finds in an integer register ([`handed`]).
    handed: Vec<bool>,
    /// Packed comparisons only the lanes of whose masks are read
    /// ([`tested_masks`]).
    tested: HashSet<ValueId>,
    /// Values only registers left over at calls hold ([`left_over`]).
    stale: Vec<bool>,
    /// A mask came from the image's read-only data.
    image: bool,
}

impl Lanes<'_> {
    fn value(&self, id: ValueId) -> &Value {
        self.function.value(id)
    }

    /// The bits of a constant or of a load of read-only data.
    fn constant(&self, id: ValueId) -> Option<u128> {
        match self.value(id).op {
            Op::Const(_) => super::address_constants::number(self.function, id),
            Op::Load { .. } => self.function.read_only.get(&id).copied(),
            // A scalar load clears the lanes above.
            Op::Ext { signed: false, v } if matches!(self.value(v).op, Op::Load { .. }) => {
                self.function.read_only.get(&v).copied()
            }
            _ => None,
        }
    }

    /// Whether a constant is one the image's read-only data holds.
    fn in_image(&self, id: ValueId) -> bool {
        self.constant(id).is_some() && !matches!(self.value(id).op, Op::Const(_))
    }

    /// The packed operation `id` is, with its lane width and operands.
    fn packed(&self, id: ValueId) -> Option<(X86FloatOp, u16, &[ValueId])> {
        let Op::Intrinsic { name, args } = &self.value(id).op else {
            return None;
        };
        match self.function.intrinsics.get(*name as usize)? {
            IntrinsicDef::Value {
                op: ValueOp::X86Float { op, bits, .. },
            } if op.is_packed() && !op.is_packed_conversion() => Some((*op, *bits, args)),
            _ => None,
        }
    }

    /// Whether `id` holds the masks of a packed comparison, or of several
    /// put together.
    fn masks(&self, id: ValueId, depth: u8) -> bool {
        match self.value(id).op {
            Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, a, b) if depth < 4 => {
                self.value(id).bits == 128 && (self.masks(a, depth + 1) || self.masks(b, depth + 1))
            }
            _ => self.packed(id).is_some_and(|(op, ..)| op.gives_mask()),
        }
    }

    /// The lane `lane` is after every shuffle, and what that one is.
    fn resolve(&mut self, lane: Lane, depth: u32) -> (Lane, Step) {
        if let Some(known) = self.known.get(&lane) {
            return known.clone();
        }
        let result = if depth > MAX_DEPTH {
            (lane, Step::Leaf)
        } else {
            match self.step(lane, depth) {
                Step::Same(v, lo) => self.resolve((v, lo, lane.2), depth + 1),
                Step::Scalar(op, None, args) => {
                    let step = match self.sum_or_product_of_zeros(op, lane.2, &args, depth) {
                        Some(zero) => Step::Const(zero),
                        None => Step::Scalar(op, None, args),
                    };
                    (lane, step)
                }
                step => (lane, step),
            }
        };
        self.known.insert(lane, result.clone());
        result
    }

    /// The zero a lane of ADDPS is where both operands are +0.0, and one of
    /// MULPS where one is a zero and the other a finite constant: exact, so
    /// no rounding mode changes it (IEEE 754 6.3), and no exception. The
    /// unused lane of a vector of three numbers is such a sum.
    fn sum_or_product_of_zeros(
        &mut self,
        op: X86FloatOp,
        bits: u16,
        args: &[Lane],
        depth: u32,
    ) -> Option<u128> {
        let &[a, b] = args else {
            return None;
        };
        if !matches!(op, X86FloatOp::Add | X86FloatOp::Multiply) {
            return None;
        }
        let mut known = |lane| match self.resolve(lane, depth + 1).1 {
            Step::Const(constant) => Some(constant),
            _ => None,
        };
        let (a, b) = (known(a)?, known(b)?);
        let (sign, exponent) = match bits {
            32 => (1 << 31, 0xff << 23),
            64 => (1 << 63, 0x7ff << 52),
            _ => return None,
        };
        let finite = |lane: u128| lane & exponent != exponent;
        match op {
            X86FloatOp::Add => (a == 0 && b == 0).then_some(0),
            _ => ((a & !sign == 0 || b & !sign == 0) && finite(a) && finite(b))
                .then_some((a ^ b) & sign),
        }
    }

    /// The bits of a lane that is a constant.
    fn constant_lane(&mut self, lane: Lane, depth: u32) -> Option<u128> {
        if let Some(constant) = self.constant(lane.0) {
            return Some((constant >> lane.1) & mask(lane.2));
        }
        match self.resolve(lane, depth + 1) {
            (_, Step::Const(constant)) => Some(constant),
            (at, _) => self
                .constant(at.0)
                .map(|constant| (constant >> at.1) & mask(at.2))
                .or_else(|| self.joined_constant(at)),
        }
    }

    /// The constant a lane of a join is on every path: a mask kept in a
    /// register that a call on some path had it loaded again after.
    fn joined_constant(&mut self, (v, lo, bits): Lane) -> Option<u128> {
        let mut seen = vec![v];
        let mut at = 0;
        let mut found = None;
        let mut image = false;
        while let Some(&id) = seen.get(at) {
            at += 1;
            if let Op::Phi { inputs, .. } = &self.value(id).op {
                for &(_, input) in inputs.iter() {
                    if !seen.contains(&input) {
                        seen.push(input);
                    }
                }
                if seen.len() > 64 {
                    return None;
                }
                continue;
            }
            let lane = (self.constant(id)? >> lo) & mask(bits);
            if *found.get_or_insert(lane) != lane {
                return None;
            }
            image |= self.in_image(id);
        }
        self.image |= image && found.is_some();
        found
    }

    /// The compare whose mask fills `lane`.
    fn compared(&mut self, lane: Lane, depth: u32) -> Option<(FloatPred, Lane, Lane)> {
        let ((v, lo, bits), _) = self.resolve(lane, depth + 1);
        if let Some((X86FloatOp::PackedCompareMask { predicate }, width, &[a, b])) = self.packed(v)
        {
            return (width == bits && self.split[v as usize])
                .then(|| (relation(predicate), (a, lo, bits), (b, lo, bits)));
        }
        let Op::Intrinsic { name, args } = &self.value(v).op else {
            return None;
        };
        match (self.function.intrinsics.get(*name as usize)?, &args[..]) {
            (
                IntrinsicDef::Value {
                    op:
                        ValueOp::X86Float {
                            op: X86FloatOp::CompareMask { predicate },
                            bits: width,
                            ..
                        },
                },
                &[a, b],
            ) if *width == bits && lo == 0 && self.value(v).bits == bits => {
                Some((relation(*predicate), (a, 0, bits), (b, 0, bits)))
            }
            _ => None,
        }
    }

    /// The value whose complement `id` is.
    fn complement(&self, id: ValueId) -> Option<ValueId> {
        match self.value(id).op {
            Op::Not(v) => Some(v),
            Op::Bin(BinaryOp::Xor, a, b) => {
                let ones = |id: ValueId| matches!(self.value(id).op, Op::Const(c) if c.get() == mask(self.value(id).bits));
                if ones(b) {
                    Some(a)
                } else if ones(a) {
                    Some(b)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// `(m & t) | (~m & f)` for a compare mask `m`.
    fn chosen(&mut self, a: ValueId, b: ValueId, lo: u8, bits: u16, depth: u32) -> Option<Step> {
        let (Op::Bin(BinaryOp::And, a0, a1), Op::Bin(BinaryOp::And, b0, b1)) =
            (&self.value(a).op, &self.value(b).op)
        else {
            return None;
        };
        let (first, second) = ([(*a0, *a1), (*a1, *a0)], [(*b0, *b1), (*b1, *b0)]);
        for (p, x) in first {
            for (q, y) in second {
                let (mask, t, f) = if self.complement(q) == Some(p) {
                    (p, x, y)
                } else if self.complement(p) == Some(q) {
                    (q, y, x)
                } else {
                    continue;
                };
                if let Some((pred, a, b)) = self.compared((mask, lo, bits), depth) {
                    return Some(Step::Choose {
                        pred,
                        a,
                        b,
                        t: (t, lo, bits),
                        f: Some((f, lo, bits)),
                    });
                }
            }
        }
        None
    }

    /// What `lane` is, one step down.
    fn step(&mut self, (v, lo, bits): Lane, depth: u32) -> Step {
        let value = self.value(v);
        let split = self.split[v as usize];
        let end = u16::from(lo) + bits;
        if value.class != Class::Int || end > value.bits {
            return Step::Leaf;
        }
        // A lane this pass does not know: of a value read whole anyway, the
        // bits it has there.
        let stop = if split { Step::Fail } else { Step::Leaf };
        let whole = lo == 0 && value.bits == bits;
        if self.handed[v as usize] && !split {
            return Step::Leaf;
        }
        match value.op {
            // The bits of an address the loader moves are no number.
            Op::Const(_) if value.address != 0 && self.function.address_model.moves() => stop,
            Op::Const(constant) => Step::Const((constant.get() >> lo) & mask(bits)),
            Op::Ext {
                signed: false,
                v: low,
            } => {
                let width = self.value(low).bits;
                if u16::from(lo) >= width {
                    Step::Const(0)
                } else if end <= width {
                    Step::Same(low, lo)
                } else {
                    stop
                }
            }
            Op::Extract { lo: from, v: wide } => match lo.checked_add(from) {
                Some(lo) => Step::Same(wide, lo),
                None => stop,
            },
            Op::Insert {
                lo: at,
                into,
                v: part,
            } => {
                let (at, to) = (u16::from(at), u16::from(at) + self.value(part).bits);
                if end <= at || u16::from(lo) >= to {
                    Step::Same(into, lo)
                } else if u16::from(lo) >= at && end <= to {
                    Step::Same(part, lo - at as u8)
                } else {
                    stop
                }
            }
            Op::Bin(op @ (BinaryOp::ShiftLeft | BinaryOp::ShiftRight), a, count)
                if value.bits == 128 =>
            {
                let Op::Const(count) = self.value(count).op else {
                    return stop;
                };
                let count = count.get();
                let from = u128::from(lo);
                if count >= 128 {
                    stop
                } else if op == BinaryOp::ShiftLeft {
                    if from >= count {
                        Step::Same(a, lo - count as u8)
                    } else if u128::from(end) <= count {
                        Step::Const(0)
                    } else {
                        stop
                    }
                } else if u128::from(end) + count <= 128 {
                    Step::Same(a, lo + count as u8)
                } else if from + count >= 128 {
                    Step::Const(0)
                } else {
                    stop
                }
            }
            Op::Bin(op @ (BinaryOp::And | BinaryOp::Or | BinaryOp::Xor), a, b)
                if value.bits == 128 =>
            {
                if split
                    && op == BinaryOp::Or
                    && let Some(chosen) = self.chosen(a, b, lo, bits, depth)
                {
                    return chosen;
                }
                let (left, right) = ((a, lo, bits), (b, lo, bits));
                let known = (
                    self.constant_lane(left, depth),
                    self.constant_lane(right, depth),
                );
                self.image |= [a, b].into_iter().any(|id| self.in_image(id));
                let neutral = if op == BinaryOp::And { mask(bits) } else { 0 };
                match known {
                    (Some(0), _) | (_, Some(0)) if op == BinaryOp::And => return Step::Const(0),
                    (Some(constant), _) if constant == neutral => return Step::Same(b, lo),
                    (_, Some(constant)) if constant == neutral => return Step::Same(a, lo),
                    _ => {}
                }
                if !split {
                    return Step::Leaf;
                }
                if op == BinaryOp::And {
                    for (mask, t) in [(left, right), (right, left)] {
                        if let Some((pred, a, b)) = self.compared(mask, depth) {
                            return Step::Choose {
                                pred,
                                a,
                                b,
                                t,
                                f: None,
                            };
                        }
                    }
                }
                match known {
                    // Fields of integers are the packed code's own.
                    (Some(constant), _) | (_, Some(constant)) if !lane_mask(constant, bits) => {
                        Step::Fail
                    }
                    (Some(constant), _) => Step::Masked(op, right, constant),
                    (_, Some(constant)) => Step::Masked(op, left, constant),
                    _ => Step::Bitwise(op, left, right),
                }
            }
            Op::Not(inner) if value.bits == 128 && split => Step::Not((inner, lo, bits)),
            Op::Phi { ref inputs, .. } if split && value.bits == 128 => {
                // The number a call returned, or on other paths one of this
                // function: the register is that number's variable.
                let mut result = false;
                let number = lo == 0
                    && inputs.iter().all(|&(_, input)| match self.value(input).op {
                        Op::CallResult { .. } => {
                            result = true;
                            true
                        }
                        Op::Ext { v, .. } => self.value(v).bits == bits,
                        // Not over lanes that are read apart: the variable
                        // would keep them whole.
                        Op::Insert { lo: 0, into, v } => {
                            self.value(v).bits == bits && !self.split[into as usize]
                        }
                        _ => false,
                    });
                if number && result {
                    Step::Leaf
                } else {
                    Step::Phi
                }
            }
            Op::Load { .. } if split && !whole => Step::Load,
            Op::Intrinsic { .. } if split => self.packed_lane((v, lo, bits)),
            Op::Result { .. } if split => {
                let Some((op, source, to)) = super::calls::packed_conversion(self.function, v)
                else {
                    return Step::Fail;
                };
                if to != bits || u16::from(lo) % bits != 0 {
                    return Step::Fail;
                }
                let index = u16::from(lo) / bits;
                let (from, count, integer) = match op {
                    X86FloatOp::FromSigned => (32, 128 / to, Some(32)),
                    X86FloatOp::Widen => (32, 2, None),
                    X86FloatOp::Narrow => (64, 2, None),
                    _ => return Step::Fail,
                };
                if index >= count {
                    return Step::Const(0);
                }
                Step::Scalar(op, integer, vec![(source, (index * from) as u8, from)])
            }
            _ => Step::Leaf,
        }
    }

    /// The scalar operation of one lane of a packed operation.
    fn packed_lane(&self, (v, lo, bits): Lane) -> Step {
        if let Some((op, width, source, count)) = packed_shifts::shift(self.function, v) {
            if width != bits || u16::from(lo) % bits != 0 {
                return Step::Fail;
            }
            return Step::Shifted(op, (source, lo, bits), count);
        }
        let Some((op, width, args)) = self.packed(v) else {
            return Step::Leaf;
        };
        if width != bits || u16::from(lo) % bits != 0 {
            return Step::Fail;
        }
        let index = u16::from(lo) / bits;
        let same = |id: ValueId| (id, lo, bits);
        let scalar = match op {
            X86FloatOp::PackedCompareMask { predicate } if self.tested.contains(&v) => {
                let &[a, b] = args else {
                    return Step::Fail;
                };
                return Step::Mask(relation(predicate), same(a), same(b));
            }
            X86FloatOp::PackedCompareMask { .. } => return Step::Fail,
            X86FloatOp::PackedAddSubtract if index % 2 == 0 => X86FloatOp::Subtract,
            X86FloatOp::PackedAddSubtract => X86FloatOp::Add,
            X86FloatOp::PackedHorizontalAdd | X86FloatOp::PackedHorizontalSubtract => {
                let half = 64 / bits;
                let &[left, right] = args else {
                    return Step::Fail;
                };
                let (operand, pair) = if index < half {
                    (left, index)
                } else {
                    (right, index - half)
                };
                let at = |lane: u16| (operand, (lane * bits) as u8, bits);
                let scalar = if op == X86FloatOp::PackedHorizontalAdd {
                    X86FloatOp::Add
                } else {
                    X86FloatOp::Subtract
                };
                return Step::Scalar(scalar, None, vec![at(2 * pair), at(2 * pair + 1)]);
            }
            _ => match op.lane_operation() {
                Some(scalar) => scalar,
                None => return Step::Fail,
            },
        };
        Step::Scalar(scalar, None, args.iter().map(|&arg| same(arg)).collect())
    }

    /// Whether the lanes of `id` may be read apart at all.
    fn splittable(&self, id: ValueId) -> bool {
        let value = self.value(id);
        if value.class != Class::Int || !matches!(value.bits, 64 | 128) || self.handed[id as usize]
        {
            return false;
        }
        match value.op {
            // A 64-bit value is two lanes where it goes into a register.
            _ if value.bits == 64
                && !self.joined[id as usize]
                && !matches!(value.op, Op::Extract { .. }) =>
            {
                false
            }
            Op::Load { addr, .. } => {
                self.value(addr).bits == 64 && self.value(addr).class == Class::Int
            }
            Op::Ext { signed: false, .. } => true,
            Op::Extract { v, .. } => self.value(v).bits == 128,
            _ if value.bits != 128 => false,
            Op::Const(_) | Op::Insert { .. } | Op::Phi { .. } | Op::Not(_) => true,
            Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, ..) => true,
            Op::Bin(BinaryOp::ShiftLeft | BinaryOp::ShiftRight, _, count) => {
                matches!(self.value(count).op, Op::Const(_))
            }
            Op::Intrinsic { .. }
                if packed_shifts::shift(self.function, id)
                    .is_some_and(|(_, bits, ..)| matches!(bits, 32 | 64)) =>
            {
                true
            }
            Op::Intrinsic { .. } => self.packed(id).is_some_and(|(op, bits, args)| {
                let binary = !matches!(op, X86FloatOp::PackedSquareRoot);
                matches!(bits, 32 | 64)
                    && args.len() == if binary { 2 } else { 1 }
                    && (op.lane_operation().is_some()
                        || self.tested.contains(&id)
                        || matches!(
                            op,
                            X86FloatOp::PackedAddSubtract
                                | X86FloatOp::PackedHorizontalAdd
                                | X86FloatOp::PackedHorizontalSubtract
                        ))
            }),
            Op::Result { of, .. } => {
                super::calls::packed_conversion(self.function, id).is_some()
                    // Nothing else the instruction writes is read.
                    && self.value(of).uses == value.uses.min(1)
            }
            _ => false,
        }
    }
}

/// A read of lanes: a lane taken alone, or a register stored.
#[derive(Debug, Clone, Copy)]
enum Root {
    Lane(ValueId),
    Store(ValueId),
}

/// The values a return finds in an integer register, through joins and
/// widening. Whether such a register is the function's result rests on what
/// else reads the value (`emit::float_returned`): a lane that passed through
/// it is read from it, as the code does.
fn handed(function: &Function) -> Vec<bool> {
    let mut handed = vec![false; function.values.len()];
    let mut pending = Vec::new();
    for block in &function.blocks {
        if let Terminator::Return { values, .. } = &block.term {
            pending.extend(
                values
                    .iter()
                    .filter(|(_, id)| function.value(*id).bits <= 64)
                    .map(|&(_, id)| id),
            );
        }
    }
    while let Some(id) = pending.pop() {
        if std::mem::replace(&mut handed[id as usize], true) {
            continue;
        }
        match &function.value(id).op {
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Ext { v, .. } => pending.push(*v),
            _ => {}
        }
    }
    handed
}

/// The blocks of the function's loops.
fn cyclic_blocks(function: &Function) -> Vec<bool> {
    let count = function.blocks.len();
    let mut cyclic = vec![false; count];
    for (index, block) in function.blocks.iter().enumerate() {
        for &header in &block.succs {
            // Blocks are in reverse postorder, so an edge back closes a loop:
            // its header and what reaches the edge without passing it.
            if header as usize > index {
                continue;
            }
            let mut seen = vec![false; count];
            seen[header as usize] = true;
            let mut pending = vec![index as BlockId];
            while let Some(at) = pending.pop() {
                if at < header || std::mem::replace(&mut seen[at as usize], true) {
                    continue;
                }
                pending.extend(function.blocks[at as usize].preds.iter().copied());
            }
            for (slot, seen) in cyclic.iter_mut().zip(seen) {
                *slot |= seen;
            }
        }
    }
    cyclic
}

/// Whether the address `id` may differ from one round of a loop to the next.
fn varies(function: &Function, id: ValueId, depth: u32) -> bool {
    if depth > 16 {
        return true;
    }
    match &function.value(id).op {
        Op::Const(_) | Op::LiveIn(_) | Op::SlotAddr(_) => false,
        Op::Phi { .. } => true,
        Op::Bin(_, a, b) => varies(function, *a, depth + 1) || varies(function, *b, depth + 1),
        Op::Ext { v, .. } | Op::Extract { v, .. } => varies(function, *v, depth + 1),
        // A pointer in memory: the same one, as far as the shape of the code
        // tells.
        Op::Load { addr, .. } => varies(function, *addr, depth + 1),
        _ => false,
    }
}

/// Whether `addr` lies in the function's own frame or its outgoing
/// arguments. A stack argument is the 64 bits of its slot, so that a store
/// of 64 bits there stays one.
fn on_the_stack(function: &Function, addr: ValueId) -> bool {
    let mut pending = vec![addr];
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        if !seen.insert(id) {
            continue;
        }
        if seen.len() > 64 {
            return true;
        }
        match &function.value(id).op {
            Op::LiveIn(var) if function.var_name(*var) == "rsp" => return true,
            Op::Bin(BinaryOp::Add | BinaryOp::Subtract | BinaryOp::And, a, b) => {
                pending.extend([*a, *b]);
            }
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Select { t, f, .. } => pending.extend([*t, *f]),
            _ => {}
        }
    }
    false
}

/// The lanes of 64 bits of a stored register, or of 32 where a half holds
/// two values.
fn stored_lanes(lanes: &mut Lanes<'_>, v: ValueId) -> Vec<Lane> {
    let bits = lanes.value(v).bits;
    let mut out = Vec::new();
    for half in 0..bits / 64 {
        let lo = (half * 64) as u8;
        let ((at, from, _), step) = lanes.resolve((v, lo, 64), 0);
        let one = match step {
            Step::Scalar(..) | Step::Choose { .. } | Step::Shifted(..) => true,
            // The sign of a double, unless the half is known to be two floats.
            Step::Masked(_, operand, constant)
                if constant == 1 << 63 || constant == u128::from(u64::MAX >> 1) =>
            {
                !matches!(lanes.resolve(operand, 0).1, Step::Fail)
            }
            // A 64-bit value of its own, or two lanes side by side of a
            // register that is not known to hold floats: one move of 64
            // bits.
            Step::Leaf => {
                from % 64 == 0
                    && u32::from(lanes.value(at).bits) >= u32::from(from) + 64
                    && lanes.packed(at).is_none_or(|(_, bits, _)| bits != 32)
            }
            _ => false,
        };
        if one {
            out.push((v, lo, 64));
        } else {
            out.push((v, lo, 32));
            out.push((v, lo + 32, 32));
        }
    }
    out
}

/// The lanes a root reads.
fn root_lanes(lanes: &mut Lanes<'_>, root: Root) -> Vec<Lane> {
    match root {
        Root::Lane(id) => {
            let value = lanes.value(id);
            match value.op {
                Op::Extract { lo, v } => vec![(v, lo, value.bits)],
                _ => Vec::new(),
            }
        }
        Root::Store(id) => match lanes.value(id).op {
            Op::Store { v, .. } => stored_lanes(lanes, v),
            _ => Vec::new(),
        },
    }
}

/// The values to split and what reads their lanes.
struct Plan {
    split: Vec<bool>,
    roots: Vec<Root>,
}

/// Find the values to split: every value starts as one and is given up
/// where something reads it whole, until nothing changes.
/// The loads two or more lanes of which scalar floating-point operations take
/// alone, through shuffles and packed operations: numbers side by side, not
/// memory that is only copied.
fn separate_numbers(lanes: &mut Lanes<'_>) -> HashSet<ValueId> {
    let function = lanes.function;
    // Only a load that is stored as it is asks for this.
    if !function.values.iter().any(|value| {
        matches!(value.op, Op::Store { v, .. } if function.value(v).bits >= 64
            && matches!(function.value(v).op, Op::Load { .. }))
    }) {
        return HashSet::new();
    }
    let mut read: HashMap<ValueId, u8> = HashMap::new();
    let mut seen: HashSet<Lane> = HashSet::new();
    let mut pending: Vec<Lane> = Vec::new();
    for value in &function.values {
        if let Op::Intrinsic { name, args } = &value.op
            && let Some(IntrinsicDef::Value {
                op: ValueOp::X86Float { op, .. },
            }) = function.intrinsics.get(*name as usize)
            && !op.is_packed()
        {
            pending.extend(args.iter().filter_map(|&arg| {
                let bits = function.value(arg).bits;
                match function.value(arg).op {
                    Op::Extract { lo, v } if matches!(bits, 32 | 64) && lo % 32 == 0 => {
                        Some((v, lo, bits))
                    }
                    _ => None,
                }
            }));
        }
    }
    while let Some(lane) = pending.pop() {
        let ((v, lo, _), step) = lanes.resolve(lane, 0);
        if !seen.insert((v, lo, lane.2)) || seen.len() > MAX_LANES {
            continue;
        }
        match step {
            Step::Scalar(_, _, args) => pending.extend(args),
            Step::Load => *read.entry(v).or_default() |= 1 << (lo / 32),
            _ => {}
        }
    }
    lanes.known.clear();
    read.into_iter()
        .filter(|(_, lanes)| lanes.count_ones() > 1)
        .map(|(id, _)| id)
        .collect()
}

/// Whether `arg` is a vector register no text shows whole: an instruction
/// read it since it was written and it is no scalar by itself, so at the call
/// it holds what a computation left there, as a join of joins does (what a
/// loop's rounds left); or it holds a number written into its low lane, and
/// the number is what the text shows.
fn spare_vector(function: &Function, arg: &Arg) -> bool {
    let ArgLoc::Register(var) = arg.loc;
    let joins = || match &function.value(arg.value).op {
        Op::Phi { inputs, .. } => (inputs.iter()).any(|&(_, input)| {
            input != arg.value && matches!(function.value(input).op, Op::Phi { .. })
        }),
        _ => false,
    };
    function.value(arg.value).bits == 128
        && function.var_name(var).starts_with("xmm")
        && match super::calls::float_lane(function, arg.value) {
            Some((shown, _)) => shown != arg.value || arg.spare && joins(),
            None => arg.spare,
        }
}

/// Whether a return shows nothing of what the vector register `var` holds:
/// some path leaves there what the function received or a call left, so it
/// is not known to be a result (`emit::returned_at`).
fn unshown_return(function: &Function, loc: RetLoc, value: ValueId) -> bool {
    matches!(loc, RetLoc::Vector(var) if !function.sysv_float_returns
        && function.value(value).bits == 128
        && !super::summary::returned_value(function, var, value))
}

/// What a call reads: all but the registers left over at it, and the number
/// one holds in its low lane.
fn site_reads(function: &Function, site: &CallSite, read: &mut impl FnMut(ValueId)) {
    if let Target::Indirect { value } = site.target {
        read(value);
    }
    read(site.mem);
    site.stack.iter().for_each(|&value| read(value));
    for arg in &site.args {
        if !spare_vector(function, arg) {
            read(arg.value);
        } else if let Some((shown, _)) = super::calls::float_lane(function, arg.value)
            && shown != arg.value
        {
            read(shown);
        }
    }
}

/// What the end of a block reads, in the same way.
fn end_reads(function: &Function, term: &Terminator, read: &mut impl FnMut(ValueId)) {
    match term {
        Terminator::TailCall { site, values, .. } => {
            site_reads(function, site, read);
            values.iter().for_each(|&(_, value)| read(value));
        }
        Terminator::Return { values, .. } => {
            for &(loc, value) in values {
                if !unshown_return(function, loc, value) {
                    read(value);
                }
            }
        }
        term => term.for_each_operand(read),
    }
}

/// The values nothing reads but registers left over at calls and returns
/// ([`spare_vector`], [`unshown_return`]), directly or through other such
/// values: no text needs one.
fn left_over(function: &Function) -> Vec<bool> {
    let mut reached = vec![false; function.values.len()];
    let mut pending = Vec::new();
    for block in &function.blocks {
        for &id in &block.body {
            let value = function.value(id);
            let effect = |name: u32| {
                !matches!(
                    function.intrinsics.get(name as usize),
                    Some(IntrinsicDef::Value { .. })
                )
            };
            match &value.op {
                Op::Call(site) => {
                    pending.push(id);
                    site_reads(function, site, &mut |value| pending.push(value));
                    pending.extend(site.preserved.iter().map(|arg| arg.value));
                }
                Op::Store { .. } | Op::OpaqueEffect { .. } => pending.push(id),
                Op::Intrinsic { name, .. } if effect(*name) => pending.push(id),
                _ if value.for_effect => pending.push(id),
                _ => {}
            }
        }
        end_reads(function, &block.term, &mut |value| pending.push(value));
        if let Terminator::TailCall { site, .. } = &block.term {
            pending.extend(site.preserved.iter().map(|arg| arg.value));
        }
    }
    while let Some(id) = pending.pop() {
        if std::mem::replace(&mut reached[id as usize], true) {
            continue;
        }
        match &function.value(id).op {
            // Its operands are among the first.
            Op::Call(_) => {}
            op => op.for_each_operand(|operand| pending.push(operand)),
        }
    }
    reached.iter().map(|&reached| !reached).collect()
}

/// What the vector registers a call lists hold, and those a return is not known
/// to return a result in, by path and by low
/// lane, that instructions read: that they do is what tells it from an
/// argument or a result (`calls::read_by_an_instruction`), also once their
/// lanes are read apart.
fn read_registers(function: &Function) -> Vec<ValueId> {
    let mut pending: Vec<ValueId> = Vec::new();
    let wide = |value: ValueId| function.value(value).bits == 128;
    let listed = |site: &CallSite, pending: &mut Vec<ValueId>| {
        let values = site.args.iter().map(|arg| arg.value);
        pending.extend(values.filter(|&value| wide(value)));
    };
    for block in &function.blocks {
        for &id in &block.body {
            if let Op::Call(site) = &function.value(id).op {
                listed(site, &mut pending);
            }
        }
        match &block.term {
            Terminator::TailCall { site, .. } => listed(site, &mut pending),
            Terminator::Return { values, .. } => pending.extend(
                values
                    .iter()
                    .filter(|&&(loc, value)| unshown_return(function, loc, value))
                    .map(|&(_, value)| value),
            ),
            _ => {}
        }
    }
    let mut found: HashSet<ValueId> = HashSet::new();
    while let Some(id) = pending.pop() {
        if !found.insert(id) {
            continue;
        }
        match &function.value(id).op {
            Op::Phi { inputs, .. } => pending.extend(inputs.iter().map(|&(_, input)| input)),
            Op::Insert { lo: 0, v, .. } | Op::Ext { v, .. } => pending.push(*v),
            _ => {}
        }
    }
    let stale = left_over(function);
    let mut read = vec![false; function.values.len()];
    for &id in function.blocks.iter().flat_map(|block| &block.body) {
        match &function.value(id).op {
            Op::Call(_) => {}
            // What nothing needs reads nothing.
            _ if stale[id as usize] => {}
            // Nor does the register that holds the value read it.
            Op::Insert { lo: 0, into, .. } if found.contains(&id) => read[*into as usize] = true,
            Op::Ext { .. } if found.contains(&id) => {}
            op => op.for_each_operand(|operand| read[operand as usize] = true),
        }
    }
    let mut found: Vec<ValueId> = found.into_iter().filter(|&id| read[id as usize]).collect();
    found.sort_unstable();
    found
}

/// The packed comparisons whose masks are at most ORed with one another and
/// shifted before their lanes are taken alone: a test of each lane
/// (`any(a < b)`). Masks that choose or clear lanes are vector code.
fn tested_masks(function: &Function, stale: &[bool]) -> HashSet<ValueId> {
    let compares = |id: ValueId| {
        matches!(&function.value(id).op, Op::Intrinsic { name, args }
        if args.len() == 2 && matches!(function.intrinsics.get(*name as usize),
            Some(IntrinsicDef::Value {
                op: ValueOp::X86Float { op: X86FloatOp::PackedCompareMask { .. }, .. },
            })))
    };
    // Most functions have none.
    if !function.intrinsics.iter().any(|intrinsic| {
        matches!(
            intrinsic,
            IntrinsicDef::Value {
                op: ValueOp::X86Float {
                    op: X86FloatOp::PackedCompareMask { .. },
                    ..
                },
            }
        )
    }) {
        return HashSet::new();
    }
    let mut masks: HashSet<ValueId> = (0..function.values.len() as ValueId)
        .filter(|&id| compares(id))
        .collect();
    if masks.is_empty() {
        return masks;
    }
    // Every value made of masks alone, then without those read otherwise.
    let made = |masks: &HashSet<ValueId>, id: ValueId| match function.value(id).op {
        _ if function.value(id).bits != 128 => false,
        Op::Bin(BinaryOp::Or, a, b) => masks.contains(&a) && masks.contains(&b),
        Op::Bin(BinaryOp::ShiftRight, a, count) => {
            masks.contains(&a) && matches!(function.value(count).op, Op::Const(_))
        }
        _ => compares(id),
    };
    loop {
        let before = masks.len();
        for id in 0..function.values.len() as ValueId {
            if made(&masks, id) {
                masks.insert(id);
            }
        }
        if masks.len() == before {
            break;
        }
    }
    loop {
        let mut other: HashSet<ValueId> = HashSet::new();
        for block in &function.blocks {
            for &id in block.phis.iter().chain(&block.body) {
                if stale[id as usize] {
                    continue;
                }
                let value = function.value(id);
                if let Op::Call(site) = &value.op {
                    site_reads(function, site, &mut |operand| {
                        other.insert(operand);
                    });
                    continue;
                }
                let lane = matches!(value.op, Op::Extract { lo, .. }
                    if lo % 32 == 0 && value.bits == 32);
                if !lane && !(masks.contains(&id) && made(&masks, id)) || compares(id) {
                    value.op.for_each_operand(|operand| {
                        other.insert(operand);
                    });
                }
            }
            end_reads(function, &block.term, &mut |operand| {
                other.insert(operand);
            });
        }
        let before = masks.len();
        masks.retain(|id| !other.contains(id));
        let held = masks.clone();
        masks.retain(|&id| made(&held, id));
        if masks.len() == before {
            break;
        }
    }
    masks.retain(|&id| compares(id));
    masks
}

fn plan(function: &Function, blocks: &[Option<BlockId>], cyclic: &[bool]) -> Option<Plan> {
    let count = function.values.len();
    let mut joined = vec![false; count];
    for value in &function.values {
        if value.bits == 128 && matches!(value.op, Op::Ext { .. } | Op::Insert { .. }) {
            value
                .op
                .for_each_operand(|operand| joined[operand as usize] = true);
        }
        // A half of 64 bits that a floating-point operation takes apart is
        // two floats in memory, not an integer.
        if let Op::Intrinsic { name, args } = &value.op
            && let Some(IntrinsicDef::Value {
                op: ValueOp::X86Float { bits: 32, .. },
            }) = function.intrinsics.get(*name as usize)
        {
            for &arg in args.iter() {
                if let Op::Extract { v, .. } = function.value(arg).op
                    && function.value(v).bits == 64
                    && matches!(function.value(v).op, Op::Load { .. })
                {
                    joined[v as usize] = true;
                }
            }
        }
    }
    let stale = left_over(function);
    let mut lanes = Lanes {
        function,
        split: vec![false; count],
        known: HashMap::new(),
        joined,
        handed: handed(function),
        tested: tested_masks(function, &stale),
        stale,
        image: false,
    };
    for id in 0..count as ValueId {
        let placed = blocks[id as usize].is_some() || function.value(id).op.is_leaf();
        lanes.split[id as usize] = placed && !lanes.stale[id as usize] && lanes.splittable(id);
    }
    if !lanes.split.contains(&true) {
        return None;
    }
    // What reads each value as a register.
    let mut conversions: HashMap<ValueId, ValueId> = HashMap::new();
    for id in 0..count as ValueId {
        if let Op::Result { of, .. } = function.value(id).op
            && lanes.split[id as usize]
        {
            conversions.insert(of, id);
        }
    }
    let mut whole = vec![false; count];
    for block in &function.blocks {
        end_reads(function, &block.term, &mut |operand| {
            whole[operand as usize] = true
        });
        // What a landing pad starts with is read whole, though no operand
        // names it.
        for &id in &block.body {
            if let Op::Call(site) = &function.value(id).op {
                site.preserved
                    .iter()
                    .for_each(|arg| whole[arg.value as usize] = true);
            }
        }
        if let Terminator::TailCall { site, .. } = &block.term {
            site.preserved
                .iter()
                .for_each(|arg| whole[arg.value as usize] = true);
        }
    }
    let numbers = separate_numbers(&mut lanes);
    let mut refused = whole;
    for _ in 0..MAX_ROUNDS {
        // Whole reads, from the readers down.
        for (split, refused) in lanes.split.iter_mut().zip(&refused) {
            *split &= !refused;
        }
        loop {
            let mut changed = false;
            for id in (0..count as ValueId).rev() {
                if blocks[id as usize].is_none() {
                    continue;
                }
                let value = function.value(id);
                let mut give_up = |lanes: &mut Lanes<'_>, operand: ValueId| {
                    if std::mem::replace(&mut lanes.split[operand as usize], false) {
                        changed = true;
                    }
                };
                match value.op {
                    // The text does not show it.
                    _ if lanes.stale[id as usize] => {}
                    Op::Call(ref site) => {
                        site_reads(function, site, &mut |operand| give_up(&mut lanes, operand));
                    }
                    _ if lanes.split[id as usize] => {
                        // Its lanes are lanes of its operands; what it reads
                        // besides is no register.
                        if let Op::Load { addr, .. } = value.op {
                            give_up(&mut lanes, addr);
                        }
                    }
                    Op::Extract { lo, .. }
                        if matches!(value.bits, 32 | 64)
                            && lo % 32 == 0
                            && value.class == Class::Int => {}
                    Op::Store { mem_in: _, addr, v } => {
                        give_up(&mut lanes, addr);
                        // A copy of memory, or of a register something else
                        // set, is one move; numbers that are computed with
                        // besides are copied one by one.
                        let moved = match function.value(v).op {
                            Op::Load { .. } => !numbers.contains(&v),
                            Op::Const(_) | Op::Ext { .. } => true,
                            _ => false,
                        };
                        if moved
                            || function.value(addr).bits != 64
                            || function.value(v).bits == 64 && on_the_stack(function, addr)
                        {
                            give_up(&mut lanes, v);
                        }
                    }
                    Op::Intrinsic { .. }
                        if conversions
                            .get(&id)
                            .is_some_and(|&result| lanes.split[result as usize]) => {}
                    ref op => op.for_each_operand(|operand| give_up(&mut lanes, operand)),
                }
            }
            if !changed {
                break;
            }
        }
        // The lanes that are read, and the values that do not have them.
        lanes.known.clear();
        let mut roots = Vec::new();
        for block in &function.blocks {
            for &id in &block.body {
                let value = function.value(id);
                match value.op {
                    _ if lanes.stale[id as usize] => {}
                    Op::Extract { lo, v }
                        if matches!(value.bits, 32 | 64)
                            && lo % 32 == 0
                            && value.class == Class::Int
                            && !lanes.split[id as usize]
                            && lanes.split[v as usize] =>
                    {
                        roots.push(Root::Lane(id));
                    }
                    Op::Store { v, .. } if lanes.split[v as usize] => roots.push(Root::Store(id)),
                    _ => {}
                }
            }
        }
        let mut given_up = Vec::new();
        let mut seen: HashSet<Lane> = HashSet::new();
        let mut pending: Vec<Lane> = Vec::new();
        // Where a bitwise operation of two registers reads a lane.
        let mut combined: HashMap<Lane, ValueId> = HashMap::new();
        for &root in &roots {
            pending.extend(root_lanes(&mut lanes, root));
        }
        while let Some(lane) = pending.pop() {
            let (at, step) = lanes.resolve(lane, 0);
            if !seen.insert(at) {
                continue;
            }
            if seen.len() > MAX_LANES {
                return None;
            }
            match step {
                Step::Fail => given_up.push(at.0),
                Step::Scalar(_, _, args) => pending.extend(args),
                Step::Mask(_, a, b) => pending.extend([a, b]),
                Step::Bitwise(_, a, b) => {
                    for operand in [a, b] {
                        combined.entry(operand).or_insert(at.0);
                        pending.push(operand);
                    }
                }
                Step::Not(a) | Step::Masked(_, a, _) | Step::Shifted(_, a, _) => {
                    pending.push(a);
                }
                Step::Phi => {
                    if let Op::Phi { inputs, .. } = &function.value(at.0).op {
                        pending.extend(inputs.iter().map(|&(_, input)| (input, at.1, at.2)));
                    }
                }
                Step::Choose { a, b, t, f, .. } => {
                    pending.extend([a, b, t]);
                    pending.extend(f);
                }
                // The masks of a packed comparison put together with others:
                // vector code, which has no form lane by lane.
                Step::Leaf if lanes.masks(at.0, 0) => {
                    given_up.extend(combined.get(&lane).or(combined.get(&at)));
                }
                Step::Leaf | Step::Const(_) | Step::Same(..) | Step::Load => {}
            }
        }
        if given_up.is_empty() {
            given_up = vector_code(&lanes, blocks, cyclic, &roots);
        }
        if given_up.is_empty() {
            return Some(Plan {
                split: lanes.split,
                roots,
            });
        }
        for id in given_up {
            refused[id as usize] = true;
        }
    }
    None
}

/// Whether what `id`, a lane read alone, is used for is only to put a whole
/// register together: a shuffle whose result is returned or handed on as
/// the vector it is.
fn put_back(lanes: &Lanes<'_>, users: &[Vec<ValueId>], id: ValueId) -> bool {
    let mut pending = vec![id];
    let mut seen = HashSet::new();
    while let Some(at) = pending.pop() {
        if !seen.insert(at) {
            continue;
        }
        if seen.len() > 32 || users[at as usize].is_empty() {
            return false;
        }
        for &user in &users[at as usize] {
            let value = lanes.function.value(user);
            let moves = match value.op {
                Op::Ext { signed, .. } => !signed,
                Op::Extract { .. } | Op::Insert { .. } => true,
                Op::Bin(BinaryOp::ShiftLeft, _, count) => {
                    matches!(lanes.function.value(count).op, Op::Const(_))
                }
                Op::Bin(BinaryOp::Or, ..) => true,
                _ => false,
            };
            // A register split into its lanes takes this one alone.
            if !moves || value.bits == 128 && lanes.split[user as usize] {
                return false;
            }
            if value.bits != 128 {
                pending.push(user);
            }
        }
    }
    true
}

/// The values of the groups that are vector code: no lane of theirs is
/// read, written or moved alone, or, where a loop steps through an array of
/// them, not in a loop.
fn vector_code(
    lanes: &Lanes<'_>,
    blocks: &[Option<BlockId>],
    cyclic: &[bool],
    roots: &[Root],
) -> Vec<ValueId> {
    let function = lanes.function;
    let count = function.values.len();
    let member =
        |id: ValueId| lanes.split[id as usize] && !matches!(function.value(id).op, Op::Const(_));
    let mut parent: Vec<u32> = (0..count as u32).collect();
    fn find(parent: &mut [u32], mut at: u32) -> u32 {
        while parent[at as usize] != at {
            parent[at as usize] = parent[parent[at as usize] as usize];
            at = parent[at as usize];
        }
        at
    }
    let looped = |id: ValueId| blocks[id as usize].is_some_and(|block| cyclic[block as usize]);
    for id in 0..count as ValueId {
        if !member(id) {
            continue;
        }
        let mut join = |operand: ValueId| {
            if member(operand) {
                let (a, b) = (find(&mut parent, id), find(&mut parent, operand));
                parent[a as usize] = b;
            }
        };
        match function.value(id).op {
            Op::Result { of, .. } => function.value(of).op.for_each_operand(join),
            Op::Load { .. } => {}
            ref op => op.for_each_operand(&mut join),
        }
    }
    // Whether a lane is touched alone, in a loop and at all, and whether a
    // loop steps through memory.
    #[derive(Default, Clone, Copy)]
    struct Group {
        /// Something but a register put together again reads it.
        read: bool,
        touched: bool,
        touched_in_loop: bool,
        steps: bool,
    }
    let mut groups: HashMap<u32, Group> = HashMap::new();
    for id in 0..count as ValueId {
        if !member(id) {
            continue;
        }
        let group = groups.entry(find(&mut parent, id)).or_default();
        let touches = match function.value(id).op {
            Op::Ext { .. }
            | Op::Extract { .. }
            | Op::Insert { .. }
            | Op::Result { .. }
            | Op::Bin(BinaryOp::ShiftLeft | BinaryOp::ShiftRight, ..) => true,
            Op::Load { addr, .. } => {
                group.steps |= looped(id) && varies(function, addr, 0);
                false
            }
            _ => lanes.packed(id).is_some_and(|(op, ..)| {
                matches!(
                    op,
                    X86FloatOp::PackedHorizontalAdd
                        | X86FloatOp::PackedHorizontalSubtract
                        | X86FloatOp::PackedAddSubtract
                )
            }),
        };
        group.touched |= touches;
        group.touched_in_loop |= touches && looped(id);
    }
    let mut users: Vec<Vec<ValueId>> = vec![Vec::new(); count];
    for id in 0..count as ValueId {
        if blocks[id as usize].is_some() {
            function
                .value(id)
                .op
                .for_each_operand(|operand| users[operand as usize].push(id));
        }
    }
    for &root in roots {
        match root {
            Root::Lane(id) => {
                if let Op::Extract { v, .. } = function.value(id).op
                    && member(v)
                    && !put_back(lanes, &users, id)
                {
                    let group = groups.entry(find(&mut parent, v)).or_default();
                    group.read = true;
                    group.touched = true;
                    group.touched_in_loop |= looped(id);
                }
            }
            Root::Store(id) => {
                if let Op::Store { v, addr, .. } = function.value(id).op
                    && member(v)
                {
                    let group = groups.entry(find(&mut parent, v)).or_default();
                    group.read = true;
                    group.steps |= looped(id) && varies(function, addr, 0);
                }
            }
        }
    }
    (0..count as ValueId)
        .filter(|&id| {
            member(id) && {
                let group = groups
                    .get(&find(&mut parent, id))
                    .copied()
                    .unwrap_or_default();
                let touched = if group.steps {
                    group.touched_in_loop
                } else {
                    group.touched
                };
                !(group.read && touched)
            }
        })
        .collect()
}

/// The values a rewrite adds, and where they go.
struct Build<'a> {
    function: &'a mut Function,
    /// Values placed right after each value, in order.
    after: HashMap<ValueId, Vec<ValueId>>,
    /// Values placed at the start of the entry block.
    entry: Vec<ValueId>,
    made: HashMap<Lane, ValueId>,
}

impl Build<'_> {
    fn push(&mut self, op: Op, bits: u16, class: Class, origin: OriginId, basis: Basis) -> ValueId {
        let id = self.function.values.len() as ValueId;
        self.function.values.push(Value {
            op,
            bits,
            class,
            origin,
            basis,
            uses: 0,
            tainted: false,
            address: 0,
            for_effect: false,
            rule: None,
        });
        id
    }

    /// A value computed where `at` is.
    fn place(&mut self, at: ValueId, op: Op, bits: u16, class: Class) -> ValueId {
        let (origin, basis) = {
            let value = self.function.value(at);
            (value.origin, value.basis)
        };
        let leaf = op.is_leaf();
        let id = self.push(op, bits, class, origin, basis);
        if leaf {
            // Leaves have no position.
        } else if self.function.value(at).op.is_leaf() {
            self.entry.push(id);
        } else {
            self.after.entry(at).or_default().push(id);
        }
        id
    }

    /// Whether `a` and `b`, lanes of `bits`, are in the relation `pred`.
    fn compare(
        &mut self,
        at: ValueId,
        pred: FloatPred,
        a: ValueId,
        b: ValueId,
        bits: u16,
    ) -> ValueId {
        let name = self.intrinsic(ValueOp::X86Float {
            op: X86FloatOp::CompareUnordered,
            bits,
            integer_bits: None,
        });
        let args = Box::new([a, b]);
        let compare = self.place(at, Op::Intrinsic { name, args }, bits, Class::Flags);
        self.place(at, Op::FloatCmp { pred, compare }, 1, Class::Int)
    }

    fn intrinsic(&mut self, op: ValueOp) -> u32 {
        let known = self
            .function
            .intrinsics
            .iter()
            .position(|def| matches!(def, IntrinsicDef::Value { op: own } if *own == op));
        known.unwrap_or_else(|| {
            self.function.intrinsics.push(IntrinsicDef::Value { op });
            self.function.intrinsics.len() - 1
        }) as u32
    }

    /// `address + offset`, a constant offset folded into the address's own,
    /// computed where `at` is; pushed to `out` where it needs a place.
    fn address(
        &mut self,
        addr: ValueId,
        offset: u64,
        at: ValueId,
        out: &mut Vec<ValueId>,
    ) -> ValueId {
        if offset == 0 {
            return addr;
        }
        let (origin, basis) = {
            let value = self.function.value(at);
            (value.origin, value.basis)
        };
        let constant = |function: &Function, id: ValueId| match function.value(id).op {
            Op::Const(constant) => Some(constant.get() as u64),
            _ => None,
        };
        if let Some(address) = constant(self.function, addr) {
            let proven = self.function.value(addr).address;
            let sum = Op::constant(u128::from(address.wrapping_add(offset)));
            let sum = self.push(sum, 64, Class::Int, origin, basis);
            self.function.values[sum as usize].address = proven;
            return sum;
        }
        let (base, step, proven) = match self.function.value(addr).op {
            Op::Bin(BinaryOp::Add, base, step) => match constant(self.function, step) {
                Some(number) => (
                    base,
                    number.wrapping_add(offset),
                    self.function.value(step).address,
                ),
                None => (addr, offset, 0),
            },
            _ => (addr, offset, 0),
        };
        if step == 0 {
            return base;
        }
        let step = self.push(
            Op::constant(u128::from(step)),
            64,
            Class::Int,
            origin,
            basis,
        );
        self.function.values[step as usize].address = proven;
        let sum = self.push(
            Op::Bin(BinaryOp::Add, base, step),
            64,
            Class::Int,
            origin,
            basis,
        );
        out.push(sum);
        sum
    }
}

/// The sign of a lane, which MOVMSKPS and MOVMSKPD take, is read from that
/// lane: the bit alone would be a read of the whole register. The top bit of
/// 64 bits is taken for the sign of a `double`.
fn sign_lanes(function: &mut Function) {
    for block in 0..function.blocks.len() {
        let mut index = 0;
        while let Some(&id) = function.blocks[block].body.get(index) {
            index += 1;
            let value = function.value(id);
            let Op::Extract { lo, v } = value.op else {
                continue;
            };
            let lane = match lo {
                63 | 127 => 64,
                31 | 95 => 32,
                _ => continue,
            };
            if value.bits != 1 || function.value(v).bits != 128 {
                continue;
            }
            // The code reads the register, although the lane may turn out to
            // be some other value: what it leaves behind is not a result.
            if !function.split_reads.contains(&v) {
                function.split_reads.push(v);
            }
            let start = lo + 1 - lane as u8;
            let read = super::remainder_branches::add(
                function,
                Op::Extract { lo: start, v },
                lane,
                id,
                super::rules::EXTRACT_PARTS,
            );
            function.blocks[block].body.insert(index - 1, read);
            index += 1;
            function.values[id as usize].op = Op::Extract {
                lo: lane as u8 - 1,
                v: read,
            };
        }
    }
}

/// Rewrite the reads of lanes. Whether any changed.
pub(crate) fn run(function: &mut Function) -> bool {
    // Scalar code moves whole registers, writes and reads their low lanes and
    // changes a sign there: that is clear as it is. Anything else moves or
    // computes lanes above the low one.
    let packed = |id: ValueId, value: &Value| match value.op {
        Op::Extract { lo, v } => lo >= 32 && matches!(function.value(v).bits, 64 | 128),
        _ if value.bits != 128 => false,
        Op::Insert { lo, .. } => lo > 0,
        Op::Bin(..) => super::calls::sign_idiom(function, id).is_none(),
        Op::Intrinsic { .. } | Op::Result { .. } => true,
        _ => false,
    };
    if !(0..)
        .zip(&function.values)
        .any(|(id, value)| packed(id, value))
    {
        return false;
    }
    sign_lanes(function);
    let mut blocks: Vec<Option<BlockId>> = vec![None; function.values.len()];
    for (index, block) in function.blocks.iter().enumerate() {
        for &id in block.phis.iter().chain(&block.body) {
            blocks[id as usize] = Some(index as BlockId);
        }
    }
    let cyclic = cyclic_blocks(function);
    let Some(plan) = plan(function, &blocks, &cyclic) else {
        return false;
    };
    let tested = !tested_masks(function, &left_over(function)).is_empty();
    let read = read_registers(function);
    let changed = rewrite(function, plan);
    if changed {
        for id in read {
            if !function.split_reads.contains(&id) {
                function.split_reads.push(id);
            }
        }
    }
    if changed && tested {
        test_relations(function);
    }
    changed
}

/// The relations a value is the masks of, ORed together.
fn relations(function: &Function, id: ValueId, out: &mut Vec<ValueId>) -> bool {
    match function.value(id).op {
        Op::Bin(BinaryOp::Or, a, b) => {
            relations(function, a, out) && relations(function, b, out) && out.len() <= 16
        }
        Op::Select { c, t, f } => {
            let constant = |id: ValueId| match function.value(id).op {
                Op::Const(constant) => Some(constant.get()),
                _ => None,
            };
            out.push(c);
            constant(f) == Some(0) && constant(t).is_some_and(|t| t != 0)
        }
        _ => false,
    }
}

/// `((a < b ? ~0 : 0) | (c < d ? ~0 : 0)) == 0`: that neither relation holds.
///
/// A test of an integer that anything else reads too, whole or in part,
/// stays: that the test reads it is what tells a register a return or a
/// call finds it in from a result or an argument (`calls::leftover`).
fn test_relations(function: &mut Function) {
    let mut other: HashSet<ValueId> = HashSet::new();
    for block in &function.blocks {
        for &id in block.phis.iter().chain(&block.body) {
            match &function.value(id).op {
                Op::Bin(BinaryOp::Or, ..) | Op::Cmp { .. } => {}
                op => op.for_each_operand(|operand| {
                    other.insert(operand);
                }),
            }
        }
        block.term.for_each_operand(|operand| {
            other.insert(operand);
        });
    }
    let read = |function: &Function, test: ValueId| {
        let mut pending = vec![test];
        while let Some(id) = pending.pop() {
            if other.contains(&id) {
                return true;
            }
            if let Op::Bin(BinaryOp::Or, a, b) = function.value(id).op {
                pending.extend([a, b]);
            }
        }
        false
    };
    for block in 0..function.blocks.len() {
        let body = std::mem::take(&mut function.blocks[block].body);
        let mut new = Vec::with_capacity(body.len());
        for id in body {
            let value = function.value(id).clone();
            let mut found = Vec::new();
            if let Op::Cmp { pred, a, b } = value.op
                && matches!(pred, Pred::Eq | Pred::Ne)
                && matches!(function.value(b).op, Op::Const(zero) if zero.get() == 0)
                && relations(function, a, &mut found)
                && !read(function, a)
            {
                let mut any = found[0];
                for &relation in &found[1..] {
                    let op = Op::Bin(BinaryOp::Or, any, relation);
                    any = function.values.len() as ValueId;
                    function.values.push(Value {
                        op,
                        ..value.clone()
                    });
                    new.push(any);
                }
                function.values[id as usize].op = if pred == Pred::Eq {
                    Op::Not(any)
                } else {
                    let zero = function.values.len() as ValueId;
                    function.values.push(Value {
                        op: Op::constant(0),
                        ..value.clone()
                    });
                    Op::Cmp {
                        pred: Pred::Ne,
                        a: any,
                        b: zero,
                    }
                };
            }
            new.push(id);
        }
        function.blocks[block].body = new;
    }
    function.recount();
}

fn rewrite(function: &mut Function, plan: Plan) -> bool {
    let known = function.values.len();
    // Every lane read, resolved, before anything changes.
    let resolved: HashMap<Lane, (Lane, Step)>;
    let image;
    let mut roots: Vec<(Root, Vec<Lane>)> = Vec::new();
    let mut wanted: HashMap<ValueId, Vec<Lane>> = HashMap::new();
    {
        let stale = left_over(function);
        let mut lanes = Lanes {
            function,
            split: plan.split,
            known: HashMap::new(),
            joined: Vec::new(),
            handed: handed(function),
            tested: tested_masks(function, &stale),
            stale,
            image: false,
        };
        let mut pending = Vec::new();
        for &root in &plan.roots {
            let read = root_lanes(&mut lanes, root);
            // The bits it already reads.
            if let (Root::Lane(_), Some(&lane)) = (root, read.first())
                && lanes.resolve(lane, 0) == (lane, Step::Leaf)
            {
                continue;
            }
            pending.extend(read.iter().copied());
            roots.push((root, read));
        }
        if roots.is_empty() {
            return false;
        }
        let mut seen: HashSet<Lane> = HashSet::new();
        while let Some(lane) = pending.pop() {
            let (at, step) = lanes.resolve(lane, 0);
            if !seen.insert(at) {
                continue;
            }
            wanted.entry(at.0).or_default().push(at);
            match step {
                Step::Scalar(_, _, args) => pending.extend(args),
                Step::Mask(_, a, b) => pending.extend([a, b]),
                Step::Bitwise(_, a, b) => pending.extend([a, b]),
                Step::Not(a) | Step::Masked(_, a, _) | Step::Shifted(_, a, _) => {
                    pending.push(a);
                }
                Step::Phi => {
                    if let Op::Phi { inputs, .. } = &function.value(at.0).op {
                        pending.extend(inputs.iter().map(|&(_, input)| (input, at.1, at.2)));
                    }
                }
                Step::Choose { a, b, t, f, .. } => {
                    pending.extend([a, b, t]);
                    pending.extend(f);
                }
                _ => {}
            }
        }
        resolved = std::mem::take(&mut lanes.known);
        image = lanes.image;
    }
    function.image_masks |= image;
    for lanes in wanted.values_mut() {
        lanes.sort_unstable();
    }
    let order: Vec<ValueId> = {
        let leaves = (0..function.values.len() as ValueId)
            .filter(|&id| function.value(id).op.is_leaf() && wanted.contains_key(&id));
        let placed = function
            .blocks
            .iter()
            .flat_map(|block| block.phis.iter().chain(&block.body).copied())
            .filter(|id| wanted.contains_key(id));
        leaves.chain(placed).collect()
    };
    let mut build = Build {
        function,
        after: HashMap::new(),
        entry: Vec::new(),
        made: HashMap::new(),
    };
    let mut phis: Vec<(ValueId, Lane)> = Vec::new();
    let mut new_phis: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    // Blocks are in reverse postorder, so what a value reads is made before
    // it; the inputs of a join are filled in afterwards.
    for id in order {
        for &lane in &wanted[&id] {
            let (_, lo, bits) = lane;
            let step = resolved
                .get(&lane)
                .map_or(Step::Leaf, |(_, step)| step.clone());
            let get = |build: &Build<'_>, lane: &Lane| {
                let at = resolved.get(lane).map_or(*lane, |&(at, _)| at);
                build.made.get(&at).copied()
            };
            let value = build.function.value(id);
            let made = match step {
                Step::Const(constant) => {
                    Some(build.place(id, Op::constant(constant), bits, Class::Int))
                }
                Step::Phi => {
                    let Op::Phi { var, .. } = value.op else {
                        unreachable!("a join")
                    };
                    let (origin, basis) = (value.origin, value.basis);
                    let phi = build.push(
                        Op::Phi {
                            var,
                            inputs: Box::new([]),
                        },
                        bits,
                        Class::Int,
                        origin,
                        basis,
                    );
                    phis.push((phi, lane));
                    new_phis.entry(id).or_default().push(phi);
                    Some(phi)
                }
                Step::Load => {
                    let Op::Load { mem, addr } = value.op else {
                        unreachable!("a load")
                    };
                    let mut added = Vec::new();
                    let addr = build.address(addr, u64::from(lo / 8), id, &mut added);
                    build.after.entry(id).or_default().extend(added);
                    Some(build.place(id, Op::Load { mem, addr }, bits, Class::Int))
                }
                Step::Scalar(op, integer_bits, args) => {
                    let args: Option<Box<[ValueId]>> =
                        args.iter().map(|arg| get(&build, arg)).collect();
                    args.map(|args| {
                        let name = build.intrinsic(ValueOp::X86Float {
                            op,
                            bits,
                            integer_bits,
                        });
                        build.place(id, Op::Intrinsic { name, args }, bits, Class::Int)
                    })
                }
                Step::Bitwise(op, a, b) => match (get(&build, &a), get(&build, &b)) {
                    (Some(a), Some(b)) => {
                        Some(build.place(id, Op::Bin(op, a, b), bits, Class::Int))
                    }
                    _ => None,
                },
                Step::Masked(op, a, constant) => get(&build, &a).map(|a| {
                    let sign = 1u128 << (bits - 1);
                    if (op == BinaryOp::Xor && constant == sign
                        || op == BinaryOp::And && constant == sign - 1)
                        && super::emit_text::lane_operation(build.function, a).is_none()
                    {
                        // As scalar code changes a sign, in a register:
                        // what says that the lane is a number.
                        let wide = build.place(
                            id,
                            Op::Ext {
                                signed: false,
                                v: a,
                            },
                            128,
                            Class::Int,
                        );
                        let mask = build.place(id, Op::constant(constant), 128, Class::Int);
                        let changed = build.place(id, Op::Bin(op, wide, mask), 128, Class::Int);
                        return build.place(
                            id,
                            Op::Extract { lo: 0, v: changed },
                            bits,
                            Class::Int,
                        );
                    }
                    let mask = build.place(id, Op::constant(constant), bits, Class::Int);
                    build.place(id, Op::Bin(op, a, mask), bits, Class::Int)
                }),
                Step::Shifted(op, a, count) => get(&build, &a).map(|a| {
                    let count = build.place(id, Op::constant(count), bits, Class::Int);
                    build.place(id, Op::Bin(op, a, count), bits, Class::Int)
                }),
                Step::Not(a) => {
                    get(&build, &a).map(|a| build.place(id, Op::Not(a), bits, Class::Int))
                }
                Step::Mask(pred, a, b) => match (get(&build, &a), get(&build, &b)) {
                    (Some(a), Some(b)) => {
                        let c = build.compare(id, pred, a, b, bits);
                        let t = build.place(id, Op::constant(mask(bits)), bits, Class::Int);
                        let f = build.place(id, Op::constant(0), bits, Class::Int);
                        Some(build.place(id, Op::Select { c, t, f }, bits, Class::Int))
                    }
                    _ => None,
                },
                Step::Choose { pred, a, b, t, f } => {
                    let zero = f.is_none();
                    let f = match &f {
                        Some(f) => get(&build, f),
                        None => None,
                    };
                    match (get(&build, &a), get(&build, &b), get(&build, &t)) {
                        (Some(a), Some(b), Some(t)) if zero || f.is_some() => {
                            let c = build.compare(id, pred, a, b, bits);
                            let f = f.unwrap_or_else(|| {
                                build.place(id, Op::constant(0), bits, Class::Int)
                            });
                            Some(build.place(id, Op::Select { c, t, f }, bits, Class::Int))
                        }
                        _ => None,
                    }
                }
                Step::Leaf | Step::Fail | Step::Same(..) => None,
            };
            // The bits the value has there.
            let made = made.unwrap_or_else(|| {
                if lo == 0 && build.function.value(id).bits == bits {
                    id
                } else {
                    build.place(id, Op::Extract { lo, v: id }, bits, Class::Int)
                }
            });
            build.made.insert(lane, made);
        }
    }
    let lane_of = |build: &Build<'_>, lane: Lane| {
        let at = resolved.get(&lane).map_or(lane, |&(at, _)| at);
        build.made[&at]
    };
    for (phi, (old, lo, bits)) in phis {
        let Op::Phi { inputs, .. } = &build.function.value(old).op else {
            unreachable!("a join")
        };
        let inputs: Box<[(BlockId, ValueId)]> = inputs
            .iter()
            .map(|&(block, input)| (block, lane_of(&build, (input, lo, bits))))
            .collect();
        if let Op::Phi { inputs: slot, .. } = &mut build.function.values[phi as usize].op {
            *slot = inputs;
        }
    }
    // The reads.
    let mut replaced: HashMap<ValueId, ValueId> = HashMap::new();
    let mut before: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    for (root, read) in roots {
        match root {
            Root::Lane(id) => {
                let made = lane_of(&build, read[0]);
                replaced.insert(id, made);
                // The instruction that took the lane reads what is made
                // here: a register it leaves that in holds no value of its
                // own (`calls::carry_return_registers`).
                if made as usize >= known {
                    let origin = build.function.value(id).origin;
                    let own = build.function.value(made).origin;
                    build.function.values[made as usize].origin =
                        build.function.origins.union(own, origin);
                }
            }
            Root::Store(id) => {
                let store = build.function.value(id).clone();
                let Op::Store { mem_in, addr, v } = store.op else {
                    continue;
                };
                let first = read[0].1;
                let mut mem = mem_in;
                let mut added = Vec::new();
                for (index, &lane) in read.iter().enumerate() {
                    let value = lane_of(&build, lane);
                    let offset = u64::from((lane.1 - first) / 8);
                    let addr = build.address(addr, offset, id, &mut added);
                    let op = Op::Store {
                        mem_in: mem,
                        addr,
                        v: value,
                    };
                    if index + 1 == read.len() {
                        // The store keeps its identity as the last: its
                        // memory state is the one later reads see.
                        build.function.values[id as usize].op = op;
                    } else {
                        mem = build.push(op, store.bits, store.class, store.origin, store.basis);
                        added.push(mem);
                    }
                }
                before.insert(id, added);
                if !build.function.split_reads.contains(&v) {
                    build.function.split_reads.push(v);
                }
            }
        }
    }
    let Build {
        function,
        mut after,
        entry,
        ..
    } = build;
    let results = |function: &Function, id: ValueId| {
        matches!(
            function.value(id).op,
            Op::CallResult { .. } | Op::Result { .. }
        )
    };
    for index in 0..function.blocks.len() {
        let body = std::mem::take(&mut function.blocks[index].body);
        let old_phis = function.blocks[index].phis.clone();
        let mut new = Vec::with_capacity(body.len());
        if index == 0 {
            new.extend(entry.iter().copied());
        }
        for phi in old_phis {
            new.extend(after.remove(&phi).unwrap_or_default());
            if let Some(added) = new_phis.remove(&phi) {
                function.blocks[index].phis.extend(added);
            }
        }
        // What reads the results of an instruction follows all of them.
        let mut waiting: Vec<ValueId> = Vec::new();
        for id in body {
            if !results(function, id) {
                new.append(&mut waiting);
            }
            new.extend(before.remove(&id).unwrap_or_default());
            new.push(id);
            let mut added = after.remove(&id).unwrap_or_default();
            if results(function, id) {
                waiting.append(&mut added);
            } else {
                new.append(&mut added);
            }
        }
        new.append(&mut waiting);
        function.blocks[index].body = new;
    }
    // A lane that is itself read through another one.
    let target = |mut id: ValueId| {
        for _ in 0..replaced.len() {
            match replaced.get(&id) {
                Some(&next) if next != id => id = next,
                _ => break,
            }
        }
        id
    };
    for value in &mut function.values {
        value.op.map_operands(target);
    }
    for block in &mut function.blocks {
        block.term.map_operands(target);
    }
    function.recount();
    true
}

/// A half of a 64-bit load that a scalar operation computes with is a
/// `float` in memory: the half is loaded alone, where the 64 bits are and
/// from the same memory. The wide load stays for what else reads it, a copy
/// as a rule. Whether any changed.
pub(crate) fn float_halves(function: &mut Function) -> bool {
    let half = |function: &Function, id: ValueId| match function.value(id).op {
        Op::Extract {
            lo: lo @ (0 | 32),
            v,
        } if function.value(id).bits == 32
            && function.value(v).bits == 64
            && !function.value(v).for_effect
            && matches!(function.value(v).op, Op::Load { .. }) =>
        {
            Some((v, lo))
        }
        _ => None,
    };
    let mut halves: BTreeSet<(ValueId, u8)> = BTreeSet::new();
    for value in &function.values {
        if let Op::Intrinsic { name, args } = &value.op
            && let Some(IntrinsicDef::Value {
                op: ValueOp::X86Float { op, bits: 32, .. },
            }) = function.intrinsics.get(*name as usize)
            && *op != X86FloatOp::FromSigned
        {
            halves.extend(args.iter().filter_map(|&arg| half(function, arg)));
        }
    }
    if halves.is_empty() {
        return false;
    }
    let mut build = Build {
        function,
        after: HashMap::new(),
        entry: Vec::new(),
        made: HashMap::new(),
    };
    for &(id, lo) in &halves {
        let Op::Load { mem, addr } = build.function.value(id).op else {
            continue;
        };
        let mut added = Vec::new();
        let addr = build.address(addr, u64::from(lo / 8), id, &mut added);
        build.after.entry(id).or_default().extend(added);
        let load = build.place(id, Op::Load { mem, addr }, 32, Class::Int);
        build.made.insert((id, lo, 32), load);
    }
    let Build {
        function,
        mut after,
        made,
        ..
    } = build;
    for block in &mut function.blocks {
        let body = std::mem::take(&mut block.body);
        for id in body {
            block.body.push(id);
            block.body.extend(after.remove(&id).unwrap_or_default());
        }
    }
    let replaced: HashMap<ValueId, ValueId> = (0..function.values.len() as ValueId)
        .filter_map(|id| {
            let (load, lo) = half(function, id)?;
            Some((id, *made.get(&(load, lo, 32))?))
        })
        .collect();
    let target = |id: ValueId| replaced.get(&id).copied().unwrap_or(id);
    for value in &mut function.values {
        value.op.map_operands(target);
    }
    for block in &mut function.blocks {
        block.term.map_operands(target);
    }
    // A register that holds the 64 bits was read.
    for &(id, _) in &halves {
        if !function.split_reads.contains(&id) {
            function.split_reads.push(id);
        }
    }
    function.recount();
    true
}

#[cfg(test)]
#[path = "vector_lanes_tests.rs"]
mod tests;
