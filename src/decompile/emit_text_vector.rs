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

use std::collections::{HashMap, HashSet};

use super::*;
use crate::decompile::hir::ValueOp;
use crate::decompile::hir::VarId;
use crate::ir::{PackedBinaryOp, X86FloatOp};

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

    /// The type's unaligned form, which g++ and clang declare beside it
    /// (`<xmmintrin.h>`, `<emmintrin.h>`) and through which their
    /// `_mm_loadu_ps`, `_mm_storeu_si128` and the like access memory: a
    /// dereference of it is a 16-byte access at any alignment (MOVUPS,
    /// MOVDQU), where one of the type itself states 16-byte alignment and
    /// compiles to MOVAPS or MOVDQA.
    pub(super) fn unaligned_name(self) -> &'static str {
        match self {
            Self::Ps => "__m128_u",
            Self::Pd => "__m128d_u",
            Self::Si => "__m128i_u",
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

/// Whether a floating-point operation on lanes of `bits` takes the low
/// lane of the register `id`, itself or through moves and joins.
fn computed_with(function: &Function, id: ValueId, bits: u16) -> bool {
    use super::float::{lane_form, x86_float_op};
    let mut carries = vec![false; function.values.len()];
    carries[id as usize] = true;
    loop {
        let mut changed = false;
        for (at, value) in function.values.iter().enumerate() {
            if carries[at] || value.uses == 0 {
                continue;
            }
            let held = |v: ValueId| carries[v as usize];
            let at_id = at as ValueId;
            if let Some((op, width, _)) = x86_float_op(function, at_id)
                && let Op::Intrinsic { args, .. } = &value.op
            {
                // A widening or a narrowing reads the other width.
                let width = match op {
                    X86FloatOp::Widen => 32,
                    X86FloatOp::Narrow => 64,
                    _ => width,
                };
                if width == bits && !op.gives_mask() && args.iter().any(|&arg| held(arg)) {
                    return true;
                }
                continue;
            }
            // CVTSS2SI and CVTSD2SI, which stay effects.
            if let Some((X86FloatOp::ToSigned, width, Some(operand))) =
                float_effect(function, at_id)
                && width == bits
                && held(operand)
            {
                return true;
            }
            // A conversion, a sign change and an absolute value are
            // operations on the number too.
            if let Some((_, source, _)) =
                crate::decompile::calls::packed_conversion(function, at_id)
                && held(source)
            {
                return true;
            }
            if let Some((_, operand, lane)) = crate::decompile::calls::sign_idiom(function, at_id)
                && lane.bits() == bits
                && held(operand)
            {
                return true;
            }
            if value.bits == bits
                && let Some(super::float::LaneForm::Sign(_, operand)) = lane_form(function, at_id)
                && held(operand)
            {
                return true;
            }
            let moved = match &value.op {
                Op::Extract { lo: 0, v } if value.bits >= bits => held(*v),
                Op::Ext { v, .. } => held(*v),
                Op::Insert { lo: 0, v, .. } => held(*v),
                Op::Insert { lo, into, .. } if u16::from(*lo) >= bits => held(*into),
                Op::Phi { inputs, .. } => inputs.iter().any(|&(_, input)| held(input)),
                Op::Select { t, f, .. } => held(*t) || held(*f),
                _ => false,
            };
            if moved {
                carries[at] = true;
                changed = true;
            }
        }
        if !changed {
            return false;
        }
    }
}

/// The type the text gives a 128-bit value where it is printed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shown {
    /// A vector type.
    Vector(Domain),
    /// `uint128_t`.
    Integer,
    /// Neither, or not known.
    Other,
}

/// The vector type of every value and every variable of the tree.
#[derive(Debug, Default, Clone)]
pub(super) struct Vectors {
    pub(super) values: Vec<Option<Domain>>,
    pub(super) vars: Vec<Option<Domain>>,
    /// Register parameters declared with a vector type because the text
    /// reads them only as that type ([`Printer::retyped`]).
    pub(super) params: HashMap<VarId, Domain>,
    /// Register parameters declared `float` (32) or `double` (64) because
    /// the text reads only their low lane, as that type.
    pub(super) scalar_params: HashMap<VarId, u16>,
    /// The values that move whole 32-bit lanes of others, with the lanes.
    pub(super) shuffles: HashMap<ValueId, Lanes>,
    /// Those of the shuffles that operations on `float` or `double` lanes
    /// read, with that type.
    floats: HashMap<ValueId, Domain>,
    /// The variables that hold lanes, once a printing showed how the text
    /// reads them ([`super::lanes`]).
    pub(super) lanes: Option<super::lanes::LaneVars>,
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
            IntrinsicDef::Value {
                op: ValueOp::PackedBinary { op, lane_bits },
            } if integer_intrinsic(*op, *lane_bits).is_some() => Some(Domain::Si),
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

/// The SSE2 intrinsic of a packed integer operation on 128 bits with lanes
/// of `lane_bits` (`_mm_add_epi32`, `_mm_cmpgt_epi16`, `_mm_packus_epi16`,
/// `_mm_cvtepu8_epi32`, ...), `None` where there is none. An extension's
/// intrinsic takes its left operand alone.
pub(super) fn integer_intrinsic(op: PackedBinaryOp, lane_bits: u16) -> Option<String> {
    use PackedBinaryOp::*;
    if let Some((from, sign)) = op.extension() {
        let kind = if sign { "epi" } else { "epu" };
        return op
            .supports_widths(128, lane_bits)
            .then(|| format!("_mm_cvt{kind}{from}_epi{lane_bits}"));
    }
    let lanes = |known: &[u16]| known.contains(&lane_bits).then_some(lane_bits);
    let (name, sign, bits) = match op {
        Add => ("add", "epi", lanes(&[8, 16, 32, 64])?),
        Subtract => ("sub", "epi", lanes(&[8, 16, 32, 64])?),
        Multiply => ("mullo", "epi", lanes(&[16, 32])?),
        UnsignedSaturatingAdd => ("adds", "epu", lanes(&[8, 16])?),
        UnsignedSaturatingSubtract => ("subs", "epu", lanes(&[8, 16])?),
        SignedSaturatingAdd => ("adds", "epi", lanes(&[8, 16])?),
        SignedSaturatingSubtract => ("subs", "epi", lanes(&[8, 16])?),
        CompareEqual => ("cmpeq", "epi", lanes(&[8, 16, 32, 64])?),
        CompareGreater => ("cmpgt", "epi", lanes(&[8, 16, 32, 64])?),
        MinimumSigned => ("min", "epi", lanes(&[8, 16, 32])?),
        MaximumSigned => ("max", "epi", lanes(&[8, 16, 32])?),
        MinimumUnsigned => ("min", "epu", lanes(&[8, 16, 32])?),
        MaximumUnsigned => ("max", "epu", lanes(&[8, 16, 32])?),
        AverageUnsigned => ("avg", "epu", lanes(&[8, 16])?),
        MultiplyHigh => ("mulhi", "epi", lanes(&[16])?),
        MultiplyHighUnsigned => ("mulhi", "epu", lanes(&[16])?),
        MultiplyEvenUnsigned => ("mul", "epu", lanes(&[64]).map(|_| 32)?),
        MultiplyAddPairs => ("madd", "epi", lanes(&[16])?),
        PackSigned => ("packs", "epi", lanes(&[16, 32])?),
        PackUnsigned => ("packus", "epi", lanes(&[16, 32])?),
        SumAbsoluteDifferences => ("sad", "epu", lanes(&[8])?),
        ShuffleBytes => ("shuffle", "epi", lanes(&[8])?),
        ShiftLeftByCount => ("sll", "epi", lanes(&[16, 32, 64])?),
        ShiftRightByCount => ("srl", "epi", lanes(&[16, 32, 64])?),
        ShiftRightArithmeticByCount => ("sra", "epi", lanes(&[16, 32])?),
        AddPairs | SignExtendFrom8 | SignExtendFrom16 | SignExtendFrom32 | ZeroExtendFrom8
        | ZeroExtendFrom16 | ZeroExtendFrom32 => return None,
    };
    Some(format!("_mm_{name}_{sign}{bits}"))
}

/// The intrinsic of a packed shift whose count is an immediate
/// (`_mm_srai_epi16`).
fn immediate_shift(op: PackedBinaryOp, lane_bits: u16) -> Option<String> {
    let name = match op {
        PackedBinaryOp::ShiftLeftByCount => "slli",
        PackedBinaryOp::ShiftRightByCount => "srli",
        PackedBinaryOp::ShiftRightArithmeticByCount => "srai",
        _ => return None,
    };
    integer_intrinsic(op, lane_bits).map(|_| format!("_mm_{name}_epi{lane_bits}"))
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
    float_effect(function, of).filter(|(op, ..)| op.is_packed())
}

/// The operation and lane width of an x86 SSE operation kept as an effect,
/// with the register value its source reads.
fn float_effect(function: &Function, of: ValueId) -> Option<(X86FloatOp, u16, Option<ValueId>)> {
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
            Some(IntrinsicDef::Value {
                op: ValueOp::PackedBinary { op, lane_bits },
            }) if value.bits == 128 && integer_intrinsic(*op, *lane_bits).is_some() => {
                // An extension reads its left operand alone.
                let read = if op.extension().is_some() { 1 } else { 2 };
                out.extend(
                    args.iter()
                        .take(read)
                        .filter(|&&arg| function.value(arg).bits == 128)
                        .map(|&arg| (arg, Domain::Si)),
                );
            }
            Some(IntrinsicDef::Value {
                op: ValueOp::MoveMask { lane_bits },
            }) => {
                if let (Some(domain), [arg]) = (move_mask_domain(*lane_bits), args.as_ref()) {
                    out.push((*arg, domain));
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
    let shuffles = shuffles(function, tree);
    let mut like: Vec<bool> = (0..count as ValueId)
        .map(|id| vector_like(function, id) || shuffles.contains_key(&id))
        .collect();
    // A bitwise operation on shuffles is vector-like too.
    loop {
        let mut changed = false;
        for id in 0..count as ValueId {
            if like[id as usize] {
                continue;
            }
            let value = function.value(id);
            if value.bits != 128 || value.class != Class::Int {
                continue;
            }
            if let Op::Bin(BinaryOp::And | BinaryOp::Or | BinaryOp::Xor, a, b) = value.op {
                let operand =
                    |id: ValueId| like[complement_of(function, id).unwrap_or(id) as usize];
                if operand(a) && operand(b) {
                    like[id as usize] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for id in 0..count as ValueId {
        let value = function.value(id);
        // What the text leaves out fixes no type.
        if value.bits != 128 || value.class != Class::Int || !printed(id) {
            continue;
        }
        if !like[id as usize] {
            // A variable or a join that also holds a value of no vector
            // type keeps `uint128_t`.
            raw[id as usize] = true;
        }
        match &value.op {
            _ if shuffles.contains_key(&id) => {
                // One printed lane by lane takes no vector.
                let by_lane = shuffle_for(&shuffles[&id], Domain::Ps)
                    .is_some_and(|shuffle| shuffle.takes != Takes::Vectors);
                for lane in shuffles[&id].lanes {
                    // A `uint128_t` is read through a cast.
                    if let Lane::Of(source, _) = lane
                        && !by_lane
                        && like[source as usize]
                    {
                        link(&mut parent, &mut raw, id, source);
                    }
                }
            }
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
    // A group of shuffles that nothing else types takes the type of the
    // shuffle intrinsics, which move the bits of any vector type alike.
    let mut fallback: HashMap<u32, Domain> = HashMap::new();
    for (&id, lanes) in &shuffles {
        let root = find(&mut parent, id);
        // Two 64-bit integers side by side are integers, two of which one is
        // a number are `double`s.
        let own = match shuffle_for(lanes, Domain::Ps) {
            Some(shuffle) if shuffle.takes == Takes::Halves => {
                let number = |half: ValueId| {
                    half != ZERO
                        && (super::float::lane_bits(function, half).is_some()
                            || entry_lane(function, half))
                };
                if shuffle.operands.iter().any(|&half| number(half)) {
                    Domain::Pd
                } else {
                    Domain::Si
                }
            }
            _ => Domain::Ps,
        };
        fallback
            .entry(root)
            .and_modify(|known| {
                *known = match (*known, own) {
                    (Domain::Ps, _) | (_, Domain::Ps) => Domain::Ps,
                    (Domain::Pd, _) | (_, Domain::Pd) => Domain::Pd,
                    _ => Domain::Si,
                };
            })
            .or_insert(own);
    }
    let read_as = |root: u32| match uses.get(&root) {
        Some(known) => *known,
        None => fallback.get(&root).copied(),
    };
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
            // The reads of a parameter say what it is ([`Printer::retyped`]),
            // not the shuffles of the variable it is joined into.
            (None, None)
                if matches!(function.value(id).op, Op::LiveIn(_)) && !uses.contains_key(&root) =>
            {
                None
            }
            (None, None) => read_as(root),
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
        *slot = defs.get(&root).copied().unwrap_or_else(|| read_as(root));
    }
    let floats = shuffles
        .keys()
        .copied()
        .filter_map(|id| {
            let root = find(&mut parent, id);
            let known = defs.get(&root).or_else(|| uses.get(&root)).copied()?;
            Some((id, known.filter(|&domain| domain != Domain::Si)?))
        })
        .collect();
    // A shuffle left without a vector type, or whose type has no intrinsic
    // for it, prints in lane form, and so do the shuffles inside it.
    let mut shuffles = shuffles;
    loop {
        let before = shuffles.len();
        shuffles.retain(|&id, lanes| {
            values[id as usize].is_some_and(|domain| shuffle_for(lanes, domain).is_some())
        });
        drop_nested(function, tree, &mut shuffles);
        if shuffles.len() == before {
            break;
        }
    }
    Vectors {
        values,
        vars,
        params: HashMap::new(),
        scalar_params: HashMap::new(),
        shuffles,
        floats,
        lanes: None,
    }
}

/// How a printing read a variable or a register parameter that it showed
/// as `uint128_t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Reads {
    /// Not read.
    #[default]
    None,
    /// Read only where a vector of this type is wanted, through the vector
    /// cast `(__m128)v`.
    Only(Domain),
    /// Read only for its low lane of these bits, as a `float` (32) or a
    /// `double` (64): `_mm_cvtss_f32(v)`.
    Lane(u16),
    /// Read in other ways too.
    Mixed,
}

impl Reads {
    fn add(&mut self, read: Option<Domain>) {
        *self = match (*self, read) {
            (Self::None, Some(domain)) => Self::Only(domain),
            (Self::Only(own), Some(domain)) if own == domain => Self::Only(own),
            (Self::Lane(bits), Some(domain)) if Domain::of_float(bits) == Some(domain) => {
                Self::Only(domain)
            }
            _ => Self::Mixed,
        };
    }

    /// A read of the low lane of `bits`: as a vector of that lane type
    /// where the others are vector reads.
    fn add_lane(&mut self, bits: u16) {
        *self = match *self {
            Self::None => Self::Lane(bits),
            Self::Lane(own) if own == bits => Self::Lane(own),
            Self::Only(domain) if Domain::of_float(bits) == Some(domain) => Self::Only(domain),
            _ => Self::Mixed,
        };
    }
}

/// The reads and writes of the variables and register parameters of one
/// printing, for [`Printer::retyped`].
#[derive(Debug, Default)]
pub(super) struct ReadLog {
    vars: Vec<Reads>,
    pub(super) params: HashMap<VarId, Reads>,
    /// Writes of each variable that do not convert what they store to the
    /// variable's type.
    untyped_writes: Vec<u32>,
}

impl ReadLog {
    pub(super) fn new(vars: usize) -> Self {
        Self {
            vars: vec![Reads::None; vars],
            params: HashMap::new(),
            untyped_writes: vec![0; vars],
        }
    }
}

impl Printer<'_> {
    /// Whether a 16-byte vector access requires its address to be
    /// 16-aligned: every instruction it comes from is a legacy SSE one with a
    /// memory operand of 16 bytes or more other than MOVUPS, MOVUPD, MOVDQU,
    /// LDDQU and the string compares, or one of the VEX and EVEX moves that
    /// fault on a misaligned address (VMOVAPS, VMOVAPD, VMOVDQA, VMOVDQA32,
    /// VMOVDQA64 and the non-temporal moves). Such an access is printed
    /// through the vector type itself, whose dereference C takes as aligned
    /// (`*(__m128*)p`); any other through its unaligned form.
    pub(super) fn vector_access_aligned(&self, origin: OriginId) -> bool {
        use iced_x86::{EncodingKind, Mnemonic};
        self.instructions(origin).is_some_and(|instructions| {
            !instructions.is_empty()
                && instructions.iter().all(|instruction| {
                    if instruction.memory_size().size() < 16 {
                        return false;
                    }
                    match instruction.encoding() {
                        EncodingKind::Legacy => !matches!(
                            instruction.mnemonic(),
                            Mnemonic::Movups
                                | Mnemonic::Movupd
                                | Mnemonic::Movdqu
                                | Mnemonic::Lddqu
                                | Mnemonic::Pcmpestri
                                | Mnemonic::Pcmpestri64
                                | Mnemonic::Pcmpestrm
                                | Mnemonic::Pcmpestrm64
                                | Mnemonic::Pcmpistri
                                | Mnemonic::Pcmpistrm
                        ),
                        EncodingKind::VEX | EncodingKind::EVEX => matches!(
                            instruction.mnemonic(),
                            Mnemonic::Vmovaps
                                | Mnemonic::Vmovapd
                                | Mnemonic::Vmovdqa
                                | Mnemonic::Vmovdqa32
                                | Mnemonic::Vmovdqa64
                                | Mnemonic::Vmovntps
                                | Mnemonic::Vmovntpd
                                | Mnemonic::Vmovntdq
                                | Mnemonic::Vmovntdqa
                        ),
                        _ => false,
                    }
                })
        })
    }

    /// Whether the load `origin` stands for puts what it reads into an XMM
    /// register (every instruction it comes from that loads does),
    /// with the bits each reads where that is one scalar (MOVSS, MOVSD).
    pub(super) fn vector_register_load(&self, origin: OriginId) -> Option<Option<u16>> {
        use iced_x86::{Mnemonic, OpKind};
        let mut found = None;
        for instruction in self.instructions(origin)? {
            // What it was stored by, where one instruction stands for both.
            if (1..instruction.op_count()).all(|op| instruction.op_kind(op) != OpKind::Memory) {
                continue;
            }
            if instruction.op0_kind() != OpKind::Register
                || !instruction.op0_register().is_vector_register()
            {
                return None;
            }
            let scalar = match instruction.mnemonic() {
                Mnemonic::Movss | Mnemonic::Vmovss => Some(32),
                Mnemonic::Movsd | Mnemonic::Vmovsd => Some(64),
                _ => None,
            };
            if found.is_some_and(|found| found != scalar) {
                return None;
            }
            found = Some(scalar);
        }
        found
    }

    /// The x86 instructions `origin` stands for, decoded; `None` where one
    /// is not known.
    pub(super) fn instructions(&self, origin: OriginId) -> Option<Vec<iced_x86::Instruction>> {
        use iced_x86::{Decoder, DecoderOptions};
        let bitness = match crate::decompile::calls::stack_pointer(self.summary.convention?)? {
            "rsp" => 64,
            "esp" => 32,
            _ => return None,
        };
        let decoded = |&insn: &_| {
            let original = crate::decompile::original_instruction(self.ir, self.function, insn)?;
            let text = original.bytes.as_str();
            let bytes = (0..text.len())
                .step_by(2)
                .map(|at| u8::from_str_radix(text.get(at..at + 2)?, 16).ok())
                .collect::<Option<Vec<u8>>>()?;
            let instruction =
                Decoder::with_ip(bitness, &bytes, original.address, DecoderOptions::NONE).decode();
            (!instruction.is_invalid()).then_some(instruction)
        };
        let members = self.function.origins.members(origin);
        members.iter().map(decoded).collect()
    }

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

    /// The vector type of a register parameter, from its entry value, or
    /// `float`/`double` for one read only for its low lane.
    pub(super) fn vector_param_type(&self, var: VarId) -> Option<&'static str> {
        match self.vectors.scalar_params.get(&var) {
            Some(32) => return Some("float"),
            Some(64) => return Some("double"),
            _ => {}
        }
        let function = self.function;
        (0..function.values.len() as ValueId)
            .find(|&id| matches!(function.value(id).op, Op::LiveIn(v) if v == var))
            .and_then(|id| self.param_domain(id))
            .map(Domain::type_name)
    }

    /// The type the text declares a 128-bit variable with: a vector type,
    /// `uint128_t` (`Some(None)`), or `None` for another variable or one
    /// declared otherwise (lanes, a `memcmp` sign).
    pub(super) fn var_vector(&self, var: VarIx) -> Option<Option<Domain>> {
        let info = self.tree.vars.get(var as usize)?;
        let other = !self.floats
            || info.bits != 128
            || info.class != Class::Int
            || self
                .float_vars
                .get(var as usize)
                .copied()
                .flatten()
                .is_some()
            || self.memcmp_vars.get(var as usize) == Some(&true);
        (!other).then(|| self.vectors.vars.get(var as usize).copied().flatten())
    }

    /// The vector type of the entry value `id` of a register parameter.
    fn param_domain(&self, id: ValueId) -> Option<Domain> {
        match self.function.value(id).op {
            Op::LiveIn(var) => self
                .vector_domain(id)
                .or_else(|| self.vectors.params.get(&var).copied()),
            _ => self.vector_domain(id),
        }
    }

    /// Note a read of the variable `var` through the value `id`: a vector
    /// cast of it ([`Self::vector_read`]) or any other read.
    pub(super) fn note_var_read(&mut self, var: VarIx, id: ValueId) {
        let read = self.take_vector_read(id);
        if let Some(reads) = self.reads.vars.get_mut(var as usize) {
            reads.add(read);
        }
    }

    /// Note a read of the register parameter `var` through its entry value
    /// `id`.
    pub(super) fn note_param_read(&mut self, var: VarId, id: ValueId) {
        let lane = self.lane_read.filter(|&(at, _)| at == id);
        if lane.is_some() {
            self.lane_read = None;
        }
        let read = self.take_vector_read(id);
        let reads = self.reads.params.entry(var).or_default();
        match lane {
            Some((_, bits)) => reads.add_lane(bits),
            None => reads.add(read),
        }
    }

    /// Whether the low lane of the register parameter `id` is stored in a
    /// slot or a global that the text declares as a number of `bits` for
    /// what else reads and writes it, as unoptimized code keeps it.
    fn kept_in_lane(&self, id: ValueId, bits: u16) -> bool {
        let function = self.function;
        function.values.iter().enumerate().any(|(at, value)| {
            let Op::Store { addr, v, .. } = value.op else {
                return false;
            };
            matches!(function.value(v).op, Op::Extract { lo: 0, v } if v == id)
                && self.bits(v) == bits
                && self
                    .lane_place(at as ValueId, bits, addr)
                    .is_some_and(|place| self.moved_lane(place) == Some(bits))
        })
    }

    /// Whether a call hands the register parameter `id`, which nothing here
    /// wrote, to a parameter its callee's declaration makes a number of `bits`.
    fn declared_number(&self, id: ValueId, bits: u16) -> bool {
        self.calls
            .calls
            .iter()
            .flat_map(|call| &call.args)
            .any(|arg| arg.value == id && arg.float.is_some_and(|lane| lane.bits() == bits))
    }

    /// The register parameter `var` declared `float` or `double`, of these
    /// bits.
    pub(super) fn scalar_param(&self, var: VarId) -> Option<u16> {
        self.vectors.scalar_params.get(&var).copied()
    }

    /// Whether the register parameter `var` is declared `float` for what its
    /// function or those it goes to do with its low 32 bits, or because MOVSS
    /// stores them: they may be the low half of a `double`. Known for a `float`
    /// is one that each direct call leaves as such (`Function::floats_left`), or
    /// that goes to a parameter a library function declares so.
    pub(super) fn assumed_float(&self, var: VarId) -> bool {
        if self.scalar_param(var) != Some(32) {
            return false;
        }
        let entry = (0..self.function.values.len() as ValueId)
            .find(|&id| matches!(self.function.value(id).op, Op::LiveIn(v) if v == var));
        entry.is_none_or(|id| {
            !self.function.floats_left.contains(&id)
                && !(self.calls.calls.iter())
                    .filter(|call| call.prototyped)
                    .flat_map(|call| &call.args)
                    .any(|arg| arg.value == id && arg.float.is_some_and(|lane| lane.bits() == 32))
        })
    }

    /// The parameters declared `float` or `double` of which this printing reads
    /// more than that number, as a variable it stored them in that is no number
    /// any more does.
    pub(super) fn whole_scalar_params(&self) -> Vec<VarId> {
        (self.vectors.scalar_params.iter())
            .filter(|&(var, &bits)| {
                (self.reads.params.get(var))
                    .is_some_and(|reads| *reads != Reads::None && *reads != Reads::Lane(bits))
            })
            .map(|(&var, _)| var)
            .collect()
    }

    /// The entry value and the bits of a parameter declared `float` or
    /// `double` ([`Self::scalar_param`]) whose low lane `id` reads: the
    /// parameter is that number, which C converts by its value where an
    /// integer is taken.
    pub(super) fn scalar_param_lane(&self, id: ValueId) -> Option<(ValueId, u16)> {
        let Op::Extract { lo: 0, v } = self.function.value(id).op else {
            return None;
        };
        let Op::LiveIn(param) = self.function.value(v).op else {
            return None;
        };
        let bits = self.scalar_param(param)?;
        (bits == self.bits(id) && self.tree.var(v).is_none()).then_some((v, bits))
    }

    /// A variable read where no vector is wanted.
    pub(super) fn note_other_read(&mut self, var: VarIx) {
        if let Some(reads) = self.reads.vars.get_mut(var as usize) {
            *reads = Reads::Mixed;
        }
    }

    /// A write of `var` that stores its value as it is printed.
    pub(super) fn note_untyped_write(&mut self, var: VarIx) {
        if let Some(count) = self.reads.untyped_writes.get_mut(var as usize) {
            *count += 1;
        }
    }

    /// The write just noted converts its value to the variable's type.
    pub(super) fn note_typed_write(&mut self, var: VarIx) {
        if let Some(count) = self.reads.untyped_writes.get_mut(var as usize) {
            *count = count.saturating_sub(1);
        }
    }

    fn take_vector_read(&mut self, id: ValueId) -> Option<Domain> {
        match self.vector_read.take() {
            Some((at, domain)) if at == id => Some(domain),
            _ => None,
        }
    }

    /// The operand `id` about to be printed with the vector cast to
    /// `domain`: when it is a variable or an entry value, its read is
    /// noted as one of that type.
    fn vector_read(&mut self, id: ValueId, domain: Domain) {
        if self.tree.var(id).is_some() || matches!(self.function.value(id).op, Op::LiveIn(_)) {
            self.vector_read = Some((id, domain));
        }
    }

    /// The vector types of this printing with every `uint128_t` variable
    /// and register parameter that the text reads only through vector
    /// casts to one type, `(__m128)v`, declared as that type instead, and
    /// written only where the write converts to it. `None` when there is
    /// none. Only declarations change: a read prints without the cast, and
    /// a write converts as a write of a vector variable does.
    pub(super) fn retyped(&self) -> Option<Vectors> {
        if !self.floats {
            return None;
        }
        let mut vectors = self.vectors.clone();
        let mut changed = false;
        if let Some(lanes) = self.lane_types() {
            vectors.lanes = Some(lanes);
            changed = true;
        }
        let lane = |var: usize| match &vectors.lanes {
            Some(lanes) => lanes.vars.get(var).copied().flatten(),
            None => self.float_vars.get(var).copied().flatten(),
        };
        let lanes: Vec<bool> = (0..self.reads.vars.len())
            .map(|var| lane(var).is_some())
            .collect();
        for (var, reads) in self.reads.vars.iter().enumerate() {
            let Reads::Only(domain) = *reads else {
                continue;
            };
            let info = self.tree.vars[var];
            let integer = info.bits == 128
                && info.class == Class::Int
                && vectors.vars.get(var).copied().flatten().is_none()
                && !lanes[var]
                && self.memcmp_vars.get(var) != Some(&true);
            if integer && self.reads.untyped_writes[var] == 0 {
                vectors.vars[var] = Some(domain);
                changed = true;
            }
        }
        for (&var, reads) in &self.reads.params {
            let Reads::Only(domain) = *reads else {
                continue;
            };
            let entry = (0..self.function.values.len() as ValueId)
                .find(|&id| matches!(self.function.value(id).op, Op::LiveIn(v) if v == var));
            if entry.is_some_and(|id| self.bits(id) == 128 && self.param_domain(id).is_none()) {
                vectors.params.insert(var, domain);
                changed = true;
            }
        }
        // A register parameter read only for its low lane, by an operation
        // on numbers of that width or as an argument declared one, is the
        // `float` or `double` the convention passes there, as compilers declare
        // it, and so is one that the functions it comes from and goes to show
        // to be (`Function::received_numbers`). One that is only copied
        // otherwise may be anything of an SSE class (a struct of two floats).
        for (&var, reads) in &self.reads.params {
            let Reads::Lane(bits) = *reads else {
                continue;
            };
            let entry = (0..self.function.values.len() as ValueId)
                .find(|&id| matches!(self.function.value(id).op, Op::LiveIn(v) if v == var));
            if !vectors.scalar_params.contains_key(&var)
                && entry.is_some_and(|id| {
                    self.bits(id) == 128
                        && self
                            .param_domain(id)
                            .is_none_or(|domain| Domain::of_float(bits) == Some(domain))
                        && (computed_with(self.function, id, bits)
                            || self.kept_in_lane(id, bits)
                            || self.function.received_numbers.contains(&(id, bits))
                            || self.declared_number(id, bits))
                })
            {
                vectors.params.remove(&var);
                vectors.scalar_params.insert(var, bits);
                changed = true;
            }
        }
        changed.then_some(vectors)
    }

    /// `id` read as a vector of type `want`: itself, or the cast intrinsic
    /// of it where its own type differs (`_mm_castps_si128(v)`). A value
    /// the text shows as an integer (`uint128_t`) is converted with the
    /// vector cast of g++ and clang, `(__m128)x`, which keeps every bit.
    pub(super) fn vector_operand(&mut self, line: &mut Line, id: ValueId, want: Domain, min: u8) {
        let outer = std::mem::replace(&mut self.integer128, false);
        self.vector_operand_in(line, id, want, min);
        self.integer128 = outer;
    }

    fn vector_operand_in(&mut self, line: &mut Line, id: ValueId, want: Domain, min: u8) {
        match self.shown_vector(id, false) {
            Shown::Vector(have) if have != want => {
                let value = self.function.value(id);
                let name = format!("_mm_cast{}_{}", have.suffix(), want.suffix());
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.operand(line, id, TOP);
                line.text.push(')');
            }
            Shown::Integer if self.vector_literal(line, id, want) => {}
            Shown::Integer => {
                let parens = UNARY < min;
                if parens {
                    line.text.push('(');
                }
                if self.tree.var(id).is_some() || !self.vector_load(line, id, want) {
                    self.cast(line, id, want.type_name());
                    self.vector_read(id, want);
                    self.operand(line, id, UNARY);
                    self.vector_read = None;
                }
                if parens {
                    line.text.push(')');
                }
            }
            _ => self.operand(line, id, min),
        }
    }

    /// The expression of `id`, which is being assigned, as a vector of type
    /// `want`.
    pub(super) fn vector_definition(&mut self, line: &mut Line, id: ValueId, want: Domain) {
        match self.shown_vector(id, true) {
            Shown::Vector(have) if have != want => {
                let value = self.function.value(id);
                let name = format!("_mm_cast{}_{}", have.suffix(), want.suffix());
                self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
                self.operation(line, id, TOP);
                line.text.push(')');
            }
            Shown::Vector(_) => self.operation(line, id, TOP),
            Shown::Integer if self.vector_load(line, id, want) => {}
            _ => {
                self.cast(line, id, want.type_name());
                self.operation(line, id, UNARY);
            }
        }
    }

    /// The load `id`, wanted as a vector of type `want` where its own value
    /// has no vector type, as an access of that type (`*(__m128_u*)rcx`).
    /// `false` for any other value.
    pub(super) fn vector_load(&mut self, line: &mut Line, id: ValueId, want: Domain) -> bool {
        let Op::Load { addr, .. } = self.function.value(id).op else {
            return false;
        };
        if self.tree.homes.loads.contains_key(&id)
            || emit::big_endian_memory(self.summary.convention)
        {
            return false;
        }
        self.deref_vector = Some(want);
        self.dereference(line, id, 128, addr);
        self.deref_vector = None;
        true
    }

    /// A constant read as a vector of type `want`: zero as
    /// `_mm_setzero_ps()`, any other by its lanes ([`vector_constant`]).
    /// `false` for a value that is no constant or has a
    /// variable.
    pub(super) fn vector_literal(&mut self, line: &mut Line, id: ValueId, want: Domain) -> bool {
        let value = self.function.value(id);
        let Op::Const(constant) = value.op else {
            return false;
        };
        if self.tree.var(id).is_some() || value.bits != 128 {
            return false;
        }
        if constant == 0 {
            let name = format!("_mm_setzero_{}", want.suffix());
            self.token(line, &name, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push_str("()");
        } else {
            // Addresses of an image the loader moves: by name.
            let text = if crate::decompile::address_constants::moves(self.function, id) {
                let halves = self
                    .calls
                    .constants
                    .get(id)
                    .and_then(|shown| shown.text.strip_prefix("__u128"));
                let Some(halves) = halves else {
                    return false;
                };
                match want {
                    Domain::Si => format!("_mm_set_epi64x{halves}"),
                    _ => format!("_mm_castsi128_{}(_mm_set_epi64x{halves})", want.suffix()),
                }
            } else {
                vector_constant(constant.get(), want)
            };
            self.token(line, &text, TokenKind::Literal, value.origin, value.basis);
        }
        true
    }

    /// The type the text gives a 128-bit value printed as an operand (its
    /// variable, or its expression) or, with `operation`, as the
    /// expression assigned to its variable: a vector type, `uint128_t` (C
    /// operators, zword's helpers, a register's entry value, an integer
    /// load), or [`Shown::Other`] where it is neither or not known.
    pub(super) fn shown_vector(&self, id: ValueId, operation: bool) -> Shown {
        let function = self.function;
        let value = function.value(id);
        if !self.floats || value.bits != 128 || value.class != Class::Int {
            return Shown::Other;
        }
        if !operation {
            if let Some(var) = self.tree.var(id) {
                // The value just put into the variable, printed in its
                // place: the type of what is printed.
                match self.substitute {
                    Some(Returned::Operand(of, source))
                        if of == var && self.tree.var(source) != Some(var) =>
                    {
                        return self.shown_vector(source, false);
                    }
                    Some(Returned::Operation(of, source)) if of == var => {
                        return self.shown_vector(source, true);
                    }
                    _ => {}
                }
                let elsewhere = self.folded.iter().any(|&(folded, ..)| folded == var)
                    || self
                        .substitute
                        .is_some_and(|returned| returned.var() == var)
                    || self
                        .float_vars
                        .get(var as usize)
                        .copied()
                        .flatten()
                        .is_some()
                    || self.memcmp_vars.get(var as usize) == Some(&true);
                if elsewhere {
                    return Shown::Other;
                }
                return match self.vectors.vars.get(var as usize).copied().flatten() {
                    Some(domain) => Shown::Vector(domain),
                    None => Shown::Integer,
                };
            }
            if self.float_bits(id).is_some() {
                return Shown::Other;
            }
        }
        if let Op::LiveIn(var) = value.op {
            // A parameter is declared with its type; any other register
            // is the entry value zword's header declares `uint128_t`.
            let param = self
                .summary
                .params
                .iter()
                .any(|param| param.place == ParamPlace::Register(var));
            return match self.param_domain(id) {
                Some(domain) if param => Shown::Vector(domain),
                _ => Shown::Integer,
            };
        }
        if self.vector_form(id) {
            return self.vector_domain(id).map_or(Shown::Other, Shown::Vector);
        }
        match &value.op {
            Op::Intrinsic { name, .. } => match function.intrinsics.get(*name as usize) {
                Some(IntrinsicDef::Value {
                    op: ValueOp::X86Float { op, bits, .. },
                }) if op.is_packed() && !op.is_packed_conversion() => {
                    match (
                        super::float::packed_intrinsic(*op, *bits),
                        Domain::of_float(*bits),
                    ) {
                        (Some(_), Some(domain)) => Shown::Vector(domain),
                        _ => Shown::Other,
                    }
                }
                Some(IntrinsicDef::Value {
                    op: ValueOp::PackedBinary { .. },
                }) => Shown::Integer,
                _ => Shown::Other,
            },
            Op::Bin(..)
            | Op::Not(_)
            | Op::Neg(_)
            | Op::Ext { .. }
            | Op::Insert { .. }
            | Op::Extract { .. }
            | Op::Const(_)
            | Op::Load { .. }
            | Op::CallResult { .. }
            | Op::Unknown { .. } => Shown::Integer,
            _ => Shown::Other,
        }
    }

    /// Whether [`Self::vector_operation`] prints the expression of `id` by
    /// its vector type.
    fn vector_form(&self, id: ValueId) -> bool {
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
        if !self.lane_form
            && self
                .vectors
                .shuffles
                .get(&id)
                .is_some_and(|lanes| shuffle_for(lanes, domain).is_some())
        {
            return true;
        }
        if let Op::Intrinsic { name, args } = &value.op
            && let Some(IntrinsicDef::Value {
                op: ValueOp::PackedBinary { op, lane_bits },
            }) = function.intrinsics.get(*name as usize)
            && integer_intrinsic(*op, *lane_bits).is_some()
            && args.len() == 2
        {
            return true;
        }
        match value.op {
            Op::Bin(op @ (BinaryOp::And | BinaryOp::Or | BinaryOp::Xor), a, b) => {
                let negated = |id: ValueId| {
                    complement_of(function, id).is_some() && self.tree.var(id).is_none()
                };
                match (negated(a), negated(b)) {
                    (false, false) => true,
                    (true, false) | (false, true) => op == BinaryOp::And,
                    (true, true) => false,
                }
            }
            Op::Insert { v, .. } if scalar_mask(function, id).is_some() => {
                !matches!(&function.value(v).op, Op::Intrinsic { args, .. }
                    if self.tree.var(v).is_some() || self.tree.var(args[0]).is_some())
            }
            Op::Const(constant) => constant == 0 && self.tree.var(id).is_none(),
            Op::Ext { .. } | Op::Insert { .. } => zero_extended(function, id).is_some(),
            Op::Load { .. } => !emit::big_endian_memory(self.summary.convention),
            _ => false,
        }
    }

    /// A 128-bit value of a vector type printed by that type: the bitwise
    /// operations as their intrinsics, a zero, a zero-extended lane, a
    /// load. `false` for any other value.
    pub(super) fn vector_operation(&mut self, line: &mut Line, id: ValueId) -> bool {
        // An intrinsic's operands are vectors again.
        let lane_form = std::mem::replace(&mut self.lane_form, false);
        let printed = self.vector_operation_in(line, id, lane_form);
        self.lane_form = lane_form;
        printed
    }

    fn vector_operation_in(&mut self, line: &mut Line, id: ValueId, lane_form: bool) -> bool {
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
        if !lane_form && self.vector_shuffle(line, id, domain) {
            return true;
        }
        if let Op::Intrinsic { name, args } = &value.op
            && let Some(IntrinsicDef::Value {
                op: ValueOp::PackedBinary { op, lane_bits },
            }) = function.intrinsics.get(*name as usize)
            && let Some(text) = integer_intrinsic(*op, *lane_bits)
            && let [left, right] = **args
        {
            // An integer operation of another vector type goes through the
            // cast intrinsic.
            let cast = domain != Domain::Si;
            if cast {
                let text = format!("_mm_castsi128_{}", domain.suffix());
                self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
                line.text.push('(');
            }
            // A count that is a constant is the immediate of the form for
            // one: `_mm_slli_epi32(v, 31)`.
            let immediate = match function.value(right).op {
                Op::Const(count) if self.tree.var(right).is_none() => {
                    immediate_shift(*op, *lane_bits).map(|text| (text, count.get() as u64))
                }
                _ => None,
            };
            let text = match &immediate {
                Some((name, _)) => name,
                None => &text,
            };
            self.token(line, text, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
            self.vector_operand(line, left, Domain::Si, TERNARY + 1);
            if let Some((_, count)) = immediate {
                // A count is 64 bits; from the lanes' width on, all are
                // the same.
                let _ = write!(line.text, ", {}", count.min(255));
            } else if op.extension().is_none() {
                line.text.push_str(", ");
                self.vector_operand(line, right, Domain::Si, TERNARY + 1);
            }
            line.text.push(')');
            if cast {
                line.text.push(')');
            }
            return true;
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

    /// Bits of a vector read as an integer: the low 32 or 64 bits as
    /// `(uint32_t)_mm_cvtsi128_si32(v)`, higher ones after a byte shift
    /// (`_mm_cvtsi128_si64(_mm_srli_si128(v, 8))`) and a bit shift of the
    /// unsigned integer. `false` for another value.
    pub(super) fn vector_low_integer(&mut self, line: &mut Line, id: ValueId) -> bool {
        if !self.floats {
            return false;
        }
        let function = self.function;
        let value = function.value(id);
        let Op::Extract { lo, v } = value.op else {
            return false;
        };
        // The bits a constant right shift brings down.
        let (lo, v) = match function.value(v).op {
            Op::Bin(BinaryOp::ShiftRight, source, count)
                if lo == 0
                    && self.tree.var(v).is_none()
                    && self.vector_domain(source).is_some() =>
            {
                match self.constant(count) {
                    Some(count) if count < 128 => (count as u8, source),
                    _ => return false,
                }
            }
            _ => (lo, v),
        };
        if self.vector_domain(v).is_none() || u16::from(lo) + value.bits > 128 {
            return false;
        }
        let bits = value.bits;
        let (bytes, shift) = (lo / 8, lo % 8);
        let (name, width) = match u16::from(shift) + bits {
            0..=32 => ("_mm_cvtsi128_si32", 32),
            33..=64 => ("_mm_cvtsi128_si64", 64),
            _ => return false,
        };
        let standard = is_standard(bits);
        if !standard && bits != 1 {
            return false;
        }
        // The intrinsics return signed integers: a shifted one is made
        // unsigned first, so that the shift brings in zeros.
        let parens = shift > 0 || !standard;
        if standard && (bits != width || shift > 0) {
            self.cast(line, id, &type_name(bits));
        }
        if parens {
            line.text.push('(');
        }
        if shift > 0 || bits == width {
            self.cast(line, id, &type_name(width));
        }
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        if bytes > 0 {
            self.token(
                line,
                "_mm_srli_si128",
                TokenKind::Intrinsic,
                value.origin,
                value.basis,
            );
            line.text.push('(');
            self.vector_operand(line, v, Domain::Si, TOP);
            let _ = write!(line.text, ", {bytes})");
        } else {
            self.vector_operand(line, v, Domain::Si, TOP);
        }
        line.text.push(')');
        if shift > 0 {
            line.text.push(' ');
            self.token(line, ">>", TokenKind::Operator, value.origin, value.basis);
            let _ = write!(line.text, " {shift}");
        }
        if parens {
            line.text.push(')');
        }
        if !standard {
            line.text.push(' ');
            self.token(line, "&", TokenKind::Operator, value.origin, value.basis);
            line.text.push_str(" 1");
        }
        true
    }
}

/// The vector of type `want` with the bits `constant`, by its lanes:
/// `_mm_set1_ps(0.5f)` where all are equal, `_mm_setr_pd(1.0, 2.0)` in
/// memory order otherwise. A lane that is a NaN, an infinity or a subnormal
/// number is a mask or an integer far more often than a number, and its
/// bits must survive: then the lanes are integers,
/// `_mm_castsi128_ps(_mm_set1_epi32(0x7fffffff))`.
pub(super) fn vector_constant(constant: u128, want: Domain) -> String {
    let lanes = |bits: u16| {
        (0..128 / bits)
            .map(|lane| (constant >> (lane * bits)) & ((1u128 << bits) - 1))
            .collect::<Vec<_>>()
    };
    let call = |set1: &str, setr: &str, texts: &[String]| {
        if texts.iter().all(|text| *text == texts[0]) {
            format!("{set1}({})", texts[0])
        } else {
            format!("{setr}({})", texts.join(", "))
        }
    };
    let float = match want {
        Domain::Ps => Some(32),
        Domain::Pd => Some(64),
        Domain::Si => None,
    };
    if let Some(bits) = float {
        let texts: Option<Vec<String>> = lanes(bits)
            .into_iter()
            .map(|lane| super::float::float_literal(lane, bits))
            .collect();
        if let Some(texts) = texts {
            let suffix = want.suffix();
            return call(
                &format!("_mm_set1_{suffix}"),
                &format!("_mm_setr_{suffix}"),
                &texts,
            );
        }
    }
    let hex = |lanes: Vec<u128>| -> Vec<String> {
        lanes
            .into_iter()
            .map(|lane| {
                if lane < 10 {
                    lane.to_string()
                } else {
                    format!("{lane:#x}")
                }
            })
            .collect()
    };
    let (words, halves) = (lanes(32), lanes(64));
    // `<immintrin.h>` has no `_mm_setr_epi64x`.
    let integers = if halves[0] == halves[1] && words[0] != words[1] {
        format!("_mm_set1_epi64x({})", hex(halves)[0])
    } else {
        call("_mm_set1_epi32", "_mm_setr_epi32", &hex(words))
    };
    if want == Domain::Si {
        integers
    } else {
        format!("_mm_castsi128_{}({integers})", want.suffix())
    }
}

/// Whether the low `bits` of `constant` are zero or a number of an ordinary
/// size as a `float` or a `double`.
pub(super) fn ordinary_number(constant: u128, bits: u16) -> bool {
    let size = if bits == 32 {
        f64::from(f32::from_bits(constant as u32)).abs()
    } else {
        f64::from_bits(constant as u64).abs()
    };
    size == 0.0 || (1e-9..1e18).contains(&size)
}

/// The vector with the bits `constant` that is only copied, so that no
/// instruction says what its lanes are: numbers where they are ordinary
/// ones in all lanes, `float` or `double` by which are written shorter
/// (`1.0` is `1.875f` in the upper half of its bits), integers otherwise.
/// The bits are the same whichever is taken.
pub(super) fn copied_constant(constant: u128) -> String {
    let digits = |bits: u16| {
        (0..128 / bits)
            .map(|lane| (constant >> (lane * bits)) & ((1u128 << bits) - 1))
            .filter(|&lane| lane != 0)
            .map(|lane| {
                ordinary_number(lane, bits)
                    .then(|| super::float::float_literal(lane, bits))
                    .flatten()
                    .map(|text| text.trim_end_matches('f').len())
            })
            .collect::<Option<Vec<_>>>()
            .and_then(|lengths| lengths.into_iter().max())
    };
    // The sign bits of two `double`s are no numbers of four `float`s.
    let signs = constant & !(1 << 127 | 1 << 63) == 0;
    let want = match (digits(32), digits(64)) {
        _ if signs => Domain::Pd,
        (Some(single), Some(double)) if double < single => Domain::Pd,
        (Some(_), _) => Domain::Ps,
        (None, Some(_)) => Domain::Pd,
        (None, None) => Domain::Si,
    };
    vector_constant(constant, want)
}

/// The vector type a move mask of lanes of `lane_bits` reads.
fn move_mask_domain(lane_bits: u16) -> Option<Domain> {
    match lane_bits {
        8 => Some(Domain::Si),
        32 => Some(Domain::Ps),
        64 => Some(Domain::Pd),
        _ => None,
    }
}

impl Printer<'_> {
    /// The values the shuffle `id` prints, one entry for each time it names
    /// one; `None` for a value that prints as no shuffle.
    pub(super) fn shuffle_reads(&self, id: ValueId) -> Option<Vec<ValueId>> {
        let lanes = self.vectors.shuffles.get(&id)?;
        let shuffle = shuffle_for(lanes, self.vector_domain(id)?)?;
        let numbers = shuffle.numbers.iter().flatten().map(|piece| match *piece {
            Piece::Value(id) | Piece::Lane(id, _) | Piece::Half(id, _) => id,
        });
        let operands = shuffle.operands.iter().copied().filter(|&id| id != ZERO);
        Some(numbers.chain(operands).collect())
    }

    /// How many times the text of `id` prints its operand: once for each lane
    /// where it is the sign bits of a value shown as an integer
    /// ([`Self::vector_move_mask`]).
    pub(super) fn mask_reads(&self, id: ValueId) -> usize {
        let Op::Intrinsic { name, args } = &self.function.value(id).op else {
            return 1;
        };
        match (self.function.intrinsics.get(*name as usize), args.as_ref()) {
            (
                Some(IntrinsicDef::Value {
                    op: ValueOp::MoveMask { lane_bits },
                }),
                [source],
            ) if self.floats
                && move_mask_domain(*lane_bits).is_some()
                && self.vector_domain(*source).is_none() =>
            {
                usize::from(128 / lane_bits)
            }
            _ => 1,
        }
    }

    /// The sign bits of the lanes of a vector as the intrinsic that
    /// gathers them: `(uint32_t)_mm_movemask_epi8(v)`, `_mm_movemask_ps`,
    /// `_mm_movemask_pd`. `false` for another value.
    pub(super) fn vector_move_mask(&mut self, line: &mut Line, id: ValueId) -> bool {
        if !self.floats {
            return false;
        }
        let function = self.function;
        let value = function.value(id);
        let Op::Intrinsic { name, args } = &value.op else {
            return false;
        };
        let Some(IntrinsicDef::Value {
            op: ValueOp::MoveMask { lane_bits },
        }) = function.intrinsics.get(*name as usize)
        else {
            return false;
        };
        let (Some(domain), [source]) = (move_mask_domain(*lane_bits), args.as_ref()) else {
            return false;
        };
        let text = match domain {
            Domain::Si => "_mm_movemask_epi8",
            Domain::Ps => "_mm_movemask_ps",
            Domain::Pd => "_mm_movemask_pd",
        };
        if self.vector_domain(*source).is_none() {
            // A value the text shows as an integer: its sign bits, one
            // shifted bit per lane.
            let lanes = 128 / lane_bits;
            let unsigned = type_name(value.bits);
            line.text.push('(');
            for lane in 0..lanes {
                if lane > 0 {
                    line.text.push_str(" | ");
                }
                line.text.push_str(&format!("(({unsigned})("));
                self.operand(line, *source, SHIFT);
                let bit = lane * lane_bits + lane_bits - 1;
                line.text.push_str(&format!(" >> {bit}) & 1)"));
                if lane > 0 {
                    line.text.push_str(&format!(" << {lane}"));
                }
            }
            line.text.push(')');
            return true;
        }
        self.cast(line, id, &type_name(value.bits));
        self.token(line, text, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        self.vector_operand(line, *source, domain, TOP);
        line.text.push(')');
        true
    }
}

/// One 32-bit lane of a 128-bit value a shuffle gathers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lane {
    Zero,
    /// Lane `.1` of the 128-bit value `.0`.
    Of(ValueId, u8),
    /// The 32-bit lane `.1` of the 32- or 64-bit value `.0`, which has `.2`
    /// of them and zeros above when it is moved into a vector.
    Low(ValueId, u8, u8),
}

/// How a text names the number in one lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Piece {
    /// A 32-bit value.
    Value(ValueId),
    /// A lane of a 128-bit variable.
    Lane(ValueId, u8),
    /// The low (`false`) or high half of a 64-bit value.
    Half(ValueId, bool),
}

/// The four lanes of a value, and how the expression names each.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Lanes {
    lanes: [Lane; 4],
    pieces: [Option<Piece>; 4],
}

impl Lanes {
    const ZERO: Self = Self {
        lanes: [Lane::Zero; 4],
        pieces: [None; 4],
    };

    fn new(lanes: [Lane; 4]) -> Self {
        Self {
            lanes,
            pieces: [None; 4],
        }
    }

    fn at(&self, index: usize) -> (Lane, Option<Piece>) {
        (self.lanes[index], self.pieces[index])
    }

    fn put(&mut self, index: usize, piece: (Lane, Option<Piece>)) {
        (self.lanes[index], self.pieces[index]) = piece;
    }
}

/// The four 32-bit lanes of the 128-bit value `id` when its expression
/// moves whole lanes (the shifts, ors, extracts, extensions and inserts the
/// lifter writes for SHUFPS, UNPCKLPS, MOVHLPS, PSHUFD and the like); a
/// value with a variable of its own, or computed otherwise, is a source
/// whose lanes are its own.
fn lanes_of(function: &Function, tree: &Tree, id: ValueId, depth: u8) -> Lanes {
    let whole = Lanes::new([
        Lane::Of(id, 0),
        Lane::Of(id, 1),
        Lane::Of(id, 2),
        Lane::Of(id, 3),
    ]);
    if depth > 12 {
        return whole;
    }
    let entry = matches!(function.value(id).op, Op::LiveIn(_));
    if depth > 0 && (entry || tree.var(id).is_some()) {
        // A variable, some lanes of which may be known zeros.
        let mut out = whole;
        for (lane, piece) in (0..).zip(&mut out.pieces) {
            *piece = Some(Piece::Lane(id, lane));
        }
        if let Some(own) = gathered(function, tree, id, depth + 4) {
            for index in 0..4 {
                if own.lanes[index] == Lane::Zero {
                    out.put(index, (Lane::Zero, None));
                }
            }
        }
        return out;
    }
    gathered(function, tree, id, depth).unwrap_or(whole)
}

/// [`lanes_of`] of an expression that moves lanes, `None` for a source.
fn gathered(function: &Function, tree: &Tree, id: ValueId, depth: u8) -> Option<Lanes> {
    let value = function.value(id);
    if value.bits != 128 || value.class != Class::Int {
        return None;
    }
    let constant = |id: ValueId| crate::decompile::address_constants::number(function, id);
    match value.op {
        Op::Const(constant) if constant == 0 => Some(Lanes::ZERO),
        Op::Bin(BinaryOp::Or, a, b) => {
            let a = lanes_of(function, tree, a, depth + 1);
            let b = lanes_of(function, tree, b, depth + 1);
            let mut out = Lanes::ZERO;
            for index in 0..4 {
                out.put(
                    index,
                    match (a.at(index), b.at(index)) {
                        ((Lane::Zero, _), piece) | (piece, (Lane::Zero, _)) => piece,
                        _ => return None,
                    },
                );
            }
            Some(out)
        }
        Op::Bin(op @ (BinaryOp::ShiftLeft | BinaryOp::ShiftRight), a, count) => {
            let count = constant(count)?;
            if count % 32 != 0 || count >= 128 {
                return None;
            }
            let by = (count / 32) as usize;
            let a = lanes_of(function, tree, a, depth + 1);
            let mut out = Lanes::ZERO;
            for index in 0..4_usize {
                let from = if op == BinaryOp::ShiftLeft {
                    index.checked_sub(by)
                } else {
                    Some(index + by).filter(|&from| from < 4)
                };
                if let Some(from) = from {
                    out.put(index, a.at(from));
                }
            }
            Some(out)
        }
        // A mask of whole lanes.
        Op::Bin(BinaryOp::And, a, mask) => {
            let mask = constant(mask)?;
            let mut out = lanes_of(function, tree, a, depth + 1);
            for index in 0..4 {
                match (mask >> (32 * index)) as u32 {
                    0 => out.put(index, (Lane::Zero, None)),
                    u32::MAX => {}
                    _ => return None,
                }
            }
            Some(out)
        }
        Op::Ext { signed: false, v } => {
            let mut out = Lanes::ZERO;
            for (index, piece) in narrow_lanes(function, tree, v, depth + 1)?
                .into_iter()
                .enumerate()
            {
                out.put(index, piece);
            }
            Some(out)
        }
        Op::Insert { lo, into, v } if lo % 32 == 0 => {
            let narrow = narrow_lanes(function, tree, v, depth + 1)?;
            let at = usize::from(lo / 32);
            if at + narrow.len() > 4 {
                return None;
            }
            let mut out = lanes_of(function, tree, into, depth + 1);
            for (index, piece) in narrow.into_iter().enumerate() {
                out.put(at + index, piece);
            }
            Some(out)
        }
        _ => None,
    }
}

/// The 32-bit lanes of a 32- or 64-bit value moved into a vector: lanes of
/// a wider value it extracts, or its own.
fn narrow_lanes(
    function: &Function,
    tree: &Tree,
    id: ValueId,
    depth: u8,
) -> Option<Vec<(Lane, Option<Piece>)>> {
    let value = function.value(id);
    let count = match value.bits {
        32 => 1,
        64 => 2,
        _ => return None,
    };
    if value.class != Class::Int {
        return None;
    }
    if tree.var(id).is_none()
        && depth <= 12
        && let Op::Extract { lo, v } = value.op
        && lo % 32 == 0
    {
        let at = usize::from(lo / 32);
        let mut lanes: Vec<(Lane, Option<Piece>)> = match function.value(v).bits {
            128 => {
                let lanes = lanes_of(function, tree, v, depth + 1);
                (0..4).map(|index| lanes.at(index)).collect()
            }
            64 => narrow_lanes(function, tree, v, depth + 1)?,
            _ => Vec::new(),
        };
        if at + count <= lanes.len() {
            lanes = lanes[at..at + count].to_vec();
            if let [(lane, piece)] = lanes.as_mut_slice()
                && *lane != Lane::Zero
            {
                match piece {
                    Some(Piece::Value(_)) => {}
                    _ => *piece = Some(Piece::Value(id)),
                }
            }
            return Some(lanes);
        }
    }
    if let Op::Ext { signed: false, v } = value.op
        && tree.var(id).is_none()
        && depth <= 12
        && function.value(v).bits == 32
    {
        let mut lanes = narrow_lanes(function, tree, v, depth + 1)?;
        lanes.push((Lane::Zero, None));
        return Some(lanes);
    }
    let half = |high| Some(Piece::Half(id, high));
    Some(match count {
        1 => vec![(Lane::Low(id, 0, 1), Some(Piece::Value(id)))],
        _ => vec![
            (Lane::Low(id, 0, 2), half(false)),
            (Lane::Low(id, 1, 2), half(true)),
        ],
    })
}

/// The values that print as shuffles: 128-bit expressions that move whole
/// lanes and that some SSE2 intrinsic computes, read as vectors (a value
/// only whose low lane is read keeps its lane expression), other than a
/// lane with zeros above it (`_mm_set_ss`).
fn shuffles(function: &Function, tree: &Tree) -> HashMap<ValueId, Lanes> {
    let count = function.values.len();
    // Whether something other than a low-lane extract reads each value,
    // something other than an extract, and an operation on vectors.
    let mut whole_read = vec![false; count];
    let mut vector_read = vec![false; count];
    let mut operand_read = vec![false; count];
    let mut wanted = Vec::new();
    for id in 0..count as ValueId {
        if skipped(tree, id) {
            continue;
        }
        let op = &function.value(id).op;
        let low_lane = matches!(op, Op::Extract { lo: 0, .. });
        let extract = matches!(op, Op::Extract { .. });
        demanded(function, id, &mut wanted);
        for (operand, _) in wanted.drain(..) {
            operand_read[operand as usize] = true;
        }
        let combined = matches!(
            op,
            Op::Bin(..) | Op::Ext { .. } | Op::Insert { .. } | Op::Phi { .. }
        ) && function.value(id).bits == 128;
        op.for_each_operand(|operand| {
            whole_read[operand as usize] |= !low_lane;
            vector_read[operand as usize] |= !extract;
            operand_read[operand as usize] |= combined;
        });
    }
    for block in &function.blocks {
        let mut read = |id: ValueId| {
            whole_read[id as usize] = true;
            vector_read[id as usize] = true;
        };
        block.term.for_each_operand(&mut read);
        if let Terminator::Return { values, .. } = &block.term {
            for &(_, value) in values.iter() {
                read(value);
            }
        }
    }
    let gathers = |id: ValueId| {
        function.value(id).bits == 128
            && matches!(
                function.value(id).op,
                Op::Bin(
                    BinaryOp::Or | BinaryOp::ShiftLeft | BinaryOp::ShiftRight,
                    ..
                ) | Op::Ext { .. }
                    | Op::Insert { .. }
            )
    };
    let mut found: HashMap<ValueId, Lanes> = (0..count as ValueId)
        .filter(|&id| whole_read[id as usize] && gathers(id) && !skipped(tree, id))
        .filter_map(|id| Some((id, gathered(function, tree, id, 0)?)))
        .collect();
    let scalars = scalar_entries(function, tree, &found);
    found.retain(|&id, lanes| {
        // A number put below the lanes of a register, as a scalar operation
        // leaves it, is a change of that number. One read from memory there
        // is `_mm_move_ss(v, _mm_set_ss(*p))`.
        if let Op::Insert { lo: 0, into, v } = function.value(id).op
            && matches!(lanes.lanes[3], Lane::Of(source, 3) if source == into)
            && !matches!(lanes.lanes[0], Lane::Of(..))
            && !(function.value(v).bits == 32
                && matches!(function.value(v).op, Op::Load { .. })
                && tree.var(v).is_none())
        {
            return false;
        }
        name_scalars(function, lanes, &scalars);
        // A lane with zeros above it is `_mm_set_ss` and the like, the low
        // half of a value with zeros above it `_mm_set_sd`.
        let low_half = matches!(lanes.lanes,
            [Lane::Of(a, 0), Lane::Of(b, 1), Lane::Zero, Lane::Zero]
            | [Lane::Low(a, 0, _), Lane::Low(b, 1, _), Lane::Zero, Lane::Zero] if a == b);
        if lanes.lanes[1..].iter().all(|lane| *lane == Lane::Zero) || low_half {
            return false;
        }
        // Numbers side by side that are only read back as integers stay an
        // integer, and so does a pair of them that no operation on vectors
        // reads.
        let read = match lanes.lanes {
            [_, _, Lane::Zero, Lane::Zero] => operand_read[id as usize],
            _ => vector_read[id as usize],
        };
        shuffle_for(lanes, Domain::Ps)
            .is_some_and(|shuffle| shuffle.takes == Takes::Vectors || read)
    });
    drop_nested(function, tree, &mut found);
    found
}

/// The entry values of XMM registers that the function reads only for their
/// low 32 or low 64 bits, with the value that reads them: a `float` or a
/// `double` argument, or a structure of two floats. One that `gathers` only
/// moves beside lanes of other vectors may be a vector as they are.
fn scalar_entries(
    function: &Function,
    tree: &Tree,
    gathers: &HashMap<ValueId, Lanes>,
) -> HashMap<ValueId, ValueId> {
    let entry = |id: ValueId| {
        matches!(function.value(id).op, Op::LiveIn(_))
            && function.value(id).bits == 128
            && tree.var(id).is_none()
    };
    // The reader of each, and how many low bits are read; 128 where another
    // operation takes the register.
    let mut readers: HashMap<ValueId, (Option<ValueId>, u16)> = HashMap::new();
    for id in (0..function.values.len() as ValueId).filter(|&id| !skipped(tree, id)) {
        let value = function.value(id);
        value.op.for_each_operand(|operand| {
            if !entry(operand) {
                return;
            }
            let (reader, read) = readers.entry(operand).or_insert((None, 0));
            let Op::Extract { lo, .. } = value.op else {
                *read = 128;
                return;
            };
            *read = (*read).max(u16::from(lo) + value.bits);
            if lo == 0 && matches!(value.bits, 32 | 64) {
                // The wider one, where there are two.
                let known = reader.map_or(0, |known| function.value(known).bits);
                if value.bits > known && tree.var(id).is_none() {
                    *reader = Some(id);
                }
            }
        });
    }
    for block in &function.blocks {
        let mut whole = |id: ValueId| {
            readers.insert(id, (None, 128));
        };
        block.term.for_each_operand(&mut whole);
        if let Terminator::Return { values, .. } = &block.term {
            values.iter().for_each(|&(_, value)| whole(value));
        }
    }
    // The gathers with a value of 32 or 64 bits among their lanes, or a
    // vector made by such a one.
    let mut numbers: HashSet<ValueId> = HashSet::new();
    loop {
        let before = numbers.len();
        for (&id, lanes) in gathers {
            if lanes.lanes.iter().any(|lane| match *lane {
                Lane::Zero => false,
                Lane::Low(..) => true,
                Lane::Of(source, _) => {
                    !vector_like(function, source)
                        && (numbers.contains(&source) || !gathers.contains_key(&source))
                }
            }) {
                numbers.insert(id);
            }
        }
        if numbers.len() == before {
            break;
        }
    }
    let beside: HashSet<ValueId> = (numbers.iter())
        .flat_map(|id| gathers[id].lanes)
        .filter_map(|lane| match lane {
            Lane::Of(source, _) => Some(source),
            _ => None,
        })
        .collect();
    readers
        .into_iter()
        .filter_map(|(entry, (reader, read))| {
            let reader = reader.filter(|&reader| read <= function.value(reader).bits)?;
            beside.contains(&entry).then_some((entry, reader))
        })
        .collect()
}

/// Name the lanes of the registers `scalars` as the number the function reads
/// there: the text then reads no more of the register than the code does
/// (`_mm_set_pd(y, *p)`, not `_mm_movelh_ps(_mm_set_sd(*p), y)`). A lane of
/// the constant 0 is a zero.
fn name_scalars(function: &Function, lanes: &mut Lanes, scalars: &HashMap<ValueId, ValueId>) {
    let old = lanes.lanes;
    for (index, lane) in old.into_iter().enumerate() {
        let named = match lane {
            Lane::Low(number, ..) if function.value(number).op == Op::Const(0u128.into()) => {
                (Lane::Zero, None)
            }
            Lane::Of(source, at) if scalars.contains_key(&source) => {
                let reader = scalars[&source];
                if function.value(reader).bits == 32 {
                    (Lane::Low(reader, 0, 1), Some(Piece::Value(reader)))
                } else {
                    let high = at == 1;
                    (Lane::Low(reader, at, 2), Some(Piece::Half(reader, high)))
                }
            }
            _ => continue,
        };
        lanes.put(index, named);
    }
}

/// Whether `id` is the low lane of a register as the function received it.
fn entry_lane(function: &Function, id: ValueId) -> bool {
    matches!(function.value(id).op, Op::Extract { lo: 0, v }
        if function.value(v).bits == 128 && matches!(function.value(v).op, Op::LiveIn(_)))
}

/// Whether the text leaves the value out.
fn skipped(tree: &Tree, id: ValueId) -> bool {
    tree.kind.get(id as usize) == Some(&Kind::Skip)
}

/// Takes out of `found` every shuffle inside a lane expression that is
/// no shuffle: it keeps the lane form, so that the expression stays one
/// type.
fn drop_nested(function: &Function, tree: &Tree, found: &mut HashMap<ValueId, Lanes>) {
    let count = function.values.len();
    let gather_op = |id: ValueId| {
        let value = function.value(id);
        value.bits > 0
            && matches!(
                value.op,
                Op::Bin(
                    BinaryOp::Or | BinaryOp::ShiftLeft | BinaryOp::ShiftRight,
                    ..
                ) | Op::Ext { .. }
                    | Op::Insert { .. }
            )
    };
    // Repeated: a shuffle that leaves lane form exposes its own operands.
    loop {
        let mut inside = Vec::new();
        for id in 0..count as ValueId {
            if !gather_op(id) || found.contains_key(&id) || skipped(tree, id) {
                continue;
            }
            function.value(id).op.for_each_operand(|operand| {
                if found.contains_key(&operand) && tree.var(operand).is_none() {
                    inside.push(operand);
                }
            });
        }
        if inside.is_empty() {
            break;
        }
        for id in inside {
            found.remove(&id);
        }
    }
}

/// Where a pick of a lane names zero: any lane of a zero vector.
const ZERO: ValueId = ValueId::MAX;

/// A shuffle of whole lanes, as the intrinsic that compiles to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Shuffle {
    /// The vector type the intrinsic takes and gives.
    pub(super) family: Domain,
    pub(super) name: &'static str,
    /// The vectors or halves it takes ([`ZERO`] for `_mm_setzero_*()` or 0).
    pub(super) operands: Vec<ValueId>,
    /// The numbers of the lanes, `None` for 0 ([`Takes::Lanes`]).
    pub(super) numbers: Vec<Option<Piece>>,
    /// The immediate: `_MM_SHUFFLE(...)` of four lane numbers,
    /// `_MM_SHUFFLE2(...)` of two, or a byte count (`.1 == 0`).
    pub(super) immediate: Option<(u8, usize)>,
    pub(super) takes: Takes,
}

/// What the operands of a [`Shuffle`] are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Takes {
    /// Vectors; one of 32 or 64 bits is moved into one, zeros above it.
    Vectors,
    /// The numbers of the four lanes, or one for all.
    Lanes,
    /// The two 64-bit halves, the high one first.
    Halves,
}

/// The intrinsic that moves lanes as `lanes` says: in the family of
/// `domain` where it has one, in the `ps` family otherwise; lane by lane
/// (`_mm_setr_*`) for the numbers of three vectors and for numbers beside
/// lanes of a vector. `None` where the expression names no number for such a
/// lane, and where nothing moves.
pub(super) fn shuffle_for(gathered: &Lanes, domain: Domain) -> Option<Shuffle> {
    let lanes = &gathered.lanes;
    let make = |family, name, operands: Vec<ValueId>, immediate| {
        Some(Shuffle {
            family,
            name,
            operands,
            numbers: Vec::new(),
            immediate,
            takes: Takes::Vectors,
        })
    };
    let set = |name, numbers| {
        Some(Shuffle {
            family: Domain::Si,
            name,
            operands: Vec::new(),
            numbers,
            immediate: None,
            takes: Takes::Lanes,
        })
    };
    // A broadcast of one 32-bit value.
    if let (Lane::Low(..), Some(x)) = gathered.at(0)
        && lanes.iter().all(|&lane| lane == lanes[0])
    {
        return set("_mm_set1_epi32", vec![Some(x)]);
    }
    let zeros = lanes.iter().filter(|lane| **lane == Lane::Zero).count();
    let whole = |low: Lane, high: Lane| match (low, high) {
        (Lane::Low(a, 0, 2), Lane::Low(b, 1, 2)) if a == b => Some(a),
        (Lane::Zero, Lane::Zero) => Some(ZERO),
        _ => None,
    };
    if zeros < 4
        && let (Some(low), Some(high)) = (whole(lanes[0], lanes[1]), whole(lanes[2], lanes[3]))
    {
        return Some(Shuffle {
            family: Domain::Si,
            name: "_mm_set_epi64x",
            operands: vec![high, low],
            numbers: Vec::new(),
            immediate: None,
            takes: Takes::Halves,
        });
    }
    // Lane by lane, where the expression names each lane.
    let by_lane = || {
        let mut numbers = Vec::with_capacity(4);
        for index in 0..4 {
            numbers.push(match gathered.at(index) {
                (Lane::Zero, _) => None,
                (_, piece) => Some(piece?),
            });
        }
        (zeros < 4).then(|| set("_mm_setr_epi32", numbers))?
    };
    // Single numbers beside each other.
    if lanes.iter().any(|lane| matches!(lane, Lane::Low(_, _, 1)))
        && lanes.iter().all(|lane| !matches!(lane, Lane::Of(..)))
    {
        return by_lane();
    }
    // Each lane's source and lane number; any number for zero.
    let mut picks = [(ZERO, None); 4];
    for (index, lane) in lanes.iter().enumerate() {
        picks[index] = match *lane {
            Lane::Of(source, at) | Lane::Low(source, at, _) => (source, Some(at)),
            Lane::Zero => (ZERO, None),
        };
    }
    // The first lane of a source from which all are zero.
    let above = |source: ValueId| {
        lanes
            .iter()
            .find_map(|lane| match *lane {
                Lane::Low(low, _, count) if low == source => Some(count),
                _ => None,
            })
            .unwrap_or(4)
    };
    let is = |pick: (ValueId, Option<u8>), source: ValueId, at: u8| {
        pick.0 == source && pick.1.is_none_or(|known| known == at)
            || pick.0 == ZERO && at >= above(source)
    };
    let at = |pick: (ValueId, Option<u8>)| pick.1.unwrap_or(0);
    let [p0, p1, p2, p3] = picks;
    if p0.0 == ZERO && p1.0 == ZERO && p2.0 == ZERO && p3.0 == ZERO {
        return None;
    }
    // The identity moves nothing.
    if (0..4).all(|index| is(picks[index], p0.0, index as u8)) {
        return None;
    }
    let ps_or = |family: Domain| {
        if family == Domain::Si {
            Domain::Si
        } else {
            Domain::Ps
        }
    };
    // Interleaves of the low or the high halves.
    for (high, half) in [(false, 0u8), (true, 2)] {
        let (x, y) = (p0.0, p1.0);
        if is(p0, x, half) && is(p1, y, half) && is(p2, x, half + 1) && is(p3, y, half + 1) {
            let name = match (domain, high) {
                (Domain::Si, false) => "_mm_unpacklo_epi32",
                (Domain::Si, true) => "_mm_unpackhi_epi32",
                (_, false) => "_mm_unpacklo_ps",
                (_, true) => "_mm_unpackhi_ps",
            };
            return make(ps_or(domain), name, vec![x, y], None);
        }
    }
    // Whole 64-bit halves: the half each result half takes, any for zero.
    let half = |first: (ValueId, Option<u8>), second: (ValueId, Option<u8>)| {
        if first.1 == Some(0) && second.0 == ZERO && above(first.0) == 1 {
            return Some((first.0, Some(0)));
        }
        if first.0 != second.0 {
            return None;
        }
        match (first.1, second.1) {
            (None, None) => Some((first.0, None)),
            (Some(low), _) if low % 2 == 0 && is(second, first.0, low + 1) => {
                Some((first.0, Some(low / 2)))
            }
            (None, Some(high)) if high % 2 == 1 => Some((first.0, Some(high / 2))),
            _ => None,
        }
    };
    if let (Some((x, i)), Some((y, j))) = (half(p0, p1), half(p2, p3)) {
        let (i, j) = match (i, j) {
            (Some(i), Some(j)) => (i, j),
            (Some(i), None) => (i, i),
            (None, Some(j)) => (j, j),
            (None, None) => (0, 0),
        };
        let pick = match (domain, i, j) {
            (Domain::Pd, ..) => Some((
                Domain::Pd,
                "_mm_shuffle_pd",
                vec![x, y],
                Some((i | (j << 1), 2)),
            )),
            (Domain::Si, 0, 0) => Some((Domain::Si, "_mm_unpacklo_epi64", vec![x, y], None)),
            (Domain::Si, 1, 1) => Some((Domain::Si, "_mm_unpackhi_epi64", vec![x, y], None)),
            (Domain::Ps, 0, 0) => Some((Domain::Ps, "_mm_movelh_ps", vec![x, y], None)),
            (Domain::Ps, 1, 1) => Some((Domain::Ps, "_mm_movehl_ps", vec![y, x], None)),
            _ => None,
        };
        if let Some((family, name, operands, immediate)) = pick {
            return make(family, name, operands, immediate);
        }
    }
    // A whole-vector shift by whole lanes, zeros shifted in (PSRLDQ,
    // PSLLDQ).
    for by in 1..4u8 {
        let source = p0.0.min(p3.0);
        let right = (0..4u8).all(|index| match index.checked_add(by).filter(|&at| at < 4) {
            Some(at) => picks[usize::from(index)] == (source, Some(at)),
            None => picks[usize::from(index)].0 == ZERO,
        });
        let left = (0..4u8).all(|index| match index.checked_sub(by) {
            Some(at) => picks[usize::from(index)] == (source, Some(at)),
            None => picks[usize::from(index)].0 == ZERO,
        });
        if source != ZERO && (right || left) {
            let name = if right {
                "_mm_srli_si128"
            } else {
                "_mm_slli_si128"
            };
            return Some(Shuffle {
                family: Domain::Si,
                name,
                operands: vec![source],
                numbers: Vec::new(),
                immediate: Some((by * 4, 0)),
                takes: Takes::Vectors,
            });
        }
    }
    // MOVSS between registers: the low lane of one, the others of another.
    if p0.0 != p1.0
        && p0.0 != ZERO
        && is(p0, p0.0, 0)
        && is(p1, p1.0, 1)
        && is(p2, p1.0, 2)
        && is(p3, p1.0, 3)
    {
        return make(Domain::Ps, "_mm_move_ss", vec![p1.0, p0.0], None);
    }
    let immediate = at(p0) | (at(p1) << 2) | (at(p2) << 4) | (at(p3) << 6);
    // One source: PSHUFD, or SHUFPS of a register with itself.
    if p0.0 != ZERO && [p1.0, p2.0, p3.0].iter().all(|&source| source == p0.0) {
        return match domain {
            Domain::Si => make(
                Domain::Si,
                "_mm_shuffle_epi32",
                vec![p0.0],
                Some((immediate, 4)),
            ),
            _ => make(
                Domain::Ps,
                "_mm_shuffle_ps",
                vec![p0.0, p0.0],
                Some((immediate, 4)),
            ),
        };
    }
    // SHUFPS: the low half from one register, the high half from another.
    if p0.0 == p1.0 && p2.0 == p3.0 {
        return make(
            Domain::Ps,
            "_mm_shuffle_ps",
            vec![p0.0, p2.0],
            Some((immediate, 4)),
        );
    }
    by_lane()
}

impl Printer<'_> {
    /// A value that moves whole lanes, as the shuffle intrinsic of its
    /// vector type (`_mm_shuffle_ps(a, b, _MM_SHUFFLE(1, 0, 3, 2))`,
    /// `_mm_unpacklo_ps`, `_mm_movehl_ps`, `_mm_set1_epi32`, ...), through a
    /// cast where its type has none. `false` for another value.
    pub(super) fn vector_shuffle(&mut self, line: &mut Line, id: ValueId, domain: Domain) -> bool {
        let outer = self.fold_read.is_none();
        self.fold_read.get_or_insert_default();
        let shown = self.show_shuffle(line, id, domain);
        if outer {
            self.fold_read = None;
        }
        shown
    }

    /// [`Self::vector_shuffle`], beside the calls printed for its operands.
    fn show_shuffle(&mut self, line: &mut Line, id: ValueId, domain: Domain) -> bool {
        let Some(lanes) = self.vectors.shuffles.get(&id).copied() else {
            return false;
        };
        let Some(mut shuffle) = shuffle_for(&lanes, domain) else {
            return false;
        };
        // What `float` operations read from memory is a `float`.
        let floats = self.vectors.floats.get(&id).copied();
        let read = |id: ValueId, domain: Domain| floats == Some(domain) && self.loaded_lane(id);
        // What an XMM register arrives with is a `float` in a vector of them.
        let arrives = |id: ValueId| {
            domain == Domain::Ps
                && self.bits(id) == 128
                && matches!(self.function.value(id).op, Op::LiveIn(_))
        };
        // Numbers set side by side: `_mm_set1_ps(f)`, `_mm_setr_ps(a, b, c,
        // d)`, `_mm_set_pd(high, low)`.
        let numbers = match shuffle.takes {
            Takes::Vectors => None,
            Takes::Lanes => shuffle
                .numbers
                .iter()
                .flatten()
                .any(|&piece| match piece {
                    Piece::Value(id) => {
                        self.float_bits(id) == Some(32)
                            || read(id, Domain::Ps)
                            || matches!(self.function.value(id).op,
                                Op::Extract { lo: 0, v } if arrives(v))
                    }
                    Piece::Lane(id, _) => {
                        self.float_bits(id) == Some(32)
                            || self.vector_domain(id) == Some(Domain::Ps)
                            || arrives(id)
                    }
                    Piece::Half(..) => false,
                })
                .then_some(32),
            Takes::Halves => shuffle
                .operands
                .iter()
                .any(|&id| {
                    id != ZERO
                        && (self.float_bits(id) == Some(64)
                            || read(id, Domain::Pd)
                            || self.tree.var(id).is_none() && entry_lane(self.function, id))
                })
                .then_some(64),
        };
        if numbers.is_some() {
            (shuffle.family, shuffle.name) = match shuffle.name {
                "_mm_set1_epi32" => (Domain::Ps, "_mm_set1_ps"),
                "_mm_setr_epi32" => (Domain::Ps, "_mm_setr_ps"),
                _ => (Domain::Pd, "_mm_set_pd"),
            };
        }
        let function = self.function;
        let value = function.value(id);
        let cast = shuffle.family != domain;
        if cast {
            let text = format!("_mm_cast{}_{}", shuffle.family.suffix(), domain.suffix());
            self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
        }
        // The expression's own operations are the intrinsic's.
        self.cite_gather(line, id, 0);
        self.token(
            line,
            shuffle.name,
            TokenKind::Intrinsic,
            value.origin,
            value.basis,
        );
        line.text.push('(');
        for (index, &piece) in shuffle.numbers.iter().enumerate() {
            if index > 0 {
                line.text.push_str(", ");
            }
            self.lane_number(line, piece, numbers.is_some(), domain);
        }
        for (index, &operand) in shuffle.operands.iter().enumerate() {
            if index > 0 {
                line.text.push_str(", ");
            }
            if shuffle.takes == Takes::Halves {
                match (operand, numbers) {
                    (ZERO, Some(_)) => line.text.push_str("0.0"),
                    (ZERO, None) => line.text.push('0'),
                    (_, Some(bits)) => self.lane_operand(line, operand, bits, TERNARY + 1),
                    _ => self.integer_half(line, operand, TERNARY + 1),
                }
            } else if operand == ZERO {
                let text = format!("_mm_setzero_{}()", shuffle.family.suffix());
                self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
            } else if self.bits(operand) < 128 {
                self.moved_in(
                    line,
                    operand,
                    shuffle.family,
                    floats == Some(shuffle.family),
                );
            } else {
                self.vector_operand(line, operand, shuffle.family, TERNARY + 1);
            }
        }
        if let Some((immediate, lanes)) = shuffle.immediate {
            if lanes == 0 {
                // A byte count.
                let _ = write!(line.text, ", {immediate}");
            } else if lanes == 4 {
                let _ = write!(
                    line.text,
                    ", _MM_SHUFFLE({}, {}, {}, {})",
                    immediate >> 6,
                    (immediate >> 4) & 3,
                    (immediate >> 2) & 3,
                    immediate & 3
                );
            } else {
                let _ = write!(
                    line.text,
                    ", _MM_SHUFFLE2({}, {})",
                    (immediate >> 1) & 1,
                    immediate & 1
                );
            }
        }
        line.text.push(')');
        if cast {
            line.text.push(')');
        }
        true
    }

    /// The number of one lane of a `_mm_setr_*` or `_mm_set1_*`: a `float`
    /// where `number` says so, 32 bits otherwise. `domain` is the type the
    /// vector is read as.
    fn lane_number(&mut self, line: &mut Line, piece: Option<Piece>, number: bool, domain: Domain) {
        let Some(piece) = piece else {
            line.text.push_str(if number { "0.0f" } else { "0" });
            return;
        };
        match piece {
            Piece::Value(id) if number => self.lane_operand(line, id, 32, TERNARY + 1),
            Piece::Value(id) if domain == Domain::Ps => {
                // Lanes of a `__m128`: numbers, if a variable holds them.
                let mark = self.lane_read_as(id, lanes::LaneRead::Lane(32));
                self.operand(line, id, TERNARY + 1);
                self.lane_read_done(mark);
            }
            Piece::Value(id) => self.operand(line, id, TERNARY + 1),
            Piece::Lane(id, 0) if number => self.low_lane(line, id, 32, TERNARY + 1),
            Piece::Lane(id, lane) => {
                let value = self.function.value(id);
                if number {
                    self.vector_operand(line, id, Domain::Ps, PRIMARY);
                    let _ = write!(line.text, "[{lane}]");
                    return;
                }
                self.cast(line, id, "uint32_t");
                if lane == 0 && self.vector_domain(id).is_some() {
                    self.token(
                        line,
                        "_mm_cvtsi128_si32",
                        TokenKind::Intrinsic,
                        value.origin,
                        value.basis,
                    );
                    line.text.push('(');
                    self.vector_operand(line, id, Domain::Si, TOP);
                    line.text.push(')');
                } else if lane == 0 {
                    self.integer_operand(line, id, UNARY);
                } else {
                    line.text.push('(');
                    self.integer_operand(line, id, SHIFT);
                    let _ = write!(line.text, " >> {})", 32 * u16::from(lane));
                }
            }
            Piece::Half(id, high) => {
                let value = self.function.value(id);
                if number {
                    self.token(
                        line,
                        "__float_from_bits",
                        TokenKind::Intrinsic,
                        value.origin,
                        value.basis,
                    );
                    line.text.push('(');
                }
                self.cast(line, id, "uint32_t");
                if high {
                    line.text.push('(');
                    self.integer_half(line, id, SHIFT);
                    line.text.push_str(" >> 32)");
                } else {
                    self.integer_half(line, id, UNARY);
                }
                if number {
                    line.text.push(')');
                }
            }
        }
    }

    /// Whether `id` is a load printed in place.
    fn loaded_lane(&self, id: ValueId) -> bool {
        self.tree.var(id).is_none() && matches!(self.function.value(id).op, Op::Load { .. })
    }

    /// The value `id` where an integer is wanted: a string the text declares
    /// `const char *` is converted to one.
    fn integer_half(&mut self, line: &mut Line, id: ValueId, min: u8) {
        if self.declared_string(id) {
            self.cast(line, id, "uint64_t");
            self.operand(line, id, UNARY);
        } else {
            self.operand(line, id, min);
        }
    }

    /// The 32- or 64-bit value `id` moved into a vector of `domain`, zeros
    /// above it.
    fn moved_in(&mut self, line: &mut Line, id: ValueId, domain: Domain, floats: bool) {
        let value = self.function.value(id);
        let bits = self.bits(id);
        let entry = self.tree.var(id).is_none() && entry_lane(self.function, id);
        let number = entry
            || Domain::of_float(bits) == Some(domain)
                && (self.float_bits(id) == Some(bits) || floats && self.loaded_lane(id));
        let (name, own) = match (number, bits) {
            (true, 32) => ("_mm_set_ss", Domain::Ps),
            (true, _) => ("_mm_set_sd", Domain::Pd),
            (false, 32) => ("_mm_cvtsi32_si128", Domain::Si),
            (false, _) => ("_mm_cvtsi64_si128", Domain::Si),
        };
        let cast = own != domain;
        if cast {
            let text = format!("_mm_cast{}_{}", own.suffix(), domain.suffix());
            self.token(line, &text, TokenKind::Intrinsic, value.origin, value.basis);
            line.text.push('(');
        }
        self.token(line, name, TokenKind::Intrinsic, value.origin, value.basis);
        line.text.push('(');
        if number {
            self.lane_operand(line, id, bits, TOP);
        } else {
            self.integer_half(line, id, TOP);
        }
        line.text.push_str(if cast { "))" } else { ")" });
    }

    /// Cite the operations of a lane-moving expression the shuffle stands
    /// for (not its sources).
    pub(super) fn cite_gather(&mut self, line: &mut Line, id: ValueId, depth: u8) {
        let function = self.function;
        if (depth > 0 && self.tree.var(id).is_some()) || depth > 12 {
            return;
        }
        let value = function.value(id);
        match value.op {
            Op::Const(_) => self.cite(line, id),
            Op::Bin(
                BinaryOp::And | BinaryOp::Or | BinaryOp::ShiftLeft | BinaryOp::ShiftRight,
                a,
                b,
            ) if value.bits == 128 => {
                self.cite(line, id);
                self.cite_gather(line, a, depth + 1);
                self.cite_gather(line, b, depth + 1);
            }
            Op::Ext { v, .. } if matches!(value.bits, 64 | 128) => {
                self.cite(line, id);
                self.cite_gather(line, v, depth + 1);
            }
            Op::Insert { into, v, .. } if value.bits == 128 => {
                self.cite(line, id);
                self.cite_gather(line, into, depth + 1);
                self.cite_gather(line, v, depth + 1);
            }
            Op::Extract { v, .. } if matches!(value.bits, 32 | 64) => {
                self.cite(line, id);
                self.cite_gather(line, v, depth + 1);
            }
            _ => {}
        }
    }
}

/// The value whose low lane of `bits` the lane-moving expression `id` has
/// as its low lane, where it moves that lane there unchanged.
pub(super) fn low_lane_source(
    function: &Function,
    tree: &Tree,
    id: ValueId,
    bits: u16,
) -> Option<ValueId> {
    let lanes = gathered(function, tree, id, 0)?;
    match (bits, lanes.lanes) {
        (32, [Lane::Of(source, 0), ..]) if source != id => Some(source),
        (64, [Lane::Of(source, 0), Lane::Of(other, 1), ..]) if source == other && source != id => {
            Some(source)
        }
        _ => None,
    }
}

/// The 32-bit value the lane-moving expression `id` has as its low lane.
pub(super) fn low_lane_piece(function: &Function, tree: &Tree, id: ValueId) -> Option<ValueId> {
    match gathered(function, tree, id, 0)?.at(0) {
        (_, Some(Piece::Value(piece))) if piece != id => Some(piece),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::integer_intrinsic;
    use crate::ir::PackedBinaryOp;

    /// The bits of a constant that is only copied, by the numbers they are.
    #[test]
    fn a_copied_constant_shows_ordinary_numbers() {
        let singles = |lanes: [f32; 4]| {
            (0..4).fold(0, |all, lane| {
                all | u128::from(lanes[lane].to_bits()) << (32 * lane)
            })
        };
        let doubles =
            |low: f64, high: f64| u128::from(low.to_bits()) | u128::from(high.to_bits()) << 64;
        for (constant, text) in [
            (
                singles([0.0, 0.0, 1.0, 0.0]),
                "_mm_setr_ps(0.0f, 0.0f, 1.0f, 0.0f)",
            ),
            (
                singles([0.0, 1.0, 0.0, 0.0]),
                "_mm_setr_ps(0.0f, 1.0f, 0.0f, 0.0f)",
            ),
            (singles([0.5; 4]), "_mm_set1_ps(0.5f)"),
            (
                singles([-0.0, 1.0, 0.0, 0.0]),
                "_mm_setr_ps(-0.0f, 1.0f, 0.0f, 0.0f)",
            ),
            (doubles(1.0, 0.0), "_mm_setr_pd(1.0, 0.0)"),
            (doubles(0.1, 0.1), "_mm_set1_pd(0.1)"),
            (doubles(-0.0, -0.0), "_mm_set1_pd(-0.0)"),
            (singles([-0.0; 4]), "_mm_set1_ps(-0.0f)"),
            (
                0x0000_0004_0000_0003_0000_0002_0000_0001,
                "_mm_setr_epi32(1, 2, 3, 4)",
            ),
            (singles([f32::NAN; 4]), "_mm_set1_epi32(0x7fc00000)"),
        ] {
            assert_eq!(super::copied_constant(constant), text);
        }
    }

    #[test]
    fn the_sse4_integer_operations_have_their_intrinsics() {
        for (op, lane_bits, name) in [
            (PackedBinaryOp::ShuffleBytes, 8, "_mm_shuffle_epi8"),
            (PackedBinaryOp::CompareEqual, 64, "_mm_cmpeq_epi64"),
            (PackedBinaryOp::CompareGreater, 64, "_mm_cmpgt_epi64"),
            (PackedBinaryOp::MinimumSigned, 8, "_mm_min_epi8"),
            (PackedBinaryOp::MaximumUnsigned, 16, "_mm_max_epu16"),
            (PackedBinaryOp::MinimumSigned, 32, "_mm_min_epi32"),
            (PackedBinaryOp::MaximumUnsigned, 32, "_mm_max_epu32"),
            (PackedBinaryOp::ShiftLeftByCount, 64, "_mm_sll_epi64"),
            (PackedBinaryOp::ShiftRightByCount, 32, "_mm_srl_epi32"),
            (
                PackedBinaryOp::ShiftRightArithmeticByCount,
                16,
                "_mm_sra_epi16",
            ),
            (PackedBinaryOp::SignExtendFrom8, 16, "_mm_cvtepi8_epi16"),
            (PackedBinaryOp::ZeroExtendFrom8, 64, "_mm_cvtepu8_epi64"),
            (PackedBinaryOp::SignExtendFrom16, 32, "_mm_cvtepi16_epi32"),
            (PackedBinaryOp::ZeroExtendFrom16, 64, "_mm_cvtepu16_epi64"),
            (PackedBinaryOp::SignExtendFrom32, 64, "_mm_cvtepi32_epi64"),
            (PackedBinaryOp::ZeroExtendFrom32, 64, "_mm_cvtepu32_epi64"),
        ] {
            assert_eq!(integer_intrinsic(op, lane_bits).as_deref(), Some(name));
        }
        assert_eq!(integer_intrinsic(PackedBinaryOp::ShuffleBytes, 16), None);
        assert_eq!(
            integer_intrinsic(PackedBinaryOp::SignExtendFrom32, 32),
            None
        );
        assert_eq!(
            integer_intrinsic(PackedBinaryOp::ZeroExtendFrom16, 16),
            None
        );
    }
}
