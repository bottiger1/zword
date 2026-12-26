//! The x87 partial remainder loop as one complete remainder.
//!
//! FPREM (FPREM1) reduces the exponent difference of its operands by at
//! most 63 per execution and sets C2 in the status word while the
//! reduction is incomplete. Compilers therefore compute `fmod` (and
//! `remainder`) on the x87 stack with a loop of one instruction and a test
//! of C2:
//!
//! ```text
//! L:  fprem
//!     fnstsw ax
//!     test ah, 4
//!     jne L
//! ```
//!
//! The value the loop leaves in ST0 is the complete remainder of the value
//! it entered with by the divisor, the same divisor in every round: what
//! one FPREM would give were its reduction never cut short. This pass finds
//! such a loop (a block that branches to itself on C2 of its one partial
//! remainder and leaves the divisor unchanged) and replaces the partial
//! remainder with the complete one of the entry value
//! ([`X86FloatOp::Remainder`]), its status update with the status the loop
//! leaves ([`X87Op::Remainder`]), and the loop's branch with the constant
//! that leaves it. Constant propagation then removes the back edge. Every
//! other value of the block must then be that of the last round: computed
//! from those two and from values the loop does not change (a register
//! whose low bits each round overwrites, as `fnstsw ax` does `rax`'s,
//! included).
//!
//! A complete remainder of two singles (doubles) widened to double extended
//! and rounded back to their format is then the remainder in that format,
//! `fmodf` (`fmod`): the remainder is exact in the operands' format.
//!
//! That the branch is taken exactly when C2 is set is proved by evaluating
//! its condition on every one of the 65536 status words, with every other
//! input unknown: a condition that depends on anything else, or that the
//! evaluation cannot decide, leaves the loop as it is.

use super::hir::{
    BlockId, Class, CondCode, Flag, Function, IntrinsicDef, Op, Pred, Terminator, Value, ValueId,
    ValueOp, X86Cc,
};
use super::origin::Basis;
use super::rules::X87_REMAINDER;
use crate::ir::{BinaryOp, Effect, FlagRule, X86FloatOp, X87Op};
use crate::ssa::Variable;

/// C2, bit 10 of the x87 status word.
const C2: u128 = 1 << 10;
/// Expression nodes one evaluation of the condition visits at most.
const MAX_NODES: usize = 64;

/// Rewrite every such loop. Returns whether anything changed.
pub fn run(function: &mut Function) -> bool {
    if !function.intrinsics.iter().any(|def| {
        matches!(
            def,
            IntrinsicDef::Value {
                op: ValueOp::X86Float {
                    op: X86FloatOp::X87PartialRemainder { .. } | X86FloatOp::Remainder { .. },
                    ..
                }
            }
        )
    }) {
        return false;
    }
    function.recount();
    let mut changed = false;
    for block in 0..function.blocks.len() as BlockId {
        if let Some(found) = find(function, block) {
            apply(function, block, found);
            changed = true;
        }
    }
    changed |= narrow(function);
    if changed {
        function.recount();
    }
    changed
}

/// A remainder of two singles or two doubles widened to double extended
/// and rounded back to their format is the remainder in that format:
/// `fmodf(a, b)` (`remainderf`), and `fmod` for doubles. The remainder of
/// two values of a format is exact in it, so neither the widening nor the
/// rounding (whatever the control word) changes it.
fn narrow(function: &mut Function) -> bool {
    let mut rewrites = Vec::new();
    for id in 0..function.values.len() as ValueId {
        let Some((X86FloatOp::X87Round, bits, args)) = x87_operation(function, id) else {
            continue;
        };
        let (&[remainder, _] | &[remainder]) = args.as_slice() else {
            continue;
        };
        if !matches!(bits, 32 | 64) {
            continue;
        }
        let Some((X86FloatOp::Remainder { ieee }, 80, operands)) =
            x87_operation(function, remainder)
        else {
            continue;
        };
        let narrowed: Option<Vec<Result<ValueId, u128>>> = operands
            .iter()
            .map(|&operand| narrow_operand(function, operand, bits))
            .collect();
        if let (Some(narrowed), 2) = (narrowed, operands.len()) {
            rewrites.push((id, ieee, bits, narrowed));
        }
    }
    let changed = !rewrites.is_empty();
    for (id, ieee, bits, narrowed) in rewrites {
        let origin = function.value(id).origin;
        let args: Vec<ValueId> = narrowed
            .into_iter()
            .map(|operand| match operand {
                Ok(value) => value,
                Err(constant) => {
                    function.values.push(Value {
                        op: Op::constant(constant),
                        bits,
                        class: Class::Int,
                        origin,
                        basis: Basis::Derived,
                        uses: 0,
                        tainted: false,
                        address: 0,
                        for_effect: false,
                        pinned: false,
                        rule: Some(X87_REMAINDER),
                    });
                    (function.values.len() - 1) as ValueId
                }
            })
            .collect();
        let name = value_intrinsic(
            function,
            ValueOp::X86Float {
                op: X86FloatOp::Remainder { ieee },
                bits,
                integer_bits: None,
            },
        );
        let value = &mut function.values[id as usize];
        value.op = Op::Intrinsic {
            name,
            args: args.into_boxed_slice(),
        };
        value.rule = Some(X87_REMAINDER);
    }
    changed
}

/// The x87 operation `id` computes: its operation, width and operands.
fn x87_operation(function: &Function, id: ValueId) -> Option<(X86FloatOp, u16, Vec<ValueId>)> {
    let Op::Intrinsic { name, args } = &function.value(id).op else {
        return None;
    };
    match function.intrinsics.get(*name as usize)? {
        IntrinsicDef::Value {
            op: ValueOp::X86Float { op, bits, .. },
        } if op.is_x87() => Some((*op, *bits, args.to_vec())),
        _ => None,
    }
}

/// The value of `bits` a widening to double extended widened, or the
/// constant of `bits` with the same value as a widened constant.
fn narrow_operand(function: &Function, id: ValueId, bits: u16) -> Option<Result<ValueId, u128>> {
    let (X86FloatOp::X87Extend, 80, args) = x87_operation(function, id)? else {
        return None;
    };
    let &[inner] = args.as_slice() else {
        return None;
    };
    let value = function.value(inner);
    if value.bits == bits && value.class == Class::Int {
        return Some(Ok(inner));
    }
    let Op::Const(constant) = value.op else {
        return None;
    };
    let wide = crate::x87_float::extend(constant.get(), value.bits)?;
    let (narrow, inexact, _) =
        crate::x87_float::round(wide, bits, crate::x87_float::Rounding::Nearest)?;
    (!inexact && crate::x87_float::extend(narrow, bits) == Some(wide)).then_some(Err(narrow))
}

/// The intrinsic of `op`, added to the function's list when it is new.
fn value_intrinsic(function: &mut Function, op: ValueOp) -> super::hir::IntrinsicId {
    match function
        .intrinsics
        .iter()
        .position(|def| matches!(def, IntrinsicDef::Value { op: known } if *known == op))
    {
        Some(index) => index as _,
        None => {
            function.intrinsics.push(IntrinsicDef::Value { op });
            (function.intrinsics.len() - 1) as _
        }
    }
}

/// A loop the pass rewrites.
struct Found {
    remainder: ValueId,
    /// The status update of the partial remainder.
    effect: ValueId,
    ieee: bool,
    dividend: ValueId,
    divisor: ValueId,
    cond: ValueId,
    /// The constant the branch condition has when the loop is left.
    exit: u128,
}

fn find(function: &Function, block: BlockId) -> Option<Found> {
    let data = function.blocks.get(block as usize)?;
    let Terminator::Branch { cond, then_, else_ } = data.term else {
        return None;
    };
    // Taken back to the loop when the condition is `loops`.
    let loops = match (then_ == block, else_ == block) {
        (true, false) => 1,
        (false, true) => 0,
        _ => return None,
    };
    if data.preds.len() != 2 || !data.preds.contains(&block) {
        return None;
    }
    let entry = *data.preds.iter().find(|&&pred| pred != block)?;
    let input = |phi: ValueId, from: BlockId| -> Option<ValueId> {
        let Op::Phi { inputs, .. } = &function.value(phi).op else {
            return None;
        };
        inputs
            .iter()
            .find(|(pred, _)| *pred == from)
            .map(|&(_, value)| value)
    };
    // The one partial remainder and the one status update of the block.
    let mut remainder = None;
    let mut status = None;
    for &id in &data.body {
        match &function.value(id).op {
            Op::Intrinsic { name, args } => match function.intrinsics.get(*name as usize)? {
                IntrinsicDef::Value {
                    op:
                        ValueOp::X86Float {
                            op: X86FloatOp::X87PartialRemainder { ieee },
                            bits: 80,
                            ..
                        },
                } if args.len() == 2 && remainder.is_none() => {
                    remainder = Some((id, *ieee, args[0], args[1]));
                }
                IntrinsicDef::Effect { effect, writes, .. }
                    if status.is_none()
                        && matches!(
                            effect.as_ref(),
                            Effect::X87 {
                                op: X87Op::PartialRemainder { .. },
                                ..
                            }
                        ) =>
                {
                    let &last = writes.last()?;
                    let is_status = matches!(
                        function.vars.get(usize::from(last)).map(|var| &var.variable),
                        Some(Variable::Register { root }) if root.as_str() == "x87_status"
                    );
                    is_status.then_some(())?;
                    status = Some((id, (writes.len() - 1) as u8));
                }
                _ => return None,
            },
            Op::Result { .. }
            | Op::Const(_)
            | Op::Bin(..)
            | Op::Not(_)
            | Op::Ext { .. }
            | Op::Extract { .. }
            | Op::Insert { .. }
            | Op::Flags { .. }
            | Op::FlagBit { .. }
            | Op::Cond { .. }
            | Op::Cmp { .. } => {}
            _ => return None,
        }
    }
    let (remainder, ieee, dividend, divisor) = remainder?;
    let (effect, index) = status?;
    // The status word the update gives.
    let word = data.body.iter().copied().find(|&id| {
        matches!(function.value(id).op, Op::Result { of, index: at } if of == effect && at == index)
    })?;
    // The dividend is the loop's ST0: the entry value, then the remainder.
    (data.phis.contains(&dividend) && input(dividend, block) == Some(remainder)).then_some(())?;
    let dividend = input(dividend, entry)?;
    // The divisor is the same in every round.
    let divisor = if data.phis.contains(&divisor) {
        (input(divisor, block) == Some(divisor)).then_some(())?;
        input(divisor, entry)?
    } else {
        (!data.body.contains(&divisor)).then_some(())?;
        divisor
    };
    // Every value of the block is then that of the loop's last round: the
    // remainder and the status are those of the complete reduction, and
    // the rest is computed from them and from values the loop does not
    // change. A join of the block that changes in the loop is read only
    // where the rewrite replaces it (the dividend by the remainder and the
    // status update, the status by the update) or into the field the next
    // round's value overwrites (`ax` of `rax`).
    let varying = |id: ValueId| data.phis.contains(&id) && input(id, block) != Some(id);
    let allowed = |phi: ValueId, user: ValueId| -> bool {
        let Some(next) = input(phi, block) else {
            return false;
        };
        if next == remainder {
            return user == remainder || user == effect;
        }
        if next == word {
            return user == effect;
        }
        user == next
            && data.body.contains(&next)
            && matches!(function.value(next).op, Op::Insert { into, .. } if into == phi)
    };
    let mut wrong = false;
    for other in &function.blocks {
        for &user in other.phis.iter().chain(&other.body) {
            function.value(user).op.for_each_operand(|operand| {
                if varying(operand) && !allowed(operand, user) {
                    wrong = true;
                }
            });
        }
        other.term.for_each_operand(|operand| {
            if varying(operand) && operand != cond {
                wrong = true;
            }
        });
    }
    if wrong || function.value(cond).uses != 1 || !data.body.contains(&cond) {
        return None;
    }
    // The branch goes back exactly when C2 is set.
    for word_value in 0..=u16::MAX {
        let c2 = u128::from(word_value) & C2 != 0;
        let mut nodes = 0;
        let (value, known) = evaluate(function, cond, word, word_value, &mut nodes)?;
        if known & 1 == 0 || (value & 1 == loops) != c2 {
            return None;
        }
    }
    Some(Found {
        remainder,
        effect,
        ieee,
        dividend,
        divisor,
        cond,
        exit: 1 - loops,
    })
}

fn apply(function: &mut Function, block: BlockId, found: Found) {
    let name = value_intrinsic(
        function,
        ValueOp::X86Float {
            op: X86FloatOp::Remainder { ieee: found.ieee },
            bits: 80,
            integer_bits: None,
        },
    );
    let remainder = &mut function.values[found.remainder as usize];
    remainder.op = Op::Intrinsic {
        name,
        args: Box::new([found.dividend, found.divisor]),
    };
    remainder.rule = Some(X87_REMAINDER);
    // The status update gives what the loop leaves.
    if let Op::Intrinsic { name, .. } = function.value(found.effect).op
        && let Some(IntrinsicDef::Effect {
            effect,
            reads,
            writes,
            side_effect,
        }) = function.intrinsics.get(name as usize).cloned()
        && let Effect::X87 { operands, .. } = *effect
    {
        let def = IntrinsicDef::Effect {
            effect: Box::new(Effect::X87 {
                op: X87Op::Remainder { ieee: found.ieee },
                operands,
            }),
            reads,
            writes,
            side_effect,
        };
        let id = match function.intrinsics.iter().position(|known| *known == def) {
            Some(index) => index,
            None => {
                function.intrinsics.push(def);
                function.intrinsics.len() - 1
            }
        };
        if let Op::Intrinsic { name, .. } = &mut function.values[found.effect as usize].op {
            *name = id as _;
        }
    }
    let origin = function.value(found.remainder).origin;
    let cond = &mut function.values[found.cond as usize];
    cond.origin = function.origins.union(cond.origin, origin);
    cond.op = Op::constant(found.exit);
    cond.class = Class::Int;
    cond.rule = Some(X87_REMAINDER);
    function.blocks[block as usize]
        .body
        .retain(|&id| id != found.cond);
}

fn mask(bits: u16) -> u128 {
    if bits >= 128 {
        u128::MAX
    } else {
        (1 << bits) - 1
    }
}

/// The known bits of `id` when the status word `word` is `value`: the
/// value and the mask of the bits it determines. `None` past the node
/// budget.
fn evaluate(
    function: &Function,
    id: ValueId,
    word: ValueId,
    value: u16,
    nodes: &mut usize,
) -> Option<(u128, u128)> {
    *nodes += 1;
    if *nodes > MAX_NODES {
        return None;
    }
    let bits = function.value(id).bits;
    let all = mask(bits);
    if id == word {
        return Some((u128::from(value) & all, all));
    }
    let mut eval = |id: ValueId| evaluate(function, id, word, value, nodes);
    Some(match &function.value(id).op {
        Op::Const(constant) => (constant.get() & all, all),
        Op::Extract { lo, v } => {
            let (v, known) = eval(*v)?;
            ((v >> lo) & all, (known >> lo) & all)
        }
        Op::Insert { lo, into, v } => {
            let width = function.value(*v).bits;
            let field = mask(width) << lo;
            let (into, into_known) = eval(*into)?;
            let (v, v_known) = eval(*v)?;
            (
                ((into & !field) | ((v << lo) & field)) & all,
                ((into_known & !field) | ((v_known << lo) & field)) & all,
            )
        }
        Op::Ext { signed: false, v } => {
            let width = function.value(*v).bits;
            let (v, known) = eval(*v)?;
            (v, known | (all & !mask(width)))
        }
        Op::Not(v) => {
            let (v, known) = eval(*v)?;
            (!v & all, known)
        }
        Op::Bin(op, left, right) => {
            let amount_bits = function.value(*right).bits;
            let (a, a_known) = eval(*left)?;
            let (b, b_known) = eval(*right)?;
            match op {
                BinaryOp::And => (a & b, (a_known & b_known) | (a_known & !a) | (b_known & !b)),
                BinaryOp::Or => (a | b, (a_known & b_known) | (a_known & a) | (b_known & b)),
                BinaryOp::Xor => ((a ^ b) & all, a_known & b_known),
                BinaryOp::ShiftRight | BinaryOp::ShiftLeft if b_known == mask(amount_bits) => {
                    let amount = u32::try_from(b).ok().filter(|&n| n < u32::from(bits))?;
                    if *op == BinaryOp::ShiftRight {
                        (a >> amount, (a_known >> amount) | (all & !(all >> amount)))
                    } else {
                        (
                            (a << amount) & all,
                            ((a_known << amount) | mask(amount as u16)) & all,
                        )
                    }
                }
                _ => (0, 0),
            }
        }
        Op::Cmp { pred, a, b } => {
            let width = mask(function.value(*a).bits);
            let (a, a_known) = eval(*a)?;
            let (b, b_known) = eval(*b)?;
            let both = a_known & b_known;
            let differs = (a ^ b) & both != 0;
            let decided = differs || (a_known & width == width && b_known & width == width);
            match pred {
                Pred::Eq if decided => (u128::from(!differs), 1),
                Pred::Ne if decided => (u128::from(differs), 1),
                _ => (0, 0),
            }
        }
        // ZF of a logic flags tuple: whether the result is zero.
        Op::Cond {
            cc: CondCode::X86(cc @ (X86Cc::E | X86Cc::Ne)),
            flags,
        } => {
            let zero = zero_flag(function, *flags, &mut eval)?;
            match zero {
                Some(zero) => (u128::from(zero == (*cc == X86Cc::E)), 1),
                None => (0, 0),
            }
        }
        Op::FlagBit {
            which: Flag::Zero,
            flags,
        } => match zero_flag(function, *flags, &mut eval)? {
            Some(zero) => (u128::from(zero), 1),
            None => (0, 0),
        },
        _ => (0, 0),
    })
}

/// ZF of an x86 logic or subtraction flags tuple when the known bits decide
/// it; `Some(None)` when they do not.
fn zero_flag(
    function: &Function,
    flags: ValueId,
    eval: &mut impl FnMut(ValueId) -> Option<(u128, u128)>,
) -> Option<Option<bool>> {
    let Op::Flags { rule, op, a, b, .. } = &function.value(flags).op else {
        return Some(None);
    };
    let width = mask(function.value(*a).bits);
    let (b, b_known) = eval(*b)?;
    let (a, a_known) = eval(*a)?;
    let (result, known) = match (rule, op) {
        (FlagRule::X86Logic, BinaryOp::And) => {
            (a & b, (a_known & b_known) | (a_known & !a) | (b_known & !b))
        }
        // CMP: zero exactly when the operands are equal.
        (FlagRule::X86Subtract, BinaryOp::Subtract) => ((a ^ b) & width, a_known & b_known),
        _ => return Some(None),
    };
    let result = result & width;
    let known = known & width;
    Some(if result & known != 0 {
        Some(false)
    } else if known == width {
        Some(true)
    } else {
        None
    })
}

#[cfg(test)]
#[path = "x87_remainder_tests.rs"]
pub(crate) mod tests;
