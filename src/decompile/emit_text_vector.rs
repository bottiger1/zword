//! SSE vectors as `__m128`, `__m128d` and `__m128i` (the readable-text
//! layer).
//!
//! A 128-bit XMM value has the vector type of the operation that defines
//! it: `__m128` for the single-precision packed operations
//! (`_mm_add_ps`), `__m128d` for the double-precision ones, `__m128i` for
//! the integer ones and the conversions to integers. A value no operation
//! defines (a parameter, a load, a join, a bitwise operation, a zero) takes
//! the type the operations that read it agree on, and keeps `uint128_t`
//! where they do not. A variable is declared with the type all its values
//! share.
//!
//! Where an operation reads a value of another vector type, the text
//! converts it with the cast intrinsic of `<immintrin.h>`
//! (`_mm_castps_si128`), which keeps every bit and generates no code. The
//! bitwise operations of a typed vector print as their intrinsics
//! (`_mm_and_ps`, `_mm_andnot_ps`, `_mm_or_si128`), a zero as
//! `_mm_setzero_ps()`, a zero-extended lane as `_mm_set_ss(x)` /
//! `_mm_cvtsi32_si128(x)`, and the low integer of a vector as
//! `_mm_cvtsi128_si32(v)`. Each is what g++, clang and MSVC compile to the
//! same bits; none changes what the text computes.

use std::collections::HashMap;

use super::*;
use crate::decompile::hir::ValueOp;
use crate::decompile::hir::VarId;
use crate::ir::X86FloatOp;

/// The vector type of a 128-bit XMM value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Domain {
    /// `__m128`: four `float` lanes.
    Ps,
    /// `__m128d`: two `double` lanes.
    Pd,
    /// `__m128i`: integer lanes.
    Si,
}

impl Domain {
    pub(super) fn type_name(self) -> &'static str {
        match self {
            Self::Ps => "__m128",
            Self::Pd => "__m128d",
            Self::Si => "__m128i",
        }
    }

    /// The suffix of the intrinsics of the type: `ps`, `pd`, `si128`.
    pub(super) fn suffix(self) -> &'static str {
        match self {
            Self::Ps => "ps",
            Self::Pd => "pd",
            Self::Si => "si128",
        }
    }

    /// The type of the lanes of `bits` of a floating-point operation.
    pub(super) fn of_float(bits: u16) -> Option<Self> {
        match bits {
            32 => Some(Self::Ps),
            64 => Some(Self::Pd),
            _ => None,
        }
    }
}

/// The vector type of every value and every variable of the tree.
#[derive(Debug, Default)]
pub(super) struct Vectors {
    pub(super) values: Vec<Option<Domain>>,
    pub(super) vars: Vec<Option<Domain>>,
}

/// The result type of a packed operation that fixes it.
fn defined(function: &Function, id: ValueId) -> Option<Domain> {
    let value = function.value(id);
    if value.bits != 128 {
        return None;
    }
    match &value.op {
        Op::Intrinsic { name, .. } => match function.intrinsics.get(*name as usize)? {
            IntrinsicDef::Value {
                op: ValueOp::X86Float { op, bits, .. },
            } if op.is_packed() && !op.is_packed_conversion() => Domain::of_float(*bits),
            _ => None,
        },
        Op::Insert { .. } => {
            scalar_mask(function, id).and_then(|(_, bits, ..)| Domain::of_float(bits))
        }
        Op::Result { of, .. } => {
            let (op, bits, _) = packed_effect(function, *of)?;
            match op {
                X86FloatOp::PackedFromSigned => Domain::of_float(bits),
                X86FloatOp::PackedWiden => Some(Domain::Pd),
                X86FloatOp::PackedNarrow => Some(Domain::Ps),
                X86FloatOp::PackedToSigned | X86FloatOp::PackedToSignedTruncate => Some(Domain::Si),
                _ => Domain::of_float(bits),
            }
        }
        _ => None,
    }
}

/// The CMPSS/CMPSD compare mask `id` puts into the low lane of `into`,
/// with its predicate, lane width and right operand, where its left
/// operand is that lane: `_mm_cmplt_ss(into, b)`.
fn scalar_mask(
    function: &Function,
    id: ValueId,
) -> Option<(crate::ir::X86ComparePredicate, u16, ValueId, ValueId)> {
    let Op::Insert { lo: 0, into, v } = function.value(id).op else {
        return None;
    };
    let (X86FloatOp::CompareMask { predicate }, bits, _) = super::float::x86_float_op(function, v)?
    else {
        return None;
    };
    let Op::Intrinsic { args, .. } = &function.value(v).op else {
        return None;
    };
    let [a, b] = **args else {
        return None;
    };
    matches!(function.value(a).op, Op::Extract { lo: 0, v: whole } if whole == into)
        .then_some((predicate, bits, into, b))
}

/// The value whose complement `id` is: `~x`, or `x ^ ~0` as ANDNPS and
/// PANDN are lifted.
fn complement_of(function: &Function, id: ValueId) -> Option<ValueId> {
    match function.value(id).op {
        Op::Not(inner) => Some(inner),
        Op::Bin(BinaryOp::Xor, a, b) => {
            let ones = |id: ValueId| matches!(function.value(id).op, Op::Const(constant) if constant == u128::MAX);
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

/// The 32- or 64-bit value `id` holds zero-extended: `Ext`, or an insert
/// into a zero register (`xorps` then `movss`).
fn zero_extended(function: &Function, id: ValueId) -> Option<ValueId> {
    let v = match function.value(id).op {
        Op::Ext { signed: false, v } => v,
        Op::Insert { lo: 0, into, v } if function.value(into).op == Op::Const(0u128.into()) => v,
        _ => return None,
    };
    matches!(function.value(v).bits, 32 | 64).then_some(v)
}

/// The low lane `id` holds of a 128-bit value.
fn lane_of(function: &Function, id: ValueId) -> Option<ValueId> {
    match function.value(id).op {
        Op::Extract { lo: 0, v } if function.value(v).bits == 128 => Some(v),
        _ => None,
    }
}

/// The operation and lane width of an x86 SSE packed operation kept as an
/// effect, with the register value its source reads.
fn packed_effect(function: &Function, of: ValueId) -> Option<(X86FloatOp, u16, Option<ValueId>)> {
    let Op::Intrinsic { name, args } = &function.value(of).op else {
        return None;
    };
    let IntrinsicDef::Effect { effect, reads, .. } = function.intrinsics.get(*name as usize)?
    else {
        return None;
    };
    let crate::ir::Effect::X86Float {
        op, bits, source, ..
    } = effect.as_ref()
    else {
        return None;
    };
    if !op.is_packed() {
        return None;
    }
    let operand = match source {
        crate::ir::Value::Read { location } => match location.as_ref() {
            crate::ir::Location::Register { slice } if slice.low_bit == 0 => reads
                .iter()
                .zip(args.iter())
                .find(|&(&var, _)| function.var_name(var) == slice.root)
                .map(|(_, &arg)| arg),
            _ => None,
        },
        _ => None,
    };
    Some((*op, *bits, operand))
}

/// The type a packed conversion reads its source as.
pub(super) fn conversion_source(op: X86FloatOp, bits: u16) -> Option<Domain> {
    match op {
        X86FloatOp::PackedFromSigned => Some(Domain::Si),
        X86FloatOp::PackedWiden => Some(Domain::Ps),
        X86FloatOp::PackedNarrow => Some(Domain::Pd),
        X86FloatOp::PackedToSigned | X86FloatOp::PackedToSignedTruncate => Domain::of_float(bits),
        _ => None,
    }
}

/// The 128-bit operands `id` reads as a vector type of its own: the
/// operands of a packed operation.
fn demanded(function: &Function, id: ValueId, out: &mut Vec<(ValueId, Domain)>) {
    let value = function.value(id);
    match &value.op {
        Op::Intrinsic { name, args } => match function.intrinsics.get(*name as usize) {
            Some(IntrinsicDef::Value {
                op: ValueOp::X86Float { op, bits, .. },
            }) if op.is_packed() && !op.is_packed_conversion() => {
                if let Some(domain) = Domain::of_float(*bits) {
                    out.extend(
                        args.iter()
                            .filter(|&&arg| function.value(arg).bits == 128)
                            .map(|&arg| (arg, domain)),
                    );
                }
            }
            Some(IntrinsicDef::Effect { .. }) => {
                if let Some((op, bits, Some(operand))) = packed_effect(function, id)
                    && let Some(domain) = conversion_source(op, bits)
                    && function.value(operand).bits == 128
                {
                    out.push((operand, domain));
                }
            }
            _ => {}
        },
        Op::Insert { .. } => {
            if let Some((_, bits, into, b)) = scalar_mask(function, id)
                && let Some(domain) = Domain::of_float(bits)
            {
                out.push((into, domain));
                out.extend(lane_of(function, b).map(|whole| (whole, domain)));
            }
        }
        _ => {}
    }
}

/// Whether `id` is a 128-bit value the vector types can describe without
/// an operation of its own fixing one: a parameter, a join, a load, a
/// zero, a zero-extended lane or a bitwise operation of such values.
fn flexible(function: &Function, id: ValueId) -> bool {
    let value = function.value(id);
    if value.bits != 128 || value.class != Class::Int {
        return false;
    }
    match &value.op {
        Op::LiveIn(_) | Op::Phi { .. } | Op::Load { .. } => true,
        Op::Const(constant) => *constant == 0,
        Op::Ext { signed: false, v } => matches!(function.value(*v).bits, 32 | 64),
        Op::Insert { .. } => zero_extended(function, id).is_some(),
        Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, a, b) => {
            let operand = |id: ValueId| match complement_of(function, id) {
                Some(inner) => vector_like(function, inner),
                None => vector_like(function, id),
            };
            operand(*a) && operand(*b)
        }
        _ => false,
    }
}

/// Whether `id` may stand where a vector is read.
fn vector_like(function: &Function, id: ValueId) -> bool {
    flexible(function, id) || defined(function, id).is_some()
}

/// The vector type of every value and variable of `tree` (empty when the
/// function has no 128-bit value).
pub(super) fn vectors(function: &Function, tree: &Tree) -> Vectors {
    let count = function.values.len();
    if !function.values.iter().any(|value| value.bits == 128) {
        return Vectors::default();
    }
    let printed = |id: ValueId| {
        tree.kind
            .get(id as usize)
            .is_some_and(|kind| *kind != Kind::Skip)
    };
    // Groups of values that must share one type.
    let mut parent: Vec<u32> = (0..count as u32).collect();
    fn find(parent: &mut [u32], mut at: u32) -> u32 {
        while parent[at as usize] != at {
            parent[at as usize] = parent[parent[at as usize] as usize];
            at = parent[at as usize];
        }
        at
    }
    let mut raw = vec![false; count];
    let link = |parent: &mut Vec<u32>, raw: &mut Vec<bool>, a: ValueId, b: ValueId| {
        let (ra, rb) = (find(parent, a), find(parent, b));
        if ra != rb {
            parent[ra as usize] = rb;
            let either = raw[ra as usize] || raw[rb as usize];
            raw[rb as usize] = either;
        }
    };
    let like: Vec<bool> = (0..count as ValueId)
        .map(|id| vector_like(function, id))
        .collect();
    for id in 0..count as ValueId {
        let value = function.value(id);
        if value.bits != 128 || value.class != Class::Int {
            continue;
        }
        if !like[id as usize] {
            // A variable or a join that also holds a value of no vector
            // type keeps `uint128_t`.
            raw[id as usize] = true;
        }
        match &value.op {
            Op::Phi { inputs, .. } => {
                for &(_, input) in inputs.iter() {
                    if function.value(input).bits == 128 {
                        link(&mut parent, &mut raw, id, input);
                    }
                }
            }
            Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, a, b) if like[id as usize] => {
                for operand in [*a, *b] {
                    let operand = match complement_of(function, operand) {
                        Some(inner) if tree.var(operand).is_none() => inner,
                        _ => operand,
                    };
                    link(&mut parent, &mut raw, id, operand);
                }
            }
            _ => {}
        }
    }
    // The values of one variable.
    let mut first: Vec<Option<ValueId>> = vec![None; tree.vars.len()];
    for id in 0..count as ValueId {
        if let Some(var) = tree.var(id) {
            match first[var as usize] {
                Some(other) => link(&mut parent, &mut raw, id, other),
                None => first[var as usize] = Some(id),
            }
        }
    }
    // What the groups are defined as and read as.
    let mut defs: HashMap<u32, Option<Domain>> = HashMap::new();
    let mut uses: HashMap<u32, Option<Domain>> = HashMap::new();
    let merge = |slot: &mut HashMap<u32, Option<Domain>>, root: u32, domain: Domain| {
        slot.entry(root)
            .and_modify(|known| {
                if *known != Some(domain) {
                    *known = None;
                }
            })
            .or_insert(Some(domain));
    };
    let mut wanted = Vec::new();
    for id in 0..count as ValueId {
        if let Some(domain) = defined(function, id) {
            let root = find(&mut parent, id);
            merge(&mut defs, root, domain);
        }
        if printed(id) {
            demanded(function, id, &mut wanted);
        }
    }
    for (operand, domain) in wanted {
        let root = find(&mut parent, operand);
        merge(&mut uses, root, domain);
    }
    let mut values = vec![None; count];
    for id in 0..count as ValueId {
        if function.value(id).bits != 128 {
            continue;
        }
        let root = find(&mut parent, id);
        values[id as usize] = match (defined(function, id), defs.get(&root)) {
            (Some(own), _) => Some(own),
            _ if raw[root as usize] => None,
            (None, Some(group)) => *group,
            (None, None) => uses.get(&root).copied().flatten(),
        };
    }
    let mut vars = vec![None; tree.vars.len()];
    for (var, slot) in vars.iter_mut().enumerate() {
        let Some(id) = first[var] else {
            continue;
        };
        let root = find(&mut parent, id);
        if raw[root as usize] || function.value(id).bits != 128 {
            continue;
        }
        *slot = defs
            .get(&root)
            .copied()
            .unwrap_or_else(|| uses.get(&root).copied().flatten());
    }
    Vectors { values, vars }
}

impl Printer<'_> {
    /// The vector type of a value.
    pub(super) fn vector_domain(&self, id: ValueId) -> Option<Domain> {
        self.vectors.values.get(id as usize).copied().flatten()
    }

    /// The vector type of a variable.
    pub(super) fn vector_var_type(&self, var: VarIx) -> Option<&'static str> {
        self.vectors
            .vars
            .get(var as usize)
            .copied()
            .flatten()
            .map(Domain::type_name)
    }

    /// The vector type of a register parameter, from its entry value.
    pub(super) fn vector_param_type(&self, var: VarId) -> Option<&'static str> {
        let function = self.function;
        (0..function.values.len() as ValueId)
            .find(|&id| matches!(function.value(id).op, Op::LiveIn(v) if v == var))
            .and_then(|id| self.vector_domain(id))
            .map(Domain::type_name)
    }

    /// `id` read as a vector of type `want`: itself, or the cast intrinsic
    /// of it where its own type differs (`_mm_castps_si128(v)`).
    pub(super) fn vector_operand(&mut self, line: &mut Line, id: ValueId, want: Domain, min: u8) {
        match self.vector_domain(id) {
            Some(have) if have != want => {
                let value = self.function.value(id);
                let name = format!("_mm_cast{}_{}", have.suffix(), want.suffix());
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.operand(line, id, TOP);
                line.text.push(')');
            }
            _ => self.operand(line, id, min),
        }
    }

    /// A 128-bit value of a vector type printed by that type: the bitwise
    /// operations as their intrinsics, a zero, a zero-extended lane, a
    /// load. `false` for any other value.
    pub(super) fn vector_operation(&mut self, line: &mut Line, id: ValueId) -> bool {
        if !self.floats {
            return false;
        }
        let Some(domain) = self.vector_domain(id) else {
            return false;
        };
        let function = self.function;
        let value = function.value(id);
        if value.bits != 128 {
            return false;
        }
        match value.op {
            Op::Bin(op @ (BinaryOp::And | BinaryOp::Or | BinaryOp::Xor), a, b) => {
                // ANDNPS: the complement of the first operand and the second.
                let negated = |id: ValueId| {
                    complement_of(function, id).filter(|_| self.tree.var(id).is_none())
                };
                let (name, left, right, complement) = match (op, negated(a), negated(b)) {
                    (BinaryOp::And, Some(inner), None) => ("andnot", inner, b, Some(a)),
                    (BinaryOp::And, None, Some(inner)) => ("andnot", inner, a, Some(b)),
                    (_, None, None) => {
                        let name = match op {
                            BinaryOp::And => "and",
                            BinaryOp::Or => "or",
                            _ => "xor",
                        };
                        (name, a, b, None)
                    }
                    _ => return false,
                };
                let text = format!("_mm_{name}_{}", domain.suffix());
                self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                if let Some(complement) = complement {
                    self.cite(line, complement);
                }
                self.vector_operand(line, left, domain, TERNARY + 1);
                line.text.push_str(", ");
                self.vector_operand(line, right, domain, TERNARY + 1);
                line.text.push(')');
                true
            }
            Op::Insert { .. } if scalar_mask(function, id).is_some() => {
                let Some((predicate, bits, into, b)) = scalar_mask(function, id) else {
                    return false;
                };
                // The mask lane and its left operand are printed nowhere
                // else.
                if let Op::Insert { v, .. } = value.op
                    && let Op::Intrinsic { args, .. } = &function.value(v).op
                    && (self.tree.var(v).is_some() || self.tree.var(args[0]).is_some())
                {
                    return false;
                }
                let kind = if bits == 32 { "ss" } else { "sd" };
                let text = format!("_mm_cmp{}_{kind}", predicate.intrinsic());
                if let Op::Insert { v, .. } = value.op {
                    self.cite(line, v);
                    if let Op::Intrinsic { args, .. } = &function.value(v).op {
                        self.cite(line, args[0]);
                    }
                }
                self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.vector_operand(line, into, domain, TERNARY + 1);
                line.text.push_str(", ");
                match lane_of(function, b).filter(|_| self.tree.var(b).is_none()) {
                    Some(whole) => {
                        self.cite(line, b);
                        self.vector_operand(line, whole, domain, TERNARY + 1);
                    }
                    None => {
                        let set = if bits == 32 {
                            "_mm_set_ss"
                        } else {
                            "_mm_set_sd"
                        };
                        self.token(line, set, TokenKind::Intrinsic, value.origin, value.basis);
                        line.text.push('(');
                        self.lane_operand(line, b, bits, TOP);
                        line.text.push(')');
                    }
                }
                line.text.push(')');
                true
            }
            Op::Const(constant) if constant == 0 && self.tree.var(id).is_none() => {
                let text = format!("_mm_setzero_{}()", domain.suffix());
                self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
                true
            }
            Op::Ext { .. } | Op::Insert { .. } if zero_extended(function, id).is_some() => {
                let Some(v) = zero_extended(function, id) else {
                    return false;
                };
                if let Op::Insert { into, .. } = value.op {
                    self.cite(line, into);
                }
                let from = self.bits(v);
                // The lane itself, the other lanes zero: MOVSS/MOVSD from
                // memory, MOVD/MOVQ.
                let (name, cast) = match (domain, from) {
                    (Domain::Ps, 32) => ("_mm_set_ss", None),
                    (Domain::Pd, 64) => ("_mm_set_sd", None),
                    (_, 32) => ("_mm_cvtsi32_si128", Some(domain)),
                    (_, 64) => ("_mm_cvtsi64_si128", Some(domain)),
                    _ => return false,
                };
                let cast = cast.filter(|&domain| domain != Domain::Si);
                if let Some(to) = cast {
                    let text = format!("_mm_castsi128_{}", to.suffix());
                    self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
                    line.text.push('(');
                }
                self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                if cast.is_none() && domain != Domain::Si {
                    self.cite(line, id);
                    self.lane_operand(line, v, from, TOP);
                } else {
                    self.operand(line, v, TOP);
                }
                line.text.push(')');
                if cast.is_some() {
                    line.text.push(')');
                }
                true
            }
            Op::Load { addr, .. } if !emit::big_endian_memory(self.summary.convention) => {
                self.deref_vector = Some(domain);
                self.dereference(line, id, 128, addr);
                self.deref_vector = None;
                true
            }
            _ => false,
        }
    }

    /// The low 32 or 64 bits of a vector read as an integer:
    /// `(uint32_t)_mm_cvtsi128_si32(v)`. `false` for another value.
    pub(super) fn vector_low_integer(&mut self, line: &mut Line, id: ValueId) -> bool {
        if !self.floats {
            return false;
        }
        let function = self.function;
        let value = function.value(id);
        let Op::Extract { lo: 0, v } = value.op else {
            return false;
        };
        if self.vector_domain(v).is_none() {
            return false;
        }
        let name = match value.bits {
            32 => "_mm_cvtsi128_si32",
            64 => "_mm_cvtsi128_si64",
            _ => return false,
        };
        self.cast(line, id, &type_name(value.bits));
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        self.vector_operand(line, v, Domain::Si, TOP);
        line.text.push(')');
        true
    }
}
