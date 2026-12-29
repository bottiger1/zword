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

/// The C type of a lane: an x87 register's 80 bits are `long double`.
pub(super) fn float_type(bits: u16) -> &'static str {
    match bits {
        32 => "float",
        80 => "long double",
        _ => "double",
    }
}

/// The C name of a `<math.h>` function on a lane: `name` suffixed `f` for
/// `float` and `l` for `long double`.
fn math_name(name: &str, bits: u16) -> String {
    match bits {
        32 => format!("{name}f"),
        80 => format!("{name}l"),
        _ => name.to_owned(),
    }
}

/// The name of the helper that gives a lane's bits as an integer.
pub(super) fn bits_helper(bits: u16) -> &'static str {
    match bits {
        32 => "__float_bits",
        80 => "__long_double_bits",
        _ => "__double_bits",
    }
}

/// The name of the helper that reads an integer's bits as a lane.
pub(super) fn from_bits_helper(bits: u16) -> &'static str {
    match bits {
        32 => "__float_from_bits",
        _ => "__double_from_bits",
    }
}

/// Whether `id` is the function's entry value of the x87 control word:
/// the default one the assumptions line states.
fn entry_x87_control(function: &Function, id: ValueId) -> bool {
    matches!(function.value(id).op, Op::LiveIn(var)
        if matches!(&function.vars.get(usize::from(var)).map(|var| &var.variable),
            Some(crate::ssa::Variable::Register { root }) if root.as_str() == "x87_control"))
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

/// The width of the signed integer the scalar conversion `id` reads.
pub(crate) fn signed_conversion(function: &Function, id: ValueId) -> Option<u16> {
    match x86_float_op(function, id)? {
        (X86FloatOp::FromSigned, _, width) => width,
        _ => None,
    }
}

/// An operation on the bits of a lane that C has a floating-point form
/// for, on a value as wide as the lane.
pub(super) enum LaneForm {
    /// `-x` or `fabsf(x)`: XOR with the sign bit alone, AND with every
    /// other bit. Both keep a NaN's payload, as C's do.
    Sign(crate::decompile::calls::SignOp, ValueId),
    /// `c ? t : f`.
    Choice(ValueId, ValueId, ValueId),
}

pub(super) fn lane_form(function: &Function, id: ValueId) -> Option<LaneForm> {
    use crate::decompile::calls::SignOp;
    let value = function.value(id);
    if value.class != Class::Int || !matches!(value.bits, 32 | 64) {
        return None;
    }
    let sign = 1u128 << (value.bits - 1);
    match value.op {
        Op::Select { c, t, f } => Some(LaneForm::Choice(c, t, f)),
        Op::Bin(op @ (BinaryOp::Xor | BinaryOp::And), a, b) => {
            let known = |id: ValueId| crate::decompile::address_constants::number(function, id);
            let (operand, mask) = match known(b) {
                Some(mask) => (a, mask),
                None => (b, known(a)?),
            };
            match op {
                BinaryOp::Xor if mask == sign => Some(LaneForm::Sign(SignOp::Negate, operand)),
                BinaryOp::And if mask == sign - 1 => {
                    Some(LaneForm::Sign(SignOp::Absolute, operand))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// The lane width of a value an x86 SSE scalar or x87 operation gives as
/// a lane (not a comparison's flags or a conversion's integer), its sign
/// changes and choices included.
pub(super) fn lane_bits(function: &Function, id: ValueId) -> Option<u16> {
    lane_bits_in(function, id, 0)
}

fn lane_bits_in(function: &Function, id: ValueId, depth: u8) -> Option<u16> {
    // An x87 register's value, whatever gives it: the IR has no other
    // 80-bit values.
    let value = function.value(id);
    if value.bits == 80 && value.class == Class::Int {
        return Some(80);
    }
    if depth < 8
        && let Some(form) = lane_form(function, id)
    {
        let lane = |id: ValueId| lane_bits_in(function, id, depth + 1);
        return match form {
            LaneForm::Sign(_, operand) => lane(operand),
            LaneForm::Choice(c, t, f) => lane(t).or_else(|| lane(f)).or_else(|| {
                // One of the two numbers just compared.
                let Op::FloatCmp { compare, .. } = function.value(c).op else {
                    return None;
                };
                let Op::Intrinsic { args, .. } = &function.value(compare).op else {
                    return None;
                };
                let (_, bits, _) = x86_float_op(function, compare)?;
                (args.contains(&t) || args.contains(&f)).then_some(bits)
            }),
        }
        .filter(|&bits| bits == value.bits);
    }
    let (op, bits, _) = x86_float_op(function, id)?;
    (!op.is_comparison() && !op.to_integer() && !op.gives_mask() && !op.is_packed()).then_some(bits)
}

/// The lane width of a value taken out of a register that holds a number
/// there: a lane of what packed arithmetic gives, or a sign change or an
/// absolute value of the register's low lane.
pub(super) fn taken_lane(function: &Function, id: ValueId) -> Option<u16> {
    let bits = function.value(id).bits;
    if packed_lane(function, id) {
        return Some(bits);
    }
    let Op::Extract { lo: 0, v } = function.value(id).op else {
        return None;
    };
    crate::decompile::calls::sign_idiom(function, v)
        .is_some_and(|(_, _, lane)| lane.bits() == bits)
        .then_some(bits)
}

/// Whether `id` is one lane of what packed arithmetic on lanes of its width
/// gives: a number, taken out of the register.
pub(super) fn packed_lane(function: &Function, id: ValueId) -> bool {
    let value = function.value(id);
    let Op::Extract { lo, v } = value.op else {
        return false;
    };
    u16::from(lo) % value.bits == 0
        && x86_float_op(function, v).is_some_and(|(op, bits, _)| {
            op.is_packed()
                && !op.gives_mask()
                && bits == value.bits
                && op.lane_operation().is_some()
        })
}

/// The `<immintrin.h>` intrinsic of an SSE packed operation of IR schema
/// 61 on lanes of `bits`: the function a C or C++ source calls for exactly
/// that instruction, with the same operand order (`_mm_sub_ps(a, b)` is
/// SUBPS of `a` and `b`, MINPS's NaN and zero rule included).
pub(super) fn packed_intrinsic(op: X86FloatOp, bits: u16) -> Option<String> {
    let kind = match bits {
        32 => "ps",
        64 => "pd",
        _ => return None,
    };
    let name = match op {
        X86FloatOp::PackedAdd => "add",
        X86FloatOp::PackedSubtract => "sub",
        X86FloatOp::PackedMultiply => "mul",
        X86FloatOp::PackedDivide => "div",
        X86FloatOp::PackedMinimum => "min",
        X86FloatOp::PackedMaximum => "max",
        X86FloatOp::PackedSquareRoot => "sqrt",
        X86FloatOp::PackedAddSubtract => "addsub",
        X86FloatOp::PackedHorizontalAdd => "hadd",
        X86FloatOp::PackedHorizontalSubtract => "hsub",
        X86FloatOp::PackedCompareMask { predicate } => {
            return Some(format!("_mm_cmp{}_{kind}", predicate.intrinsic()));
        }
        X86FloatOp::PackedDotProduct { .. } if bits == 32 => "dp",
        X86FloatOp::PackedBlend => "blendv",
        X86FloatOp::PackedReciprocalApprox if bits == 32 => "rcp",
        X86FloatOp::PackedReciprocalSqrtApprox if bits == 32 => "rsqrt",
        X86FloatOp::PackedFusedMultiplyAdd {
            negate_product,
            negate_addend,
        } => match (negate_product, negate_addend) {
            (false, false) => "fmadd",
            (false, true) => "fmsub",
            (true, false) => "fnmadd",
            (true, true) => "fnmsub",
        },
        _ => return None,
    };
    Some(format!("_mm_{name}_{kind}"))
}

/// The lane type of each variable of the tree: the width every value it
/// holds is a lane of, a join of lanes included.
pub(super) fn float_vars(function: &Function, tree: &Tree) -> Vec<Option<u16>> {
    let count = function.values.len();
    // Phis whose every input is a lane of one width, to a fixed point.
    let mut lane: Vec<Option<u16>> = (0..count as ValueId)
        .map(|id| lane_bits(function, id).or_else(|| taken_lane(function, id)))
        .collect();
    let phis: Vec<ValueId> = function
        .blocks
        .iter()
        .flat_map(|block| block.phis.iter().copied())
        .filter(|&phi| matches!(function.value(phi).bits, 32 | 64 | 80))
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
    let sse = |id: ValueId| {
        x86_float_op(function, id).is_some_and(|(op, bits, _)| !op.is_x87() && bits != 80)
    };
    (0..function.values.len() as ValueId).any(|id| {
        // A relation prints the compare's operands in place of the compare.
        let operation = match function.value(id).op {
            Op::FloatCmp { compare, .. } => sse(compare),
            _ => sse(id),
        };
        operation
            && tree
                .kind
                .get(id as usize)
                .is_some_and(|kind| *kind != Kind::Skip)
    })
}

/// Whether the function prints an x87 operation or compare as C: its
/// values follow from the default x87 control word and a register stack
/// that never overflows or underflows (the lifter's model of it).
pub(super) fn prints_x87_operations(function: &Function, tree: &Tree) -> bool {
    (0..function.values.len() as ValueId).any(|id| {
        let compare = match function.value(id).op {
            Op::FloatCmp { compare, .. } => compare,
            _ => id,
        };
        x86_float_op(function, compare).is_some_and(|(op, bits, _)| op.is_x87() || bits == 80)
            && tree
                .kind
                .get(id as usize)
                .is_some_and(|kind| *kind != Kind::Skip)
    })
}

/// A lane constant as a C literal that reads back to the same bits:
/// `0.5f`, `-2.0`, `1.0L`, `(long double)0.1`; `None` for a NaN, an
/// infinity or a subnormal number, and for a double extended value no
/// double holds.
pub(super) fn float_literal(value: u128, bits: u16) -> Option<String> {
    if bits == 80 {
        let (double, inexact, _) =
            crate::x87_float::round(value, 64, crate::x87_float::Rounding::Nearest)?;
        // The double must also widen back to the same bits (a
        // pseudo-denormal or a NaN payload would not).
        return (!inexact && crate::x87_float::extend(double, 64) == Some(value))
            .then(|| long_double_literal(double, 64))
            .flatten();
    }
    if bits == 32 {
        let float = f32::from_bits(value as u32);
        (float.is_finite() && (float == 0.0 || float.is_normal())).then(|| format!("{float:?}f"))
    } else {
        let float = f64::from_bits(value as u64);
        (float.is_finite() && (float == 0.0 || float.is_normal())).then(|| format!("{float:?}"))
    }
}

/// The `long double` literal of the float or double `value` (`bits` 32 or
/// 64), widened exactly: `0.5L` when its decimal digits are its exact
/// value, else the float or double literal cast, `(long double)0.1`
/// (`0.1L` is the double extended value nearest 0.1, not the double).
fn long_double_literal(value: u128, bits: u16) -> Option<String> {
    let text = float_literal(value, bits)?;
    let (exact, digits) = if bits == 32 {
        (f64::from(f32::from_bits(value as u32)), 6)
    } else {
        (f64::from_bits(value as u64), 15)
    };
    Some(
        if decimal_digits(exact).is_some_and(|count| count <= digits) {
            format!("{}L", text.trim_end_matches('f'))
        } else {
            format!("(long double){text}")
        },
    )
}

/// The significant decimal digits of the exact value of `value`, when
/// there are at most 38. A float or double with at most `FLT_DIG` (6) or
/// `DBL_DIG` (15) of them prints them all as its shortest literal: no
/// other decimal of that many digits reads back to it.
fn decimal_digits(value: f64) -> Option<u32> {
    if value == 0.0 {
        return Some(1);
    }
    let raw = value.to_bits();
    let biased = ((raw >> 52) & 0x7ff) as i32;
    let mut mantissa = raw & ((1 << 52) - 1);
    let mut power = if biased == 0 {
        -1074
    } else {
        mantissa |= 1 << 52;
        biased - 1075
    };
    let zeros = mantissa.trailing_zeros();
    mantissa >>= zeros;
    power += zeros as i32;
    // The value is mantissa * 2^power: an integer, or mantissa * 5^k over
    // 10^k.
    let mut number = if power >= 0 {
        u128::from(mantissa).checked_shl(u32::try_from(power).ok()?)?
    } else {
        u128::from(mantissa).checked_mul(5u128.checked_pow(power.unsigned_abs())?)?
    };
    if power >= 0 && number >> power != u128::from(mantissa) {
        return None;
    }
    while number % 10 == 0 {
        number /= 10;
    }
    Some(number.ilog10() + 1)
}

/// [`float_literal`], and a subnormal number as the hexadecimal literal of
/// its exact value (`0x1p-149f`); `None` for a NaN or an infinity.
pub(super) fn exact_float_literal(value: u128, bits: u16) -> Option<String> {
    if let Some(text) = float_literal(value, bits) {
        return Some(text);
    }
    if bits == 80 {
        return None;
    }
    let (sign, mantissa, exponent, suffix) = if bits == 32 {
        let raw = value as u32;
        (
            raw >> 31 == 1,
            u64::from(raw & 0x7f_ffff),
            (raw >> 23) & 0xff,
            "f",
        )
    } else {
        let raw = value as u64;
        (
            raw >> 63 == 1,
            raw & ((1 << 52) - 1),
            ((raw >> 52) & 0x7ff) as u32,
            "",
        )
    };
    // A subnormal number is its mantissa times the least power of two.
    let least = if bits == 32 { 149 } else { 1074 };
    (exponent == 0 && mantissa != 0).then(|| {
        format!(
            "{}{mantissa:#x}p-{least}{suffix}",
            if sign { "-" } else { "" }
        )
    })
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
            None => lane_bits(self.function, id)
                .or_else(|| self.narrowed_lane(id).map(|(_, bits)| bits)),
        }
    }

    /// The value a read of `id`, for a lane, prints in place of its
    /// variable, and whether as its operation: what was just put there
    /// ([`Printer::substitute`]), or a packed conversion that prints as the
    /// scalar one. The variable is read then.
    fn lane_in_place(&mut self, id: ValueId) -> Option<(ValueId, bool)> {
        let var = self.tree.var(id)?;
        if !self.floats
            || self
                .float_vars
                .get(var as usize)
                .copied()
                .flatten()
                .is_some()
        {
            return None;
        }
        if let Some(position) = self.folded.iter().position(|&(folded, ..)| folded == var) {
            let (_, _, bind) = self.folded[position];
            crate::decompile::calls::packed_conversion(self.function, bind)?;
            self.folded.remove(position);
            if let Some(read) = &mut self.fold_read {
                read.push(var);
            }
            return Some((bind, true));
        }
        let returned = self.substitute.filter(|returned| returned.var() == var)?;
        let (source, operation) = match returned {
            Returned::Operand(_, source) => (source, false),
            Returned::Operation(_, source) => (source, true),
        };
        if self.bits(source) != self.bits(id) || self.prints_pointer(source) {
            return None;
        }
        self.substitute = None;
        Some((source, operation))
    }

    /// `id` was printed as an integer operand: where it is the low lane of
    /// a register parameter, the parameter holds integers, not a float.
    fn note_integer_lane(&mut self, id: ValueId) {
        let function = self.function;
        if self.tree.var(id).is_none()
            && let Op::Extract { lo: 0, v } = function.value(id).op
            && let Op::LiveIn(var) = function.value(v).op
        {
            self.note_param_read(var, v);
        }
    }

    /// The type of a variable that holds lanes.
    pub(super) fn float_var_type(&self, var: VarIx) -> Option<&'static str> {
        // The sign of a `memcmp` that `repz cmpsb` computes.
        if self.memcmp_vars.get(var as usize) == Some(&true) {
            return Some("int");
        }
        if !self.floats {
            return None;
        }
        self.float_vars
            .get(var as usize)
            .copied()
            .flatten()
            .map(float_type)
            .or_else(|| self.vector_var_type(var))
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
        let name = bits_helper(bits);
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
        // A double extended value that is no operation's (a load, an x87
        // register the function received) is printed as an operand of
        // that type.
        if bits == 80 && x86_float_op(self.function, id).is_none() {
            self.lane_operand(line, id, bits, TERNARY);
            return;
        }
        if lane_bits(self.function, id) == Some(bits) {
            self.operation(line, id, TERNARY);
            return;
        }
        if self.bits(id) == 128 && bits != 80 {
            self.low_lane_in(line, id, bits, TERNARY, true);
        } else {
            self.lane_operand_in(line, id, bits, TERNARY, true);
        }
    }

    /// A value read as a lane of `bits`, binding at least as tightly as
    /// `min`.
    pub(super) fn lane_operand(&mut self, line: &mut Line, id: ValueId, bits: u16, min: u8) {
        let mark = self.lane_read_as(id, super::lanes::LaneRead::Lane(bits));
        self.lane_operand_in(line, id, bits, min, false);
        self.lane_read_done(mark);
    }

    /// [`Self::lane_operand`], or with `define` the value being assigned to
    /// its variable: its expression.
    pub(super) fn lane_operand_in(
        &mut self,
        line: &mut Line,
        id: ValueId,
        bits: u16,
        min: u8,
        define: bool,
    ) {
        if !define && let Some((source, operation)) = self.lane_in_place(id) {
            if operation && lane_bits(self.function, source) == Some(bits) {
                self.operation(line, source, min);
            } else {
                self.lane_operand_in(line, source, bits, min, operation);
            }
            return;
        }
        let inline = define || self.tree.var(id).is_none();
        // A double extended load: through a `long double *`.
        if bits == 80
            && inline
            && self.function.value(id).bits == 80
            && let Op::Load { addr, .. } = self.function.value(id).op
            && !self.decls.pointer_loads.contains_key(&id)
        {
            self.deref_float = Some(bits);
            self.dereference(line, id, bits, addr);
            self.deref_float = None;
            return;
        }
        if !define && self.float_bits(id) == Some(bits) {
            self.float_ok = true;
            self.operand(line, id, min);
            return;
        }
        let function = self.function;
        let value = function.value(id);
        if let Some(constant) = self.constant(id)
            && inline
            && let Some(text) = float_literal(constant, bits)
        {
            self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
            return;
        }
        // A load of a read-only constant: its value, with its address.
        if inline
            && value.bits == bits
            && let Op::Load { addr, .. } = value.op
            && let Some(constant) = function.read_only.get(&id).copied()
            && let Some(text) = exact_float_literal(constant, bits)
        {
            self.read_only_literal = true;
            self.cite(line, addr);
            self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
            if let Some(address) = self.constant_address(addr) {
                line.text.push_str(&format!(" /* {address:#x} */"));
            }
            return;
        }
        if inline && value.bits == bits {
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
                    self.cite(line, id);
                    self.low_lane(line, v, bits, min);
                    return;
                }
                _ => {}
            }
        }
        if inline && value.bits == bits && self.lane_form_text(line, id, min) {
            return;
        }
        // An upper lane of an XMM register: the element of the vector.
        if inline
            && value.bits == bits
            && let Op::Extract { lo, v } = value.op
            && lo > 0
            && u16::from(lo) % bits == 0
            && self.bits(v) == 128
            && let Some(domain) = super::vector::Domain::of_float(bits)
        {
            self.cite(line, id);
            self.vector_operand(line, v, domain, PRIMARY);
            let _ = write!(line.text, "[{}]", u16::from(lo) / bits);
            return;
        }
        // A double extended value that is no operation's prints as it is.
        if bits == 80 {
            self.float_ok = true;
            self.operand(line, id, min);
            return;
        }
        let name = from_bits_helper(bits);
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        if define {
            self.operation(line, id, TOP);
        } else {
            self.operand(line, id, TOP);
        }
        line.text.push(')');
    }

    /// A sign change or a choice of the lane `id`, as C's: `-x`,
    /// `fabsf(x)`, `c ? t : f`. `false` for another value.
    pub(super) fn lane_form_text(&mut self, line: &mut Line, id: ValueId, min: u8) -> bool {
        use crate::decompile::calls::SignOp;
        let value = self.function.value(id);
        let bits = value.bits;
        let Some(form) = lane_form(self.function, id).filter(|_| self.floats) else {
            return false;
        };
        let parens = match form {
            LaneForm::Sign(SignOp::Negate, _) => UNARY < min,
            LaneForm::Sign(SignOp::Absolute, _) => false,
            LaneForm::Choice(..) => TERNARY < min,
        };
        if parens {
            line.text.push('(');
        }
        match form {
            LaneForm::Sign(SignOp::Negate, operand) => {
                self.token(line, "-", TokenKind::Operator, value.origin, value.basis);
                self.negated_operand(line, |printer, line| {
                    printer.lane_operand(line, operand, bits, UNARY)
                });
            }
            LaneForm::Sign(SignOp::Absolute, operand) => {
                let name = math_name("fabs", bits);
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.lane_operand(line, operand, bits, TOP);
                line.text.push(')');
            }
            LaneForm::Choice(c, t, f) => {
                self.operand(line, c, TERNARY + 1);
                line.text.push(' ');
                self.token(line, "?", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.lane_operand(line, t, bits, TERNARY + 1);
                line.text.push_str(" : ");
                self.lane_operand(line, f, bits, TERNARY + 1);
            }
        }
        if parens {
            line.text.push(')');
        }
        true
    }

    /// The bit `id` as `signbit(x) != 0`, or its complement as
    /// `signbit(x) == 0`, where it is the sign of the number `x`; the other
    /// way round with `negate`. `false` for another value.
    pub(super) fn sign_test(
        &mut self,
        line: &mut Line,
        id: ValueId,
        negate: bool,
        min: u8,
    ) -> bool {
        let (bit, set) = match self.function.value(id).op {
            Op::Not(v) if self.tree.var(v).is_none() => (v, negate),
            _ => (id, !negate),
        };
        let Op::Extract { lo, v } = self.function.value(bit).op else {
            return false;
        };
        if self.bits(bit) != 1 || !self.sign_of(line, bit, v, u16::from(lo) + 1, set, min) {
            return false;
        }
        self.cite(line, id);
        true
    }

    /// A signed comparison of a number's bits with zero that asks for their
    /// sign, `__float_bits(x) < 0` as an integer, as `signbit(x) != 0`.
    /// `false`, printing nothing, for another one.
    pub(super) fn sign_compare(
        &mut self,
        line: &mut Line,
        id: ValueId,
        pred: Pred,
        a: ValueId,
        b: ValueId,
        min: u8,
    ) -> bool {
        let bits = self.bits(a);
        let set = match (pred, self.constant(b)) {
            (Pred::Slt, Some(0)) => true,
            (Pred::Sge, Some(0)) => false,
            (Pred::Sgt | Pred::Sle, Some(ones)) if ones == mask(bits) => pred == Pred::Sle,
            _ => return false,
        };
        let v = match self.function.value(a).op {
            Op::Extract { lo: 0, v }
                if self.tree.var(a).is_none() && self.float_bits(a) != Some(bits) =>
            {
                v
            }
            _ => a,
        };
        if self.float_bits(v) != Some(bits) || !self.sign_of(line, id, v, bits, set, min) {
            return false;
        }
        self.cite(line, a);
        true
    }

    /// `signbit(x) != 0` (or `== 0` without `set`) for the number `x` of
    /// `lane` bits in the low lane of `v`, citing `id`. `false`, printing
    /// nothing, where `v` holds none.
    fn sign_of(
        &mut self,
        line: &mut Line,
        id: ValueId,
        v: ValueId,
        lane: u16,
        set: bool,
        min: u8,
    ) -> bool {
        if !self.floats
            || !matches!(lane, 32 | 64)
            || self.float_bits(v) != Some(lane) && !self.entry_xmm(v)
        {
            return false;
        }
        let value = self.function.value(id);
        let parens = EQUAL < min;
        if parens {
            line.text.push('(');
        }
        self.token(
            line,
            "signbit",
            TokenKind::Intrinsic,
            value.origin,
            value.basis,
        );
        line.text.push('(');
        if self.bits(v) == lane {
            self.lane_operand(line, v, lane, TOP);
        } else {
            self.low_lane(line, v, lane, TOP);
        }
        line.text.push_str(if set { ") != 0" } else { ") == 0" });
        if parens {
            line.text.push(')');
        }
        true
    }

    /// Whether `id` is what an XMM register holds at the entry.
    fn entry_xmm(&self, id: ValueId) -> bool {
        self.bits(id) == 128
            && matches!(self.function.value(id).op, Op::LiveIn(var)
                if matches!(&self.function.vars[usize::from(var)].variable,
                    Variable::Register { root } if root.starts_with("xmm")))
    }

    /// The low lane of `bits` of the XMM register value `id`: `-x` and
    /// `fabsf(x)` for the sign idioms (`calls::sign_idiom`), the lane an
    /// instruction wrote, else `_mm_cvtss_f32(id)` / `_mm_cvtsd_f64(id)`.
    pub(super) fn low_lane(&mut self, line: &mut Line, id: ValueId, bits: u16, min: u8) {
        let mark = self.lane_read_as(id, super::lanes::LaneRead::Lane(bits));
        if self.tree.var(id).is_some() && self.float_bits(id) == Some(bits) {
            // The variable holds that lane.
            self.float_ok = true;
            self.operand(line, id, min);
        } else {
            self.low_lane_in(line, id, bits, min, false);
        }
        self.lane_read_done(mark);
    }

    /// [`Self::low_lane`], or with `define` that lane of the value being
    /// assigned to its variable: of its expression.
    pub(super) fn low_lane_in(
        &mut self,
        line: &mut Line,
        id: ValueId,
        bits: u16,
        min: u8,
        define: bool,
    ) {
        if !define && let Some((source, operation)) = self.lane_in_place(id) {
            self.low_lane_in(line, source, bits, min, operation);
            return;
        }
        let function = self.function;
        let value = function.value(id);
        let inline = define || self.tree.var(id).is_none();
        if self.floats && inline {
            if let Some((sign, operand, lane)) = crate::decompile::calls::sign_idiom(function, id)
                && lane.bits() == bits
            {
                if let Op::Bin(_, a, b) = value.op {
                    let mask = if a == operand { b } else { a };
                    self.cite(line, mask);
                    // The sign mask of read-only data, not a constant.
                    let mask = match function.value(mask).op {
                        Op::Ext { v, .. } => v,
                        _ => mask,
                    };
                    self.read_only_literal |= matches!(function.value(mask).op, Op::Load { .. });
                }
                match sign {
                    crate::decompile::calls::SignOp::Negate => {
                        let parens = UNARY < min;
                        if parens {
                            line.text.push('(');
                        }
                        self.token(line, "-", TokenKind::Operator, value.origin, value.basis);
                        self.negated_operand(line, |printer, line| {
                            printer.low_lane(line, operand, bits, UNARY)
                        });
                        if parens {
                            line.text.push(')');
                        }
                    }
                    crate::decompile::calls::SignOp::Absolute => {
                        let name = if bits == 32 { "fabsf" } else { "fabs" };
                        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                        line.text.push('(');
                        self.low_lane(line, operand, bits, TOP);
                        line.text.push(')');
                    }
                }
                return;
            }
            if let Op::Insert { lo: 0, v, .. } | Op::Ext { signed: false, v } = value.op
                && self.bits(v) == bits
            {
                self.cite(line, id);
                self.lane_operand(line, v, bits, min);
                return;
            }
            // A constant register read for its low lane: the number there.
            if value.bits == 128
                && let Some(constant) = self
                    .constant(id)
                    .or_else(|| function.read_only.get(&id).copied())
                && let Some(text) = exact_float_literal(constant & mask(bits), bits)
            {
                self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
                if let Op::Load { addr, .. } = value.op {
                    self.read_only_literal = true;
                    self.cite(line, addr);
                    if let Some(address) = self.constant_address(addr) {
                        let _ = write!(line.text, " /* {address:#x} */");
                    }
                }
                return;
            }
            // A shuffle read for its low lane: the lane it moved there.
            if value.bits == 128
                && let Some(source) = super::vector::low_lane_source(function, self.tree, id, bits)
            {
                self.cite_gather(line, id, 0);
                self.low_lane(line, source, bits, min);
                return;
            }
            if value.bits == 128
                && bits == 32
                && let Some(piece) = super::vector::low_lane_piece(function, self.tree, id)
            {
                self.cite_gather(line, id, 0);
                self.lane_operand(line, piece, bits, min);
                return;
            }
        }
        if self.floats && inline {
            // The low lane of a packed conversion: the scalar conversion of
            // the source's low lane.
            if let Some((op, source, to)) = crate::decompile::calls::packed_conversion(function, id)
                && to == bits
            {
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cite(line, id);
                let cast = if bits == 32 { "(float)" } else { "(double)" };
                self.token(line, cast, TokenKind::Type, value.origin, value.basis);
                match op {
                    X86FloatOp::FromSigned => {
                        // A variable declared `int32_t` is that number.
                        let signed = matches!(function.value(source).op,
                            Op::Ext { signed: false, v } | Op::Insert { lo: 0, v, .. }
                                if self.tree.var(source).is_none()
                                    && self.bits(v) == 32
                                    && self.declared_signed(v));
                        // A variable declared `__m128i`, a join of such
                        // numbers: C has no conversion of one.
                        let vector =
                            self.tree.var(source).is_some() && self.vector_domain(source).is_some();
                        if !signed && !vector {
                            self.token(
                                line,
                                "(int32_t)",
                                TokenKind::Type,
                                value.origin,
                                value.basis,
                            );
                        }
                        match function.value(source).op {
                            Op::Ext { signed: false, v } | Op::Insert { lo: 0, v, .. }
                                if self.tree.var(source).is_none() && self.bits(v) == 32 =>
                            {
                                self.cite(line, source);
                                if signed {
                                    self.signed_operand(line, v, 32);
                                } else {
                                    self.operand(line, v, UNARY);
                                }
                                self.note_integer_lane(v);
                            }
                            _ if vector => {
                                self.token(
                                    line,
                                    "_mm_cvtsi128_si32",
                                    TokenKind::Intrinsic,
                                    value.origin,
                                    value.basis,
                                );
                                line.text.push('(');
                                self.vector_operand(line, source, super::vector::Domain::Si, TOP);
                                line.text.push(')');
                            }
                            _ => self.operand(line, source, UNARY),
                        }
                    }
                    _ => {
                        let from = if op == X86FloatOp::Widen { 32 } else { 64 };
                        self.low_lane(line, source, from, UNARY);
                    }
                }
                if parens {
                    line.text.push(')');
                }
                return;
            }
            if self.packed_low_lane(line, id, bits, min) {
                return;
            }
        }
        // A register parameter: noted as read for its low lane, and
        // itself where it is declared that `float` or `double`.
        let parameter = match value.op {
            Op::LiveIn(var) if inline => Some(var),
            _ => None,
        };
        if let Some(var) = parameter
            && self.scalar_param(var) == Some(bits)
        {
            self.lane_read = Some((id, bits));
            self.operand(line, id, min);
            self.lane_read = None;
            return;
        }
        // A variable that is a vector of such lanes: its first element, as
        // the others print.
        if self.floats
            && !define
            && self.tree.var(id).is_some()
            && let Some(domain) = super::vector::Domain::of_float(bits)
            && matches!(self.shown_vector(id, false),
                super::vector::Shown::Vector(have) if have == domain)
        {
            self.operand(line, id, PRIMARY);
            line.text.push_str("[0]");
            return;
        }
        let name = if bits == 32 {
            "_mm_cvtss_f32"
        } else {
            "_mm_cvtsd_f64"
        };
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        if parameter.is_some() {
            self.lane_read = Some((id, bits));
        }
        match super::vector::Domain::of_float(bits) {
            Some(domain) if define && !value.op.is_leaf() => {
                self.vector_definition(line, id, domain)
            }
            Some(domain) => self.vector_operand(line, id, domain, TOP),
            None => self.operand(line, id, TOP),
        }
        self.lane_read = None;
        line.text.push(')');
    }

    /// The low lane of a packed lane-wise operation printed in place (read
    /// for that lane alone): the scalar operation of the operands' low
    /// lanes, which the instruction computes in that lane exactly as the
    /// scalar one does (`mulps` lane 0 is `mulss`): `a * b`, `a < b ? a :
    /// b`, `sqrtf(a)`. `false` for another value.
    fn packed_low_lane(&mut self, line: &mut Line, id: ValueId, bits: u16, min: u8) -> bool {
        let function = self.function;
        let value = function.value(id);
        let Some((op, lane, _)) = x86_float_op(function, id) else {
            return false;
        };
        let Op::Intrinsic { args, .. } = &value.op else {
            return false;
        };
        let (Some(scalar), true) = (op.lane_operation(), lane == bits) else {
            return false;
        };
        let symbol = match scalar {
            X86FloatOp::Add => Some(("+", ADD)),
            X86FloatOp::Subtract => Some(("-", ADD)),
            X86FloatOp::Multiply => Some(("*", MULTIPLY)),
            X86FloatOp::Divide => Some(("/", MULTIPLY)),
            _ => None,
        };
        match (scalar, args.as_ref(), symbol) {
            (_, &[a, b], Some((symbol, precedence))) => {
                let parens = precedence < min;
                if parens {
                    line.text.push('(');
                }
                self.cite(line, id);
                self.low_lane(line, a, bits, precedence);
                line.text.push(' ');
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.low_lane(line, b, bits, precedence + 1);
                if parens {
                    line.text.push(')');
                }
            }
            (X86FloatOp::Minimum | X86FloatOp::Maximum, &[a, b], None) => {
                let symbol = if scalar == X86FloatOp::Minimum {
                    "<"
                } else {
                    ">"
                };
                let parens = TERNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cite(line, id);
                self.low_lane(line, a, bits, RELATION + 1);
                line.text.push(' ');
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.low_lane(line, b, bits, RELATION + 1);
                line.text.push(' ');
                self.token(line, "?", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.low_lane(line, a, bits, TERNARY + 1);
                line.text.push_str(" : ");
                self.low_lane(line, b, bits, TERNARY + 1);
                if parens {
                    line.text.push(')');
                }
            }
            (X86FloatOp::SquareRoot, &[a], None) => {
                let name = if bits == 32 { "sqrtf" } else { "sqrt" };
                self.cite(line, id);
                self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.low_lane(line, a, bits, TOP);
                line.text.push(')');
            }
            _ => return false,
        }
        true
    }

    /// Whether every reader of the 32-bit value `id` reads its bits the same
    /// whether it is printed signed or unsigned: a variable it is assigned
    /// to (declared with its width), a store of it, a narrower part of it,
    /// an equality or a signed relation. A widening, a call argument, a
    /// return or an unsigned relation would read a signed C value
    /// differently.
    fn read_as_own_bits(&self, id: ValueId) -> bool {
        if self.tree.var(id).is_some() {
            return true;
        }
        let function = self.function;
        let mut any = false;
        for block in &function.blocks {
            for &user in block.phis.iter().chain(&block.body) {
                // A value nothing printed reads is no reader.
                if self.tree.kind.get(user as usize) == Some(&Kind::Skip) {
                    continue;
                }
                let op = &function.value(user).op;
                let mut reads = false;
                op.for_each_operand(|operand| reads |= operand == id);
                if !reads {
                    continue;
                }
                any = true;
                let same = match op {
                    Op::Store { addr, .. } => *addr != id,
                    Op::Extract { .. } => true,
                    Op::Cmp { pred, .. } => matches!(
                        pred,
                        Pred::Eq | Pred::Ne | Pred::Slt | Pred::Sle | Pred::Sgt | Pred::Sge
                    ),
                    _ => false,
                };
                if !same {
                    return false;
                }
            }
            let mut reads = false;
            block
                .term
                .for_each_operand(|operand| reads |= operand == id);
            if reads {
                return false;
            }
        }
        any
    }

    /// The operand of a unary minus, printed by `print` as a prefix
    /// operator's operand; in parentheses where its own text starts with a
    /// minus, so that `- -x` does not read as a decrement.
    fn negated_operand(&mut self, line: &mut Line, print: impl FnOnce(&mut Self, &mut Line)) {
        let (start, tokens, pieces) = (line.text.len(), line.tokens.len(), line.pieces.len());
        print(self, line);
        if line.text[start..].starts_with('-') {
            parenthesize(line, start, tokens, pieces);
        }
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
            (X86FloatOp::SquareRoot | X86FloatOp::RoundToIntegral { .. }, &[a]) => {
                let base = match op {
                    X86FloatOp::RoundToIntegral { control } => round_function(control),
                    _ => "sqrt",
                };
                let name = if bits == 32 {
                    format!("{base}f")
                } else {
                    base.to_owned()
                };
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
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
                // `unsigned_conversions`: of an unsigned integer.
                if let Op::Ext { signed: false, v } = self.function.value(a).op
                    && width == 128
                {
                    self.cast(line, id, &type_name(self.bits(v)));
                    self.operand(line, v, UNARY);
                    self.note_integer_lane(v);
                    if parens {
                        line.text.push(')');
                    }
                    return true;
                }
                if width == 32 && self.bits(a) == 32 && self.declared_signed(a) {
                    self.signed_operand(line, a, 32);
                    self.note_integer_lane(a);
                    if parens {
                        line.text.push(')');
                    }
                    return true;
                }
                self.cast(line, id, &format!("int{width}_t"));
                if !self.signed_truncation(line, a, width) {
                    self.operand(line, a, UNARY);
                    self.note_integer_lane(a);
                }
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
                // After a cast to its own signed type (`signed_operand`),
                // the cast before it is the conversion.
                if self.bare_signed == Some(id) {
                    self.cite(line, id);
                    self.lane_operand(line, a, bits, UNARY);
                    return true;
                }
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                // `int x = (int)f`: where nothing reads more than the
                // integer's own bits, the signed integer is those bits.
                if !(width == 32 && self.bits(id) == 32 && self.read_as_own_bits(id)) {
                    self.cast(line, id, &format!("uint{width}_t"));
                }
                self.cast(line, id, &format!("int{width}_t"));
                self.lane_operand(line, a, bits, UNARY);
                if parens {
                    line.text.push(')');
                }
            }
            // A packed operation: its intrinsic, on the registers' values.
            (op, args) if op.is_packed() && !op.is_packed_conversion() => {
                let Some(name) = packed_intrinsic(op, bits) else {
                    return false;
                };
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                let domain = super::vector::Domain::of_float(bits);
                for (index, &arg) in args.iter().enumerate() {
                    if index > 0 {
                        line.text.push_str(", ");
                    }
                    match domain {
                        Some(domain) => self.vector_operand(line, arg, domain, TERNARY + 1),
                        None => self.operand(line, arg, TERNARY + 1),
                    }
                }
                if let X86FloatOp::PackedDotProduct { control } = op {
                    line.text.push_str(", ");
                    let control = format!("{control:#x}");
                    self.token(
                        line,
                        &control,
                        TokenKind::Literal,
                        value.origin,
                        value.basis,
                    );
                }
                line.text.push(')');
            }
            // CMPSS/CMPSD: the lane is all ones when the relation holds.
            // C's relations are the predicates exactly, NaN operands
            // included: `<` and `<=` are false on a NaN and `!=` true.
            (X86FloatOp::CompareMask { predicate }, &[a, b]) => {
                use crate::ir::X86ComparePredicate as P;
                let parens = TERNARY < min;
                if parens {
                    line.text.push('(');
                }
                let relation = match predicate {
                    P::Equal => Some("=="),
                    P::Less | P::NotLess => Some("<"),
                    P::LessEqual | P::NotLessEqual => Some("<="),
                    P::NotEqual => Some("!="),
                    P::Unordered | P::Ordered => None,
                };
                let negate = matches!(predicate, P::NotLess | P::NotLessEqual | P::Ordered);
                if negate {
                    self.token(line, "!", TokenKind::Operator, value.origin, value.basis);
                }
                match relation {
                    Some(symbol) => {
                        line.text.push('(');
                        self.lane_operand(line, a, bits, RELATION + 1);
                        line.text.push(' ');
                        self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                        line.text.push(' ');
                        self.lane_operand(line, b, bits, RELATION + 1);
                        line.text.push(')');
                    }
                    None => {
                        self.token(
                            line,
                            "isunordered",
                            TokenKind::Intrinsic,
                            value.origin,
                            value.basis,
                        );
                        line.text.push('(');
                        self.lane_operand(line, a, bits, TERNARY + 1);
                        line.text.push_str(", ");
                        self.lane_operand(line, b, bits, TERNARY + 1);
                        line.text.push(')');
                    }
                }
                line.text.push_str(" ? ");
                let ones = literal(mask(bits));
                self.token(line, &ones, TokenKind::Literal, value.origin, value.basis);
                line.text.push_str(" : 0");
                if parens {
                    line.text.push(')');
                }
            }
            // RCPSS and RSQRTSS: the processor's approximation, which no C
            // operator gives; the intrinsic of the instruction on the lane.
            (X86FloatOp::ReciprocalApprox | X86FloatOp::ReciprocalSqrtApprox, &[a]) => {
                let name = if op == X86FloatOp::ReciprocalApprox {
                    "_mm_rcp_ss"
                } else {
                    "_mm_rsqrt_ss"
                };
                self.token(
                    line,
                    "_mm_cvtss_f32",
                    TokenKind::Intrinsic,
                    value.origin,
                    value.basis,
                );
                line.text.push('(');
                self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                // The low lane of a register: the intrinsic of the register,
                // whose other lanes do not reach the low result lane.
                match self.function.value(a).op {
                    Op::Extract { lo: 0, v }
                        if self.tree.var(a).is_none() && self.bits(v) == 128 =>
                    {
                        self.cite(line, a);
                        self.vector_operand(line, v, super::vector::Domain::Ps, TOP);
                        line.text.push_str("))");
                    }
                    _ => {
                        self.token(
                            line,
                            "_mm_set_ss",
                            TokenKind::Intrinsic,
                            value.origin,
                            value.basis,
                        );
                        line.text.push('(');
                        self.lane_operand(line, a, bits, TOP);
                        line.text.push_str(")))");
                    }
                }
            }
            // VFMADD and its sign forms: C's `fma`, which rounds the
            // product and the sum once as the instruction does; a negated
            // operand is negated exactly.
            (
                X86FloatOp::FusedMultiplyAdd {
                    negate_product,
                    negate_addend,
                },
                &[a, b, c],
            ) => {
                let name = if bits == 32 { "fmaf" } else { "fma" };
                self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                for (index, (operand, negate)) in
                    [(a, negate_product), (b, false), (c, negate_addend)]
                        .into_iter()
                        .enumerate()
                {
                    if index > 0 {
                        line.text.push_str(", ");
                    }
                    if negate {
                        self.token(line, "-", TokenKind::Operator, value.origin, value.basis);
                        self.negated_operand(line, |printer, line| {
                            printer.lane_operand(line, operand, bits, UNARY)
                        });
                    } else {
                        self.lane_operand(line, operand, bits, TERNARY + 1);
                    }
                }
                line.text.push(')');
            }
            // FLD of a single or double, FLD1 and FLDZ: the value widened
            // to `long double`, exactly; FLD of a double extended value is
            // that value.
            (X86FloatOp::X87Extend, &[a]) => {
                let from = self.bits(a);
                if from == 80 {
                    self.lane_operand(line, a, 80, min);
                    return true;
                }
                if self.tree.var(a).is_none()
                    && let Some(constant) = self.constant(a)
                    && crate::x87_float::extend(constant, from).is_some()
                    && let Some(text) = long_double_literal(constant, from)
                {
                    self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
                    return true;
                }
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cast(line, id, float_type(80));
                self.lane_operand(line, a, from, UNARY);
                if parens {
                    line.text.push(')');
                }
            }
            // FST of a double extended value: the value itself.
            (X86FloatOp::X87Round, &[a]) => self.lane_operand(line, a, 80, min),
            // FST to a single or double: C's conversion, which rounds by
            // the control word, the default one when the function did not
            // change it.
            (X86FloatOp::X87Round, &[a, control]) => {
                if !entry_x87_control(function, control) {
                    return false;
                }
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cite(line, control);
                self.cast(line, id, float_type(bits));
                self.lane_operand(line, a, 80, UNARY);
                if parens {
                    line.text.push(')');
                }
            }
            // FCHS: `-x`, which flips the sign bit alone as FCHS does.
            (X86FloatOp::X87ChangeSign, &[a]) => {
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.token(line, "-", TokenKind::Operator, value.origin, value.basis);
                self.negated_operand(line, |printer, line| {
                    printer.lane_operand(line, a, bits, UNARY)
                });
                if parens {
                    line.text.push(')');
                }
            }
            (X86FloatOp::X87Absolute, &[a]) => {
                let name = math_name("fabs", bits);
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.lane_operand(line, a, bits, TOP);
                line.text.push(')');
            }
            // A complete remainder (`x87_remainder`): C's `fmod` (quotient
            // truncated) or `remainder` (quotient rounded to even) of the
            // lane type, both exact: `fmodl`, or `fmodf` and `fmod` of
            // values widened and rounded back.
            (X86FloatOp::Remainder { ieee }, &[a, b]) => {
                let name = math_name(if ieee { "remainder" } else { "fmod" }, bits);
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.lane_operand(line, a, bits, TERNARY + 1);
                line.text.push_str(", ");
                self.lane_operand(line, b, bits, TERNARY + 1);
                line.text.push(')');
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

/// The C function ROUNDSS/ROUNDSD with the immediate `control` computes:
/// the one compilers build that immediate for (`floor` 9, `ceil` 10,
/// `trunc` 11, `roundeven` 8, `rint` 4, `nearbyint` 12). Bit 3 only
/// suppresses the inexact exception, so the forms without it (the
/// `_mm_floor_ss` family) print as the same function.
fn round_function(control: u8) -> &'static str {
    if control & 4 != 0 {
        if control & 8 != 0 {
            "nearbyint"
        } else {
            "rint"
        }
    } else {
        match control & 3 {
            0 => "roundeven",
            1 => "floor",
            2 => "ceil",
            _ => "trunc",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{exact_float_literal, float_literal, long_double_literal};

    #[test]
    fn long_double_literals_are_the_widened_values() {
        // (long double)0.1 is 0x3ffb cccccccccccccd000; 0.1L is
        // 0x3ffb cccccccccccccccd, another value.
        assert_eq!(
            float_literal(0x3ffb_cccc_cccc_cccc_d000, 80).as_deref(),
            Some("(long double)0.1")
        );
        assert_eq!(
            long_double_literal(0x3fb9_9999_9999_999a, 64).as_deref(),
            Some("(long double)0.1")
        );
        assert_eq!(
            long_double_literal(0x3dcc_cccd, 32).as_deref(),
            Some("(long double)0.1f")
        );
        // A float whose exact value has more digits than its literal.
        assert_eq!(
            long_double_literal(0x3580_0000, 32).as_deref(),
            Some("(long double)9.536743e-7f")
        );
        // Decimal digits that are the exact value read back the same.
        assert_eq!(
            float_literal(0x3ffe_8000_0000_0000_0000, 80).as_deref(),
            Some("0.5L")
        );
        assert_eq!(
            float_literal(0x4005_c800_0000_0000_0000, 80).as_deref(),
            Some("100.0L")
        );
        assert_eq!(
            long_double_literal(0x3fc0_0000, 32).as_deref(),
            Some("1.5L")
        );
        assert_eq!(
            long_double_literal(0x8000_0000_0000_0000, 64).as_deref(),
            Some("-0.0L")
        );
    }

    #[test]
    fn literals_read_back_to_the_same_bits() {
        assert_eq!(
            exact_float_literal(0x3dcc_cccd, 32).as_deref(),
            Some("0.1f")
        );
        assert_eq!(
            exact_float_literal(0x437f_0000, 32).as_deref(),
            Some("255.0f")
        );
        assert_eq!(
            exact_float_literal(0x8000_0000, 32).as_deref(),
            Some("-0.0f")
        );
        assert_eq!(
            exact_float_literal(0x3fb9_9999_9999_999a, 64).as_deref(),
            Some("0.1")
        );
        // Subnormal numbers: the mantissa times the least power of two.
        assert_eq!(exact_float_literal(1, 32).as_deref(), Some("0x1p-149f"));
        assert_eq!(
            exact_float_literal(0x8040_0000, 32).as_deref(),
            Some("-0x400000p-149f")
        );
        assert_eq!(exact_float_literal(1, 64).as_deref(), Some("0x1p-1074"));
        // NaNs and infinities have no literal.
        assert_eq!(exact_float_literal(0x7fc0_0000, 32), None);
        assert_eq!(exact_float_literal(0x7ff0_0000_0000_0000, 64), None);
    }
}
