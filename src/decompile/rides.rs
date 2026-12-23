//! Assignments printed inside the test that reads them.
//!
//! `if (a) X else { v = load; if (v == 5) X else Y }` runs `X` exactly when
//! `a || (v = load) == 5` holds, so `X` can print once. The assignment has
//! to print in the condition, in the place where the test reads `v`. That
//! says the same only where
//!
//! * the assignment does nothing else (a load or an operation on values: no
//!   call and no store), so that its place among the operands of the test
//!   does not matter;
//! * the test reads `v` exactly once, or C would leave open which read
//!   comes first, and reads it whenever it is evaluated: not in one arm of
//!   a `?:`.
//!
//! The printer checks both again on what it prints. Where they do not hold
//! the function is laid out again without that assignment among those
//! (`Riders`): the layout counted on the test.

use super::dom::NONE;
use super::emit::{Cond, Stmt, VarIx};
use super::hir::{Class, Function, Op, ValueId};
use crate::ir::BinaryOp;

/// Values of a test looked at.
const MAX_READS: usize = 32;

/// The assignments a layout may count on in tests.
#[derive(Debug, Clone, Default)]
pub(crate) enum Riders {
    #[default]
    None,
    /// All that fit but those of these variables, which the printer could
    /// not print there.
    Except(Vec<VarIx>),
}

impl Riders {
    pub(super) fn allow(&self, statement: &Stmt) -> bool {
        match (self, statement) {
            (Self::Except(out), Stmt::Assign { var, .. }) => !out.contains(var),
            _ => false,
        }
    }
}

/// Whether a statement may print in the test right behind it.
pub(super) fn rides(function: &Function, var_of: &[u32], statement: &Stmt, cond: &Cond) -> bool {
    let Stmt::Assign { var, value } = *statement else {
        return false;
    };
    let source = function.value(value);
    // (Where an atomic operation prints decides where its old value is
    // assigned.)
    source.class == Class::Int
        && source.bits <= 64
        && function.atomics.is_empty()
        && plain(&source.op)
        && reads(function, var_of, cond.value, var) == Some(1)
}

/// Whether an operation prints each operand once and always evaluates it.
fn plain(op: &Op) -> bool {
    match op {
        Op::Const(_)
        | Op::LiveIn(_)
        | Op::SlotAddr(_)
        | Op::Not(_)
        | Op::Neg(_)
        | Op::Ext { .. }
        | Op::Extract { .. }
        | Op::Cmp { .. }
        | Op::Load { .. } => true,
        Op::Bin(operator, ..) => matches!(
            operator,
            BinaryOp::Add
                | BinaryOp::Subtract
                | BinaryOp::Multiply
                | BinaryOp::Xor
                | BinaryOp::And
                | BinaryOp::Or
                | BinaryOp::ShiftLeft
                | BinaryOp::ShiftRight
                | BinaryOp::ShiftArithmeticRight
                | BinaryOp::X86ShiftLeft
                | BinaryOp::X86ShiftRight
                | BinaryOp::X86ShiftArithmeticRight
        ),
        _ => false,
    }
}

/// How often the printed value `id` reads `var`; `None` when something in
/// it may print an operand twice or not evaluate it.
fn reads(function: &Function, var_of: &[u32], id: ValueId, var: VarIx) -> Option<usize> {
    let mut left = vec![id];
    let mut count = 0;
    for _ in 0..MAX_READS {
        let Some(id) = left.pop() else {
            return Some(count);
        };
        match var_of.get(id as usize) {
            Some(&own) if own != NONE => count += usize::from(own == var),
            _ => {
                let op = &function.value(id).op;
                if !plain(op) {
                    return None;
                }
                match op {
                    Op::Load { addr, .. } => left.push(*addr),
                    _ => op.for_each_operand(|operand| left.push(operand)),
                }
            }
        }
    }
    None
}
