//! The routine of an x86-64 ELF image that resumes unwinding, found by
//! what calls it rather than by name.
//!
//! An image that links the unwinder statically and is stripped calls a
//! routine with no name at the end of every cleanup landing pad: the pad
//! runs the destructors of its frame and hands the exception object it was
//! entered with back to the unwinder, which continues in an outer frame and
//! never returns to the pad (Itanium C++ ABI "Exception Handling": a
//! landing pad is entered with the exception object in the first return
//! register, `rax`; a cleanup ends in `_Unwind_Resume(object)`). Neither the
//! name table nor a proof over the routine's body can say it does not
//! return: it ends by installing another frame's context.
//!
//! A landing pad whose call-site rows are all cleanups (action 0) has
//! nothing else to pass its exception object to. This module follows each
//! such pad's first instructions from its entry, tracking which registers
//! and frame slots still hold the value `rax` had there, up to the first
//! direct call whose first argument register (`rdi`) holds it. It does not
//! go past a call that does not return, such as the `__stack_chk_fail` a
//! function with a stack canary ends in: one known by its name ends the path,
//! and so does the end of the code's row in the unwind table, where the next
//! function's code follows, whose registers hold something else. A routine
//! that [`MIN_PADS`] distinct pads end with in this way is taken to resume
//! unwinding. That is an inference from the image's own tables and code,
//! and the graph warning of each call states it as one.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{
    Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess,
    OpKind, Register,
};

use crate::image::Image;

/// Distinct cleanup landing pads that must end in a call to a routine for
/// it to be taken as the one that resumes unwinding.
pub(crate) const MIN_PADS: usize = 8;
/// Instructions followed from one landing pad, over all its paths.
const MAX_PAD_INSTRUCTIONS: usize = 96;
/// Bytes read at once where decoding starts or continues after a jump.
const WINDOW: usize = 256;

/// Registers a call may change under the System V AMD64 convention.
const CALLER_SAVED: [Register; 9] = [
    Register::RAX,
    Register::RCX,
    Register::RDX,
    Register::RSI,
    Register::RDI,
    Register::R8,
    Register::R9,
    Register::R10,
    Register::R11,
];

/// Where the exception object is held on one path of a pad.
#[derive(Clone, Default)]
struct Holders {
    registers: BTreeSet<Register>,
    /// Frame slots by base register (`rsp` or `rbp`) and displacement.
    slots: BTreeSet<(Register, i64)>,
}

/// Every routine that at least [`MIN_PADS`] cleanup landing pads of the
/// image's call-site tables end with, passing it their exception object,
/// with the number of such pads.
pub(crate) fn routines(image: &Image) -> BTreeMap<u64, usize> {
    let mut pads = BTreeSet::new();
    for table in image.elf_x64_call_site_tables().values() {
        for (pad, cleanup) in table.landing_pads() {
            if cleanup {
                pads.insert(pad);
            }
        }
    }
    let mut counts: BTreeMap<u64, usize> = BTreeMap::new();
    let rows: BTreeMap<u64, u64> = (image.x64_function_rows().unwrap_or_default().into_iter())
        .map(|(start, end, _)| (start, end))
        .collect();
    for pad in pads {
        for target in sinks(image, &rows, pad) {
            *counts.entry(target).or_default() += 1;
        }
    }
    counts.retain(|_, count| *count >= MIN_PADS);
    counts
}

/// The targets of the direct calls that the code from `pad` reaches with
/// the pad's entry `rax` in `rdi`, following each path up to the first such
/// call, within the unwind rows `rows` (start and end).
fn sinks(image: &Image, rows: &BTreeMap<u64, u64>, pad: u64) -> BTreeSet<u64> {
    let mut found = BTreeSet::new();
    let mut info = InstructionInfoFactory::new();
    let mut pending = vec![(
        pad,
        Holders {
            registers: BTreeSet::from([Register::RAX]),
            slots: BTreeSet::new(),
        },
    )];
    let mut seen = BTreeSet::new();
    let mut budget = MAX_PAD_INSTRUCTIONS;
    'paths: while let Some((start, mut holders)) = pending.pop() {
        if !seen.insert(start) {
            continue;
        }
        let Some(end) = (rows.range(..=start).next_back())
            .map(|(_, &end)| end)
            .filter(|&end| start < end)
        else {
            continue;
        };
        let Ok(bytes) = image.read_code(start, WINDOW) else {
            continue;
        };
        let mut decoder = Decoder::with_ip(64, &bytes, start, DecoderOptions::NONE);
        while decoder.can_decode() {
            if budget == 0 {
                break 'paths;
            }
            if decoder.ip() >= end {
                continue 'paths;
            }
            budget -= 1;
            let instruction = decoder.decode();
            if instruction.is_invalid() {
                continue 'paths;
            }
            match instruction.flow_control() {
                FlowControl::Call => {
                    if holders.registers.contains(&Register::RDI) {
                        if instruction.is_call_near() {
                            found.insert(instruction.near_branch_target());
                        }
                        continue 'paths;
                    }
                    if crate::analysis::named_noreturn(image, instruction.near_branch_target()) {
                        continue 'paths;
                    }
                    for register in CALLER_SAVED {
                        holders.registers.remove(&register);
                    }
                }
                FlowControl::IndirectCall => {
                    if holders.registers.contains(&Register::RDI) {
                        continue 'paths;
                    }
                    for register in CALLER_SAVED {
                        holders.registers.remove(&register);
                    }
                }
                FlowControl::Next => track(&instruction, &mut holders, &mut info),
                FlowControl::ConditionalBranch => {
                    pending.push((instruction.near_branch_target(), holders.clone()));
                }
                FlowControl::UnconditionalBranch if instruction.is_jmp_short_or_near() => {
                    pending.push((instruction.near_branch_target(), holders));
                    continue 'paths;
                }
                _ => continue 'paths,
            }
            if holders.registers.is_empty() && holders.slots.is_empty() {
                continue 'paths;
            }
        }
    }
    found
}

/// A frame slot operand: `[rsp + d]` or `[rbp + d]` with no index.
fn slot(instruction: &Instruction, operand: u32) -> Option<(Register, i64)> {
    (instruction.op_kind(operand) == OpKind::Memory
        && matches!(instruction.memory_base(), Register::RSP | Register::RBP)
        && instruction.memory_index() == Register::None
        && instruction.segment_prefix() == Register::None)
        .then(|| {
            (
                instruction.memory_base(),
                instruction.memory_displacement64() as i64,
            )
        })
}

fn is_gpr64(operand: OpKind, register: Register) -> bool {
    operand == OpKind::Register && register.is_gpr64()
}

/// Move the exception object through one instruction that falls through.
fn track(instruction: &Instruction, holders: &mut Holders, info: &mut InstructionInfoFactory) {
    if instruction.mnemonic() == Mnemonic::Mov && instruction.op_count() == 2 {
        let (to, from) = (instruction.op0_kind(), instruction.op1_kind());
        if is_gpr64(to, instruction.op0_register()) && is_gpr64(from, instruction.op1_register()) {
            if holders.registers.contains(&instruction.op1_register()) {
                holders.registers.insert(instruction.op0_register());
            } else {
                holders.registers.remove(&instruction.op0_register());
            }
            return;
        }
        if let Some(slot) = slot(instruction, 0)
            && is_gpr64(from, instruction.op1_register())
        {
            if holders.registers.contains(&instruction.op1_register()) {
                holders.slots.insert(slot);
            } else {
                holders.slots.remove(&slot);
            }
            return;
        }
        if is_gpr64(to, instruction.op0_register())
            && let Some(slot) = slot(instruction, 1)
            && instruction.memory_size().size() == 8
        {
            if holders.slots.contains(&slot) {
                holders.registers.insert(instruction.op0_register());
            } else {
                holders.registers.remove(&instruction.op0_register());
            }
            return;
        }
    }
    let info = info.info(instruction);
    for used in info.used_registers() {
        if matches!(
            used.access(),
            OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
        ) {
            let register = used.register().full_register();
            holders.registers.remove(&register);
            if register == Register::RSP {
                holders.slots.retain(|(base, _)| *base != Register::RSP);
            }
        }
    }
    for used in info.used_memory() {
        if matches!(
            used.access(),
            OpAccess::Write | OpAccess::CondWrite | OpAccess::ReadWrite | OpAccess::ReadCondWrite
        ) {
            holders.slots.retain(|&(base, displacement)| {
                base != used.base() || displacement != used.displacement() as i64
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tests/fixtures/elf_resume/resume.so` (see its README): nine
    /// functions with a cleanup each, whose landing pads end by passing
    /// their exception object to a routine of the image that has no name.
    #[test]
    fn the_routine_cleanup_pads_end_with_is_found() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_resume/resume.so");
        let image = Image::open(&path).unwrap();
        let found = routines(&image);
        assert_eq!(found.len(), 1, "{found:x?}");
        let (&routine, &pads) = found.iter().next().unwrap();
        assert!(pads >= 9, "{pads}");
        assert_eq!(image.elf_x64_resume_routine(routine), Some(pads));
        assert!(!image.noreturn_names().entries.contains_key(&routine));
    }

    /// `tests/fixtures/elf_resume_guard` (see its README): each cold part
    /// ends in a call of `__stack_chk_fail`. The code behind it is another
    /// function's, which passes the address of an object to `note` in the
    /// register that held the exception object before. `note` returns.
    #[test]
    fn the_code_behind_a_stack_check_is_not_the_pads() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_resume_guard/guard.so");
        let image = Image::open(&path).unwrap();
        // 9 pads of `single_*` and 18 of `inner_*` end in `_Unwind_Resume`.
        assert_eq!(routines(&image), BTreeMap::from([(0x690, 27)]));
    }

    /// Code that calls the routine, traversed as a function of its own (as
    /// a sweep does with a part it finds no owner for), stops at the call.
    #[test]
    fn a_call_to_the_routine_does_not_return() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_resume/resume.so");
        let image = Image::open(&path).unwrap();
        let (&routine, _) = routines(&image).iter().next().unwrap();
        let pad = image
            .elf_x64_call_site_tables()
            .values()
            .flat_map(|table| table.landing_pads())
            .find(|&(_, cleanup)| cleanup)
            .unwrap()
            .0;
        let graph = crate::analysis::analyze_function(
            &image,
            pad,
            crate::analysis::Limits {
                max_instructions: 64,
                max_blocks: 16,
            },
        )
        .unwrap();
        let call = graph
            .blocks
            .iter()
            .flat_map(|block| &block.instructions)
            .find(|record| record.flow == "call")
            .unwrap();
        assert!(call.successors.is_empty(), "{graph:#?}");
        let expected = format!(
            "noreturn: call at 0x{:x} to 0x{routine:x}: it resumes unwinding",
            call.address
        );
        assert!(
            graph
                .warnings
                .iter()
                .any(|warning| warning.starts_with(&expected)),
            "{:?}",
            graph.warnings
        );
    }

    /// The image of `elf_cold` imports its unwinder: its pads call a PLT
    /// stub with a name, and fewer than [`MIN_PADS`] of them.
    #[test]
    fn too_few_pads_name_no_routine() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/elf_cold/cold.so");
        let image = Image::open(&path).unwrap();
        assert!(routines(&image).is_empty());
    }
}
