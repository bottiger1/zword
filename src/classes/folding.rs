//! What tells a function that classes have from a common base from functions
//! of theirs with the same code, of which a linker or a compiler kept one.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register,
};

use super::{Abi, ClassModel, Data, SlotTarget};
use crate::image::Image;

/// Bytes of a function read.
const READ: usize = 256;
/// Instructions of the shortest functions, which are compared.
const SHORT: usize = 6;
/// Slot functions beyond the first of their code that show that equal
/// functions stay apart.
const COPIES: usize = 3;

/// The deleting destructors among the functions in slots, and whether equal
/// functions were left apart: `(deleting, apart)`.
pub(super) fn read(image: &Image, data: &Data, model: &ClassModel) -> (BTreeSet<u64>, bool) {
    let mut deleting = BTreeSet::new();
    if model.architecture != "x86_64" {
        return (deleting, false);
    }
    let mut short: BTreeMap<Vec<u8>, usize> = BTreeMap::new();
    for &function in model.slot_functions.keys() {
        let Ok(bytes) = image.read_code(function, READ) else {
            continue;
        };
        let found = match model.abi {
            Abi::Msvc => msvc_deleting(&bytes, function),
            _ => itanium_deleting(image, data, &bytes, function),
        };
        if found {
            deleting.insert(function);
        }
        if let Some(code) = short_code(&bytes, function) {
            *short.entry(code).or_default() += 1;
        }
    }
    // A compiler folds equal functions of one source file without the linker,
    // so copies prove nothing where GCC may have built the image.
    let copies: usize = short.values().map(|count| count - 1).sum();
    (deleting, model.abi == Abi::Msvc && copies >= COPIES)
}

fn decode(bytes: &[u8], at: u64) -> impl Iterator<Item = Instruction> + '_ {
    let mut decoder = Decoder::with_ip(64, bytes, at, DecoderOptions::NONE);
    std::iter::from_fn(move || decoder.can_decode().then(|| decoder.decode()))
        .take_while(|instruction| !instruction.is_invalid())
}

/// `test dl, 1` or `test bl, 1` before a branch, in the code up to the first
/// return: the flags argument of MSVC's `??_G` and `??_E`.
fn msvc_deleting(bytes: &[u8], at: u64) -> bool {
    let body: Vec<Instruction> = decode(bytes, at)
        .take_while(|instruction| instruction.flow_control() != FlowControl::Return)
        .collect();
    body.windows(2).any(|pair| {
        matches!(pair[0].code(), Code::Test_rm8_imm8 | Code::Test_AL_imm8)
            && pair[0].op0_kind() == OpKind::Register
            && matches!(pair[0].immediate8(), 1 | 2)
            && pair[1].flow_control() == FlowControl::ConditionalBranch
    })
}

/// A call or a jump to `operator delete` in the code up to the first return
/// or jump away.
fn itanium_deleting(image: &Image, data: &Data, bytes: &[u8], at: u64) -> bool {
    let deletes = |instruction: &Instruction| {
        let slot = if instruction.op0_kind() == OpKind::NearBranch64 {
            let target = instruction.near_branch_target();
            // The PLT entry: a jump through the slot of the import.
            let Ok(stub) = image.read_code(target, 16) else {
                return false;
            };
            decode(&stub, target)
                .take(3)
                .find(|jump| jump.is_jmp_near_indirect() && jump.is_ip_rel_memory_operand())
                .map(|jump| jump.ip_rel_memory_address())
        } else {
            (instruction.is_ip_rel_memory_operand()).then(|| instruction.ip_rel_memory_address())
        };
        slot.and_then(|slot| data.bound(slot))
            .is_some_and(|name| name.starts_with("_ZdlPv"))
    };
    for instruction in decode(bytes, at) {
        match instruction.flow_control() {
            FlowControl::Return => return false,
            FlowControl::UnconditionalBranch | FlowControl::IndirectBranch => {
                return deletes(&instruction);
            }
            FlowControl::Call | FlowControl::IndirectCall if deletes(&instruction) => return true,
            _ => {}
        }
    }
    false
}

/// The bytes of a function of a few instructions that means the same at
/// every address: no call, no jump, no address of its own.
fn short_code(bytes: &[u8], at: u64) -> Option<Vec<u8>> {
    for (position, instruction) in decode(bytes, at).take(SHORT).enumerate() {
        if instruction.flow_control() == FlowControl::Return {
            let end = (instruction.next_ip() - at) as usize;
            return (position < SHORT).then(|| bytes[..end].to_vec());
        }
        if instruction.flow_control() != FlowControl::Next
            || instruction.is_ip_rel_memory_operand()
            || instruction.mnemonic() == Mnemonic::Mov
                && instruction.op1_kind() == OpKind::Immediate64
            || instruction.memory_base() == Register::RSP
        {
            return None;
        }
    }
    None
}

/// Whether the function in `slot` of `table` is a destructor: a deleting one,
/// or the one before it, which is the complete destructor of the Itanium ABI.
/// Each class has its own.
pub(super) fn destructor(model: &ClassModel, table: usize, slot: usize) -> bool {
    let deleting = |slot: usize| matches!(model.vtables[table].slots.get(slot), Some(SlotTarget::Code(function)) if model.deleting.contains(function));
    deleting(slot) || model.abi != Abi::Msvc && deleting(slot + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flags_test_is_a_deleting_destructor_and_a_short_function_has_its_bytes() {
        // push rbx; sub rsp,20h; mov rbx,rcx; test dl,1; je +5; call; ...; ret
        let deleting = [
            0x40, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b, 0xd9, 0xf6, 0xc2, 1, 0x74, 5, 0xe8, 0,
            0, 0, 0, 0xc3,
        ];
        assert!(msvc_deleting(&deleting, 0x1000));
        assert_eq!(short_code(&deleting, 0x1000), None);
        // xor eax,eax; ret, and what lies behind it.
        assert!(!msvc_deleting(
            &[0x33, 0xc0, 0xc3, 0xf6, 0xc2, 1, 0x74, 0],
            0x1000
        ));
        let zero = short_code(&[0x33, 0xc0, 0xc3, 0xcc], 0x1000);
        assert_eq!(zero.as_deref(), Some(&[0x33, 0xc0, 0xc3][..]));
        // lea rax,[rip+8]; ret
        assert_eq!(short_code(&[0x48, 0x8d, 5, 8, 0, 0, 0, 0xc3], 0x1000), None);
    }
}
