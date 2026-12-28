//! VEX.128 (AVX) forms of the SSE instructions the legacy lifters cover,
//! and the FMA3 fused multiply-adds on XMM registers, from IR schema 63.
//!
//! A VEX.128 instruction computes the low 128 bits of its destination as
//! the legacy SSE instruction of the same name does (Intel SDM, Volume 2),
//! with two differences. It clears bits 255:128 of the destination YMM
//! register, which the IR does not track: XMM roots are the low 128 bits,
//! and every 256-bit instruction stays opaque, so nothing lifted reads
//! those bits. And a form with one operand more than the legacy one reads
//! that operand, operand 1 (the VEX.vvvv register for arithmetic, the
//! register operand of an immediate shift), where the legacy form reads its
//! destination: `vsubsd xmm0, xmm1, xmm2` is `xmm0 = xmm1 - xmm2` with the
//! upper lane of `xmm1`.
//!
//! The lift reuses the legacy lifters on the legacy code with operand 1
//! left out, then reads operand 1 in place of the destination's earlier
//! value: in the values a write computes, as [`Effect::X86Float`]'s
//! `first`, and for a write of part of the destination as the rest of
//! operand 1. A remaining register operand equal to the destination is
//! lifted through a stand-in register and renamed back, so both reads keep
//! their own register. A form the legacy lifters leave opaque, a 256-bit
//! form and an effect this module cannot rename stay opaque.

use std::collections::HashMap;
use std::sync::OnceLock;

use iced_x86::{Code, EncodingKind, Instruction, OpKind, Register};

use super::{
    BinaryOp, Effect, LiftStatus, Location, RegisterName, RegisterSlice, Value, X86FloatOp, binary,
    binary_constant, effective_address_with_absolute, read,
};

const XMM_BITS: u8 = 128;

/// Lift a VEX-encoded XMM instruction, or `None` to leave it to the other
/// lifters. `legacy` lifts a legacy-encoded instruction.
pub(super) fn lift(
    instruction: &Instruction,
    legacy: impl Fn(&Instruction) -> (LiftStatus, Vec<Effect>),
) -> Option<Vec<Effect>> {
    if instruction.encoding() != EncodingKind::VEX {
        return None;
    }
    if let Some(effects) = lift_fused(instruction) {
        return Some(effects);
    }
    let (mut shaped, extra) = shape(instruction)?;
    if !extra {
        // Same operands: only the untracked upper YMM bits differ.
        return exact(&legacy(&shaped));
    }
    let destination = xmm_operand(instruction, 0)?;
    let first = xmm_operand(instruction, 1)?;
    // A remaining register equal to the destination is lifted as a
    // stand-in and renamed back to itself.
    let stand_in = if destination.number() == 15 {
        Register::XMM14
    } else {
        Register::XMM15
    };
    let mut renamed = None;
    for index in 1..shaped.op_count() {
        if shaped.op_kind(index) == OpKind::Register && shaped.op_register(index) == destination {
            renamed = Some(root(destination));
            shaped.set_op_register(index, stand_in);
        }
    }
    let mut effects = exact(&legacy(&shaped))?;
    if first == destination && renamed.is_none() {
        return Some(effects);
    }
    let renames = Renames {
        destination: root(destination),
        first: root(first),
        stand_in: renamed.map(|to| (root(stand_in), to)),
    };
    for effect in &mut effects {
        renames.effect(effect)?;
    }
    Some(effects)
}

/// The legacy instruction a VEX.128 XMM instruction computes the low 128
/// bits of, and whether the VEX form has an extra operand 1 (its first
/// source) that the legacy form left out: operands 2.. moved down by one.
fn shape(instruction: &Instruction) -> Option<(Instruction, bool)> {
    let code = legacy_code(instruction.code())?;
    let mut shaped = *instruction;
    shaped.set_code(code);
    match instruction.op_count().checked_sub(shaped.op_count())? {
        0 => Some((shaped, false)),
        1 if instruction.op_count() >= 2 => {
            for index in 2..instruction.op_count() {
                let kind = instruction.op_kind(index);
                shaped.set_op_kind(index - 1, kind);
                if kind == OpKind::Register {
                    shaped.set_op_register(index - 1, instruction.op_register(index));
                }
            }
            Some((shaped, true))
        }
        _ => None,
    }
}

/// The legacy form of a VEX.128 XMM instruction whose operands it keeps
/// (no first source), for the checks that pick a semantic row.
pub(super) fn same_operand_legacy(instruction: &Instruction) -> Option<Instruction> {
    if instruction.encoding() != EncodingKind::VEX {
        return None;
    }
    match shape(instruction)? {
        (shaped, false) => Some(shaped),
        _ => None,
    }
}

fn exact((status, effects): &(LiftStatus, Vec<Effect>)) -> Option<Vec<Effect>> {
    (*status == LiftStatus::Exact).then(|| effects.clone())
}

fn root(register: Register) -> RegisterName {
    RegisterName::new(&format!("xmm{}", register.number()))
}

fn xmm_operand(instruction: &Instruction, index: u32) -> Option<Register> {
    (instruction.op_kind(index) == OpKind::Register).then_some(())?;
    let register = instruction.op_register(index);
    (register.is_xmm() && register.number() < 16).then_some(register)
}

/// The legacy code of a VEX.128 XMM code: `VEX_Vaddsd_xmm_xmm_xmmm64` is
/// `Addsd_xmm_xmmm64` (operand 1 left out) and `VEX_Vmovaps_xmm_xmmm128`
/// is `Movaps_xmm_xmmm128`. The register and memory forms of VMOVSS and
/// VMOVSD map to the legacy register-or-memory code they share.
fn legacy_code(code: Code) -> Option<Code> {
    static CODES: OnceLock<HashMap<String, Code>> = OnceLock::new();
    let codes = CODES.get_or_init(|| {
        Code::values()
            .filter(|code| !format!("{code:?}").starts_with("VEX_"))
            .filter(|code| !format!("{code:?}").starts_with("EVEX_"))
            .map(|code| (format!("{code:?}"), code))
            .collect()
    });
    let name = format!("{code:?}");
    let rest = name.strip_prefix("VEX_V")?;
    let mut parts = rest.split('_');
    let mnemonic = parts.next()?;
    let operands: Vec<&str> = parts.collect();
    // XMM forms only: no YMM, no general-register-only (BMI) codes.
    if operands.iter().any(|operand| operand.contains("ymm"))
        || !operands.iter().any(|operand| operand.contains("xmm"))
    {
        return None;
    }
    let mut legacy = String::with_capacity(name.len());
    let mut chars = mnemonic.chars();
    legacy.extend(chars.next()?.to_uppercase());
    legacy.push_str(chars.as_str());
    let with = |operands: &[&str]| {
        let mut text = legacy.clone();
        for operand in operands {
            text.push('_');
            text.push_str(operand);
        }
        text
    };
    if let Some(&found) = codes.get(&with(&operands)) {
        return Some(found);
    }
    if operands.len() < 2 {
        return None;
    }
    let mut shorter = operands.clone();
    shorter.remove(1);
    if let Some(&found) = codes.get(&with(&shorter)) {
        return Some(found);
    }
    // VMOVSS and VMOVSD name their memory forms `m32`/`m64`; the legacy
    // codes take a register or memory operand there.
    let widened: Vec<String> = operands
        .iter()
        .map(|operand| match *operand {
            "m32" | "m64" | "m128" => format!("xmm{operand}"),
            other => other.to_owned(),
        })
        .collect();
    let widened: Vec<&str> = widened.iter().map(String::as_str).collect();
    if widened != operands
        && let Some(&found) = codes.get(&with(&widened))
    {
        return Some(found);
    }
    match code {
        Code::VEX_Vmovss_xmm_xmm_xmm => Some(Code::Movss_xmm_xmmm32),
        Code::VEX_Vmovsd_xmm_xmm_xmm => Some(Code::Movsd_xmm_xmmm64),
        _ => None,
    }
}

/// How the legacy lift's registers become the VEX instruction's.
struct Renames {
    destination: RegisterName,
    first: RegisterName,
    /// The stand-in for a source equal to the destination, and that root.
    stand_in: Option<(RegisterName, RegisterName)>,
}

impl Renames {
    /// The root a read of `name` in the legacy lift reads in the VEX form.
    fn read(&self, name: &RegisterName) -> Option<RegisterName> {
        if *name == self.destination {
            return Some(self.first.clone());
        }
        match &self.stand_in {
            Some((stand_in, to)) if name == stand_in => Some(to.clone()),
            _ => None,
        }
    }

    fn effect(&self, effect: &mut Effect) -> Option<()> {
        match effect {
            Effect::Write {
                destination, value, ..
            } => {
                self.value(value)?;
                let Location::Register { slice } = destination else {
                    return Some(());
                };
                if self
                    .stand_in
                    .as_ref()
                    .is_some_and(|(from, _)| slice.root == *from)
                {
                    return None;
                }
                if slice.root != self.destination || (slice.low_bit == 0 && slice.bits == XMM_BITS)
                {
                    return Some(());
                }
                // Part of the destination: the rest is the first source's.
                let whole = RegisterSlice {
                    root: slice.root.clone(),
                    low_bit: 0,
                    bits: XMM_BITS,
                };
                let merged = merge_into(
                    read(Location::Register {
                        slice: RegisterSlice {
                            root: self.first.clone(),
                            low_bit: 0,
                            bits: XMM_BITS,
                        },
                    }),
                    std::mem::replace(value, Value::Constant { value: 0, bits: 8 }),
                    slice.low_bit,
                    slice.bits,
                )?;
                *destination = Location::Register { slice: whole };
                *value = merged;
                Some(())
            }
            Effect::X86Float {
                op,
                register,
                source,
                first,
                ..
            } => {
                if first.is_some() || op.to_integer() || register.root != self.destination {
                    return None;
                }
                self.value(source)?;
                if op.reads_register() && self.first != self.destination {
                    *first = Some(Box::new(RegisterSlice {
                        root: self.first.clone(),
                        low_bit: 0,
                        bits: XMM_BITS,
                    }));
                } else if !op.reads_register() && self.first != self.destination {
                    // The form reads only its source: operand 1 is unused.
                    return None;
                }
                Some(())
            }
            _ => None,
        }
    }

    fn value(&self, value: &mut Value) -> Option<()> {
        match value {
            Value::Read { location } => match location.as_mut() {
                Location::Register { slice } => {
                    if let Some(to) = self.read(&slice.root) {
                        slice.root = to;
                    }
                    Some(())
                }
                Location::Memory { .. } => Some(()),
            },
            Value::ReadMemoryLanes { .. } | Value::Constant { .. } | Value::Address { .. } => {
                Some(())
            }
            Value::Extend { value, .. }
            | Value::ByteSwap { value, .. }
            | Value::CountLeadingZeros { value, .. }
            | Value::RepeatLane { value, .. }
            | Value::PackedShiftLeft { value, .. } => self.value(value),
            Value::MultiplyHigh { left, right, .. }
            | Value::Binary { left, right, .. }
            | Value::PackedBinary { left, right, .. } => {
                self.value(left)?;
                self.value(right)
            }
            Value::Select {
                condition,
                when_true,
                when_false,
                ..
            } => {
                if !matches!(condition, super::SelectCondition::X86 { .. }) {
                    return None;
                }
                self.value(when_true)?;
                self.value(when_false)
            }
            // No VEX form maps to it: VBLENDVPS names its mask register.
            Value::PackedBlend { .. }
            | Value::MipsDivide { .. }
            | Value::Arm32Add8Ge { .. }
            | Value::Arm32Select8 { .. }
            | Value::Aarch64Aes { .. }
            | Value::Aarch64Intrinsic { .. }
            | Value::X87 { .. } => None,
        }
    }
}

/// `whole` with bits `low..low + bits` replaced by `part` (a value of
/// `bits`), as 128-bit shifts and ORs.
fn merge_into(whole: Value, part: Value, low: u8, bits: u8) -> Option<Value> {
    let top = u16::from(low) + u16::from(bits);
    if bits == 0 || top > u16::from(XMM_BITS) {
        return None;
    }
    let wide = u16::from(XMM_BITS);
    let mut merged = binary_constant(
        BinaryOp::ShiftLeft,
        Value::Extend {
            value: Box::new(part),
            bits: wide,
            signed: false,
        },
        u64::from(low),
        wide,
    );
    if top < wide {
        let above = binary_constant(
            BinaryOp::ShiftLeft,
            binary_constant(BinaryOp::ShiftRight, whole.clone(), u64::from(top), wide),
            u64::from(top),
            wide,
        );
        merged = binary(BinaryOp::Or, above, merged, wide);
    }
    if low > 0 {
        let shift = u64::from(wide - u16::from(low));
        let below = binary_constant(
            BinaryOp::ShiftRight,
            binary_constant(BinaryOp::ShiftLeft, whole, shift, wide),
            shift,
            wide,
        );
        merged = binary(BinaryOp::Or, below, merged, wide);
    }
    Some(merged)
}

/// VFMADD, VFMSUB, VFNMADD and VFNMSUB in the 132, 213 and 231 orders, SS,
/// SD, PS and PD on XMM registers (FMA3, VEX.128). With the destination
/// `d`, operand 1 `s2` and operand 2 `s3` (register or memory): 132
/// multiplies `d` by `s3` and adds `s2`, 213 multiplies `s2` by `d` and
/// adds `s3`, 231 multiplies `s2` by `s3` and adds `d`.
fn lift_fused(instruction: &Instruction) -> Option<Vec<Effect>> {
    let name = format!("{:?}", instruction.mnemonic());
    let (negate_product, negate_addend, rest) = [
        ("Vfmadd", false, false),
        ("Vfmsub", false, true),
        ("Vfnmadd", true, false),
        ("Vfnmsub", true, true),
    ]
    .into_iter()
    .find_map(|(prefix, product, addend)| {
        name.strip_prefix(prefix)
            .map(|rest| (product, addend, rest))
    })?;
    // Not VFMADDSUB/VFMSUBADD, whose names continue differently.
    let (order, kind) = rest.split_at_checked(3)?;
    let (bits, packed) = match kind {
        "ss" => (32u8, false),
        "sd" => (64, false),
        "ps" => (32, true),
        "pd" => (64, true),
        _ => return None,
    };
    if instruction.op_count() != 3 {
        return None;
    }
    let destination = xmm_operand(instruction, 0)?;
    let second = xmm_operand(instruction, 1)?;
    let width = if packed { XMM_BITS } else { bits };
    let lane = |register: Register| {
        read(Location::Register {
            slice: RegisterSlice {
                root: root(register),
                low_bit: 0,
                bits: width,
            },
        })
    };
    let third = match instruction.op2_kind() {
        OpKind::Register => lane(xmm_operand(instruction, 2)?),
        OpKind::Memory => read(Location::Memory {
            address: effective_address_with_absolute(instruction, true)?,
            bits: width.into(),
        }),
        _ => return None,
    };
    let (d, s2) = (lane(destination), lane(second));
    let operands = match order {
        "132" => vec![d, third, s2],
        "213" => vec![s2, d, third],
        "231" => vec![s2, third, d],
        _ => return None,
    };
    let op = if packed {
        X86FloatOp::PackedFusedMultiplyAdd {
            negate_product,
            negate_addend,
        }
    } else {
        X86FloatOp::FusedMultiplyAdd {
            negate_product,
            negate_addend,
        }
    };
    Some(vec![Effect::X86FusedMultiplyAdd {
        op,
        bits: bits.into(),
        register: RegisterSlice {
            root: root(destination),
            low_bit: 0,
            bits: XMM_BITS,
        },
        operands,
    }])
}

/// Whether IR schema 63 lifts the instruction and the earlier schemas do
/// not: a VEX-encoded fused multiply-add or VEX.128 form this module lifts.
pub(super) fn lifts(instruction: &Instruction) -> bool {
    instruction.encoding() == EncodingKind::VEX
        && lift(instruction, |legacy| {
            super::x86_core::lift(legacy, super::X86_MXCSR_IR_SCHEMA_VERSION)
        })
        .is_some()
}

#[cfg(test)]
#[path = "x86_vex_tests.rs"]
mod tests;
