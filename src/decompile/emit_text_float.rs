//! Scalar SSE floating point as C (the readable-text layer).
//!
//! An x86 SSE scalar operation whose operands are values
//! ([`ValueOp::X86Float`], `rules::x86_float_value`) is the C operation of
//! its lane type: `a + b`, `a < b ? a : b` (MINSS), `sqrtf(a)`, `(float)d`,
//! `(int32_t)f` (CVTTSS2SI), and a relation of a compare's operands is C's
//! comparison: `a < b`, `!(a >= b)`, `isunordered(a, b)`. Each prints what a
//! C compiler targeting SSE compiles to exactly that instruction, under the
//! default MXCSR the function's assumptions line states.
//!
//! A value the operations give is `float` or `double`; a variable that
//! holds only such values is declared so. Where an operation reads a value
//! that is not one, the text says how the bits become the lane: a load
//! through a `float *`, `_mm_cvtss_f32` of an XMM register, a literal of a
//! constant, `__float_from_bits` of anything else. Where an integer is
//! expected of a float, `__float_bits` gives its bits.

use super::*;
use crate::decompile::hir::{FloatPred, ValueOp};
use crate::ir::X86FloatOp;

/// The C type of a lane.
pub(super) fn float_type(bits: u16) -> &'static str {
    if bits == 32 { "float" } else { "double" }
}

/// The operation, lane width and integer width of a value intrinsic that is
/// an x86 SSE scalar operation.
pub(super) fn x86_float_op(
    function: &Function,
    id: ValueId,
) -> Option<(X86FloatOp, u16, Option<u16>)> {
    let Op::Intrinsic { name, .. } = function.value(id).op else {
        return None;
    };
    match function.intrinsics.get(name as usize)? {
        IntrinsicDef::Value {
            op:
                ValueOp::X86Float {
                    op,
                    bits,
                    integer_bits,
                },
        } => Some((*op, *bits, *integer_bits)),
        _ => None,
    }
}

/// The lane width of a value an x86 SSE scalar operation gives as a lane
/// (not a comparison's flags or a conversion's integer).
pub(super) fn lane_bits(function: &Function, id: ValueId) -> Option<u16> {
    let (op, bits, _) = x86_float_op(function, id)?;
    (!op.is_comparison() && !op.to_integer()).then_some(bits)
}

/// The lane type of each variable of the tree: the width every value it
/// holds is a lane of, a join of lanes included.
pub(super) fn float_vars(function: &Function, tree: &Tree) -> Vec<Option<u16>> {
    let count = function.values.len();
    // Phis whose every input is a lane of one width, to a fixed point.
    let mut lane: Vec<Option<u16>> = (0..count as ValueId)
        .map(|id| lane_bits(function, id))
        .collect();
    let phis: Vec<ValueId> = function
        .blocks
        .iter()
        .flat_map(|block| block.phis.iter().copied())
        .filter(|&phi| matches!(function.value(phi).bits, 32 | 64))
        .collect();
    for &phi in &phis {
        lane[phi as usize] = Some(function.value(phi).bits);
    }
    loop {
        let mut changed = false;
        for &phi in &phis {
            let Some(bits) = lane[phi as usize] else {
                continue;
            };
            let Op::Phi { inputs, .. } = &function.value(phi).op else {
                continue;
            };
            if inputs
                .iter()
                .any(|&(_, input)| lane[input as usize] != Some(bits))
            {
                lane[phi as usize] = None;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    let mut vars: Vec<Option<Option<u16>>> = vec![None; tree.vars.len()];
    for id in 0..count as ValueId {
        let Some(var) = tree.var(id) else {
            continue;
        };
        let slot = &mut vars[var as usize];
        *slot = Some(match *slot {
            None => lane[id as usize],
            Some(known) if known == lane[id as usize] => known,
            Some(_) => None,
        });
    }
    vars.into_iter().map(Option::flatten).collect()
}

/// Whether the function prints an x86 SSE scalar operation as C.
pub(super) fn prints_float_operations(function: &Function, tree: &Tree) -> bool {
    (0..function.values.len() as ValueId).any(|id| {
        // A relation prints the compare's operands in place of the compare.
        let operation = match function.value(id).op {
            Op::FloatCmp { compare, .. } => x86_float_op(function, compare).is_some(),
            _ => x86_float_op(function, id).is_some(),
        };
        operation
            && tree
                .kind
                .get(id as usize)
                .is_some_and(|kind| *kind != Kind::Skip)
    })
}

/// A lane constant as a C literal that reads back to the same bits:
/// `0.5f`, `-2.0`; `None` for a NaN, an infinity or a subnormal number.
fn float_literal(value: u128, bits: u16) -> Option<String> {
    if bits == 32 {
        let float = f32::from_bits(value as u32);
        (float.is_finite() && (float == 0.0 || float.is_normal())).then(|| format!("{float:?}f"))
    } else {
        let float = f64::from_bits(value as u64);
        (float.is_finite() && (float == 0.0 || float.is_normal())).then(|| format!("{float:?}"))
    }
}

impl Printer<'_> {
    /// The lane width a value prints as: its variable's type, or the
    /// operation's.
    pub(super) fn float_bits(&self, id: ValueId) -> Option<u16> {
        if !self.floats {
            return None;
        }
        match self.tree.var(id) {
            Some(var) => self.float_vars.get(var as usize).copied().flatten(),
            None => lane_bits(self.function, id),
        }
    }

    /// The type of a variable that holds lanes.
    pub(super) fn float_var_type(&self, var: VarIx) -> Option<&'static str> {
        if !self.floats {
            return None;
        }
        self.float_vars
            .get(var as usize)
            .copied()
            .flatten()
            .map(float_type)
    }

    /// `__float_bits(x)`: the bits of a lane where an integer is read.
    pub(super) fn float_as_bits(
        &mut self,
        line: &mut Line,
        id: ValueId,
        bits: u16,
        operation: bool,
    ) {
        let value = self.function.value(id);
        let name = if bits == 32 {
            "__float_bits"
        } else {
            "__double_bits"
        };
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        if operation {
            self.operation(line, id, TOP);
        } else {
            self.float_ok = true;
            self.operand(line, id, TOP);
        }
        line.text.push(')');
    }

    /// The value assigned to a variable of lanes of `bits`, printed as its
    /// operation.
    pub(super) fn lane_value(&mut self, line: &mut Line, id: ValueId, bits: u16) {
        if lane_bits(self.function, id) == Some(bits) {
            self.operation(line, id, TERNARY);
            return;
        }
        let value = self.function.value(id);
        let name = if bits == 32 {
            "__float_from_bits"
        } else {
            "__double_from_bits"
        };
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        self.operation(line, id, TOP);
        line.text.push(')');
    }

    /// A value read as a lane of `bits`, binding at least as tightly as
    /// `min`.
    pub(super) fn lane_operand(&mut self, line: &mut Line, id: ValueId, bits: u16, min: u8) {
        if self.float_bits(id) == Some(bits) {
            self.float_ok = true;
            self.operand(line, id, min);
            return;
        }
        let function = self.function;
        let value = function.value(id);
        if let Some(constant) = self.constant(id)
            && self.tree.var(id).is_none()
            && let Some(text) = float_literal(constant, bits)
        {
            self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
            return;
        }
        if self.tree.var(id).is_none() && value.bits == bits {
            match value.op {
                // A load of the lane: through a pointer to its type.
                Op::Load { addr, .. } if !self.decls.pointer_loads.contains_key(&id) => {
                    self.deref_float = Some(bits);
                    self.dereference(line, id, bits, addr);
                    self.deref_float = None;
                    return;
                }
                // The low lane of an XMM register.
                Op::Extract { lo: 0, v } if self.bits(v) == 128 => {
                    let name = if bits == 32 {
                        "_mm_cvtss_f32"
                    } else {
                        "_mm_cvtsd_f64"
                    };
                    self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                    line.text.push('(');
                    self.operand(line, v, TOP);
                    line.text.push(')');
                    return;
                }
                _ => {}
            }
        }
        let name = if bits == 32 {
            "__float_from_bits"
        } else {
            "__double_from_bits"
        };
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        self.operand(line, id, TOP);
        line.text.push(')');
    }

    /// An x86 SSE scalar operation as C, or `false` where the text keeps
    /// the intrinsic.
    pub(super) fn float_operation(&mut self, line: &mut Line, id: ValueId, min: u8) -> bool {
        if !self.floats {
            return false;
        }
        let Some((op, bits, integer_bits)) = x86_float_op(self.function, id) else {
            return false;
        };
        let function = self.function;
        let value = function.value(id);
        let Op::Intrinsic { args, .. } = &value.op else {
            return false;
        };
        let operator = |symbol: &str, precedence: u8| (symbol.to_owned(), precedence);
        match (op, args.as_ref()) {
            (
                X86FloatOp::Add | X86FloatOp::Subtract | X86FloatOp::Multiply | X86FloatOp::Divide,
                &[a, b],
            ) => {
                let (symbol, precedence) = match op {
                    X86FloatOp::Add => operator("+", ADD),
                    X86FloatOp::Subtract => operator("-", ADD),
                    X86FloatOp::Multiply => operator("*", MULTIPLY),
                    _ => operator("/", MULTIPLY),
                };
                let parens = precedence < min;
                if parens {
                    line.text.push('(');
                }
                self.lane_operand(line, a, bits, precedence);
                line.text.push(' ');
                self.token(
                    line,
                    &symbol,
                    TokenKind::Operator,
                    value.origin,
                    value.basis,
                );
                line.text.push(' ');
                self.lane_operand(line, b, bits, precedence + 1);
                if parens {
                    line.text.push(')');
                }
            }
            // MINSS and MAXSS give the second operand unless the first is
            // strictly less (greater): `a < b ? a : b` exactly, NaNs and
            // signed zeros included.
            (X86FloatOp::Minimum | X86FloatOp::Maximum, &[a, b]) => {
                let symbol = if op == X86FloatOp::Minimum { "<" } else { ">" };
                let parens = TERNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.lane_operand(line, a, bits, RELATION + 1);
                line.text.push(' ');
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.lane_operand(line, b, bits, RELATION + 1);
                line.text.push(' ');
                self.token(line, "?", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.lane_operand(line, a, bits, TERNARY + 1);
                line.text.push_str(" : ");
                self.lane_operand(line, b, bits, TERNARY + 1);
                if parens {
                    line.text.push(')');
                }
            }
            (X86FloatOp::SquareRoot, &[a]) => {
                let name = if bits == 32 { "sqrtf" } else { "sqrt" };
                self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.lane_operand(line, a, bits, TOP);
                line.text.push(')');
            }
            (X86FloatOp::Widen | X86FloatOp::Narrow, &[a]) => {
                let from = if op == X86FloatOp::Widen { 32 } else { 64 };
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cast(line, id, float_type(bits));
                self.lane_operand(line, a, from, UNARY);
                if parens {
                    line.text.push(')');
                }
            }
            (X86FloatOp::FromSigned, &[a]) => {
                let Some(width) = integer_bits else {
                    return false;
                };
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cast(line, id, float_type(bits));
                self.cast(line, id, &format!("int{width}_t"));
                self.operand(line, a, UNARY);
                if parens {
                    line.text.push(')');
                }
            }
            // CVTTSS2SI is C's conversion to a signed integer, which
            // truncates. The value is the integer's bits, as every value of
            // the text: `(uint32_t)(int32_t)f`, which a wider reader
            // extends with zeroes as the instruction does.
            (X86FloatOp::ToSignedTruncate, &[a]) => {
                let Some(width) = integer_bits else {
                    return false;
                };
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cast(line, id, &format!("uint{width}_t"));
                self.cast(line, id, &format!("int{width}_t"));
                self.lane_operand(line, a, bits, UNARY);
                if parens {
                    line.text.push(')');
                }
            }
            (X86FloatOp::CompareOrdered | X86FloatOp::CompareUnordered, &[a, b]) => {
                let name = match (op, bits) {
                    (X86FloatOp::CompareOrdered, 32) => "__x86_comiss",
                    (X86FloatOp::CompareOrdered, _) => "__x86_comisd",
                    (_, 32) => "__x86_ucomiss",
                    _ => "__x86_ucomisd",
                };
                self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.lane_operand(line, a, bits, TERNARY + 1);
                line.text.push_str(", ");
                self.lane_operand(line, b, bits, TERNARY + 1);
                line.text.push(')');
            }
            _ => return false,
        }
        true
    }

    /// A relation of an x86 compare's operands as C, or `false` where the
    /// text keeps the intrinsic.
    pub(super) fn float_relation(
        &mut self,
        line: &mut Line,
        id: ValueId,
        pred: FloatPred,
        min: u8,
    ) -> bool {
        if !self.floats {
            return false;
        }
        let Op::FloatCmp { compare, .. } = self.function.value(id).op else {
            return false;
        };
        let Some((op, bits, _)) = x86_float_op(self.function, compare) else {
            return false;
        };
        let Op::Intrinsic { args, .. } = &self.function.value(compare).op else {
            return false;
        };
        let &[a, b] = args.as_ref() else {
            return false;
        };
        if !op.is_comparison() {
            return false;
        }
        let value = self.function.value(id);
        self.cite(line, compare);
        // C's relational operators are false when an operand is a NaN, and
        // `!=` is true; the unordered forms are their negations.
        let (negate, symbol, precedence) = match pred {
            FloatPred::Olt => (false, "<", RELATION),
            FloatPred::Ole => (false, "<=", RELATION),
            FloatPred::Ogt => (false, ">", RELATION),
            FloatPred::Oge => (false, ">=", RELATION),
            FloatPred::Oeq => (false, "==", EQUAL),
            FloatPred::Une => (false, "!=", EQUAL),
            FloatPred::Uge => (true, "<", RELATION),
            FloatPred::Ugt => (true, "<=", RELATION),
            FloatPred::Ule => (true, ">", RELATION),
            FloatPred::Ult => (true, ">=", RELATION),
            FloatPred::Uno | FloatPred::Ord | FloatPred::One | FloatPred::Ueq => {
                let negate = matches!(pred, FloatPred::Ord | FloatPred::Ueq);
                let name = if matches!(pred, FloatPred::Uno | FloatPred::Ord) {
                    "isunordered"
                } else {
                    "islessgreater"
                };
                let parens = negate && UNARY < min;
                if parens {
                    line.text.push('(');
                }
                if negate {
                    self.token(line, "!", TokenKind::Operator, value.origin, value.basis);
                }
                self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.lane_operand(line, a, bits, TERNARY + 1);
                line.text.push_str(", ");
                self.lane_operand(line, b, bits, TERNARY + 1);
                line.text.push(')');
                if parens {
                    line.text.push(')');
                }
                return true;
            }
        };
        let parens = if negate {
            UNARY < min
        } else {
            precedence < min
        };
        if parens {
            line.text.push('(');
        }
        if negate {
            self.token(line, "!", TokenKind::Operator, value.origin, value.basis);
            line.text.push('(');
        }
        self.lane_operand(line, a, bits, precedence + 1);
        line.text.push(' ');
        self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
        line.text.push(' ');
        self.lane_operand(line, b, bits, precedence + 1);
        if negate {
            line.text.push(')');
        }
        if parens {
            line.text.push(')');
        }
        true
    }
}
