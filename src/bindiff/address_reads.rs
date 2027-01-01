//! How far past an address it takes a function reads and writes there.
//!
//! `lea rax, [x]; mov rax, [rax]` reads eight bytes of `x`, as one
//! instruction that names `x` would (linkers write the first where a compiler
//! loaded `x`'s address from the GOT). Where the register that takes the
//! address does nothing but give the base of such accesses until it is
//! overwritten, the accesses are all the function makes through it, however
//! large the object is. What is not known (the register is copied, added to,
//! compared, given to a call, still held where the function is left) has no
//! answer.

use std::collections::BTreeSet;

use iced_x86::{
    FlowControl, Instruction, InstructionInfoFactory, Mnemonic, OpAccess, OpKind, Register,
};

/// Instructions followed from one address.
const MAX_STEPS: usize = 256;
/// Furthest an access may lie past the address.
const MAX_OFFSET: u64 = 1 << 16;

/// Whether the instruction uses its memory operand as its operands say, and
/// no register but those they name.
fn is_plain(instruction: &Instruction) -> bool {
    matches!(
        instruction.mnemonic(),
        Mnemonic::Mov
            | Mnemonic::Movzx
            | Mnemonic::Movsx
            | Mnemonic::Movsxd
            | Mnemonic::Movd
            | Mnemonic::Movq
            | Mnemonic::Movss
            | Mnemonic::Movsd
            | Mnemonic::Movaps
            | Mnemonic::Movups
            | Mnemonic::Movapd
            | Mnemonic::Movupd
            | Mnemonic::Movdqa
            | Mnemonic::Movdqu
            | Mnemonic::Add
            | Mnemonic::Sub
            | Mnemonic::And
            | Mnemonic::Or
            | Mnemonic::Xor
            | Mnemonic::Inc
            | Mnemonic::Dec
            | Mnemonic::Cmp
            | Mnemonic::Test
            | Mnemonic::Addss
            | Mnemonic::Addsd
            | Mnemonic::Subss
            | Mnemonic::Subsd
            | Mnemonic::Mulss
            | Mnemonic::Mulsd
            | Mnemonic::Divss
            | Mnemonic::Divsd
            | Mnemonic::Ucomiss
            | Mnemonic::Ucomisd
            | Mnemonic::Comiss
            | Mnemonic::Comisd
    )
}

/// Whether a function called or returned to may find something in the
/// register, by the convention or (`windows`) by one the linker chose.
fn is_handed_on(held: Register, call: bool, windows: bool) -> bool {
    if windows {
        return true;
    }
    let kept = matches!(
        held,
        Register::RBX
            | Register::RBP
            | Register::R12
            | Register::R13
            | Register::R14
            | Register::R15
    );
    if call {
        !kept && held != Register::R11
    } else {
        matches!(held, Register::RAX | Register::RDX) || kept
    }
}

/// How many bytes from the address on the code reads or writes through the
/// register that the instruction at `at` loads it into; `None` where that is
/// not known. `code` is the whole function, in order. `entered` says that
/// control may enter it elsewhere than at its start (a landing pad, a label
/// whose address is taken): a register a call keeps may be read there.
pub(super) fn reach(code: &[Instruction], at: usize, entered: bool, windows: bool) -> Option<u64> {
    let first = code.get(at)?;
    if !matches!(first.mnemonic(), Mnemonic::Lea | Mnemonic::Mov)
        || first.op0_kind() != OpKind::Register
        || first.op0_register().size() < 4
        || first.mnemonic() == Mnemonic::Mov && first.op1_kind() == OpKind::Memory
    {
        return None;
    }
    let held = first.op0_register().full_register();
    let mut info = InstructionInfoFactory::new();
    let mut seen = BTreeSet::new();
    let mut ahead = vec![at + 1];
    let mut reach = 0_u64;
    while let Some(at) = ahead.pop() {
        if !seen.insert(at) {
            continue;
        }
        if seen.len() > MAX_STEPS {
            return None;
        }
        let one = code.get(at)?;
        if one.is_invalid() {
            return None;
        }
        let (mut reads, mut overwritten) = (false, false);
        for used in info.info(one).used_registers() {
            if used.register().full_register() != held {
                continue;
            }
            match used.access() {
                // Writing four bytes clears the four above.
                OpAccess::Write if used.register().size() >= 4 => overwritten = true,
                OpAccess::Read => reads = true,
                _ => return None,
            }
        }
        if reads {
            let names = |operand: u32| {
                one.op_kind(operand) == OpKind::Register
                    && one.op_register(operand).full_register() == held
            };
            // The first operand may be the register that is overwritten.
            let is_source = names(0) && !overwritten || (1..one.op_count()).any(names);
            let has_memory =
                (0..one.op_count()).any(|operand| one.op_kind(operand) == OpKind::Memory);
            let size = one.memory_size().size() as u64;
            let offset = one.memory_displacement64();
            if !is_plain(one)
                || !has_memory
                || is_source
                || one.memory_base() != held
                || one.memory_index() != Register::None
                || matches!(one.memory_segment(), Register::FS | Register::GS)
                || size == 0
                || offset >= MAX_OFFSET
            {
                return None;
            }
            reach = reach.max(offset + size);
        }
        if overwritten {
            continue;
        }
        match one.flow_control() {
            FlowControl::Next => ahead.push(at + 1),
            FlowControl::ConditionalBranch | FlowControl::UnconditionalBranch => {
                // Code that is not read here may read the register.
                let target = code
                    .binary_search_by_key(&one.near_branch_target(), Instruction::ip)
                    .ok()?;
                ahead.push(target);
                if one.flow_control() == FlowControl::ConditionalBranch {
                    ahead.push(at + 1);
                }
            }
            FlowControl::Call | FlowControl::IndirectCall => {
                if entered || is_handed_on(held, true, windows) {
                    return None;
                }
                // What a call may overwrite counts as if it did not.
                ahead.push(at + 1);
            }
            FlowControl::Return if !is_handed_on(held, false, windows) => {}
            _ => return None,
        }
    }
    (reach != 0).then_some(reach)
}

#[cfg(test)]
mod tests {
    use iced_x86::{Decoder, DecoderOptions};

    use super::*;

    /// The reach of the address `lea rax,[rip+0x1000]` takes before `rest`.
    fn after(rest: &[u8], entered: bool) -> Option<u64> {
        from(&[0x48, 0x8d, 0x05, 0, 0x10, 0, 0], rest, entered)
    }

    fn from(lea: &[u8], rest: &[u8], entered: bool) -> Option<u64> {
        let bytes = [lea, rest].concat();
        let code: Vec<Instruction> = Decoder::with_ip(64, &bytes, 0x1000, DecoderOptions::NONE)
            .iter()
            .collect();
        reach(&code, 0, entered, false)
    }

    #[test]
    fn an_address_used_as_a_base_until_it_is_overwritten_reaches_what_is_read() {
        // mov rax,[rax]; ret
        assert_eq!(after(&[0x48, 0x8b, 0x00, 0xc3], false), Some(8));
        // mov edx,[rax+8]; add word [rax],1; xor eax,eax; ret
        let reads = [0x8b, 0x50, 0x08, 0x66, 0x83, 0x00, 0x01, 0x31, 0xc0, 0xc3];
        assert_eq!(after(&reads, true), Some(12));
        // je +3 past `mov rax,[rax]`; mov eax,[rax+4]; ret: both paths count.
        let paths = [0x74, 0x04, 0x48, 0x8b, 0x00, 0xc3, 0x8b, 0x40, 0x04, 0xc3];
        assert_eq!(after(&paths, false), Some(8));
        // xor eax,eax; ret: nothing is read.
        assert_eq!(after(&[0x31, 0xc0, 0xc3], false), None);
    }

    #[test]
    fn an_address_that_goes_elsewhere_reaches_nothing_known() {
        for rest in [
            // ret: the caller has it.
            &[0xc3][..],
            // mov edx,[rax+rcx*4]; xor eax,eax; ret
            &[0x8b, 0x14, 0x88, 0x31, 0xc0, 0xc3],
            // mov edx,[rax-4]
            &[0x8b, 0x50, 0xfc, 0x31, 0xc0, 0xc3],
            // mov rdx,rax
            &[0x48, 0x89, 0xc2, 0x31, 0xc0, 0xc3],
            // mov [rax],rax: it is stored too.
            &[0x48, 0x89, 0x00, 0x31, 0xc0, 0xc3],
            // add rax,4; mov eax,[rax]
            &[0x48, 0x83, 0xc0, 0x04, 0x8b, 0x00, 0xc3],
            // mov al,[rax]; mov edx,[rax]: written in part.
            &[0x8a, 0x00, 0x8b, 0x10, 0xc3],
            // cmove eax,[rax]
            &[0x0f, 0x44, 0x00, 0xc3],
            // lea rdx,[rax+8]
            &[0x48, 0x8d, 0x50, 0x08, 0x31, 0xc0, 0xc3],
            // lock cmpxchg [rax],edx: compares eax too.
            &[0xf0, 0x0f, 0xb1, 0x10, 0x31, 0xc0, 0xc3],
            // jmp out of the function.
            &[0xe9, 0, 0x10, 0, 0],
            // jmp rdx
            &[0xff, 0xe2],
            // mov edx,[rax]; the function runs on.
            &[0x8b, 0x10],
        ] {
            assert_eq!(after(rest, false), None, "{rest:x?}");
        }
    }

    #[test]
    fn a_call_may_take_the_address_unless_it_lies_in_a_register_calls_keep() {
        // call; mov eax,[held]; pop rbx; ret
        let rdi = [0x48, 0x8d, 0x3d, 0, 0x10, 0, 0];
        let rbx = [0x48, 0x8d, 0x1d, 0, 0x10, 0, 0];
        let through = |modrm: u8| [0xe8, 0, 0, 0, 0, 0x8b, modrm, 0x5b, 0xc3];
        assert_eq!(from(&rdi, &through(0x07), false), None);
        assert_eq!(from(&rbx, &through(0x03), false), Some(4));
        // A landing pad may read it.
        assert_eq!(from(&rbx, &through(0x03), true), None);
        // On Windows a linker may choose what a call takes.
        let code: Vec<Instruction> = Decoder::with_ip(
            64,
            &[&rbx[..], &through(0x03)].concat(),
            0x1000,
            DecoderOptions::NONE,
        )
        .iter()
        .collect();
        assert_eq!(reach(&code, 0, false, true), None);
    }
}
