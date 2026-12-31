//! Functions of several classes with the same code, of which a linker or a
//! compiler kept one, that are known not to come from a common base.

use std::collections::BTreeSet;

use iced_x86::{Code, Decoder, DecoderOptions, FlowControl, Instruction, OpKind};

use super::present::{endless, runtime_stub};
use super::{Abi, ClassModel, Data, SlotTarget};
use crate::function_index::FunctionIndex;
use crate::image::Image;

/// Bytes of a function read.
const READ: usize = 256;
/// The deleting destructors among the functions in slots.
pub(super) fn deleting_destructors(
    image: &Image,
    data: &Data,
    model: &ClassModel,
) -> BTreeSet<u64> {
    if model.architecture != "x86_64" {
        return BTreeSet::new();
    }
    (model.slot_functions.keys().copied())
        .filter(|&function| {
            image
                .read_code(function, READ)
                .is_ok_and(|bytes| match model.abi {
                    Abi::Msvc => msvc_deleting(&bytes, function),
                    _ => itanium_deleting(image, data, &bytes, function),
                })
        })
        .collect()
}

/// The routines in slots of several classes that stand for pure virtual
/// functions, by their name or their code. A function of one class is left
/// to it.
pub(super) fn pure_routines(
    image: &Image,
    index: &FunctionIndex,
    model: &ClassModel,
) -> BTreeSet<u64> {
    let named = |function: u64| {
        let function = index.at_entry(function)?;
        let name = index.function_name(&function)?;
        name.inferred_from
            .is_none()
            .then(|| super::itanium::pure_routine(name.name))
    };
    (model.slot_functions.keys().copied())
        .filter(|&function| {
            model
                .holding_classes(function)
                .is_none_or(|classes| classes.len() > 1)
                && named(function).unwrap_or_else(|| {
                    endless(image, function)
                        .is_some_and(|code| runtime_stub(image, function, &code))
                })
        })
        .collect()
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
    fn a_flags_test_before_a_branch_is_a_deleting_destructor() {
        // push rbx; sub rsp,20h; mov rbx,rcx; test dl,1; je +5; call; ...; ret
        let deleting = [
            0x40, 0x53, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b, 0xd9, 0xf6, 0xc2, 1, 0x74, 5, 0xe8, 0,
            0, 0, 0, 0xc3,
        ];
        assert!(msvc_deleting(&deleting, 0x1000));
        // xor eax,eax; ret, and what lies behind it.
        assert!(!msvc_deleting(
            &[0x33, 0xc0, 0xc3, 0xf6, 0xc2, 1, 0x74, 0],
            0x1000
        ));
    }
}
