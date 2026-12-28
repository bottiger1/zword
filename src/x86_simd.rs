//! Legacy SSE operations on the low 128 bits of XMM registers.
//! Memory effects describe successful accesses, including for aligned forms.

use iced_x86::{Code, EncodingKind, Instruction, OpKind, Register};

use super::{
    BinaryOp, Effect, LiftStatus, Location, PackedBinaryOp, RegisterSlice, Value, X86FloatOp,
    binary, effective_address_with_absolute, read, register_slice, zero_extends,
};

const XMM_BITS: u8 = 128;

pub(super) fn lift(instruction: &Instruction) -> Option<(LiftStatus, Vec<Effect>)> {
    use Code::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }

    let effect = match instruction.code() {
        Movups_xmm_xmmm128 | Movups_xmmm128_xmm | Movupd_xmm_xmmm128 | Movupd_xmmm128_xmm
        | Movaps_xmm_xmmm128 | Movaps_xmmm128_xmm | Movapd_xmm_xmmm128 | Movapd_xmmm128_xmm
        | Movdqu_xmm_xmmm128 | Movdqu_xmmm128_xmm | Movdqa_xmm_xmmm128 | Movdqa_xmmm128_xmm => {
            write(
                operand(instruction, 0, XMM_BITS)?,
                read(operand(instruction, 1, XMM_BITS)?),
                false,
            )
        }
        Xorps_xmm_xmmm128 | Xorpd_xmm_xmmm128 | Pxor_xmm_xmmm128 => {
            packed_logic(instruction, BinaryOp::Xor)?
        }
        Andps_xmm_xmmm128 | Andpd_xmm_xmmm128 | Pand_xmm_xmmm128 => {
            packed_logic(instruction, BinaryOp::And)?
        }
        Orps_xmm_xmmm128 | Orpd_xmm_xmmm128 | Por_xmm_xmmm128 => {
            packed_logic(instruction, BinaryOp::Or)?
        }
        Movd_xmm_rm32 | Movd_rm32_xmm => scalar_move(instruction, 32, true)?,
        Movq_xmm_rm64 | Movq_rm64_xmm | Movq_xmm_xmmm64 | Movq_xmmm64_xmm => {
            scalar_move(instruction, 64, true)?
        }
        Movss_xmm_xmmm32 | Movss_xmmm32_xmm => scalar_move(instruction, 32, false)?,
        Movsd_xmm_xmmm64 | Movsd_xmmm64_xmm => scalar_move(instruction, 64, false)?,
        _ => return None,
    };
    Some((LiftStatus::Exact, vec![effect]))
}

pub(super) fn lift_integer_arithmetic(
    instruction: &Instruction,
) -> Option<(LiftStatus, Vec<Effect>)> {
    use Code::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let (op, lane_bits) = match instruction.code() {
        Paddb_xmm_xmmm128 => (PackedBinaryOp::Add, 8),
        Paddw_xmm_xmmm128 => (PackedBinaryOp::Add, 16),
        Paddd_xmm_xmmm128 => (PackedBinaryOp::Add, 32),
        Paddq_xmm_xmmm128 => (PackedBinaryOp::Add, 64),
        Psubb_xmm_xmmm128 => (PackedBinaryOp::Subtract, 8),
        Psubw_xmm_xmmm128 => (PackedBinaryOp::Subtract, 16),
        Psubd_xmm_xmmm128 => (PackedBinaryOp::Subtract, 32),
        Psubq_xmm_xmmm128 => (PackedBinaryOp::Subtract, 64),
        Pmullw_xmm_xmmm128 => (PackedBinaryOp::Multiply, 16),
        Pmulld_xmm_xmmm128 => (PackedBinaryOp::Multiply, 32),
        _ => return None,
    };
    let destination = operand(instruction, 0, XMM_BITS)?;
    let source = operand(instruction, 1, XMM_BITS)?;
    let value = Value::PackedBinary {
        op,
        left: Box::new(read(destination.clone())),
        right: Box::new(read(source)),
        bits: XMM_BITS.into(),
        lane_bits,
    };
    Some((LiftStatus::Exact, vec![write(destination, value, false)]))
}

/// The legacy SSE2 packed integer instructions of IR schema 62: compares,
/// packs, saturating sums and differences, minimum, maximum, average, high
/// products, PMULUDQ, PMADDWD and PSADBW, each a [`Value::PackedBinary`] of
/// the destination register and the source written to the destination.
pub(super) fn lift_packed_integer(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let (op, lane_bits) = match instruction.code() {
        Pcmpeqb_xmm_xmmm128 => (PackedBinaryOp::CompareEqual, 8),
        Pcmpeqw_xmm_xmmm128 => (PackedBinaryOp::CompareEqual, 16),
        Pcmpeqd_xmm_xmmm128 => (PackedBinaryOp::CompareEqual, 32),
        Pcmpgtb_xmm_xmmm128 => (PackedBinaryOp::CompareGreater, 8),
        Pcmpgtw_xmm_xmmm128 => (PackedBinaryOp::CompareGreater, 16),
        Pcmpgtd_xmm_xmmm128 => (PackedBinaryOp::CompareGreater, 32),
        Packsswb_xmm_xmmm128 => (PackedBinaryOp::PackSigned, 16),
        Packssdw_xmm_xmmm128 => (PackedBinaryOp::PackSigned, 32),
        Packuswb_xmm_xmmm128 => (PackedBinaryOp::PackUnsigned, 16),
        Paddsb_xmm_xmmm128 => (PackedBinaryOp::SignedSaturatingAdd, 8),
        Paddsw_xmm_xmmm128 => (PackedBinaryOp::SignedSaturatingAdd, 16),
        Psubsb_xmm_xmmm128 => (PackedBinaryOp::SignedSaturatingSubtract, 8),
        Psubsw_xmm_xmmm128 => (PackedBinaryOp::SignedSaturatingSubtract, 16),
        Paddusb_xmm_xmmm128 => (PackedBinaryOp::UnsignedSaturatingAdd, 8),
        Paddusw_xmm_xmmm128 => (PackedBinaryOp::UnsignedSaturatingAdd, 16),
        Psubusb_xmm_xmmm128 => (PackedBinaryOp::UnsignedSaturatingSubtract, 8),
        Psubusw_xmm_xmmm128 => (PackedBinaryOp::UnsignedSaturatingSubtract, 16),
        Pminsw_xmm_xmmm128 => (PackedBinaryOp::MinimumSigned, 16),
        Pmaxsw_xmm_xmmm128 => (PackedBinaryOp::MaximumSigned, 16),
        Pminub_xmm_xmmm128 => (PackedBinaryOp::MinimumUnsigned, 8),
        Pmaxub_xmm_xmmm128 => (PackedBinaryOp::MaximumUnsigned, 8),
        Pavgb_xmm_xmmm128 => (PackedBinaryOp::AverageUnsigned, 8),
        Pavgw_xmm_xmmm128 => (PackedBinaryOp::AverageUnsigned, 16),
        Pmulhw_xmm_xmmm128 => (PackedBinaryOp::MultiplyHigh, 16),
        Pmulhuw_xmm_xmmm128 => (PackedBinaryOp::MultiplyHighUnsigned, 16),
        Pmuludq_xmm_xmmm128 => (PackedBinaryOp::MultiplyEvenUnsigned, 64),
        Pmaddwd_xmm_xmmm128 => (PackedBinaryOp::MultiplyAddPairs, 16),
        Psadbw_xmm_xmmm128 => (PackedBinaryOp::SumAbsoluteDifferences, 8),
        _ => return None,
    };
    let destination = operand(instruction, 0, XMM_BITS)?;
    let source = operand(instruction, 1, XMM_BITS)?;
    let value = Value::PackedBinary {
        op,
        left: Box::new(read(destination.clone())),
        right: Box::new(read(source)),
        bits: XMM_BITS.into(),
        lane_bits,
    };
    Some(vec![write(destination, value, false)])
}

/// The legacy SSSE3 PSHUFB, the SSE4.1 PCMPEQQ, PMINSB, PMAXSB, PMINUW,
/// PMAXUW, PMINSD, PMAXSD, PMINUD and PMAXUD, and the SSE4.2 PCMPGTQ of IR
/// schema 65, each a [`Value::PackedBinary`] of the destination register
/// and the source written to the destination.
pub(super) fn lift_sse4_integer(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let (op, lane_bits) = match instruction.code() {
        Pshufb_xmm_xmmm128 => (PackedBinaryOp::ShuffleBytes, 8),
        Pcmpeqq_xmm_xmmm128 => (PackedBinaryOp::CompareEqual, 64),
        Pcmpgtq_xmm_xmmm128 => (PackedBinaryOp::CompareGreater, 64),
        Pminsb_xmm_xmmm128 => (PackedBinaryOp::MinimumSigned, 8),
        Pmaxsb_xmm_xmmm128 => (PackedBinaryOp::MaximumSigned, 8),
        Pminuw_xmm_xmmm128 => (PackedBinaryOp::MinimumUnsigned, 16),
        Pmaxuw_xmm_xmmm128 => (PackedBinaryOp::MaximumUnsigned, 16),
        Pminsd_xmm_xmmm128 => (PackedBinaryOp::MinimumSigned, 32),
        Pmaxsd_xmm_xmmm128 => (PackedBinaryOp::MaximumSigned, 32),
        Pminud_xmm_xmmm128 => (PackedBinaryOp::MinimumUnsigned, 32),
        Pmaxud_xmm_xmmm128 => (PackedBinaryOp::MaximumUnsigned, 32),
        _ => return None,
    };
    let destination = operand(instruction, 0, XMM_BITS)?;
    let source = operand(instruction, 1, XMM_BITS)?;
    let value = Value::PackedBinary {
        op,
        left: Box::new(read(destination.clone())),
        right: Box::new(read(source)),
        bits: XMM_BITS.into(),
        lane_bits,
    };
    Some(vec![write(destination, value, false)])
}

/// Legacy SSE scalar floating-point arithmetic, comparisons and
/// conversions (IR schema 33): one [`Effect::X86Float`].
pub(super) fn lift_float(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    use X86FloatOp::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let (op, bits, integer_bits) = match instruction.code() {
        Addss_xmm_xmmm32 => (Add, 32, None),
        Addsd_xmm_xmmm64 => (Add, 64, None),
        Subss_xmm_xmmm32 => (Subtract, 32, None),
        Subsd_xmm_xmmm64 => (Subtract, 64, None),
        Mulss_xmm_xmmm32 => (Multiply, 32, None),
        Mulsd_xmm_xmmm64 => (Multiply, 64, None),
        Divss_xmm_xmmm32 => (Divide, 32, None),
        Divsd_xmm_xmmm64 => (Divide, 64, None),
        Minss_xmm_xmmm32 => (Minimum, 32, None),
        Minsd_xmm_xmmm64 => (Minimum, 64, None),
        Maxss_xmm_xmmm32 => (Maximum, 32, None),
        Maxsd_xmm_xmmm64 => (Maximum, 64, None),
        Sqrtss_xmm_xmmm32 => (SquareRoot, 32, None),
        Sqrtsd_xmm_xmmm64 => (SquareRoot, 64, None),
        Comiss_xmm_xmmm32 => (CompareOrdered, 32, None),
        Comisd_xmm_xmmm64 => (CompareOrdered, 64, None),
        Ucomiss_xmm_xmmm32 => (CompareUnordered, 32, None),
        Ucomisd_xmm_xmmm64 => (CompareUnordered, 64, None),
        Cvtsi2ss_xmm_rm32 => (FromSigned, 32, Some(32)),
        Cvtsi2ss_xmm_rm64 => (FromSigned, 32, Some(64)),
        Cvtsi2sd_xmm_rm32 => (FromSigned, 64, Some(32)),
        Cvtsi2sd_xmm_rm64 => (FromSigned, 64, Some(64)),
        Cvtss2sd_xmm_xmmm32 => (Widen, 64, None),
        Cvtsd2ss_xmm_xmmm64 => (Narrow, 32, None),
        Cvtss2si_r32_xmmm32 => (ToSigned, 32, Some(32)),
        Cvtss2si_r64_xmmm32 => (ToSigned, 32, Some(64)),
        Cvtsd2si_r32_xmmm64 => (ToSigned, 64, Some(32)),
        Cvtsd2si_r64_xmmm64 => (ToSigned, 64, Some(64)),
        Cvttss2si_r32_xmmm32 => (ToSignedTruncate, 32, Some(32)),
        Cvttss2si_r64_xmmm32 => (ToSignedTruncate, 32, Some(64)),
        Cvttsd2si_r32_xmmm64 => (ToSignedTruncate, 64, Some(32)),
        Cvttsd2si_r64_xmmm64 => (ToSignedTruncate, 64, Some(64)),
        _ => return None,
    };
    if instruction.op_count() != 2 || instruction.op0_kind() != OpKind::Register {
        return None;
    }
    let destination = instruction.op0_register();
    let register = if op.to_integer() {
        let width = u8::try_from(integer_bits?).ok()?;
        register_slice(destination).filter(|slice| slice.bits == width && slice.low_bit == 0)?
    } else {
        if !destination.is_xmm() || destination.number() >= 16 {
            return None;
        }
        xmm(destination, XMM_BITS)
    };
    let source_bits = u8::try_from(op.source_bits(bits, integer_bits)?).ok()?;
    let source = operand(instruction, 1, source_bits)?;
    Some(vec![Effect::X86Float {
        op,
        bits,
        integer_bits,
        register,
        source: read(source),
        first: None,
    }])
}

/// The SSE4.1 ROUNDSS and ROUNDSD (IR schema 66): one [`Effect::X86Float`]
/// of [`X86FloatOp::RoundToIntegral`] that keeps the destination's upper
/// lanes, with the immediate in the operation. Bits 7:4 of the immediate
/// are reserved; a form that sets them stays opaque.
pub(super) fn lift_round(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let bits = match instruction.code() {
        Roundss_xmm_xmmm32_imm8 => 32,
        Roundsd_xmm_xmmm64_imm8 => 64,
        _ => return None,
    };
    if instruction.op_count() != 3
        || instruction.op0_kind() != OpKind::Register
        || instruction.op2_kind() != OpKind::Immediate8
    {
        return None;
    }
    let control = instruction.immediate8();
    let destination = instruction.op0_register();
    if control > 0x0f || !destination.is_xmm() || destination.number() >= 16 {
        return None;
    }
    let source = operand(instruction, 1, bits)?;
    Some(vec![Effect::X86Float {
        op: X86FloatOp::RoundToIntegral { control },
        bits: bits.into(),
        integer_bits: None,
        register: xmm(destination, XMM_BITS),
        source: read(source),
        first: None,
    }])
}

/// The SSE4.1 DPPS, one [`Effect::X86Float`] of
/// [`X86FloatOp::PackedDotProduct`], and BLENDVPS and BLENDVPD, whose mask
/// is XMM0 in the legacy encoding, a [`Value::PackedBlend`] written to the
/// destination.
pub(super) fn lift_sse4_float(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let lane_bits = match instruction.code() {
        Dpps_xmm_xmmm128_imm8 => None,
        Blendvps_xmm_xmmm128 => Some(32),
        Blendvpd_xmm_xmmm128 => Some(64),
        _ => return None,
    };
    let destination = operand(instruction, 0, XMM_BITS)?;
    let source = operand(instruction, 1, XMM_BITS)?;
    let Some(lane_bits) = lane_bits else {
        let Location::Register { slice } = destination else {
            return None;
        };
        return Some(vec![Effect::X86Float {
            op: X86FloatOp::PackedDotProduct {
                control: instruction.immediate8(),
            },
            bits: 32,
            integer_bits: None,
            register: slice,
            source: read(source),
            first: None,
        }]);
    };
    let value = Value::PackedBlend {
        left: Box::new(read(destination.clone())),
        right: Box::new(read(source)),
        mask: Box::new(read(Location::Register {
            slice: xmm(Register::XMM0, XMM_BITS),
        })),
        bits: XMM_BITS.into(),
        lane_bits,
    };
    Some(vec![write(destination, value, false)])
}

/// Legacy SSE2 packed conversions between doubleword integers, single and
/// double precision (IR schema 48): one [`Effect::X86Float`] that replaces
/// the whole destination XMM register. The MMX forms (CVTPI2PS and the
/// like) and the VEX and EVEX encodings are outside this lift.
pub(super) fn lift_packed_convert(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    use X86FloatOp::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let (op, bits) = match instruction.code() {
        Cvtdq2pd_xmm_xmmm64 => (PackedFromSigned, 64),
        Cvtdq2ps_xmm_xmmm128 => (PackedFromSigned, 32),
        Cvtps2pd_xmm_xmmm64 => (PackedWiden, 64),
        Cvtpd2ps_xmm_xmmm128 => (PackedNarrow, 32),
        Cvtps2dq_xmm_xmmm128 => (PackedToSigned, 32),
        Cvtpd2dq_xmm_xmmm128 => (PackedToSigned, 64),
        Cvttps2dq_xmm_xmmm128 => (PackedToSignedTruncate, 32),
        Cvttpd2dq_xmm_xmmm128 => (PackedToSignedTruncate, 64),
        _ => return None,
    };
    if instruction.op_count() != 2 || instruction.op0_kind() != OpKind::Register {
        return None;
    }
    let destination = instruction.op0_register();
    if !destination.is_xmm() || destination.number() >= 16 {
        return None;
    }
    let integer_bits = op.is_packed_integer().then_some(32);
    let source_bits = u8::try_from(op.source_bits(bits, integer_bits)?).ok()?;
    let source = operand(instruction, 1, source_bits)?;
    // A register source is an XMM register as well.
    if instruction.op1_kind() == OpKind::Register && !instruction.op1_register().is_xmm() {
        return None;
    }
    Some(vec![Effect::X86Float {
        op,
        bits,
        integer_bits,
        register: xmm(destination, XMM_BITS),
        source: read(source),
        first: None,
    }])
}

/// Legacy SSE, SSE2 and SSE3 packed floating-point arithmetic, the
/// CMPPS/CMPPD/CMPSS/CMPSD masks and the RCP/RSQRT approximations (IR
/// schema 61): one [`Effect::X86Float`]. A packed operation computes the
/// whole destination register; CMPSS, CMPSD, RCPSS and RSQRTSS write its
/// low lane and keep the others. A compare immediate above 7 is reserved
/// in the legacy encoding and is not lifted.
pub(super) fn lift_packed_arithmetic(instruction: &Instruction) -> Option<Vec<Effect>> {
    use Code::*;
    use X86FloatOp::*;
    if instruction.encoding() != EncodingKind::Legacy {
        return None;
    }
    let predicate = || super::X86ComparePredicate::from_immediate(instruction.immediate8().into());
    let (op, bits) = match instruction.code() {
        Addps_xmm_xmmm128 => (PackedAdd, 32),
        Addpd_xmm_xmmm128 => (PackedAdd, 64),
        Subps_xmm_xmmm128 => (PackedSubtract, 32),
        Subpd_xmm_xmmm128 => (PackedSubtract, 64),
        Mulps_xmm_xmmm128 => (PackedMultiply, 32),
        Mulpd_xmm_xmmm128 => (PackedMultiply, 64),
        Divps_xmm_xmmm128 => (PackedDivide, 32),
        Divpd_xmm_xmmm128 => (PackedDivide, 64),
        Minps_xmm_xmmm128 => (PackedMinimum, 32),
        Minpd_xmm_xmmm128 => (PackedMinimum, 64),
        Maxps_xmm_xmmm128 => (PackedMaximum, 32),
        Maxpd_xmm_xmmm128 => (PackedMaximum, 64),
        Sqrtps_xmm_xmmm128 => (PackedSquareRoot, 32),
        Sqrtpd_xmm_xmmm128 => (PackedSquareRoot, 64),
        Addsubps_xmm_xmmm128 => (PackedAddSubtract, 32),
        Addsubpd_xmm_xmmm128 => (PackedAddSubtract, 64),
        Haddps_xmm_xmmm128 => (PackedHorizontalAdd, 32),
        Haddpd_xmm_xmmm128 => (PackedHorizontalAdd, 64),
        Hsubps_xmm_xmmm128 => (PackedHorizontalSubtract, 32),
        Hsubpd_xmm_xmmm128 => (PackedHorizontalSubtract, 64),
        Cmpps_xmm_xmmm128_imm8 => (
            PackedCompareMask {
                predicate: predicate()?,
            },
            32,
        ),
        Cmppd_xmm_xmmm128_imm8 => (
            PackedCompareMask {
                predicate: predicate()?,
            },
            64,
        ),
        Cmpss_xmm_xmmm32_imm8 => (
            CompareMask {
                predicate: predicate()?,
            },
            32,
        ),
        Cmpsd_xmm_xmmm64_imm8 => (
            CompareMask {
                predicate: predicate()?,
            },
            64,
        ),
        Rcpps_xmm_xmmm128 => (PackedReciprocalApprox, 32),
        Rsqrtps_xmm_xmmm128 => (PackedReciprocalSqrtApprox, 32),
        Rcpss_xmm_xmmm32 => (ReciprocalApprox, 32),
        Rsqrtss_xmm_xmmm32 => (ReciprocalSqrtApprox, 32),
        _ => return None,
    };
    if instruction.op0_kind() != OpKind::Register {
        return None;
    }
    let destination = instruction.op0_register();
    if !destination.is_xmm() || destination.number() >= 16 {
        return None;
    }
    if instruction.op1_kind() == OpKind::Register && !instruction.op1_register().is_xmm() {
        return None;
    }
    let source_bits = u8::try_from(op.source_bits(bits, None)?).ok()?;
    let source = operand(instruction, 1, source_bits)?;
    Some(vec![Effect::X86Float {
        op,
        bits,
        integer_bits: None,
        register: xmm(destination, XMM_BITS),
        source: read(source),
        first: None,
    }])
}

fn packed_logic(instruction: &Instruction, op: BinaryOp) -> Option<Effect> {
    let destination = operand(instruction, 0, XMM_BITS)?;
    let source = operand(instruction, 1, XMM_BITS)?;
    let value = binary(op, read(destination.clone()), read(source), XMM_BITS.into());
    Some(write(destination, value, false))
}

pub(super) fn vex_extract_width(instruction: &Instruction) -> Option<u8> {
    if instruction.op0_kind() != OpKind::Register {
        return None;
    }
    match instruction.code() {
        Code::VEX_Vmovd_rm32_xmm => Some(32),
        Code::VEX_Vmovq_rm64_xmm => Some(64),
        _ => None,
    }
}

pub(super) fn lift_vex_extract(instruction: &Instruction) -> Option<Effect> {
    scalar_move(instruction, vex_extract_width(instruction)?, true)
}

fn scalar_move(instruction: &Instruction, bits: u8, integer: bool) -> Option<Effect> {
    let into_xmm =
        instruction.op0_kind() == OpKind::Register && instruction.op0_register().is_xmm();
    let clears_upper_xmm = into_xmm && (integer || instruction.op1_kind() == OpKind::Memory);
    let destination_bits = if clears_upper_xmm { XMM_BITS } else { bits };
    let destination = operand(instruction, 0, destination_bits)?;
    let source = read(operand(instruction, 1, bits)?);
    let value = if clears_upper_xmm {
        Value::Extend {
            value: Box::new(source),
            bits: XMM_BITS.into(),
            signed: false,
        }
    } else {
        source
    };
    let zero_extend_gpr = !into_xmm && zero_extends(&destination);
    Some(write(destination, value, zero_extend_gpr))
}

fn operand(instruction: &Instruction, index: u32, bits: u8) -> Option<Location> {
    match instruction.op_kind(index) {
        OpKind::Register => {
            let register = instruction.op_register(index);
            let slice = if register.is_xmm() && register.number() < 16 {
                xmm(register, bits)
            } else {
                register_slice(register).filter(|slice| slice.bits == bits)?
            };
            Some(Location::Register { slice })
        }
        OpKind::Memory => Some(Location::Memory {
            address: effective_address_with_absolute(instruction, true)?,
            bits: bits.into(),
        }),
        _ => None,
    }
}

fn xmm(register: Register, bits: u8) -> RegisterSlice {
    RegisterSlice {
        root: format!("xmm{}", register.number()).into(),
        low_bit: 0,
        bits,
    }
}

fn write(destination: Location, value: Value, zero_extend_upper: bool) -> Effect {
    Effect::Write {
        destination,
        value,
        zero_extend_upper,
    }
}

#[cfg(test)]
mod tests {
    use iced_x86::{Decoder, DecoderOptions};

    use super::*;

    fn decode(bytes: &[u8]) -> Instruction {
        let mut decoder = Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE);
        let instruction = decoder.decode();
        assert!(!instruction.is_invalid());
        assert_eq!(instruction.len(), bytes.len());
        instruction
    }

    fn effect(bytes: &[u8]) -> Effect {
        let (status, mut effects) = lift(&decode(bytes)).expect("supported SSE instruction");
        assert_eq!(status, LiftStatus::Exact);
        assert_eq!(effects.len(), 1);
        effects.remove(0)
    }

    fn xmm_location(register: Register, bits: u8) -> Location {
        Location::Register {
            slice: xmm(register, bits),
        }
    }

    #[test]
    fn rounds_and_extensions_lift_from_schema_66_only() {
        let schema = super::super::X86_SSE4_ROUND_IR_SCHEMA_VERSION;
        // roundss xmm0,xmm1,9; roundsd xmm2,xmm3,0xc.
        for (bytes, bits, control, register, source) in [
            (
                &[0x66, 0x0f, 0x3a, 0x0a, 0xc1, 0x09][..],
                32u8,
                9u8,
                Register::XMM0,
                xmm_location(Register::XMM1, 32),
            ),
            (
                &[0x66, 0x0f, 0x3a, 0x0b, 0xd3, 0x0c][..],
                64,
                12,
                Register::XMM2,
                xmm_location(Register::XMM3, 64),
            ),
        ] {
            let instruction = decode(bytes);
            let expected = vec![Effect::X86Float {
                op: X86FloatOp::RoundToIntegral { control },
                bits: bits.into(),
                integer_bits: None,
                register: xmm(register, XMM_BITS),
                source: read(source),
                first: None,
            }];
            assert_eq!(lift_round(&instruction), Some(expected.clone()));
            assert_eq!(
                super::super::x86_core::lift(&instruction, schema),
                (LiftStatus::Exact, expected)
            );
            let (status, _) = super::super::x86_core::lift(&instruction, schema - 1);
            assert_ne!(status, LiftStatus::Exact, "{bytes:02x?}");
        }
        // A reserved immediate bit stays opaque.
        assert!(lift_round(&decode(&[0x66, 0x0f, 0x3a, 0x0a, 0xc1, 0x19])).is_none());

        // pmovsxbw xmm0,xmm1 reads the whole register; pmovzxdq xmm0,[rax]
        // the 64 bits it extends.
        let instruction = decode(&[0x66, 0x0f, 0x38, 0x20, 0xc1]);
        let destination = xmm_location(Register::XMM0, 128);
        let expected = vec![Effect::Write {
            destination,
            value: Value::PackedBinary {
                op: PackedBinaryOp::SignExtendFrom8,
                left: Box::new(read(xmm_location(Register::XMM1, 128))),
                right: Box::new(Value::Constant {
                    value: 0,
                    bits: 128,
                }),
                bits: 128,
                lane_bits: 16,
            },
            zero_extend_upper: false,
        }];
        assert_eq!(
            super::super::x86_core::lift(&instruction, schema),
            (LiftStatus::Exact, expected)
        );
        let (status, effects) = super::super::x86_core::lift(&instruction, schema - 1);
        assert_eq!(status, LiftStatus::Exact);
        assert!(!matches!(
            effects.as_slice(),
            [Effect::Write {
                value: Value::PackedBinary { .. },
                ..
            }]
        ));
        let instruction = decode(&[0x66, 0x0f, 0x38, 0x35, 0x00]);
        let effects = super::super::x86_simd_shuffle::lift_packed_extensions(&instruction);
        let Some([Effect::Write { value, .. }]) = effects.as_deref() else {
            panic!("pmovzxdq lifts");
        };
        let Value::PackedBinary {
            op,
            left,
            lane_bits,
            ..
        } = value
        else {
            panic!("a packed extension");
        };
        assert_eq!((*op, *lane_bits), (PackedBinaryOp::ZeroExtendFrom32, 64));
        assert!(matches!(
            left.as_ref(),
            Value::Extend { value, bits: 128, signed: false }
                if matches!(value.as_ref(), Value::Read { location }
                    if matches!(location.as_ref(), Location::Memory { bits: 64, .. }))
        ));
    }

    #[test]
    fn vex_extract_has_only_the_gpr_destination_effect() {
        for (bytes, dst, src, bits) in [
            (
                &[0xc5, 0xf9, 0x7e, 0xc0][..],
                Register::EAX,
                Register::XMM0,
                32,
            ),
            (
                &[0xc4, 0xc1, 0xf9, 0x7e, 0xe9],
                Register::R9,
                Register::XMM5,
                64,
            ),
        ] {
            let actual = lift_vex_extract(&decode(bytes));
            assert_eq!(
                actual,
                Some(write(
                    Location::Register {
                        slice: register_slice(dst).unwrap()
                    },
                    read(xmm_location(src, bits)),
                    bits == 32,
                )),
            );
        }
        // Memory and SIMD destinations need separate effects.
        for bytes in [[0xc5, 0xf9, 0x7e, 0x00], [0xc5, 0xf9, 0x6e, 0xe0]] {
            assert!(lift_vex_extract(&decode(&bytes)).is_none());
        }
    }

    #[test]
    fn mandatory_prefixes_distinguish_packed_and_scalar_memory_widths() {
        for (bytes, width) in [
            (&[0x0f, 0x10, 0x00][..], 128),   // movups xmm0,[rax]
            (&[0x66, 0x0f, 0x10, 0x00], 128), // movupd xmm0,[rax]
            (&[0xf3, 0x0f, 0x10, 0x00], 32),  // movss xmm0,[rax]
            (&[0xf2, 0x0f, 0x10, 0x00], 64),  // movsd xmm0,[rax]
        ] {
            let instruction = decode(bytes);
            let source = read(Location::Memory {
                address: effective_address_with_absolute(&instruction, true).unwrap(),
                bits: width,
            });
            let value = if width == 128 {
                source
            } else {
                Value::Extend {
                    value: Box::new(source),
                    bits: 128,
                    signed: false,
                }
            };
            assert_eq!(
                effect(bytes),
                write(xmm_location(Register::XMM0, 128), value, false)
            );
        }
        assert!(matches!(
            effect(&[0xf3, 0x0f, 0x11, 0x08]), // movss [rax],xmm1
            Effect::Write { destination: Location::Memory { bits: 32, .. }, value, zero_extend_upper: false }
                if value == read(xmm_location(Register::XMM1, 32))
        ));
    }

    #[test]
    fn scalar_register_transfers_preserve_or_clear_upper_lanes() {
        for (bytes, bits) in [
            (&[0xf3, 0x0f, 0x10, 0xc1][..], 32), // movss xmm0,xmm1
            (&[0xf2, 0x0f, 0x11, 0xc8], 64),     // movsd xmm0,xmm1
        ] {
            assert_eq!(
                effect(bytes),
                write(
                    xmm_location(Register::XMM0, bits),
                    read(xmm_location(Register::XMM1, bits)),
                    false
                )
            );
        }
        for bytes in [[0xf3, 0x0f, 0x7e, 0xc0], [0x66, 0x0f, 0xd6, 0xc0]] {
            assert_eq!(
                effect(&bytes), // movq xmm0,xmm0
                write(
                    xmm_location(Register::XMM0, 128),
                    Value::Extend {
                        value: Box::new(read(xmm_location(Register::XMM0, 64))),
                        bits: 128,
                        signed: false,
                    },
                    false
                )
            );
        }
        assert_eq!(
            effect(&[0x66, 0x44, 0x0f, 0x7e, 0xc8]), // movd eax,xmm9
            write(
                Location::Register {
                    slice: register_slice(Register::EAX).unwrap()
                },
                read(xmm_location(Register::XMM9, 32)),
                true
            ),
        );
    }

    #[test]
    fn xmm_logic_reads_aliases_and_leaves_mmx_and_avx_outside_scope() {
        let destination = xmm_location(Register::XMM9, 128);
        assert_eq!(
            effect(&[0x66, 0x45, 0x0f, 0xef, 0xc9]), // pxor xmm9,xmm9
            write(
                destination.clone(),
                binary(
                    BinaryOp::Xor,
                    read(destination.clone()),
                    read(destination),
                    128
                ),
                false
            ),
        );
        for bytes in [
            &[0x0f, 0xef, 0xc0][..],               // pxor mm0,mm0
            &[0xc5, 0xf9, 0xef, 0xc0],             // vpxor xmm0,xmm0,xmm0
            &[0x62, 0xf1, 0x7d, 0x08, 0xef, 0xc0], // vpxord xmm0,xmm0,xmm0
        ] {
            assert!(lift(&decode(bytes)).is_none());
        }
    }

    #[test]
    fn scalar_float_operations_name_their_register_source_and_widths() {
        use X86FloatOp::*;
        let float = |bytes: &[u8]| match lift_float(&decode(bytes)).as_deref() {
            Some(
                [
                    Effect::X86Float {
                        op,
                        bits,
                        integer_bits,
                        register,
                        source,
                        first: None,
                    },
                ],
            ) => (*op, *bits, *integer_bits, register.clone(), source.clone()),
            other => panic!("{bytes:x?}: {other:?}"),
        };
        // addsd xmm0, xmm1: the low 64 bits of xmm1 into xmm0's low lane.
        assert_eq!(
            float(&[0xf2, 0x0f, 0x58, 0xc1]),
            (
                Add,
                64,
                None,
                xmm(Register::XMM0, 128),
                read(xmm_location(Register::XMM1, 64))
            )
        );
        // ucomiss xmm9, [rax]: a 32-bit memory source.
        let instruction = decode(&[0x44, 0x0f, 0x2e, 0x08]);
        assert_eq!(
            float(&[0x44, 0x0f, 0x2e, 0x08]),
            (
                CompareUnordered,
                32,
                None,
                xmm(Register::XMM9, 128),
                read(Location::Memory {
                    address: effective_address_with_absolute(&instruction, true).unwrap(),
                    bits: 32,
                })
            )
        );
        // cvtsi2sd xmm2, eax; cvttsd2si r8d, xmm3; cvtss2sd xmm0, xmm1.
        let eax = register_slice(Register::EAX).unwrap();
        assert_eq!(
            float(&[0xf2, 0x0f, 0x2a, 0xd0]),
            (
                FromSigned,
                64,
                Some(32),
                xmm(Register::XMM2, 128),
                read(Location::Register { slice: eax })
            )
        );
        let r8d = register_slice(Register::R8D).unwrap();
        assert_eq!(
            float(&[0xf2, 0x44, 0x0f, 0x2c, 0xc3]),
            (
                ToSignedTruncate,
                64,
                Some(32),
                r8d,
                read(xmm_location(Register::XMM3, 64))
            )
        );
        assert_eq!(
            float(&[0xf3, 0x0f, 0x5a, 0xc1]),
            (
                Widen,
                64,
                None,
                xmm(Register::XMM0, 128),
                read(xmm_location(Register::XMM1, 32))
            )
        );
        // AVX forms and packed operations are outside this lift.
        for bytes in [
            &[0xc5, 0xfb, 0x58, 0xc1][..], // vaddsd xmm0, xmm0, xmm1
            &[0x0f, 0x58, 0xc1],           // addps xmm0, xmm1
        ] {
            assert!(lift_float(&decode(bytes)).is_none());
        }
    }

    #[test]
    fn packed_conversions_replace_the_register_and_read_the_lanes_they_convert() {
        use X86FloatOp::*;
        let packed = |bytes: &[u8]| match lift_packed_convert(&decode(bytes)).as_deref() {
            Some(
                [
                    Effect::X86Float {
                        op,
                        bits,
                        integer_bits,
                        register,
                        source,
                        first: None,
                    },
                ],
            ) => (*op, *bits, *integer_bits, register.clone(), source.clone()),
            other => panic!("{bytes:x?}: {other:?}"),
        };
        // Mnemonic, lane width, integer width and the source bits read,
        // from the Intel SDM operation section of each instruction.
        for (bytes, op, bits, integer_bits, source_bits) in [
            (
                &[0xf3, 0x0f, 0xe6, 0xc8][..],
                PackedFromSigned,
                64,
                Some(32),
                64,
            ), // cvtdq2pd
            (&[0x0f, 0x5b, 0xc8], PackedFromSigned, 32, Some(32), 128), // cvtdq2ps
            (&[0x0f, 0x5a, 0xc8], PackedWiden, 64, None, 64),           // cvtps2pd
            (&[0x66, 0x0f, 0x5a, 0xc8], PackedNarrow, 32, None, 128),   // cvtpd2ps
            (&[0x66, 0x0f, 0x5b, 0xc8], PackedToSigned, 32, Some(32), 128), // cvtps2dq
            (&[0xf2, 0x0f, 0xe6, 0xc8], PackedToSigned, 64, Some(32), 128), // cvtpd2dq
            (
                &[0xf3, 0x0f, 0x5b, 0xc8],
                PackedToSignedTruncate,
                32,
                Some(32),
                128,
            ), // cvttps2dq
            (
                &[0x66, 0x0f, 0xe6, 0xc8],
                PackedToSignedTruncate,
                64,
                Some(32),
                128,
            ), // cvttpd2dq
        ] {
            assert_eq!(
                packed(bytes),
                (
                    op,
                    bits,
                    integer_bits,
                    xmm(Register::XMM1, 128),
                    read(xmm_location(Register::XMM0, source_bits))
                ),
                "{bytes:x?}"
            );
            assert!(op.is_packed() && !op.to_integer() && !op.is_comparison());
            assert_eq!(
                op.source_bits(bits, integer_bits),
                Some(u16::from(source_bits))
            );
            // The scalar lift leaves the packed forms alone.
            assert!(lift_float(&decode(bytes)).is_none());
        }
        // cvtdq2pd xmm9, [rax]: a 64-bit memory source and a high register.
        let instruction = decode(&[0xf3, 0x44, 0x0f, 0xe6, 0x08]);
        assert_eq!(
            packed(&[0xf3, 0x44, 0x0f, 0xe6, 0x08]),
            (
                PackedFromSigned,
                64,
                Some(32),
                xmm(Register::XMM9, 128),
                read(Location::Memory {
                    address: effective_address_with_absolute(&instruction, true).unwrap(),
                    bits: 64,
                })
            )
        );
        // cvtpd2ps xmm0, [rip+0x10]: all 128 bits of the memory operand.
        assert!(matches!(
            packed(&[0x66, 0x0f, 0x5a, 0x05, 0x10, 0, 0, 0]).4,
            Value::Read { location } if matches!(*location, Location::Memory { bits: 128, .. })
        ));
        // Outside this lift: the scalar conversions, the MMX forms, the
        // VEX and EVEX encodings, and the 256-bit forms.
        for bytes in [
            &[0xf2, 0x0f, 0x5a, 0xc8][..],         // cvtsd2ss xmm1, xmm0
            &[0xf3, 0x0f, 0x5a, 0xc8],             // cvtss2sd xmm1, xmm0
            &[0x0f, 0x2a, 0xc8],                   // cvtpi2ps xmm1, mm0
            &[0x66, 0x0f, 0x2a, 0xc8],             // cvtpi2pd xmm1, mm0
            &[0x0f, 0x2d, 0xc8],                   // cvtps2pi mm1, xmm0
            &[0xc5, 0xfa, 0xe6, 0xc8],             // vcvtdq2pd xmm1, xmm0
            &[0xc5, 0xfe, 0xe6, 0xc8],             // vcvtdq2pd ymm1, xmm0
            &[0xc5, 0xf8, 0x5b, 0xc8],             // vcvtdq2ps xmm1, xmm0
            &[0xc5, 0xf9, 0x5a, 0xc8],             // vcvtpd2ps xmm1, xmm0
            &[0x62, 0xf1, 0x7e, 0x08, 0xe6, 0xc8], // vcvtdq2pd xmm1, xmm0 (EVEX)
            &[0x0f, 0x58, 0xc8],                   // addps xmm1, xmm0
        ] {
            assert!(lift_packed_convert(&decode(bytes)).is_none(), "{bytes:x?}");
        }
    }

    #[test]
    fn packed_integer_arithmetic_uses_independent_wrapping_lanes() {
        for (bytes, op, lane_bits) in [
            (&[0x66, 0x0f, 0xfc, 0xc1][..], PackedBinaryOp::Add, 8),
            (&[0x66, 0x0f, 0xfd, 0xc1], PackedBinaryOp::Add, 16),
            (&[0x66, 0x0f, 0xfe, 0xc1], PackedBinaryOp::Add, 32),
            (&[0x66, 0x0f, 0xd4, 0xc1], PackedBinaryOp::Add, 64),
            (&[0x66, 0x0f, 0xf8, 0xc1], PackedBinaryOp::Subtract, 8),
            (&[0x66, 0x0f, 0xf9, 0xc1], PackedBinaryOp::Subtract, 16),
            (&[0x66, 0x0f, 0xfa, 0xc1], PackedBinaryOp::Subtract, 32),
            (&[0x66, 0x0f, 0xfb, 0xc1], PackedBinaryOp::Subtract, 64),
            (&[0x66, 0x0f, 0xd5, 0xc1], PackedBinaryOp::Multiply, 16),
            (
                &[0x66, 0x0f, 0x38, 0x40, 0xc1],
                PackedBinaryOp::Multiply,
                32,
            ),
        ] {
            let destination = xmm_location(Register::XMM0, 128);
            assert_eq!(
                lift_integer_arithmetic(&decode(bytes)),
                Some((
                    LiftStatus::Exact,
                    vec![write(
                        destination.clone(),
                        Value::PackedBinary {
                            op,
                            left: Box::new(read(destination)),
                            right: Box::new(read(xmm_location(Register::XMM1, 128))),
                            bits: 128,
                            lane_bits,
                        },
                        false,
                    )],
                ))
            );
        }
    }

    #[test]
    fn packed_integer_arithmetic_reads_aliases_and_full_memory_sources() {
        let destination = xmm_location(Register::XMM9, 128);
        let instruction = decode(&[0x66, 0x45, 0x0f, 0xf8, 0xc9]); // psubb xmm9,xmm9
        assert_eq!(
            lift_integer_arithmetic(&instruction),
            Some((
                LiftStatus::Exact,
                vec![write(
                    destination.clone(),
                    Value::PackedBinary {
                        op: PackedBinaryOp::Subtract,
                        left: Box::new(read(destination.clone())),
                        right: Box::new(read(destination)),
                        bits: 128,
                        lane_bits: 8,
                    },
                    false,
                )],
            ))
        );
        let instruction = decode(&[0x66, 0x0f, 0x38, 0x40, 0x00]); // pmulld xmm0,[rax]
        let source = read(Location::Memory {
            address: effective_address_with_absolute(&instruction, true).unwrap(),
            bits: 128,
        });
        assert!(matches!(
            lift_integer_arithmetic(&instruction),
            Some((LiftStatus::Exact, effects))
                if matches!(effects.as_slice(), [Effect::Write {
                    value: Value::PackedBinary { right, .. }, ..
                }] if **right == source)
        ));
        for bytes in [
            &[0x0f, 0xfc, 0xc1][..],               // paddb mm0,mm1
            &[0x66, 0x0f, 0xec, 0xc1],             // paddsb xmm0,xmm1
            &[0xc5, 0xf9, 0xfc, 0xc1],             // vpaddb xmm0,xmm0,xmm1
            &[0x62, 0xf1, 0x7d, 0x08, 0xfc, 0xc1], // vpaddb xmm0,xmm0,xmm1
        ] {
            assert!(lift_integer_arithmetic(&decode(bytes)).is_none());
        }
    }

    #[test]
    fn packed_arithmetic_reads_the_register_and_the_whole_source() {
        use super::super::X86ComparePredicate as P;
        use X86FloatOp::*;
        let lifted = |bytes: &[u8]| match lift_packed_arithmetic(&decode(bytes)).as_deref() {
            Some(
                [
                    Effect::X86Float {
                        op,
                        bits,
                        integer_bits: None,
                        register,
                        source,
                        first: None,
                    },
                ],
            ) => (*op, *bits, register.clone(), source.clone()),
            other => panic!("{bytes:x?}: {other:?}"),
        };
        // Operation, lane width and source bits (Intel SDM operation
        // sections): xmm1 <- op(xmm1, xmm0).
        for (bytes, op, bits, source_bits, reads) in [
            (&[0x0f, 0x58, 0xc8][..], PackedAdd, 32, 128, true), // addps
            (&[0x66, 0x0f, 0x58, 0xc8], PackedAdd, 64, 128, true), // addpd
            (&[0x0f, 0x5c, 0xc8], PackedSubtract, 32, 128, true), // subps
            (&[0x66, 0x0f, 0x5c, 0xc8], PackedSubtract, 64, 128, true), // subpd
            (&[0x0f, 0x59, 0xc8], PackedMultiply, 32, 128, true), // mulps
            (&[0x66, 0x0f, 0x59, 0xc8], PackedMultiply, 64, 128, true), // mulpd
            (&[0x0f, 0x5e, 0xc8], PackedDivide, 32, 128, true),  // divps
            (&[0x66, 0x0f, 0x5e, 0xc8], PackedDivide, 64, 128, true), // divpd
            (&[0x0f, 0x5d, 0xc8], PackedMinimum, 32, 128, true), // minps
            (&[0x66, 0x0f, 0x5f, 0xc8], PackedMaximum, 64, 128, true), // maxpd
            (&[0x0f, 0x51, 0xc8], PackedSquareRoot, 32, 128, false), // sqrtps
            (&[0x66, 0x0f, 0x51, 0xc8], PackedSquareRoot, 64, 128, false), // sqrtpd
            (&[0xf2, 0x0f, 0xd0, 0xc8], PackedAddSubtract, 32, 128, true), // addsubps
            (
                &[0x66, 0x0f, 0x7c, 0xc8],
                PackedHorizontalAdd,
                64,
                128,
                true,
            ), // haddpd
            (
                &[0xf2, 0x0f, 0x7d, 0xc8],
                PackedHorizontalSubtract,
                32,
                128,
                true,
            ), // hsubps
            (&[0x0f, 0x53, 0xc8], PackedReciprocalApprox, 32, 128, false), // rcpps
            (
                &[0x0f, 0x52, 0xc8],
                PackedReciprocalSqrtApprox,
                32,
                128,
                false,
            ), // rsqrtps
            (&[0xf3, 0x0f, 0x53, 0xc8], ReciprocalApprox, 32, 32, true), // rcpss
            (
                &[0xf3, 0x0f, 0x52, 0xc8],
                ReciprocalSqrtApprox,
                32,
                32,
                true,
            ), // rsqrtss
            (
                &[0x0f, 0xc2, 0xc8, 0x01],
                PackedCompareMask { predicate: P::Less },
                32,
                128,
                true,
            ), // cmpltps
            (
                &[0x66, 0x0f, 0xc2, 0xc8, 0x07],
                PackedCompareMask {
                    predicate: P::Ordered,
                },
                64,
                128,
                true,
            ), // cmpordpd
            (
                &[0xf3, 0x0f, 0xc2, 0xc8, 0x06],
                CompareMask {
                    predicate: P::NotLessEqual,
                },
                32,
                32,
                true,
            ), // cmpnless
            (
                &[0xf2, 0x0f, 0xc2, 0xc8, 0x04],
                CompareMask {
                    predicate: P::NotEqual,
                },
                64,
                64,
                true,
            ), // cmpneqsd
        ] {
            assert_eq!(
                lifted(bytes),
                (
                    op,
                    bits,
                    xmm(Register::XMM1, 128),
                    read(xmm_location(Register::XMM0, source_bits))
                ),
                "{bytes:x?}"
            );
            assert_eq!(op.reads_register(), reads, "{bytes:x?}");
            assert_eq!(op.is_packed(), source_bits == 128, "{bytes:x?}");
            assert!(!op.to_integer() && !op.is_comparison());
            // No other lift takes these forms.
            assert!(lift_float(&decode(bytes)).is_none());
            assert!(lift_packed_convert(&decode(bytes)).is_none());
        }
        // A memory source of a packed operation is 128 bits, of a scalar
        // one its lane: mulps xmm9, [rax]; cmpless xmm0, [rip+0x10].
        assert!(matches!(
            lifted(&[0x44, 0x0f, 0x59, 0x08]),
            (PackedMultiply, 32, register, Value::Read { location })
                if register == xmm(Register::XMM9, 128)
                    && matches!(*location, Location::Memory { bits: 128, .. })
        ));
        assert!(matches!(
            lifted(&[0xf3, 0x0f, 0xc2, 0x05, 0x10, 0, 0, 0, 0x02]),
            (CompareMask { predicate: P::LessEqual }, 32, _, Value::Read { location })
                if matches!(*location, Location::Memory { bits: 32, .. })
        ));
        // A reserved compare predicate (8 and above) is not lifted.
        assert!(lift_packed_arithmetic(&decode(&[0x0f, 0xc2, 0xc8, 0x08])).is_none());
    }

    #[test]
    fn packed_integer_instructions_lift_as_packed_binary_values() {
        for (bytes, op, lane_bits) in [
            (
                &[0x66, 0x0f, 0x74, 0xc1][..],
                PackedBinaryOp::CompareEqual,
                8,
            ),
            (&[0x66, 0x0f, 0x76, 0xc1], PackedBinaryOp::CompareEqual, 32),
            (
                &[0x66, 0x0f, 0x65, 0xc1],
                PackedBinaryOp::CompareGreater,
                16,
            ),
            (
                &[0x66, 0x0f, 0x66, 0xc1],
                PackedBinaryOp::CompareGreater,
                32,
            ),
            (&[0x66, 0x0f, 0x63, 0xc1], PackedBinaryOp::PackSigned, 16),
            (&[0x66, 0x0f, 0x6b, 0xc1], PackedBinaryOp::PackSigned, 32),
            (&[0x66, 0x0f, 0x67, 0xc1], PackedBinaryOp::PackUnsigned, 16),
            (
                &[0x66, 0x0f, 0xec, 0xc1],
                PackedBinaryOp::SignedSaturatingAdd,
                8,
            ),
            (
                &[0x66, 0x0f, 0xe9, 0xc1],
                PackedBinaryOp::SignedSaturatingSubtract,
                16,
            ),
            (
                &[0x66, 0x0f, 0xdd, 0xc1],
                PackedBinaryOp::UnsignedSaturatingAdd,
                16,
            ),
            (
                &[0x66, 0x0f, 0xd8, 0xc1],
                PackedBinaryOp::UnsignedSaturatingSubtract,
                8,
            ),
            (&[0x66, 0x0f, 0xea, 0xc1], PackedBinaryOp::MinimumSigned, 16),
            (
                &[0x66, 0x0f, 0xde, 0xc1],
                PackedBinaryOp::MaximumUnsigned,
                8,
            ),
            (
                &[0x66, 0x0f, 0xe3, 0xc1],
                PackedBinaryOp::AverageUnsigned,
                16,
            ),
            (
                &[0x66, 0x0f, 0xe4, 0xc1],
                PackedBinaryOp::MultiplyHighUnsigned,
                16,
            ),
            (
                &[0x66, 0x0f, 0xf4, 0xc1],
                PackedBinaryOp::MultiplyEvenUnsigned,
                64,
            ),
            (
                &[0x66, 0x0f, 0xf5, 0xc1],
                PackedBinaryOp::MultiplyAddPairs,
                16,
            ),
            (
                &[0x66, 0x0f, 0xf6, 0xc1],
                PackedBinaryOp::SumAbsoluteDifferences,
                8,
            ),
        ] {
            let destination = xmm_location(Register::XMM0, 128);
            assert_eq!(
                lift_packed_integer(&decode(bytes)),
                Some(vec![write(
                    destination.clone(),
                    Value::PackedBinary {
                        op,
                        left: Box::new(read(destination)),
                        right: Box::new(read(xmm_location(Register::XMM1, 128))),
                        bits: 128,
                        lane_bits,
                    },
                    false,
                )]),
                "{bytes:02x?}"
            );
            assert!(op.supports_widths(128, lane_bits), "{op:?}");
        }
        let instruction = decode(&[0x66, 0x0f, 0x66, 0x00]); // pcmpgtd xmm0,[rax]
        let source = read(Location::Memory {
            address: effective_address_with_absolute(&instruction, true).unwrap(),
            bits: 128,
        });
        assert!(matches!(
            lift_packed_integer(&instruction).as_deref(),
            Some([Effect::Write { value: Value::PackedBinary { right, .. }, .. }])
                if **right == source
        ));
        for bytes in [
            &[0x0f, 0x66, 0xc1][..],   // pcmpgtd mm0,mm1
            &[0xc5, 0xf9, 0x66, 0xc1], // vpcmpgtd xmm0,xmm0,xmm1
            &[0x66, 0x0f, 0xfc, 0xc1], // paddb (schema 17)
        ] {
            assert!(lift_packed_integer(&decode(bytes)).is_none());
        }
    }

    #[test]
    fn sse4_integer_forms_lift_from_schema_65_only() {
        for (bytes, op, lane_bits) in [
            (
                &[0x66, 0x0f, 0x38, 0x00, 0xc1][..],
                PackedBinaryOp::ShuffleBytes,
                8,
            ),
            (
                &[0x66, 0x0f, 0x38, 0x29, 0xc1],
                PackedBinaryOp::CompareEqual,
                64,
            ),
            (
                &[0x66, 0x0f, 0x38, 0x37, 0xc1],
                PackedBinaryOp::CompareGreater,
                64,
            ),
            (
                &[0x66, 0x0f, 0x38, 0x38, 0xc1],
                PackedBinaryOp::MinimumSigned,
                8,
            ),
            (
                &[0x66, 0x0f, 0x38, 0x3e, 0xc1],
                PackedBinaryOp::MaximumUnsigned,
                16,
            ),
            (
                &[0x66, 0x0f, 0x38, 0x3d, 0xc1],
                PackedBinaryOp::MaximumSigned,
                32,
            ),
            (
                &[0x66, 0x0f, 0x38, 0x3b, 0xc1],
                PackedBinaryOp::MinimumUnsigned,
                32,
            ),
        ] {
            let destination = xmm_location(Register::XMM0, 128);
            let expected = vec![write(
                destination.clone(),
                Value::PackedBinary {
                    op,
                    left: Box::new(read(destination)),
                    right: Box::new(read(xmm_location(Register::XMM1, 128))),
                    bits: 128,
                    lane_bits,
                },
                false,
            )];
            let instruction = decode(bytes);
            assert_eq!(lift_sse4_integer(&instruction), Some(expected.clone()));
            assert!(op.supports_widths(128, lane_bits), "{op:?}");
            assert_eq!(
                super::super::x86_core::lift(
                    &instruction,
                    super::super::X86_SSE4_IR_SCHEMA_VERSION
                ),
                (LiftStatus::Exact, expected),
                "{bytes:02x?}"
            );
            let (status, _) = super::super::x86_core::lift(
                &instruction,
                super::super::X86_SSE4_IR_SCHEMA_VERSION - 1,
            );
            assert_ne!(status, LiftStatus::Exact, "{bytes:02x?}");
        }
        // The MMX form of PSHUFB stays opaque.
        assert!(lift_sse4_integer(&decode(&[0x0f, 0x38, 0x00, 0xc1])).is_none());
        // psrld xmm0,xmm1 and psraw xmm2,[rax]: the shifts by a count read
        // the whole source.
        let instruction = decode(&[0x66, 0x0f, 0xd2, 0xc1]);
        let destination = xmm_location(Register::XMM0, 128);
        assert_eq!(
            super::super::x86_core::lift(&instruction, super::super::X86_SSE4_IR_SCHEMA_VERSION),
            (
                LiftStatus::Exact,
                vec![write(
                    destination.clone(),
                    Value::PackedBinary {
                        op: PackedBinaryOp::ShiftRightByCount,
                        left: Box::new(read(destination)),
                        right: Box::new(read(xmm_location(Register::XMM1, 128))),
                        bits: 128,
                        lane_bits: 32,
                    },
                    false,
                )]
            )
        );
        let (status, _) = super::super::x86_core::lift(
            &instruction,
            super::super::X86_SSE4_IR_SCHEMA_VERSION - 1,
        );
        assert_ne!(status, LiftStatus::Exact);
        let instruction = decode(&[0x66, 0x0f, 0xe1, 0x10]);
        let (status, effects) =
            super::super::x86_core::lift(&instruction, super::super::X86_SSE4_IR_SCHEMA_VERSION);
        assert_eq!(status, LiftStatus::Exact);
        assert!(matches!(
            effects.as_slice(),
            [Effect::Write {
                value: Value::PackedBinary {
                    op: PackedBinaryOp::ShiftRightArithmeticByCount,
                    lane_bits: 16,
                    right,
                    ..
                },
                ..
            }] if matches!(&**right, Value::Read { location } if matches!(&**location, Location::Memory { bits: 128, .. }))
        ));
    }

    #[test]
    fn sse4_integer_values_follow_the_instruction_definitions() {
        let apply =
            |op: PackedBinaryOp, left, right, lane| op.apply(left, right, 128, lane).unwrap();
        // PCMPGTQ is signed: 1 > -1 in the low lane, -2 > -1 is false.
        let quads = |low: u64, high: u64| u128::from(low) | (u128::from(high) << 64);
        assert_eq!(
            apply(
                PackedBinaryOp::CompareGreater,
                quads(1, u64::MAX - 1),
                quads(u64::MAX, u64::MAX),
                64
            ),
            quads(u64::MAX, 0)
        );
        assert_eq!(
            apply(PackedBinaryOp::CompareEqual, quads(7, 8), quads(7, 9), 64),
            quads(u64::MAX, 0)
        );
        // PSHUFB: byte 0 picks byte 15; bytes 1 and 2 (0x80, 0x93) are
        // cleared by their top bit; byte 3 picks byte 3 by the low four bits
        // of 0x13.
        let left = u128::from_le_bytes(core::array::from_fn(|index| index as u8 + 0xa0));
        let control = u128::from_le_bytes(core::array::from_fn(|index| match index {
            0 => 0x0f,
            1 => 0x80,
            2 => 0x93,
            3 => 0x13,
            _ => 0xff,
        }));
        assert_eq!(
            apply(PackedBinaryOp::ShuffleBytes, left, control, 8),
            0xaf | (0xa3 << 24)
        );
        // Shifts by a count: only the low quadword counts; a count of the
        // lane width or more clears the lane or fills it with its sign.
        let words = |value: u128| (0..8).fold(0_u128, |acc, lane| acc | (value << (16 * lane)));
        let count = |count: u64| u128::from(count) | (1 << 64);
        assert_eq!(
            apply(
                PackedBinaryOp::ShiftRightByCount,
                words(0x8421),
                count(4),
                16
            ),
            words(0x0842)
        );
        assert_eq!(
            apply(
                PackedBinaryOp::ShiftLeftByCount,
                words(0x8421),
                count(16),
                16
            ),
            0
        );
        assert_eq!(
            apply(
                PackedBinaryOp::ShiftRightArithmeticByCount,
                words(0x8421),
                count(200),
                16
            ),
            words(0xffff)
        );
        assert_eq!(
            apply(
                PackedBinaryOp::ShiftRightArithmeticByCount,
                words(0x8421),
                count(1),
                16
            ),
            words(0xc210)
        );
        assert_eq!(
            apply(
                PackedBinaryOp::ShiftLeftByCount,
                quads(3, 1 << 63),
                count(63),
                64
            ),
            quads(1 << 63, 0)
        );
    }

    #[test]
    fn packed_integer_values_follow_the_instruction_definitions() {
        let words = |values: [u16; 8]| {
            values
                .iter()
                .enumerate()
                .fold(0_u128, |acc, (lane, &value)| {
                    acc | (u128::from(value) << (16 * lane))
                })
        };
        let apply =
            |op: PackedBinaryOp, left, right, lane| op.apply(left, right, 128, lane).unwrap();
        // PCMPGTW is signed: 1 > -1, -2 > -3.
        assert_eq!(
            apply(
                PackedBinaryOp::CompareGreater,
                words([1, 0xfffe, 0, 0, 0, 0, 0, 0]),
                words([0xffff, 0xfffd, 0, 0, 0, 0, 0, 0]),
                16
            ),
            words([0xffff, 0xffff, 0, 0, 0, 0, 0, 0])
        );
        // PACKSSDW clamps 70000 to 32767 and -70000 to -32768, left source low.
        let dwords = |values: [u32; 4]| {
            values
                .iter()
                .enumerate()
                .fold(0_u128, |acc, (lane, &value)| {
                    acc | (u128::from(value) << (32 * lane))
                })
        };
        assert_eq!(
            apply(
                PackedBinaryOp::PackSigned,
                dwords([70000, (-70000_i32) as u32, 5, 0]),
                dwords([1, 2, 3, 4]),
                32
            ),
            words([0x7fff, 0x8000, 5, 0, 1, 2, 3, 4])
        );
        // PMADDWD: 0x8000 * 0x8000 twice wraps to 0x80000000.
        assert_eq!(
            apply(
                PackedBinaryOp::MultiplyAddPairs,
                words([0x8000; 8]),
                words([0x8000; 8]),
                16
            ),
            dwords([0x8000_0000; 4])
        );
        // PMULHW of -2 and 3 is the high word of -6: all ones.
        assert_eq!(
            apply(
                PackedBinaryOp::MultiplyHigh,
                words([0xfffe; 8]),
                words([3; 8]),
                16
            ),
            words([0xffff; 8])
        );
        // PAVGB rounds up: (1 + 2 + 1) >> 1 = 2.
        assert_eq!(apply(PackedBinaryOp::AverageUnsigned, 1, 2, 8), 2);
        // PMULUDQ multiplies the low doublewords of each quadword.
        assert_eq!(
            apply(
                PackedBinaryOp::MultiplyEvenUnsigned,
                dwords([0xffff_ffff, 7, 2, 9]),
                dwords([0xffff_ffff, 7, 3, 9]),
                64
            ),
            0xffff_fffe_0000_0001 | (6 << 64)
        );
    }
}
