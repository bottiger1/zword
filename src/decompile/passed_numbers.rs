//! What the XMM argument registers hold where a function calls or jumps to
//! another: whether the caller leaves a `float` there, a `double`, or
//! something its code does not tell.
//!
//! MOVSS stores the low 32 bits of a register. They are a `float`, or the low
//! half of a `double` (`memcpy(&f, &d, 4)`), and the code of the function that
//! stores them does not say which; that of its callers may. This pass follows
//! the registers along every path of a caller (the lifted blocks, a resolved
//! switch included) and names a number only for the instructions
//! [`after`] lists. Anything else, and two paths that differ, is
//! [`Passed::Other`]: nothing is claimed of it.

use std::collections::BTreeMap;

use iced_x86::{Decoder, DecoderOptions, Instruction, Mnemonic, OpKind, Register};

use super::xmm_results::{Abi, MAX_PASSES, Sites, Step, call_slot, entry_block, step};
use crate::ir::{ControlTarget, Effect, FunctionIr};

/// What an XMM register holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Passed {
    /// Zero in every bit: 0 of any type.
    Zero,
    /// A `float` in the low 32 bits, loaded, moved from a general register or
    /// computed, with nothing of another value above it.
    Single,
    /// A `float` computed in the low 32 bits of a register that held
    /// something else, which may still be above it.
    LowSingle,
    /// As `Single`, a `double` in the low 64 bits.
    Double,
    /// The 8 bytes MOVSD loaded: a `double`, or two `float`s.
    Loaded,
    /// What the function received in this XMM register.
    Received(u8),
    /// What the function at this address left in XMM0.
    Result(u64),
    /// Something else, or not known.
    Other,
}

impl Passed {
    fn joined(self, other: Self) -> Self {
        use Passed::*;
        match (self, other) {
            (same, other) if same == other => same,
            (Zero, number @ (Single | LowSingle | Double))
            | (number @ (Single | LowSingle | Double), Zero) => number,
            (Single, LowSingle) | (LowSingle, Single) => LowSingle,
            _ => Other,
        }
    }

    /// Whether the low 32 bits are a `float`, zero counting as one.
    fn low_single(self) -> bool {
        matches!(self, Self::Zero | Self::Single | Self::LowSingle)
    }

    /// The register after an operation that wrote `number` to its low lane,
    /// the lanes above being those of `self`.
    fn with_low(self, number: Self) -> Self {
        match (self, number) {
            (Self::Zero | Self::Single | Self::Double | Self::Loaded, _) => number,
            (_, Self::Single) => Self::LowSingle,
            _ => Self::Other,
        }
    }
}

/// The XMM registers XMM0 to XMM7 at each call of `ir` and at each jump out
/// of it or back to its entry, by the instruction's address. `part`: `ir` is a
/// part of another function, which received nothing. `resumed` are the blocks
/// that code outside `ir` also goes to (landing pads). Empty when the analysis
/// does not settle.
pub(super) fn passed_numbers(
    ir: &FunctionIr,
    abi: Abi,
    part: bool,
    resumed: &[u64],
) -> BTreeMap<u64, [Passed; 8]> {
    let index: BTreeMap<u64, usize> = ir
        .blocks
        .iter()
        .enumerate()
        .map(|(position, block)| (block.start, position))
        .collect();
    let mut entry = [Passed::Other; 16];
    if !part {
        for (register, held) in entry.iter_mut().enumerate().take(abi.arguments()) {
            *held = Passed::Received(register as u8);
        }
    }
    let mut held_in: Vec<Option<[Passed; 16]>> = vec![None; ir.blocks.len()];
    if let Some(first) = held_in.get_mut(entry_block(ir)) {
        *first = Some(entry);
    }
    for start in resumed {
        if let Some(&position) = index.get(start) {
            held_in[position] = Some([Passed::Other; 16]);
        }
    }
    let mut found = BTreeMap::new();
    let mut settled = false;
    for _ in 0..=MAX_PASSES {
        let report = settled;
        let mut changed = false;
        for (position, block) in ir.blocks.iter().enumerate() {
            let Some(mut held) = held_in[position] else {
                continue;
            };
            for instruction in &block.instructions {
                let leaves = instruction.effects.iter().any(|effect| match effect {
                    Effect::Call { .. } | Effect::AbiCall { .. } => true,
                    Effect::Branch {
                        target: ControlTarget::Direct { address },
                        ..
                    } => *address == ir.entry || !index.contains_key(address),
                    _ => false,
                });
                if report && leaves {
                    found.insert(
                        instruction.address,
                        std::array::from_fn(|register| held[register]),
                    );
                }
                match step(instruction, ir.schema_version, &Sites::NONE) {
                    Step::Plain { writes: 0, .. } => {}
                    Step::Plain { writes, .. } => {
                        let after = crate::ir::decode_hex(instruction.bytes.as_str())
                            .and_then(|bytes| {
                                let decoded = Decoder::with_ip(
                                    64,
                                    &bytes,
                                    instruction.address,
                                    DecoderOptions::NONE,
                                )
                                .decode();
                                after(&decoded, &held)
                            })
                            .filter(|&(register, _)| writes == 1 << register);
                        for (register, held) in held.iter_mut().enumerate() {
                            if writes & (1 << register) != 0 {
                                *held = Passed::Other;
                            }
                        }
                        if let Some((register, value)) = after {
                            held[register] = value;
                        }
                    }
                    Step::Call { kept, .. } => {
                        for (register, held) in held.iter_mut().enumerate() {
                            if abi.volatile() & !kept & (1 << register) != 0 {
                                *held = Passed::Other;
                            }
                        }
                        let callee = instruction.effects.iter().find_map(|effect| match effect {
                            Effect::Call {
                                target: ControlTarget::Direct { address },
                            }
                            | Effect::AbiCall {
                                target: ControlTarget::Direct { address },
                                ..
                            } => Some(*address),
                            _ => None,
                        });
                        if kept & 1 == 0
                            && call_slot(instruction).is_none()
                            && let Some(callee) = callee
                        {
                            held[0] = Passed::Result(callee);
                        }
                    }
                    Step::Unknown => held = [Passed::Other; 16],
                }
            }
            for next in (block.successors.iter()).filter_map(|start| index.get(start).copied()) {
                let merged = match held_in[next] {
                    None => held,
                    Some(known) => {
                        std::array::from_fn(|register| known[register].joined(held[register]))
                    }
                };
                if held_in[next] != Some(merged) {
                    held_in[next] = Some(merged);
                    changed = true;
                }
            }
        }
        if report {
            break;
        }
        settled = !changed;
    }
    if !settled {
        found.clear();
    }
    found
}

fn xmm_index(register: Register) -> Option<usize> {
    register
        .is_xmm()
        .then(|| register.number())
        .filter(|&index| index < 16)
}

/// The XMM register `instruction` writes and what it holds then, `held` being
/// the registers before. `None` for an instruction not listed here.
fn after(instruction: &Instruction, held: &[Passed; 16]) -> Option<(usize, Passed)> {
    use Mnemonic::*;
    if instruction.op0_kind() != OpKind::Register {
        return None;
    }
    let to = xmm_index(instruction.op0_register())?;
    let last = instruction.op_count().checked_sub(1)?;
    let memory = instruction.op_kind(last) == OpKind::Memory;
    let register = |operand: u32| {
        (instruction.op_kind(operand) == OpKind::Register)
            .then(|| xmm_index(instruction.op_register(operand)))
            .flatten()
    };
    // The register whose upper lanes stay: the one written, or the first
    // source of a VEX form with three operands.
    let under = match last {
        1 => held[to],
        2 => register(1).map_or(Passed::Other, |index| held[index]),
        _ => Passed::Other,
    };
    let source = register(last).map_or(Passed::Other, |index| held[index]);
    let value = match instruction.mnemonic() {
        Movaps | Movapd | Movups | Movupd | Movdqa | Movdqu | Vmovaps | Vmovapd | Vmovups
        | Vmovupd | Vmovdqa | Vmovdqu
            if !memory =>
        {
            source
        }
        Movss | Vmovss if memory => Passed::Single,
        Movss | Vmovss if source.low_single() => under.with_low(Passed::Single),
        Movsd | Vmovsd if memory => Passed::Loaded,
        // `movd` takes 32 bits, which a `double` is not.
        Movd | Vmovd => Passed::Single,
        Addss | Subss | Mulss | Divss | Minss | Maxss | Sqrtss | Rsqrtss | Rcpss | Cvtsd2ss
        | Cvtsi2ss | Vaddss | Vsubss | Vmulss | Vdivss | Vminss | Vmaxss | Vsqrtss | Vcvtsd2ss
        | Vcvtsi2ss
            if last <= 2 =>
        {
            under.with_low(Passed::Single)
        }
        Vfmadd132ss | Vfmadd213ss | Vfmadd231ss | Vfmsub132ss | Vfmsub213ss | Vfmsub231ss
        | Vfnmadd132ss | Vfnmadd213ss | Vfnmadd231ss | Vfnmsub132ss | Vfnmsub213ss
        | Vfnmsub231ss => held[to].with_low(Passed::Single),
        Addsd | Subsd | Mulsd | Divsd | Minsd | Maxsd | Sqrtsd | Cvtss2sd | Cvtsi2sd | Vaddsd
        | Vsubsd | Vmulsd | Vdivsd | Vminsd | Vmaxsd | Vsqrtsd | Vcvtss2sd | Vcvtsi2sd
            if last <= 2 =>
        {
            under.with_low(Passed::Double)
        }
        // Packed conversions compilers use on one number.
        Cvtdq2ps | Vcvtdq2ps if source == Passed::Single => Passed::Single,
        Cvtpd2ps | Vcvtpd2ps if source == Passed::Double => Passed::Single,
        Xorps | Xorpd | Pxor | Vxorps | Vxorpd | Vpxor
            if register(last).is_some()
                && register(last) == (if last == 1 { Some(to) } else { register(1) }) =>
        {
            Passed::Zero
        }
        // The sign changed or cleared by a constant: a `float` if it was one.
        Andps | Xorps | Vandps | Vxorps
            if memory && last <= 2 && matches!(under, Passed::Received(_) | Passed::Result(_)) =>
        {
            under
        }
        // The same of a number known here, or one of two chosen by a mask:
        // with a `float` on either side it is one.
        Andps | Andnps | Orps | Xorps | Vandps | Vandnps | Vorps | Vxorps | Pand | Pandn | Por
        | Pxor
            if last <= 2
                && (matches!(under, Passed::Single | Passed::LowSingle)
                    || matches!(source, Passed::Single | Passed::LowSingle)) =>
        {
            match (under, source) {
                (Passed::Double | Passed::Loaded, _) | (_, Passed::Double | Passed::Loaded) => {
                    Passed::Other
                }
                (Passed::Single, _) if memory => Passed::Single,
                (Passed::Single | Passed::Zero, Passed::Single | Passed::Zero) => Passed::Single,
                _ => Passed::LowSingle,
            }
        }
        _ => return None,
    };
    Some((to, value))
}

#[cfg(test)]
#[path = "passed_numbers_tests.rs"]
mod tests;
