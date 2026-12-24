//! Which C function a forward `rep movs` is: `memcpy` where nothing shows
//! that its ranges overlap, `memmove` where the destination starts a known
//! distance below the source, and the instruction itself (`__movsq`) where
//! the destination may start inside the source.
//!
//! `rep movs` with the direction flag clear copies element by element, from
//! the lowest address up, and each element read sees the elements written
//! before it (Intel SDM, "REP/REPE/REPZ/REPNE/REPNZ", "MOVS"). With the
//! destination `d` bytes above the source and more than `d` bytes to copy
//! that repeats the first `d` bytes: MSVC writes `for (i = a; i < n; i++)
//! p[i] = v` for a 16-byte `v` as a store of the first element and `rep
//! movsq` from it to the next, and an LZ decoder copies a match with
//! `__movsb(out, out - distance, length)`. `memcpy` has no meaning there and
//! `memmove` another one. With the destination below the source no element is
//! written before it is read, which is what `memmove` gives.
//!
//! `memcpy` stays for two addresses with nothing in common: compilers write
//! `rep movs` for the copies C declares disjoint (`memcpy`, an assignment of
//! structures).

use super::hir::{Class, Function, Op, SlotId, ValueId, VarId};
use crate::ir::BinaryOp;

/// What a forward `rep movs` does with its two ranges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Overlap {
    /// Nothing shows an overlap, or there is none.
    Apart,
    /// The destination starts below the source (or at it).
    Down,
    /// The destination starts this many bytes above the source, and the
    /// length is larger or not known.
    Repeats(u64),
    /// Both addresses are computed from one value and how far apart they are
    /// is not known.
    Unknown,
}

/// Operations followed from one address.
const MAX_STEPS: usize = 64;

/// What a sum is made of besides its constant: a value, a register the
/// function received, or the address of a frame slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Term {
    Value(ValueId),
    Entry(VarId),
    Slot(SlotId),
}

/// A 64-bit address as a constant and terms times their factors, modulo
/// 2^64.
#[derive(Debug, Default)]
struct Sum {
    constant: u64,
    terms: Vec<(Term, u64)>,
}

/// The low 64 bits of a constant of at most 64 bits.
fn constant(function: &Function, id: ValueId) -> Option<u64> {
    let value = function.value(id);
    match value.op {
        Op::Const(constant) if value.bits <= 64 => {
            Some((constant.get() & super::eval::mask(value.bits)) as u64)
        }
        _ => None,
    }
}

impl Sum {
    fn add(&mut self, term: Term, factor: u64) {
        match self.terms.iter_mut().find(|(known, _)| *known == term) {
            Some((_, held)) => *held = held.wrapping_add(factor),
            None => self.terms.push((term, factor)),
        }
    }

    fn of(function: &Function, address: ValueId) -> Self {
        let mut sum = Self::default();
        let mut work = vec![(address, 1_u64)];
        let mut steps = 0;
        while let Some((id, factor)) = work.pop() {
            let value = function.value(id);
            let constant = |id: ValueId| constant(function, id);
            steps += 1;
            if value.class == Class::Int && value.bits == 64 && steps <= MAX_STEPS {
                match value.op {
                    Op::Const(_) => {
                        if let Some(constant) = constant(id) {
                            sum.constant = sum.constant.wrapping_add(constant.wrapping_mul(factor));
                            continue;
                        }
                    }
                    Op::LiveIn(var) => {
                        sum.add(Term::Entry(var), factor);
                        continue;
                    }
                    Op::SlotAddr(slot) => {
                        sum.add(Term::Slot(slot), factor);
                        continue;
                    }
                    Op::Bin(BinaryOp::Add, a, b) => {
                        work.extend([(a, factor), (b, factor)]);
                        continue;
                    }
                    Op::Bin(BinaryOp::Subtract, a, b) => {
                        work.extend([(a, factor), (b, factor.wrapping_neg())]);
                        continue;
                    }
                    Op::Bin(BinaryOp::Multiply, a, b) => {
                        if let Some((other, times)) = constant(b)
                            .map(|times| (a, times))
                            .or_else(|| constant(a).map(|times| (b, times)))
                        {
                            work.push((other, factor.wrapping_mul(times)));
                            continue;
                        }
                    }
                    Op::Bin(BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft, a, b) => {
                        if let Some(by) = constant(b).filter(|by| *by < 64) {
                            work.push((a, factor.wrapping_mul(1 << by)));
                            continue;
                        }
                    }
                    _ => {}
                }
            }
            sum.add(Term::Value(id), factor);
        }
        sum
    }
}

/// At most how many bytes `count` elements are; `None` when any number.
fn longest(function: &Function, count: ValueId, bytes: u64) -> Option<u64> {
    let constant = |id: ValueId| constant(function, id);
    let most = match function.value(count).op {
        Op::Const(_) => constant(count)?,
        Op::Bin(BinaryOp::And, a, b) => constant(a).or_else(|| constant(b))?,
        Op::Ext { signed: false, v } => return longest(function, v, bytes),
        _ => return None,
    };
    most.checked_mul(bytes)
}

fn greatest_common_divisor(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// How the ranges of a forward copy of `count` elements of `bytes` bytes
/// from `source` to `destination` lie.
pub(crate) fn copy(
    function: &Function,
    destination: ValueId,
    source: ValueId,
    count: ValueId,
    bytes: u64,
) -> Overlap {
    let (to, from) = (Sum::of(function, destination), Sum::of(function, source));
    let most = longest(function, count, bytes);
    let above = to.constant.wrapping_sub(from.constant);
    let mut apart: Vec<(Term, u64)> = to.terms.clone();
    let mut shared = false;
    for &(term, factor) in &from.terms {
        match apart.iter_mut().find(|(known, _)| *known == term) {
            Some((_, held)) => {
                shared |= factor != 0 && *held != 0;
                *held = held.wrapping_sub(factor);
            }
            None => apart.push((term, factor.wrapping_neg())),
        }
    }
    apart.retain(|&(_, factor)| factor != 0);
    if apart.is_empty() {
        let distance = above.cast_signed();
        return match most {
            Some(most) if distance != 0 && distance.unsigned_abs() >= most => Overlap::Apart,
            _ if distance <= 0 => Overlap::Down,
            _ => Overlap::Repeats(above),
        };
    }
    if !shared {
        return Overlap::Apart;
    }
    // Elements of one array: the distance is `above` plus a multiple of the
    // step, and no such number is less than the length either way, or only 0
    // is (an element assigned to itself).
    if let Some(most) = most {
        let step = apart.iter().fold(0, |step, &(_, factor)| {
            greatest_common_divisor(step, factor.cast_signed().unsigned_abs())
        });
        let rest = above.cast_signed().rem_euclid(step.cast_signed().max(1)) as u64;
        if step.cast_signed() > 0
            && (rest == 0 && most <= step || rest >= most && step - rest >= most)
        {
            return Overlap::Apart;
        }
    }
    Overlap::Unknown
}

#[cfg(test)]
#[path = "inline_copy_tests.rs"]
mod tests;
