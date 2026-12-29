//! The printing half of the inferred-types layer (semantic profiles with
//! `PassSet::INFERRED_TYPES`, the twin at id offset 0x2000000 over the
//! readable-text layer; docs/pseudocode-semantics.md "Inferred types").
//!
//! Every rule here prints the same value as the profile below it, by C's
//! own conversions, with fewer casts:
//!
//! - **Low bits.** Where only the low M bits of a value are read (it is
//!   assigned to an M-bit unsigned variable, stored at M bits, converted by
//!   `(intM_t)`, or cut to M bits), a cut to M bits or more inside it, an
//!   unsigned extension of an M-bit or narrower value, and the result cast
//!   of an 8- or 16-bit operation are not printed: the low M bits of an
//!   addition, subtraction, multiplication, bitwise operation, complement,
//!   negation or left shift depend only on the low M bits of its operands.
//!   An operation is printed so only when C computes it in an unsigned type
//!   at least M bits wide (no signed overflow is possible), or it is a
//!   bitwise operation of values that are never negative.
//! - **Exact cuts.** `(uint32_t)((uint64_t)v1 + 1)` is `v1 + 1` when C's
//!   type of the latter is `uint32_t` itself.
//! - **Comparisons.** An unsigned comparison reads the whole value of each
//!   side: an unsigned extension is printed as the value it extends (C's
//!   conversions give the same number), and a mask by a constant that fits
//!   the width needs no cut before or after it (`(v24 & 0x40) == 0` for
//!   `(uint8_t)(v24 & 0x40) == 0`).
//!
//! - **Usual arithmetic conversions.** An extension of a narrower value as
//!   an operand of a 32- or 64-bit operation whose other operand has the
//!   operation's unsigned type is the narrower value (or its `(intN_t)`
//!   cast); an unsigned extension of an unsigned extension is one.
//! - **Declarations** (`super::super::inferred_types`): narrower integers,
//!   `bool`, `int32_t` and typed pointers, with `*p`, `p[k]` and steps in
//!   elements; a typed pointer read as an integer is converted where it
//!   stands, `(uint64_t)p` (`Printer::pointer_ok`).
//!
//! What is no longer printed is still cited by an empty token.

use super::*;
use crate::decompile::inferred_types::{Decl, Step};
use crate::decompile::library_types::CallResult;

/// The C type of a printed expression, as far as the layer needs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CTy {
    /// An unsigned integer type of this width.
    U(u16),
    /// A signed integer type of this width (`int` after promotion, a
    /// literal) whose value is never negative where the layer uses it.
    S(u16),
    /// A signed integer type of this width whose value may be negative: a
    /// variable the layer declares `int32_t`. Only signed comparisons and
    /// sign extensions read it without a cast.
    I(u16),
    /// Anything else: a pointer, a library type, a helper's result.
    Other,
}

impl CTy {
    /// An integer type whose values, where the layer uses them, are the
    /// unsigned number the value stands for.
    pub(super) fn exact(self) -> bool {
        matches!(self, CTy::U(_) | CTy::S(_))
    }
}

/// How the layer prints the low bits of a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Low {
    /// As the profile below prints it.
    Plain,
    /// A constant cut to the low bits: its literal.
    Literal(u128),
    /// An unsigned extension of a value no wider than the low bits: the
    /// value itself.
    Zext(ValueId),
    /// An unsigned extension of a value that prints as an `int32_t`: the
    /// value converted to `uint32_t`.
    Unsigned(ValueId),
    /// A cut, or an extension of a wider value: the low bits of the value.
    Trunc(ValueId),
    /// The operation itself, its operands at the low bits, with no cast.
    Op,
}

/// How an operand of an unsigned comparison is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whole {
    /// An unsigned extension: the value it extends (`via` is a cut of the
    /// extension that the value fits, also not printed).
    Zext { via: Option<ValueId>, v: ValueId },
    /// A mask by a constant that fits the width: `low(a) & c` (`via` is a
    /// cut of the mask, not printed).
    Mask {
        via: Option<ValueId>,
        and: ValueId,
        a: ValueId,
        c: ValueId,
        /// The width whose low bits the mask keeps.
        width: u16,
    },
}

/// The type C gives a hexadecimal (or small decimal) literal without a
/// suffix on LP64 and LLP64 alike.
fn literal_type(constant: u128) -> CTy {
    if constant <= 0x7fff_ffff {
        CTy::S(32)
    } else if constant <= 0xffff_ffff {
        CTy::U(32)
    } else if constant <= 0x7fff_ffff_ffff_ffff {
        CTy::S(64)
    } else if constant <= u128::from(u64::MAX) {
        CTy::U(64)
    } else {
        CTy::Other
    }
}

/// The type of an integer of `bits` bits printed as `uintN_t` (`bool`, as
/// the `int` it promotes to, for one bit). C promotes the narrower ones to
/// `int` where they are operands ([`usual`]).
fn promoted(bits: u16) -> CTy {
    match bits {
        1 => CTy::S(32),
        8 | 16 | 32 | 64 | 128 => CTy::U(bits),
        _ => CTy::Other,
    }
}

/// C's usual arithmetic conversions of two (promoted) integer types.
fn usual(a: CTy, b: CTy) -> CTy {
    let promote = |ty: CTy| match ty {
        CTy::U(bits) | CTy::S(bits) if bits < 32 => CTy::S(32),
        other => other,
    };
    match (promote(a), promote(b)) {
        (CTy::Other | CTy::I(_), _) | (_, CTy::Other | CTy::I(_)) => CTy::Other,
        (CTy::U(x), CTy::U(y)) => CTy::U(x.max(y)),
        (CTy::S(x), CTy::S(y)) => CTy::S(x.max(y)),
        (CTy::U(u), CTy::S(s)) | (CTy::S(s), CTy::U(u)) => {
            if u >= s {
                CTy::U(u)
            } else {
                CTy::S(s)
            }
        }
    }
}

impl Printer<'_> {
    /// Whether the profile prints the layer.
    pub(super) fn inferred(&self) -> bool {
        self.inferred_types
    }

    /// Whether the profile below prints `id`'s operation as an infix
    /// operator (`binary`), rather than as a helper.
    fn infix_binary(&self, id: ValueId) -> bool {
        let Op::Bin(op, _, b) = self.function.value(id).op else {
            return false;
        };
        let bits = self.bits(id);
        let count = self.constant(b);
        let x86_count = count.map(|count| count & if bits == 64 { 63 } else { 31 });
        let form = match op {
            BinaryOp::Add | BinaryOp::Subtract | BinaryOp::And | BinaryOp::Or | BinaryOp::Xor => {
                true
            }
            BinaryOp::Multiply => bits >= 32,
            BinaryOp::ShiftLeft | BinaryOp::ShiftRight => {
                count.is_some_and(|count| count < u128::from(bits))
            }
            BinaryOp::X86ShiftLeft | BinaryOp::X86ShiftRight => {
                x86_count.is_some_and(|count| count < u128::from(bits))
            }
            _ => false,
        };
        form && (is_standard(bits) || bits == 128)
    }

    /// Whether the readable-text layer prints `id` as one of its idioms.
    fn readable_idiom(&self, id: ValueId) -> bool {
        if !self.readable_text {
            return false;
        }
        if self.types.and_then(|types| types.buffer(id)).is_some() {
            return true;
        }
        let tree = self.tree;
        if super::super::readable_text::sign_extension(self.function, id, |v| tree.var(v).is_some())
            .is_some()
        {
            return true;
        }
        matches!(self.function.value(id).op, Op::Insert { into, .. }
            if self.constant(into).is_some() && self.tree.var(into).is_none())
    }

    /// The C type of `id` as the profile below prints it: as an operand,
    /// or (`operation`) as its own operation.
    pub(super) fn printed_type(&self, id: ValueId, operation: bool) -> CTy {
        let value = self.function.value(id);
        let bits = value.bits;
        if value.class != Class::Int {
            return CTy::Other;
        }
        if !operation && let Some(var) = self.tree.var(id) {
            // The bits of a number are read by `__float_bits(v)`, an
            // unsigned integer, whatever the integer reads voted for.
            if let Some(Some(width)) = self.float_vars.get(var as usize)
                && self.floats
                && self.substitute.is_none_or(|returned| returned.var() != var)
            {
                return promoted(*width);
            }
            // A signed library type (named-types layer) is read as the
            // signed number its bits stand for, as `int32_t` is.
            if let Some(width) = self.types.and_then(|types| types.var_signed(var)) {
                return CTy::I(width);
            }
            // The exact-casts layer: an unsigned library type of the
            // value's width reads as that `uintN_t`.
            if self.exact_casts
                && self.types.and_then(|types| types.var_unsigned(var)) == Some(bits)
            {
                return promoted(bits);
            }
            if self.types.and_then(|types| types.var_type(var)).is_some() {
                return CTy::Other;
            }
            // A call folded into its reader, or a value printed in place of
            // the variable, is printed as its own expression and has that
            // expression's type: a constant is an `int`, whatever the
            // variable's width.
            if let Some(result) = self.folded_result(var) {
                return match result {
                    None => promoted(bits),
                    Some(CallResult::Signed) => CTy::I(64),
                    Some(CallResult::BytePointer | CallResult::Pointer) => CTy::Other,
                };
            }
            if let Some(returned) = self.substitute.filter(|returned| returned.var() == var) {
                let (Returned::Operand(_, source) | Returned::Operation(_, source)) = returned;
                if self.tree.var(source) == Some(var) {
                    return promoted(bits);
                }
                // A pointer is converted where it is printed (`var_read`).
                if self.pointer_expression(source) || self.prints_pointer(source) {
                    return promoted(bits);
                }
                return self.printed_type(source, matches!(returned, Returned::Operation(..)));
            }
            return match self.decls.var(var) {
                Some(Decl::Uint(width)) => promoted(width),
                Some(Decl::Bool) => CTy::S(32),
                Some(Decl::Pointer(..) | Decl::Struct(_) | Decl::String) => CTy::Other,
                Some(Decl::Int32) => CTy::I(32),
                Some(Decl::Int64) => CTy::I(64),
                None => promoted(bits),
            };
        }
        match value.op {
            Op::Const(_) => {
                if self.calls.constants.get(id).is_some() {
                    CTy::Other
                } else {
                    self.constant(id).map_or(CTy::Other, literal_type)
                }
            }
            Op::LiveIn(var) => {
                if self.entry_pointee(var).is_some() {
                    CTy::Other
                } else if let Some(width) = self.types.and_then(|types| types.param_signed(var)) {
                    CTy::I(width)
                } else if self.exact_casts
                    && self.types.and_then(|types| types.param_unsigned(var)) == Some(bits)
                {
                    promoted(bits)
                } else if self.types.and_then(|types| types.param_type(var)).is_some() {
                    CTy::Other
                } else if let Some(Decl::Uint(width)) = self.decls.param(var) {
                    promoted(width)
                } else if self.decls.param(var) == Some(Decl::Int32) {
                    CTy::I(32)
                } else if let Some(Decl::Pointer(..) | Decl::Struct(_)) = self.decls.param(var) {
                    CTy::Other
                } else {
                    promoted(bits)
                }
            }
            _ if self.step(id).is_some() => CTy::Other,
            _ if self.readable_idiom(id) => {
                if self.types.and_then(|types| types.buffer(id)).is_some() {
                    CTy::Other
                } else {
                    promoted(bits)
                }
            }
            Op::Bin(..) if self.infix_binary(id) => {
                if self.int_result(id) {
                    CTy::S(32)
                } else {
                    promoted(bits)
                }
            }
            // A choice between signed numbers is one.
            Op::Select { t, f, .. } => {
                match (self.printed_type(t, false), self.printed_type(f, false)) {
                    (CTy::I(width), CTy::I(other)) if width == other => CTy::I(width),
                    (CTy::I(width), CTy::S(other)) | (CTy::S(other), CTy::I(width))
                        if other <= width =>
                    {
                        CTy::I(width)
                    }
                    _ => CTy::Other,
                }
            }
            Op::Cmp { pred, a, .. } => {
                let width = self.bits(a);
                let signed = matches!(pred, Pred::Slt | Pred::Sle | Pred::Sgt | Pred::Sge);
                let equality = matches!(pred, Pred::Eq | Pred::Ne);
                let exact = if signed {
                    is_standard(width)
                } else {
                    equality || is_standard(width) || width == 128
                };
                if exact { CTy::S(32) } else { CTy::Other }
            }
            Op::Not(_) if bits == 1 => CTy::S(32),
            Op::Not(_) | Op::Neg(_) if is_standard(bits) || bits == 128 => promoted(bits),
            Op::Ext { signed, v } => {
                let from = self.bits(v);
                let wide = is_standard(bits) || bits == 128;
                if wide && (is_standard(from) || (!signed && from == 1)) {
                    promoted(bits)
                } else {
                    CTy::Other
                }
            }
            Op::Extract { lo: 0, v } => {
                let from = self.bits(v);
                if is_standard(bits) && (is_standard(from) || from == 128) {
                    promoted(bits)
                } else {
                    CTy::Other
                }
            }
            // A home slot's load prints as the parameter.
            Op::Load { .. }
                if let Some(&entry) = self.tree.homes.loads.get(&id)
                    && let ty @ CTy::I(_) = self.printed_type(entry, false) =>
            {
                ty
            }
            Op::Load { addr, .. } => {
                let field = self
                    .types
                    .and_then(|types| types.field(addr, bits))
                    .is_some();
                if field
                    || !is_standard(bits)
                    || (bits > 8 && emit::big_endian_memory(self.summary.convention))
                {
                    CTy::Other
                } else {
                    promoted(bits)
                }
            }
            _ => CTy::Other,
        }
    }

    /// The call printed in place of the variable `var` (`folded`), as how C
    /// reads its result where a prototype says other than as an unsigned
    /// number. None when no call is folded there.
    #[allow(clippy::option_option)]
    fn folded_result(&self, var: VarIx) -> Option<Option<CallResult>> {
        let &(_, effect, _) = self.folded.iter().find(|&&(folded, ..)| folded == var)?;
        Some(
            self.calls
                .of_value(effect)
                .and_then(|call| self.types?.call_result(call.instruction)),
        )
    }

    /// [`Printer::folded_result`] of the operand `id`.
    fn operand_result(&self, id: ValueId) -> Option<CallResult> {
        self.folded_result(self.tree.var(id)?).flatten()
    }

    /// Which operands of a 32- or 64-bit operator need a cast to
    /// `uintN_t` of its width for C to compute it at that width, unsigned:
    /// C computes in the wider of the types its operands *print* with, and
    /// a value printed in place of a variable may print in a narrower one
    /// (`1` is an `int`), or as a pointer or a signed number. `b` is the
    /// type of the right operand when it is no value's own (a negated
    /// constant), and None for an operator that computes in the left
    /// operand's type.
    fn width_casts(
        &self,
        op: BinaryOp,
        bits: u16,
        a: ValueId,
        b: Option<(Option<ValueId>, CTy)>,
    ) -> (bool, bool) {
        if !self.inferred() || !matches!(bits, 32 | 64) {
            return (false, false);
        }
        let other = b.and_then(|(id, _)| id);
        // A pointer steps in its elements; bytes only when it points at
        // bytes, and only on the left of a subtraction.
        let steps = matches!(op, BinaryOp::Add | BinaryOp::Subtract);
        let pointer = |side: Option<ValueId>, step: bool| {
            side.and_then(|id| self.operand_result(id))
                .is_some_and(|result| match result {
                    CallResult::Signed => false,
                    CallResult::BytePointer => !step,
                    CallResult::Pointer => true,
                })
        };
        let mut left = pointer(Some(a), steps);
        let mut right = pointer(other, op == BinaryOp::Add);
        let whole = CTy::U(bits);
        let ta = if left {
            whole
        } else {
            self.printed_type(a, false)
        };
        let tb = match b {
            Some(_) if right => whole,
            Some((_, ty)) => ty,
            None => ta,
        };
        if ta == CTy::Other || tb == CTy::Other {
            // Beside an operand of a type not known here an `int32_t` is
            // converted itself: the other may be an `int` as well.
            let number = |ty: CTy| bits == 32 && matches!(ty, CTy::I(32));
            left |= number(ta) && b.is_some();
            right |= number(tb);
            return (left, right);
        }
        // A signed operand converts to the other's unsigned type by the
        // same bits; `usual` knows no signed type.
        let converts = |signed: CTy, other: CTy| {
            matches!(signed, CTy::I(width) if width == bits) && other == whole
        };
        if (b.is_some() && (converts(ta, tb) || converts(tb, ta))) || usual(ta, tb) == whole {
            return (left, right);
        }
        let literal = |id: ValueId| self.literal_operand(id);
        if literal(a) && other.is_some_and(|other| !literal(other)) {
            right = true;
        } else {
            left = true;
        }
        (left, right)
    }

    /// The constant `id` prints as a plain literal, itself or in place of
    /// the variable it is given to.
    fn printed_literal(&self, id: ValueId) -> Option<u128> {
        let source = match (self.tree.var(id), self.substitute) {
            (Some(var), Some(Returned::Operand(own, source))) if own == var => source,
            _ => id,
        };
        self.literal_operand(source)
            .then(|| self.constant(source))
            .flatten()
    }

    /// Whether `id` is a sum, difference, product or left shift of
    /// literals that C computes as an `int`, with the same result: `2 * 4`
    /// needs no cast.
    pub(super) fn int_result(&self, id: ValueId) -> bool {
        const INT_MAX: u128 = 0x7fff_ffff;
        let value = self.function.value(id);
        let Op::Bin(op, a, b) = value.op else {
            return false;
        };
        let (Some(a), Some(b)) = (self.printed_literal(a), self.printed_literal(b)) else {
            return false;
        };
        if !matches!(value.bits, 32 | 64) || a > INT_MAX {
            return false;
        }
        let modulus = 1u128 << value.bits;
        let result = match op {
            // `a + -b` prints as `a - b`.
            BinaryOp::Add if b > INT_MAX => a.checked_sub(modulus.wrapping_sub(b)),
            BinaryOp::Add => a.checked_add(b),
            BinaryOp::Subtract => a.checked_sub(b),
            BinaryOp::Multiply if b <= INT_MAX => a.checked_mul(b),
            BinaryOp::ShiftLeft if b < 32 => Some(a << b),
            _ => None,
        };
        result.is_some_and(|result| result <= INT_MAX)
    }

    /// Whether `a op b` at 32 bits prints with the literal `b` as an
    /// unsigned number, `v + 1u`: C then computes it unsigned with an
    /// `int32_t` `a`, which needs no cast.
    pub(super) fn unsigned_literal(&self, op: BinaryOp, bits: u16, a: ValueId, b: u128) -> bool {
        self.casts()
            && bits == 32
            && matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::Xor
            )
            && literal_type(b) == CTy::S(32)
            && self.printed_type(a, false) == CTy::I(32)
    }

    /// The same of the right operand `b`, when it prints as a literal.
    pub(super) fn unsigned_right(&self, id: ValueId, a: ValueId, b: ValueId) -> bool {
        let Op::Bin(op, ..) = self.function.value(id).op else {
            return false;
        };
        self.literal_operand(b)
            && self
                .constant(b)
                .is_some_and(|constant| self.unsigned_literal(op, self.bits(id), a, constant))
    }

    /// [`Printer::width_casts`] of `a op b`.
    pub(super) fn infix_casts(&self, id: ValueId, a: ValueId, b: ValueId) -> (bool, bool) {
        let Op::Bin(op, ..) = self.function.value(id).op else {
            return (false, false);
        };
        if self.int_result(id) {
            return (false, false);
        }
        if matches!(
            op,
            BinaryOp::ShiftLeft
                | BinaryOp::ShiftRight
                | BinaryOp::X86ShiftLeft
                | BinaryOp::X86ShiftRight
        ) {
            return (self.single_cast(self.bits(id), a), false);
        }
        self.width_casts(
            op,
            self.bits(id),
            a,
            Some((Some(b), self.printed_type(b, false))),
        )
    }

    /// [`Printer::width_casts`] of `a - magnitude`.
    pub(super) fn negated_cast(&self, bits: u16, a: ValueId, magnitude: u128) -> bool {
        let right = Some((None, literal_type(magnitude)));
        self.width_casts(BinaryOp::Subtract, bits, a, right).0
    }

    /// Whether the operand of `>>`, `<<`, `~` or `-` needs a cast to its
    /// own width ([`Printer::width_casts`]).
    pub(super) fn single_cast(&self, bits: u16, a: ValueId) -> bool {
        self.width_casts(BinaryOp::ShiftLeft, bits, a, None).0
    }

    /// Whether `id` prints as a number of a signed type that may be
    /// negative.
    pub(super) fn prints_signed(&self, id: ValueId) -> bool {
        matches!(self.printed_type(id, false), CTy::I(_))
    }

    /// Which operands of an unsigned `a / b` or `a % b` of `bits` need a
    /// cast to `uintN_t`: C divides unsigned as soon as one operand is
    /// unsigned at that width. An operand whose type is not known here
    /// counts as signed beside one that is.
    pub(super) fn unsigned_casts(&self, bits: u16, a: ValueId, b: ValueId) -> (bool, bool) {
        let whole = CTy::U(bits);
        let (ta, tb) = (self.printed_type(a, false), self.printed_type(b, false));
        if ta == whole || tb == whole {
            return (false, false);
        }
        let signed = |ty: CTy| matches!(ty, CTy::I(_));
        (signed(ta), !signed(ta) && signed(tb))
    }

    /// Whether the arms of a choice of `bits` both print in types narrower
    /// than it.
    pub(super) fn narrow_arms(&self, bits: u16, t: ValueId, f: ValueId) -> bool {
        let (t, f) = (self.printed_type(t, false), self.printed_type(f, false));
        self.inferred()
            && matches!(bits, 32 | 64)
            && t.exact()
            && f.exact()
            && usual(t, f) != CTy::U(bits)
    }

    /// Whether `id` is printed in place (no variable, not a leaf) or is
    /// printed as its own operation (`top`).
    fn in_place(&self, id: ValueId, top: bool) -> bool {
        top || (self.tree.var(id).is_none() && !self.function.value(id).op.is_leaf())
    }

    /// How the low `m` bits of `id` are printed, and the C type of what is
    /// printed. `top` prints `id`'s own operation rather than its variable.
    pub(super) fn low(&self, id: ValueId, m: u16, top: bool) -> (Low, CTy) {
        let function = self.function;
        let value = function.value(id);
        let plain = (Low::Plain, self.printed_type(id, top));
        if value.class != Class::Int || value.bits < m {
            return plain;
        }
        // A vector is no integer: its bits are read through an intrinsic,
        // also where a shift moves them down.
        if value.bits == 128
            && (self.vector_domain(id).is_some()
                || matches!(value.op, Op::Bin(_, a, _) if self.vector_domain(a).is_some()))
        {
            return (Low::Plain, CTy::Other);
        }
        if let Op::Const(_) = value.op
            && self.tree.var(id).is_none()
            && self.calls.constants.get(id).is_none()
            && let Some(constant) = self.constant(id)
        {
            let cut = constant & mask(m);
            return (Low::Literal(cut), literal_type(cut));
        }
        // The cast-types layer: an insertion into zero is the field
        // zero-extended.
        if self.casts()
            && self.in_place(id, top)
            && let Some((_, v)) = self.zero_insert(id)
        {
            if self.bits(v) > m {
                let (_, ty) = self.low(v, m, false);
                return if ty == CTy::Other {
                    plain
                } else {
                    (Low::Trunc(v), ty)
                };
            }
            return match self.zext_root(id) {
                Some(root) => (Low::Zext(root), self.printed_type(root, false)),
                None => plain,
            };
        }
        if !self.in_place(id, top) || self.readable_idiom(id) {
            return plain;
        }
        // The exact-casts layer: the address of a named frame slot and a
        // step of a typed pointer print as themselves.
        if self.exact_casts
            && (self.decls.taken_slot(id).is_some()
                || self.step(id).is_some()
                || self.decls.struct_bytes(id).is_some())
        {
            return plain;
        }
        match value.op {
            Op::Ext { signed: false, v } => {
                let from = self.bits(v);
                if !(is_standard(from) || from == 1) {
                    return plain;
                }
                if from > m {
                    // The low bits of the extension are the low bits of v.
                    let (_, ty) = self.low(v, m, false);
                    return if ty == CTy::Other {
                        plain
                    } else {
                        (Low::Trunc(v), ty)
                    };
                }
                // A constant cut to a width it already fits.
                if self.tree.var(v).is_none()
                    && let Op::Extract { lo: 0, v: source } = function.value(v).op
                    && self.tree.var(source).is_none()
                    && self.calls.constants.get(source).is_none()
                    && let Some(constant) = self.constant(source)
                {
                    let cut = constant & mask(from);
                    return (Low::Literal(cut), literal_type(cut));
                }
                // An `int32_t` read without its sign: `(uint32_t)v`, or
                // `v` where the low 32 bits are all that is read.
                if self.casts() && from == 32 && self.printed_type(v, false) == CTy::I(32) {
                    return if m == 32 {
                        (Low::Trunc(v), CTy::I(32))
                    } else {
                        (Low::Unsigned(v), CTy::U(32))
                    };
                }
                // The cast-types layer: the innermost exact value of a
                // chain of unsigned extensions.
                if self.casts() {
                    return match self.zext_root(id) {
                        Some(root) => (Low::Zext(root), self.printed_type(root, false)),
                        None => plain,
                    };
                }
                match self.printed_type(v, false) {
                    ty if ty.exact() => (Low::Zext(v), ty),
                    _ => plain,
                }
            }
            Op::Extract { lo: 0, v } => {
                let from = self.bits(v);
                if !(is_standard(from) || from == 128) || !is_standard(value.bits) {
                    return plain;
                }
                let (_, ty) = self.low(v, m, false);
                if ty == CTy::Other {
                    plain
                } else {
                    (Low::Trunc(v), ty)
                }
            }
            // Nothing reads the bits above a field written at bit 0: the
            // register's other bits go, where they are no load of their own.
            Op::Insert { lo: 0, into, v }
                if self.bits(v) >= m
                    && function.value(v).class == Class::Int
                    && (self.tree.var(into).is_some() || function.value(into).op.is_leaf()) =>
            {
                let (_, ty) = self.low(v, m, false);
                if ty == CTy::Other {
                    plain
                } else {
                    (Low::Trunc(v), ty)
                }
            }
            Op::Bin(op, a, b) if self.infix_binary(id) => {
                let bits = value.bits;
                match op {
                    BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::Xor => {
                        let (mut ta, mut tb, ..) = self.low_sides(a, Some(b), m);
                        if op == BinaryOp::Add
                            && let Some(negated) = self.negated_addend(a, b, m)
                        {
                            ta = self.low_sides(a, None, m).0;
                            tb = literal_type(negated);
                        }
                        let ty = usual(ta, tb);
                        let arithmetic =
                            matches!(op, BinaryOp::Add | BinaryOp::Subtract | BinaryOp::Multiply);
                        // The cast-types layer: a bitwise operation of values
                        // narrower than M sets no bit above their width.
                        let narrow = self.casts() && !arithmetic;
                        let fits = match ty {
                            CTy::U(width) => (width >= m || narrow) && (!arithmetic || width >= 32),
                            CTy::S(_) => !arithmetic,
                            CTy::I(_) | CTy::Other => false,
                        };
                        if fits { (Low::Op, ty) } else { plain }
                    }
                    BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft => {
                        let Some(count) = self.constant(b) else {
                            return plain;
                        };
                        let count = if op == BinaryOp::X86ShiftLeft {
                            count & u128::from(bits - 1)
                        } else {
                            count
                        };
                        match self.low_sides(a, None, m).0 {
                            CTy::U(width) if width >= m && width >= 32 && count < u128::from(m) => {
                                (Low::Op, CTy::U(width))
                            }
                            _ => plain,
                        }
                    }
                    _ => plain,
                }
            }
            Op::Not(v) | Op::Neg(v) if is_standard(value.bits) => {
                match self.low_sides(v, None, m).0 {
                    CTy::U(width) if width >= m && width >= 32 => (Low::Op, CTy::U(width)),
                    _ => plain,
                }
            }
            _ => plain,
        }
    }

    /// The types of the operands of an operator printed at the low `m`
    /// bits, and which of them prints under a `(uint32_t)` cast: an
    /// `int32_t` one, unless the other is unsigned and at least as wide, to
    /// whose type C converts it by the same low bits.
    fn low_sides(&self, a: ValueId, b: Option<ValueId>, m: u16) -> (CTy, CTy, bool, bool) {
        let whole = CTy::U(32);
        let ta = self.low(a, m, false).1;
        let tb = b.map_or(CTy::S(32), |b| self.low(b, m, false).1);
        if !self.casts() || m > 32 {
            return (ta, tb, false, false);
        }
        let signed = CTy::I(32);
        match (ta, tb) {
            (_, CTy::U(32 | 64)) if ta == signed => (tb, tb, false, false),
            (CTy::U(32 | 64), _) if tb == signed => (ta, ta, false, false),
            _ if ta == signed => (whole, if tb == signed { whole } else { tb }, true, false),
            _ if tb == signed => (ta, whole, false, true),
            _ => (ta, tb, false, false),
        }
    }

    /// The magnitude to subtract when `a + b` with a constant `b` reads
    /// better as `a - magnitude` at the low `m` bits: the constant is in the
    /// upper half of `m` bits and `a` is printed unsigned and at least `m`
    /// bits wide, so the subtraction is computed in `a`'s type.
    fn negated_addend(&self, a: ValueId, b: ValueId, m: u16) -> Option<u128> {
        if self.tree.var(b).is_some() || self.calls.constants.get(b).is_some() || m < 8 {
            return None;
        }
        let constant = self.constant(b)? & mask(m);
        if constant < 1u128 << (m - 1) {
            return None;
        }
        match self.low_sides(a, None, m).0 {
            CTy::U(width) if width >= m && width >= 32 => Some((mask(m) - constant + 1) & mask(m)),
            _ => None,
        }
    }

    /// The low `m` bits of `id`, as [`Printer::low`] decides.
    pub(super) fn print_low(&mut self, line: &mut Line, id: ValueId, m: u16, min: u8, top: bool) {
        let (shape, _) = self.low(id, m, top);
        match shape {
            Low::Plain => {
                if top {
                    self.operation(line, id, min);
                } else {
                    self.operand(line, id, min);
                }
            }
            Low::Literal(constant) => {
                let value = self.function.value(id);
                // A cut of a constant cites the cut and the constant.
                if let Op::Ext { v, .. } = value.op {
                    self.cite(line, v);
                    if let Op::Extract { v: source, .. } = self.function.value(v).op {
                        self.cite(line, source);
                    }
                }
                self.token(
                    line,
                    &literal(constant),
                    TokenKind::Literal,
                    value.origin,
                    value.basis,
                );
                if let Some(note) = self.calls.constants.note(id) {
                    line.text.push_str(note);
                }
            }
            Low::Zext(v) => {
                if self.casts() {
                    self.print_zext_chain(line, id, v, min);
                } else {
                    self.cite(line, id);
                    self.operand(line, v, min);
                }
            }
            Low::Unsigned(v) => {
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.cast(line, id, "uint32_t");
                self.operand(line, v, UNARY);
                if parens {
                    line.text.push(')');
                }
            }
            Low::Trunc(v) => {
                self.cite(line, id);
                self.print_low(line, v, m, min, false);
            }
            Low::Op => self.low_operation(line, id, m, min),
        }
    }

    /// An operation [`Printer::low`] prints at the low `m` bits.
    fn low_operation(&mut self, line: &mut Line, id: ValueId, m: u16, min: u8) {
        // A 128-bit lane expression keeps the lane form below it.
        let lanes = self.function.value(id).bits == 128
            && matches!(
                self.function.value(id).op,
                Op::Bin(
                    BinaryOp::Or | BinaryOp::ShiftLeft | BinaryOp::ShiftRight,
                    ..
                )
            );
        let outer = self.lane_form;
        self.lane_form |= lanes;
        self.low_operation_in(line, id, m, min);
        self.lane_form = outer;
    }

    fn low_operation_in(&mut self, line: &mut Line, id: ValueId, m: u16, min: u8) {
        let function = self.function;
        let value = function.value(id);
        match value.op {
            Op::Bin(op, a, b) => {
                let (symbol, precedence, left, right) = match op {
                    BinaryOp::Add => ("+", ADD, ADD, MULTIPLY),
                    BinaryOp::Subtract => ("-", ADD, ADD, MULTIPLY),
                    BinaryOp::Multiply => ("*", MULTIPLY, MULTIPLY, UNARY),
                    BinaryOp::And => ("&", AND, self.low_chain(op, a, m, AND), UNARY),
                    BinaryOp::Or => ("|", OR, self.low_chain(op, a, m, OR), UNARY),
                    BinaryOp::Xor => ("^", XOR, self.low_chain(op, a, m, XOR), UNARY),
                    _ => ("<<", SHIFT, UNARY, UNARY),
                };
                let parens = precedence < min;
                if parens {
                    line.text.push('(');
                }
                let negated = if op == BinaryOp::Add {
                    self.negated_addend(a, b, m)
                } else {
                    None
                };
                let shift = matches!(op, BinaryOp::ShiftLeft | BinaryOp::X86ShiftLeft);
                let other = (!shift && negated.is_none()).then_some(b);
                let (.., cast_left, cast_right) = self.low_sides(a, other, m);
                // `v + 1u` for `(uint32_t)v + 1`.
                let shown = negated.or_else(|| {
                    self.literal_operand(b)
                        .then(|| self.constant(b).map(|constant| constant & mask(m)))
                        .flatten()
                });
                let suffix = cast_left
                    && !shift
                    && shown.is_some_and(|shown| literal_type(shown) == CTy::S(32));
                let cast_left = cast_left && !suffix;
                if cast_left {
                    self.cast(line, id, "uint32_t");
                }
                self.print_low(line, a, m, if cast_left { UNARY } else { left }, false);
                line.text.push(' ');
                let symbol = if negated.is_some() { "-" } else { symbol };
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                if let Some(magnitude) = negated {
                    let constant = function.value(b);
                    self.token(
                        line,
                        &literal(magnitude),
                        TokenKind::Literal,
                        constant.origin,
                        constant.basis,
                    );
                } else if shift {
                    let bits = value.bits;
                    let count = self.constant(b).unwrap_or(0);
                    let count = if op == BinaryOp::X86ShiftLeft {
                        count & u128::from(bits - 1)
                    } else {
                        count
                    };
                    let constant = function.value(b);
                    self.token(
                        line,
                        &literal(count),
                        TokenKind::Literal,
                        constant.origin,
                        constant.basis,
                    );
                } else {
                    if cast_right {
                        self.cast(line, id, "uint32_t");
                    }
                    self.print_low(line, b, m, if cast_right { UNARY } else { right }, false);
                }
                if suffix {
                    line.text.push('u');
                }
                if parens {
                    line.text.push(')');
                }
            }
            Op::Not(v) | Op::Neg(v) => {
                let symbol = if matches!(value.op, Op::Not(_)) {
                    "~"
                } else {
                    "-"
                };
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                if self.low_sides(v, None, m).2 {
                    self.cast(line, id, "uint32_t");
                }
                self.print_low(line, v, m, UNARY, false);
                if parens {
                    line.text.push(')');
                }
            }
            _ => self.operation(line, id, min),
        }
    }

    /// The least precedence of the left operand of a bitwise operator
    /// printed at the low bits: its own when that operand is printed as the
    /// same operator, unary otherwise.
    fn low_chain(&self, op: BinaryOp, left: ValueId, m: u16, precedence: u8) -> u8 {
        let continues = self.low(left, m, false).0 == Low::Op
            && matches!(self.function.value(left).op, Op::Bin(inner, ..) if inner == op);
        if continues { precedence } else { UNARY }
    }

    /// An extract of the low bits of `v`, printed without its cast when the
    /// C type of the low bits as printed is the cut's own type; otherwise
    /// with its cast and the low bits inside it. False when the profile
    /// below's form is kept.
    pub(super) fn inferred_cut(&mut self, line: &mut Line, id: ValueId, min: u8) -> bool {
        let value = self.function.value(id);
        let Op::Extract { lo: 0, v } = value.op else {
            return false;
        };
        let bits = value.bits;
        let from = self.bits(v);
        if !is_standard(bits) || !(is_standard(from) || from == 128) {
            return false;
        }
        let (shape, ty) = self.low(v, bits, false);
        // A variable or parameter the layer declares at the cut's width is
        // the cut itself.
        if shape == Low::Plain && ty != CTy::U(bits) {
            return false;
        }
        if ty == CTy::U(bits) {
            self.cite(line, id);
            self.print_low(line, v, bits, min, false);
        } else {
            self.cast(line, id, &type_name(bits));
            self.print_low(line, v, bits, UNARY, false);
        }
        true
    }

    /// The element width of the pointer `id` prints as, when the layer types
    /// it: a variable or a parameter declared `uintN_t *`.
    pub(super) fn typed_pointer(&self, id: ValueId) -> Option<u16> {
        self.typed_pointer_group(id).map(|(bits, _)| bits)
    }

    /// The same with its group ([`Decl::Pointer`]).
    pub(super) fn typed_pointer_group(&self, id: ValueId) -> Option<(u16, u16)> {
        match self.pointer_decl(id) {
            Some(Decl::Pointer(bits, group)) => Some((bits, group)),
            _ => None,
        }
    }

    /// The typed pointer whose element of `bits` the access at `address`
    /// is, as [`Self::typed_dereference`] prints it.
    pub(super) fn element_access(&self, address: ValueId, bits: u16) -> Option<(u16, u16)> {
        let pointer = self
            .typed_pointer_group(address)
            .filter(|&(width, _)| width == bits);
        if pointer.is_some() || self.tree.var(address).is_some() {
            return pointer;
        }
        let (base, _) = self.step(address)?;
        self.typed_pointer_group(base)
            .filter(|&(width, _)| width == bits)
    }

    /// The width of the elements of a value of the function a landing
    /// pad's routine names (`pad_entry`), when that function's text
    /// declares it a pointer to an unsigned integer type.
    fn entry_pointee(&self, var: VarId) -> Option<u16> {
        self.function
            .entry_names
            .iter()
            .find(|(named, ..)| *named == var)
            .and_then(|(.., pointee)| *pointee)
    }

    /// A step of a typed pointer: one the layer inferred, or a whole
    /// number of elements added to such a named entry value.
    fn step(&self, id: ValueId) -> Option<(ValueId, Step)> {
        if let Some(step) = self.decls.step(id) {
            return Some(step);
        }
        let value = self.function.value(id);
        let Op::Bin(op @ (BinaryOp::Add | BinaryOp::Subtract), a, b) = value.op else {
            return None;
        };
        if value.bits != 64 {
            return None;
        }
        let constant = |id: ValueId| {
            let constant = crate::decompile::address_constants::number(self.function, id)?;
            Some(constant as u64 as i64)
        };
        let (base, bytes) = match (constant(a), constant(b)) {
            (_, Some(bytes)) if op == BinaryOp::Add => (a, bytes),
            (_, Some(bytes)) => (a, bytes.wrapping_neg()),
            (Some(bytes), None) if op == BinaryOp::Add => (b, bytes),
            _ => return None,
        };
        let Op::LiveIn(var) = self.function.value(base).op else {
            return None;
        };
        let size = i64::from(self.entry_pointee(var)? / 8);
        (bytes % size == 0).then_some((base, Step::Elements(bytes / size)))
    }

    /// The structure the pointer `id` points to, when the struct-types
    /// layer declares it a pointer to one.
    pub(super) fn struct_pointer(&self, id: ValueId) -> Option<u16> {
        match self.pointer_decl(id) {
            Some(Decl::Struct(index)) => Some(index),
            _ => None,
        }
    }

    /// The declaration of the variable or parameter `id` prints as, unless
    /// it is printed as its own expression instead.
    fn pointer_decl(&self, id: ValueId) -> Option<Decl> {
        match self.tree.var(id) {
            Some(var) => {
                let substituted = self.folded.iter().any(|&(folded, ..)| folded == var)
                    || self
                        .substitute
                        .is_some_and(|returned| returned.var() == var);
                if substituted {
                    return None;
                }
                self.decls.var(var)
            }
            None => match self.function.value(id).op {
                Op::LiveIn(register) => self
                    .entry_pointee(register)
                    .map(|bits| Decl::Pointer(bits, super::lanes::NO_GROUP))
                    .or_else(|| self.decls.param(register)),
                // The cast-types layer: a load of a slot declared a pointer.
                Op::Load { .. } => self.named_slot_load(id),
                _ => None,
            },
        }
    }

    /// Print `address` as the address of a field or element of a structure
    /// the struct-types layer declares, or as bytes past its pointer.
    pub(super) fn structure_bytes(&mut self, line: &mut Line, address: ValueId) -> bool {
        if !self.inferred() || self.tree.var(address).is_some() {
            return false;
        }
        let Some((base, index, offset, field)) = self.decls.struct_bytes(address) else {
            return false;
        };
        if base == address || offset == 0 || self.struct_pointer(base) != Some(index as u16) {
            return false;
        }
        let element = self
            .declared_lane(super::lanes::LanePlace::Elements(index))
            .map(|bits| u64::from(bits / 8))
            .filter(|&bytes| offset % bytes == 0);
        if element.is_none() && field.is_none() {
            return false;
        }
        let computed = self.function.value(address);
        self.cite(line, address);
        self.token(
            line,
            "&",
            TokenKind::Operator,
            computed.origin,
            computed.basis,
        );
        self.pointer_ok = Some(base);
        self.operand(line, base, PRIMARY);
        self.pointer_ok = None;
        if let Some(bytes) = element {
            line.text.push('[');
            let text = literal(u128::from(offset / bytes));
            self.token(
                line,
                &text,
                TokenKind::Literal,
                computed.origin,
                computed.basis,
            );
            line.text.push(']');
        } else if let Some(field) = field {
            self.token(
                line,
                "->",
                TokenKind::Operator,
                computed.origin,
                computed.basis,
            );
            self.token(
                line,
                &field.name(),
                TokenKind::Field,
                computed.origin,
                Basis::Assumed,
            );
        }
        true
    }

    /// The structure a field access of `bits` at `address` points to, when
    /// it prints as a field (`p->field_8`) declared a pointer to one.
    pub(super) fn pointer_field(&self, address: ValueId, bits: u16) -> Option<u16> {
        if !self.inferred() {
            return None;
        }
        let (base, index, field) = self.decls.struct_field(address, bits)?;
        (self.struct_pointer(base) == Some(index as u16))
            .then_some(field.pointee)
            .flatten()
    }

    /// The structure a load prints as a pointer to, when it is a load of a
    /// field declared a pointer to one.
    pub(super) fn pointer_field_load(&self, id: ValueId) -> Option<u16> {
        let value = self.function.value(id);
        match value.op {
            Op::Load { addr, .. } => self.pointer_field(addr, value.bits),
            _ => None,
        }
    }

    /// The exact-casts layer: a sign extension of a narrower value given
    /// to an `m`-bit unsigned destination (a variable, a store, a return,
    /// a call argument), which C converts from the narrower signed type by
    /// the same sign extension: `(int32_t)v` for `(uint64_t)(int32_t)v`.
    /// False when `id` (printed in place, or `top`) is no such extension.
    pub(super) fn sign_extended(
        &mut self,
        line: &mut Line,
        id: ValueId,
        m: u16,
        top: bool,
    ) -> bool {
        if !self.in_place(id, top) || self.readable_idiom(id) || self.bits(id) < m {
            return false;
        }
        let Op::Ext { signed: true, v } = self.function.value(id).op else {
            return false;
        };
        let from = self.bits(v);
        if !is_standard(from) || from >= m {
            return false;
        }
        self.cite(line, id);
        if self.signed_already(v, from) {
            self.signed_operand(line, v, from);
        } else {
            self.cast(line, id, &format!("int{from}_t"));
            if !self.signed_truncation(line, v, from) {
                self.operand(line, v, UNARY);
            }
        }
        true
    }

    /// The exact-casts layer: an access of `bits` through a variable or
    /// parameter a library type declares a pointer to an integer of that
    /// width (`int *v3`), printed `*v3`. A store converts its value to the
    /// pointee's type by the same bits. A load is printed so only where
    /// every reader reads the same bits whatever the pointee's signedness:
    /// an assignment to a variable of that width, a store of that width,
    /// a cut to fewer bits, or an equality with a constant below
    /// 2^(bits-1). False when the access is none of these.
    pub(super) fn library_dereference(
        &mut self,
        line: &mut Line,
        id: ValueId,
        bits: u16,
        address: ValueId,
    ) -> bool {
        let Some(types) = self.types else {
            return false;
        };
        let pointee = match self.tree.var(address) {
            Some(var) => {
                // A call printed in place of the variable is no pointer
                // expression the text declares.
                let substituted = self.folded.iter().any(|&(folded, ..)| folded == var)
                    || self
                        .substitute
                        .is_some_and(|returned| returned.var() == var);
                if substituted {
                    return false;
                }
                types.var_pointee_bits(var)
            }
            None => match self.function.value(address).op {
                Op::LiveIn(register) => types.param_pointee_bits(register),
                _ => None,
            },
        };
        if pointee != Some(bits) {
            return false;
        }
        let store = matches!(self.function.value(id).op, Op::Store { .. });
        if !store && !self.reads_bits_alike(id, bits) {
            return false;
        }
        let value = self.function.value(id);
        self.token(line, "*", TokenKind::Operator, value.origin, value.basis);
        self.operand(line, address, UNARY);
        true
    }

    /// Whether every reader of the load `id` of `bits` reads its bits
    /// alike as a signed or an unsigned number (`library_dereference`).
    fn reads_bits_alike(&self, id: ValueId, bits: u16) -> bool {
        let function = self.function;
        if let Some(var) = self.tree.var(id) {
            return self.tree.vars[var as usize].bits == bits
                && self.var_dest(var) == Dest::Unsigned(bits);
        }
        let mut read = false;
        for value in function.values.iter() {
            let mut uses = false;
            value.op.for_each_operand(|operand| uses |= operand == id);
            if let Op::Phi { inputs, .. } = &value.op {
                uses |= inputs.iter().any(|&(_, input)| input == id);
            }
            if !uses {
                continue;
            }
            read = true;
            let fine = match value.op {
                Op::Cmp {
                    pred: Pred::Eq | Pred::Ne,
                    a,
                    b,
                } => {
                    let other = if a == id { b } else { a };
                    a != b
                        && self.literal_operand(other)
                        && self
                            .constant(other)
                            .is_some_and(|constant| constant < 1u128 << (bits - 1))
                }
                Op::Extract { lo: 0, v } => v == id && value.bits < bits,
                Op::Store { addr, v, .. } => v == id && addr != id,
                _ => false,
            };
            if !fine {
                return false;
            }
        }
        for block in &function.blocks {
            let mut uses = false;
            block.term.for_each_operand(|operand| uses |= operand == id);
            if uses {
                return false;
            }
        }
        // A call argument or a register set for a call is read whole.
        let passed = self.calls.calls.iter().any(|call| {
            call.args.iter().any(|arg| arg.value == id) || call.beside().any(|arg| arg.value == id)
        });
        read && !passed
    }

    /// Whether `id` is a step of a typed pointer printed in its elements.
    pub(super) fn pointer_step_of(&self, id: ValueId) -> bool {
        self.decls
            .step(id)
            .is_some_and(|(base, _)| self.typed_pointer(base).is_some())
    }

    /// Whether `id` prints as a typed pointer: a variable or parameter the
    /// layer declares a pointer, or a step of one printed in its elements.
    /// Whether `id` is read from a variable the propagated-types layer
    /// declares `const char *`.
    pub(super) fn string_var(&self, id: ValueId) -> bool {
        self.tree
            .var(id)
            .is_some_and(|var| self.decls.var(var) == Some(Decl::String))
    }

    /// Whether `id` is a variable or a parameter the text declares
    /// `const char *`.
    pub(super) fn declared_string(&self, id: ValueId) -> bool {
        self.pointer_decl(id) == Some(Decl::String)
    }

    /// The propagated-types layer: a choice between two strings, printed
    /// as the strings (`c ? "a" : "b"`). False when `id` is no such choice.
    pub(super) fn string_choice(
        &mut self,
        line: &mut Line,
        id: ValueId,
        min: u8,
        top: bool,
    ) -> bool {
        if !self.propagated_types {
            return false;
        }
        let Some((c, t, f)) = crate::decompile::inferred_types::string_choice(
            self.calls,
            self.function,
            self.tree,
            id,
            top,
        ) else {
            return false;
        };
        let value = self.function.value(id);
        let parens = TERNARY < min;
        if parens {
            line.text.push('(');
        }
        self.operand(line, c, TERNARY + 1);
        line.text.push(' ');
        self.token(line, "?", TokenKind::Operator, value.origin, value.basis);
        line.text.push(' ');
        self.give(line, t, Dest::Pointer, TERNARY + 1, false);
        line.text.push_str(" : ");
        self.give(line, f, Dest::Pointer, TERNARY + 1, false);
        if parens {
            line.text.push(')');
        }
        true
    }

    pub(super) fn pointer_expression(&self, id: ValueId) -> bool {
        if self.typed_pointer(id).is_some()
            || self.struct_pointer(id).is_some()
            || self.decls.taken_slot(id).is_some()
            || self.string_var(id)
        {
            return true;
        }
        self.tree.var(id).is_none()
            && self
                .step(id)
                .is_some_and(|(base, _)| self.typed_pointer(base).is_some())
    }

    /// Whether the operation of `id`, printed in place, is a pointer in C:
    /// a load of one, a step of one, or the address of a named slot.
    pub(super) fn prints_pointer(&self, id: ValueId) -> bool {
        self.inferred()
            && (self.decls.pointer_loads.contains_key(&id)
                || self.pointer_field_load(id).is_some()
                || self.pointer_step_of(id)
                || self.decls.taken_slot(id).is_some()
                || matches!(
                    self.named_slot_load(id),
                    Some(Decl::Pointer(..) | Decl::Struct(_) | Decl::String)
                ))
    }

    /// An access of `bits` at `address` through a typed pointer: `*p` at
    /// the pointer, `p[k]` at a step of whole elements, `p[x]` at a byte
    /// pointer plus an integer. False when the address is no such pointer.
    pub(super) fn typed_dereference(
        &mut self,
        line: &mut Line,
        id: ValueId,
        bits: u16,
        address: ValueId,
    ) -> bool {
        let value = self.function.value(id);
        if self.typed_pointer(address) == Some(bits) {
            // Of several numbers, the first.
            if let Some((_, group)) = self.typed_pointer_group(address)
                && self.decls.several(group)
                && self
                    .lane_place(id, bits, address)
                    .is_some_and(|place| self.declared_lane(place).is_some())
            {
                self.pointer_ok = Some(address);
                self.operand(line, address, PRIMARY);
                self.token(line, "[0]", TokenKind::Operator, value.origin, value.basis);
                return true;
            }
            self.token(line, "*", TokenKind::Operator, value.origin, value.basis);
            self.pointer_ok = Some(address);
            self.operand(line, address, UNARY);
            return true;
        }
        if self.tree.var(address).is_some() {
            return false;
        }
        let Some((base, step)) = self.step(address) else {
            return false;
        };
        if self.typed_pointer(base) != Some(bits) {
            return false;
        }
        self.cite(line, address);
        self.pointer_ok = Some(base);
        self.operand(line, base, PRIMARY);
        line.text.push('[');
        match step {
            Step::Elements(elements) => {
                let shown = self.function.value(address);
                let text = if elements < 0 {
                    format!("-{}", literal(u128::from(elements.unsigned_abs())))
                } else {
                    literal(elements as u128)
                };
                self.token(line, &text, TokenKind::Literal, shown.origin, shown.basis);
            }
            Step::Bytes(index) => self.operand(line, index, TOP),
            Step::Index(index) => {
                self.cite_scale(line, address, base);
                self.operand(line, index, TOP);
            }
            Step::Row(index, elements, plus) => {
                self.row(line, address, index, elements, plus, TOP);
            }
        }
        self.token(line, "]", TokenKind::Operator, value.origin, value.basis);
        true
    }

    /// The array-types layer: the scaling of an index C makes by itself
    /// (`p[i]` for `p + i * 4`) stays cited.
    fn cite_scale(&mut self, line: &mut Line, address: ValueId, base: ValueId) {
        if let Op::Bin(_, a, b) = self.function.value(address).op {
            self.cite(line, if a == base { b } else { a });
        }
    }

    /// The elements `index * elements + plus` the step `address` goes, whose
    /// scaling C makes by itself.
    fn row(
        &mut self,
        line: &mut Line,
        address: ValueId,
        index: ValueId,
        elements: u64,
        plus: i64,
        min: u8,
    ) {
        self.cite_steps(line, address, index, 0);
        let precedence = if plus != 0 { ADD } else { MULTIPLY };
        let scaled = elements != 1;
        let parens = (scaled || plus != 0) && precedence < min;
        if parens {
            line.text.push('(');
        }
        let inner = match (scaled, plus != 0) {
            (true, _) => MULTIPLY,
            (false, true) => ADD,
            (false, false) => min,
        };
        self.operand(line, index, inner);
        if scaled {
            let _ = write!(line.text, " * {}", literal(u128::from(elements)));
        }
        if plus != 0 {
            let sign = if plus < 0 { '-' } else { '+' };
            let _ = write!(
                line.text,
                " {sign} {}",
                literal(u128::from(plus.unsigned_abs()))
            );
        }
        if parens {
            line.text.push(')');
        }
    }

    /// Cite the sums and the scaling between the address `id` and the
    /// `index` it is computed from.
    fn cite_steps(&mut self, line: &mut Line, id: ValueId, index: ValueId, depth: u8) {
        if id == index || depth > 3 || self.tree.var(id).is_some() {
            return;
        }
        let Op::Bin(_, a, b) = self.function.value(id).op else {
            return;
        };
        self.cite(line, id);
        self.cite_steps(line, a, index, depth + 1);
        self.cite_steps(line, b, index, depth + 1);
    }

    /// A step of a typed pointer, in its elements: `p + k`, `p - k`, or a
    /// byte pointer plus an integer, `p + x`. False when `id` is none.
    pub(super) fn pointer_step(&mut self, line: &mut Line, id: ValueId, min: u8) -> bool {
        let Some((base, step)) = self.step(id) else {
            return false;
        };
        if self.typed_pointer(base).is_none() {
            return false;
        }
        let value = self.function.value(id);
        match step {
            Step::Elements(0) => {
                self.cite(line, id);
                self.pointer_ok = Some(base);
                self.operand(line, base, min);
            }
            Step::Elements(elements) => {
                let parens = ADD < min;
                if parens {
                    line.text.push('(');
                }
                self.pointer_ok = Some(base);
                self.operand(line, base, ADD);
                line.text.push(' ');
                let symbol = if elements < 0 { "-" } else { "+" };
                self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.token(
                    line,
                    &literal(u128::from(elements.unsigned_abs())),
                    TokenKind::Literal,
                    value.origin,
                    value.basis,
                );
                // The bytes the elements make, which the instructions show.
                if let Some(width) = self.typed_pointer(base).filter(|&width| width > 8) {
                    let bytes = elements.unsigned_abs() * u64::from(width / 8);
                    let _ = write!(line.text, " /* {} bytes */", literal(u128::from(bytes)));
                }
                if parens {
                    line.text.push(')');
                }
            }
            Step::Index(index) => {
                let parens = ADD < min;
                if parens {
                    line.text.push('(');
                }
                self.pointer_ok = Some(base);
                self.operand(line, base, ADD);
                line.text.push(' ');
                self.token(line, "+", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.cite_scale(line, id, base);
                self.operand(line, index, ADD + 1);
                if parens {
                    line.text.push(')');
                }
            }
            Step::Row(index, elements, plus) => {
                let parens = ADD < min;
                if parens {
                    line.text.push('(');
                }
                self.pointer_ok = Some(base);
                self.operand(line, base, ADD);
                line.text.push(' ');
                self.token(line, "+", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.row(line, id, index, elements, plus, ADD + 1);
                if parens {
                    line.text.push(')');
                }
            }
            Step::Bytes(index) => {
                let parens = ADD < min;
                if parens {
                    line.text.push('(');
                }
                self.pointer_ok = Some(base);
                self.operand(line, base, ADD);
                line.text.push(' ');
                self.token(line, "+", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                self.operand(line, index, MULTIPLY);
                if parens {
                    line.text.push(')');
                }
            }
        }
        true
    }

    /// An extension of a narrower value that C's usual arithmetic
    /// conversions make by themselves: `id` (inline, of `bits`) extends
    /// `v` without (`signed` false) or with its sign.
    fn widened(&self, id: ValueId, bits: u16) -> Option<(ValueId, bool)> {
        // The cast-types layer: an insertion into zero is the field
        // zero-extended.
        if self.casts()
            && self.in_place(id, false)
            && self.bits(id) == bits
            && let Some((_, v)) = self.zero_insert(id)
        {
            return self.printed_type(v, false).exact().then_some((v, false));
        }
        if !self.in_place(id, false) || self.readable_idiom(id) || self.bits(id) != bits {
            return None;
        }
        let Op::Ext { signed, v } = self.function.value(id).op else {
            return None;
        };
        let from = self.bits(v);
        if signed {
            (is_standard(from) && from < bits).then_some((v, true))
        } else {
            ((is_standard(from) || from == 1) && from < bits && self.printed_type(v, false).exact())
                .then_some((v, false))
        }
    }

    /// An addition, subtraction, multiplication or bitwise operation of 32
    /// or 64 bits one operand of which is an extension of a narrower value
    /// and the other is printed as the operation's own unsigned type: C
    /// converts the narrower one to that type by the same extension (zero
    /// for an unsigned value or a non-negative `int`, sign for a signed
    /// one), so the extension is printed as the narrower value, or under
    /// its `(intN_t)` cast. False when the operation is not one.
    pub(super) fn widening(
        &mut self,
        line: &mut Line,
        id: ValueId,
        symbol: &str,
        left: (ValueId, u8),
        right: (ValueId, u8),
    ) -> bool {
        let bits = self.bits(id);
        let Op::Bin(op, ..) = self.function.value(id).op else {
            return false;
        };
        if !matches!(bits, 32 | 64)
            || !matches!(
                op,
                BinaryOp::Add
                    | BinaryOp::Subtract
                    | BinaryOp::Multiply
                    | BinaryOp::And
                    | BinaryOp::Or
                    | BinaryOp::Xor
            )
        {
            return false;
        }
        let whole = |side: ValueId| self.printed_type(side, false) == CTy::U(bits);
        // Which side's extension is not printed, by position: both sides
        // may be the same value (`x * x`), and only one of them may drop
        // its extension, or C computes the operation at the narrower width.
        let (dropped_left, dropped) =
            match (self.widened(left.0, bits), self.widened(right.0, bits)) {
                (Some(inner), _) if whole(right.0) && !self.pointer_expression(right.0) => {
                    (true, inner)
                }
                (_, Some(inner)) if whole(left.0) && !self.pointer_expression(left.0) => {
                    (false, inner)
                }
                _ => return false,
            };
        let value = self.function.value(id);
        let side = |this: &mut Self, line: &mut Line, (operand, min): (ValueId, u8), drop: bool| {
            if drop {
                let (inner, signed) = dropped;
                this.cite(line, operand);
                if let Some((into, _)) = this.zero_insert(operand).filter(|_| this.casts()) {
                    this.cite(line, into);
                }
                if signed {
                    let from = this.bits(inner);
                    if this.signed_already(inner, from) {
                        this.signed_operand(line, inner, from);
                    } else {
                        this.cast(line, operand, &format!("int{from}_t"));
                        if !this.signed_truncation(line, inner, from) {
                            this.operand(line, inner, UNARY);
                        }
                    }
                } else {
                    this.operand(line, inner, min);
                }
            } else {
                this.operand(line, operand, min);
            }
        };
        side(self, line, left, dropped_left);
        line.text.push(' ');
        self.token(line, symbol, TokenKind::Operator, value.origin, value.basis);
        line.text.push(' ');
        side(self, line, right, !dropped_left);
        true
    }

    /// Whether `id`, read as a signed number of `bits` (`(intN_t)id`), is
    /// printed by [`Printer::signed_operand`] in a signed type of exactly
    /// that width: a variable the layer declares `int32_t`, or an `int`
    /// expression whose low 32 bits are the value's, which C reads as the
    /// signed number those bits stand for. The cast is then not printed.
    pub(super) fn signed_already(&self, id: ValueId, bits: u16) -> bool {
        match self.low(id, bits, false).1 {
            CTy::I(width) => width == bits,
            CTy::S(width) => width == bits && bits == 32,
            _ => false,
        }
    }

    /// A value given to a variable the layer declares `bool`: every value
    /// given to it is 0 or 1 (`inferred_types`), so a comparison or one-bit
    /// value under unsigned extensions and cuts is given as it is.
    pub(super) fn print_bool(&mut self, line: &mut Line, id: ValueId, min: u8, top: bool) {
        let function = self.function;
        let mut shown = id;
        let mut layers = Vec::new();
        loop {
            if !self.in_place(shown, top && shown == id) {
                break;
            }
            match function.value(shown).op {
                Op::Ext { signed: false, v } | Op::Extract { lo: 0, v } => {
                    layers.push(shown);
                    shown = v;
                }
                _ => break,
            }
        }
        let bare = shown != id
            && (self.bits(shown) == 1
                || (self.in_place(shown, false)
                    && matches!(function.value(shown).op, Op::Cmp { .. })));
        if !bare {
            if top {
                self.operation(line, id, min);
            } else {
                self.operand(line, id, min);
            }
            return;
        }
        for layer in layers {
            self.cite(line, layer);
        }
        self.operand(line, shown, min);
    }

    /// How an operand of an unsigned comparison prints its whole value
    /// with fewer casts, when it can.
    fn whole(&self, id: ValueId) -> Option<Whole> {
        let function = self.function;
        // The cast-types layer: an insertion into zero is the field
        // zero-extended.
        if self.casts()
            && self.in_place(id, false)
            && let Some((_, v)) = self.zero_insert(id)
        {
            return self
                .printed_type(v, false)
                .exact()
                .then_some(Whole::Zext { via: None, v });
        }
        if !self.in_place(id, false) || self.readable_idiom(id) {
            return None;
        }
        let value = function.value(id);
        let bits = value.bits;
        let mask_of = |and: ValueId, width: u16, cut: bool| -> Option<(ValueId, ValueId)> {
            if !self.in_place(and, false) || self.readable_idiom(and) {
                return None;
            }
            let Op::Bin(BinaryOp::And, x, y) = function.value(and).op else {
                return None;
            };
            let (a, c) = match (self.literal_operand(x), self.literal_operand(y)) {
                (false, true) => (x, y),
                (true, false) => (y, x),
                _ => return None,
            };
            let constant = self.constant(c)?;
            // A cut of the mask keeps the constant's low bits.
            if (!cut && constant > mask(width)) || self.low(a, width, false).1 == CTy::Other {
                return None;
            }
            Some((a, c))
        };
        match value.op {
            Op::Ext { signed: false, v } => {
                let from = self.bits(v);
                ((is_standard(from) || from == 1) && self.printed_type(v, false).exact())
                    .then_some(Whole::Zext { via: None, v })
            }
            Op::Bin(BinaryOp::And, ..) if is_standard(bits) => {
                let (a, c) = mask_of(id, bits, false)?;
                Some(Whole::Mask {
                    via: None,
                    and: id,
                    a,
                    c,
                    width: bits,
                })
            }
            Op::Extract { lo: 0, v } if is_standard(bits) => {
                let from = self.bits(v);
                if !is_standard(from) || !self.in_place(v, false) || self.readable_idiom(v) {
                    return None;
                }
                match function.value(v).op {
                    Op::Bin(BinaryOp::And, ..) => {
                        let (a, c) = mask_of(v, bits, true)?;
                        Some(Whole::Mask {
                            via: Some(id),
                            and: v,
                            a,
                            c,
                            width: bits,
                        })
                    }
                    Op::Ext {
                        signed: false,
                        v: inner,
                    } => {
                        let width = self.bits(inner);
                        ((is_standard(width) || width == 1)
                            && width <= bits
                            && self.printed_type(inner, false).exact())
                        .then_some(Whole::Zext {
                            via: Some(id),
                            v: inner,
                        })
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// Whether `id` is a constant printed as a plain literal.
    fn literal_operand(&self, id: ValueId) -> bool {
        self.tree.var(id).is_none()
            && self.calls.constants.get(id).is_none()
            && matches!(self.function.value(id).op, Op::Const(_))
    }

    /// Whether `id`, a side of `==` or `!=` at 32 bits, prints as an
    /// `int32_t`: C compares it with any other side of 32 bits or fewer by
    /// the same bits.
    pub(super) fn equal_signed(&self, id: ValueId) -> bool {
        self.casts() && self.bits(id) == 32 && self.low(id, 32, false).1 == CTy::I(32)
    }

    /// An operand of an unsigned comparison.
    pub(super) fn compared(&mut self, line: &mut Line, id: ValueId, min: u8) {
        match self.whole(id) {
            Some(Whole::Zext { via, v }) => {
                if let Some(via) = via {
                    self.cite(line, via);
                }
                self.cite(line, if via.is_some() { self.inner(id) } else { id });
                if via.is_none()
                    && let Some((into, _)) = self.zero_insert(id).filter(|_| self.casts())
                {
                    self.cite(line, into);
                }
                self.compared(line, v, min);
            }
            Some(Whole::Mask {
                via,
                and,
                a,
                c,
                width,
            }) => {
                if let Some(via) = via {
                    self.cite(line, via);
                }
                let value = self.function.value(and);
                let parens = AND < min;
                if parens {
                    line.text.push('(');
                }
                self.print_low(line, a, width, UNARY, false);
                line.text.push(' ');
                self.token(line, "&", TokenKind::Operator, value.origin, value.basis);
                line.text.push(' ');
                let constant = self.constant(c).unwrap_or(0) & mask(width);
                let shown = self.function.value(c);
                self.token(
                    line,
                    &literal(constant),
                    TokenKind::Literal,
                    shown.origin,
                    shown.basis,
                );
                if parens {
                    line.text.push(')');
                }
            }
            None => self.operand(line, id, min),
        }
    }

    /// The operand of a one-operand operation.
    fn inner(&self, id: ValueId) -> ValueId {
        match self.function.value(id).op {
            Op::Extract { v, .. } | Op::Ext { v, .. } => v,
            _ => id,
        }
    }
}
