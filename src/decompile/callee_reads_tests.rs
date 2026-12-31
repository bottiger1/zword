//! Tests of the argument registers a callee reads.
//!
//! Bit `i` stands for the `i`th integer argument register of the
//! convention as the conventions list them: Microsoft x64 RCX, RDX, R8,
//! R9; System V AMD64 RDI, RSI, RDX, RCX, R8, R9. The expected masks are
//! written from the instructions of each body by hand.

use super::*;
use crate::decompile::register_flow;
use crate::decompile::ssa_build::tests::{
    absolute, add, based, block, branch, call, compare, constant, function, instruction, load,
    read, read_bits, store, straight_line, write,
};
use crate::ir::{Effect, EffectiveAddress, EffectiveAddressParts, FunctionIr, LiftStatus, Value};

fn ret() -> Effect {
    Effect::Return { stack_pop_bytes: 0 }
}

fn program(effects: Vec<Effect>) -> FunctionIr {
    straight_line(
        effects
            .into_iter()
            .enumerate()
            .map(|(index, effect)| {
                let status = match effect {
                    Effect::AbiCall { .. } => LiftStatus::Partial,
                    _ => LiftStatus::Exact,
                };
                instruction(0x1000 + index as u64, status, vec![effect])
            })
            .collect(),
    )
}

fn reads(ir: &FunctionIr, convention: CallConvention) -> BodyReads {
    jump_reads(ir, convention, &[])
}

fn jump_reads(ir: &FunctionIr, convention: CallConvention, tail_jumps: &[u64]) -> BodyReads {
    let options = BuildOptions {
        call_results: true,
        list_unknown_arguments: true,
        ..BuildOptions::default()
    };
    let build = ssa_build::build(ir, &options).expect("builds");
    // 0x40 writes the second argument register, and what the loader binds
    // to 0x5000 is not known to the compiler.
    let lost = |address| match address {
        0x40 => 0b10,
        0x5000 => argument_losses::ALL,
        _ => 0,
    };
    body_reads(&build.function, convention, tail_jumps, Some(&lost))
}

#[test]
fn stack_parameters_are_the_slots_loaded_and_never_stored() {
    // sub rsp, 0x28; the fifth parameter (entry RSP + 0x28) and the
    // seventh (+ 0x38) are loaded; the sixth (+ 0x30) is loaded but also
    // written, so it may be a local reusing the slot.
    let adjust = |by: i64| write("rsp", add(read("rsp"), constant(by as u64)));
    let ir = program(vec![
        adjust(-0x28),
        write("rax", load(based("rsp", 0x50))),
        write("rcx", load(based("rsp", 0x60))),
        store(based("rsp", 0x58), constant(0)),
        write("rdx", load(based("rsp", 0x58))),
        // The home space (entry RSP + 8 .. 0x28) holds no stack parameter.
        write("r8", load(based("rsp", 0x30))),
        adjust(0x28),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::MicrosoftX64).stack, 0b101);
    // Under System V the stack parameters start at entry RSP + 8.
    let ir = program(vec![write("rax", load(based("rsp", 0x10))), ret()]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).stack, 0b10);
}

/// `int f(struct { int v[6]; } m, int i) { return m.v[i & 3] + m.v[5]; }`
/// with the structure on the stack: a load inside a slot and one with an
/// index in its address read parameters, unless the function wrote there.
#[test]
fn parts_of_a_structure_on_the_stack_are_stack_parameters() {
    // and rdi, 3; mov ecx, [rsp + rdi*4 + by]
    let element = |by: i64| {
        let mask = Value::Binary {
            op: BinaryOp::And,
            left: Box::new(read("rdi")),
            right: Box::new(constant(3)),
            bits: 64,
        };
        let address = EffectiveAddress::from(EffectiveAddressParts {
            index: based("rdi", 0).into_parts().base,
            scale: 4,
            ..based("rsp", by).into_parts()
        });
        vec![write("rdi", mask), write("rcx", load(address))]
    };
    let member = || write("rax", load(based("rsp", 0x1c)));
    let found = |body: Vec<Effect>| {
        let mut body = body;
        body.push(ret());
        reads(&program(body), CallConvention::SysvAmd64).stack
    };
    assert_eq!(found(vec![member()]), 0b100);
    assert_eq!(found(element(8)), 0b1);
    // An array of the function's own, below its stack parameters.
    assert_eq!(found(element(-0x18)), 0);
    assert_eq!(
        found(vec![store(based("rsp", 0x18), constant(0)), member()]),
        0
    );
}

#[test]
fn a_stack_slot_loaded_before_the_function_stores_to_it_is_a_parameter() {
    // sub rsp, 0x28; the fifth parameter (entry RSP + 0x28) is loaded,
    // then the slot is reused; a store to the sixth's slot (+ 0x30) before
    // its load leaves it no parameter.
    let adjust = |by: i64| write("rsp", add(read("rsp"), constant(by as u64)));
    let ir = program(vec![
        adjust(-0x28),
        write("rax", load(based("rsp", 0x50))),
        store(based("rsp", 0x50), constant(0)),
        store(based("rsp", 0x58), constant(0)),
        write("rdx", load(based("rsp", 0x58))),
        adjust(0x28),
        ret(),
    ]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!((found.stack, found.stack_stored), (0b1, 0b11));
    // A store to other bytes before the load does not hide it.
    let ir = program(vec![
        adjust(-0x28),
        store(based("rsp", 0x58), constant(0)),
        write("rax", load(based("rsp", 0x50))),
        store(based("rsp", 0x50), constant(0)),
        adjust(0x28),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::MicrosoftX64).stack, 0b1);
}

#[test]
fn registers_read_before_written_are_read() {
    // rax = rcx + r8: the first and third Microsoft x64 argument registers.
    let ir = program(vec![write("rax", add(read("rcx"), read("r8"))), ret()]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!(found.direct, 0b0101);
    assert!(found.forwarded.is_empty());
    // The same body under System V: RCX is the fourth register, R8 the
    // fifth.
    let found = reads(&ir, CallConvention::SysvAmd64);
    assert_eq!(found.direct, 0b1_1000);
}

#[test]
fn a_register_written_first_or_only_observed_is_not_read() {
    // RDX is set before it is read; RCX and R9 reach the return untouched.
    let ir = program(vec![
        write("rdx", constant(7)),
        write("rax", add(read("rdx"), constant(1))),
        ret(),
    ]);
    assert_eq!(
        reads(&ir, CallConvention::MicrosoftX64),
        BodyReads::default()
    );
    // A body that only returns reads nothing.
    let ir = program(vec![ret()]);
    assert_eq!(
        reads(&ir, CallConvention::MicrosoftX64),
        BodyReads::default()
    );
}

#[test]
fn zeroing_a_register_with_itself_is_not_a_read() {
    // xor r9, r9; sub r8, r8: both registers become zero whatever they
    // held. rax = r9 + r8 then reads only the zeros.
    let xor = |root: &str| crate::ir::Value::Binary {
        op: crate::ir::BinaryOp::Xor,
        left: Box::new(read(root)),
        right: Box::new(read(root)),
        bits: 64,
    };
    let sub = |root: &str| crate::ir::Value::Binary {
        op: crate::ir::BinaryOp::Subtract,
        left: Box::new(read(root)),
        right: Box::new(read(root)),
        bits: 64,
    };
    let ir = program(vec![
        write("r9", xor("r9")),
        write("r8", sub("r8")),
        write("rax", add(read("r9"), read("r8"))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::MicrosoftX64).direct, 0);
    // xor r9, rdx reads both.
    let ir = program(vec![
        write(
            "r9",
            crate::ir::Value::Binary {
                op: crate::ir::BinaryOp::Xor,
                left: Box::new(read("r9")),
                right: Box::new(read("rdx")),
                bits: 64,
            },
        ),
        write("rax", read("r9")),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::MicrosoftX64).direct, 0b1010);
}

#[test]
fn zeroing_the_low_half_of_a_register_is_not_a_read() {
    // xor ecx, ecx; xor r8d, r8d: the 32-bit idiom reads ECX and R8D out
    // of RCX and R8 and zeroes the whole registers. rax = rcx + r8 reads
    // only the zeros; rdx + 1 reads RDX.
    let xor32 = |root: &str| Effect::Write {
        destination: crate::decompile::ssa_build::tests::location(root, 0, 32),
        value: crate::ir::Value::Binary {
            op: crate::ir::BinaryOp::Xor,
            left: Box::new(read_bits(root, 32)),
            right: Box::new(read_bits(root, 32)),
            bits: 32,
        },
        zero_extend_upper: true,
    };
    let ir = program(vec![
        xor32("rcx"),
        xor32("r8"),
        write("rax", add(read("rcx"), read("r8"))),
        write("r9", add(read_bits("rdx", 32), constant(1))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b100);
    // mov eax, esi; ret: the low half the body returns is read.
    let ir = program(vec![
        Effect::Write {
            destination: crate::decompile::ssa_build::tests::location("rax", 0, 32),
            value: read_bits("rsi", 32),
            zero_extend_upper: true,
        },
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b10);
}

#[test]
fn the_low_bits_a_body_wrote_are_no_read_of_the_register() {
    // mov r8b, [rsp + 8]; mov [rsp - 8], r8b: the byte stored is the one
    // written, not R8's entry value. RDX's low byte written, then all of
    // RDX read: RDX is read.
    let byte = |root: &str| Effect::Write {
        destination: crate::decompile::ssa_build::tests::location(root, 0, 8),
        value: crate::ir::Value::Read {
            location: Box::new(crate::ir::Location::Memory {
                address: based("rsp", 8),
                bits: 8,
            }),
        },
        zero_extend_upper: false,
    };
    let ir = program(vec![
        byte("r8"),
        Effect::Write {
            destination: crate::ir::Location::Memory {
                address: based("rsp", -8),
                bits: 8,
            },
            value: read_bits("r8", 8),
            zero_extend_upper: false,
        },
        byte("rdx"),
        write("rcx", add(read("rdx"), constant(1))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::MicrosoftX64).direct, 0b10);
}

#[test]
fn a_microsoft_variadic_prologue_spilling_its_variable_arguments_is_not_a_read_of_them() {
    // printf(fmt, ...) as MSVC compiles it: RDX, R8 and R9 spilled to
    // their home slots, va_start's pointer (entry RSP + 0x10) stored to a
    // local, the format in RCX read. The variable arguments are not.
    let spills = |named: Vec<Effect>, rest: Vec<Effect>, va: i64| {
        let mut effects = vec![
            store(based("rsp", 0x10), read("rdx")),
            store(based("rsp", 0x18), read("r8")),
            store(based("rsp", 0x20), read("r9")),
            store(based("rsp", -8), add(read("rsp"), constant(va as u64))),
        ];
        // va_arg: ap += 8 through the frame variable.
        effects.push(store(
            based("rsp", -8),
            add(load(based("rsp", -8)), constant(8)),
        ));
        effects.extend(named);
        effects.extend(rest);
        effects.push(ret());
        program(effects)
    };
    let format = || vec![write("rax", load(based("rcx", 0)))];
    let ms = CallConvention::MicrosoftX64;
    assert_eq!(reads(&spills(format(), vec![], 0x10), ms).direct, 0b1);
    // vsnprintf-style f(buf, fmt, ...): va_start at R8's slot, the format
    // in RDX read from the register; RDX's spill below stays a read.
    let both = vec![write("rax", add(load(based("rcx", 0)), read("rdx")))];
    assert_eq!(reads(&spills(both, vec![], 0x18), ms).direct, 0b11);
    // A slot also loaded at its fixed offset is a parameter after all.
    let direct = spills(format(), vec![write("rdx", load(based("rsp", 0x20)))], 0x10);
    assert_eq!(reads(&direct, ms).direct, 0b1111);
    // &b of a fixed f(a, b, c, d) spilled as MSVC /Od does: RCX, the
    // parameter below the pointer, is not read from its register, so
    // nothing shows a variadic function.
    assert_eq!(reads(&spills(vec![], vec![], 0x10), ms).direct, 0b1110);
    // The pointer at R9's slot (`&d`): one spill is no evidence.
    let last = vec![write("rax", add(read("rcx"), read("r8")))];
    assert_eq!(reads(&spills(last, vec![], 0x20), ms).direct, 0b1111);
    // A slot also stored with another value holds no spilled argument.
    let over = vec![store(based("rsp", 0x18), constant(0))];
    assert_eq!(
        reads(&spills(format(), over, 0x10), ms).direct & 0b1110,
        0b1110
    );
    // The pointer handed straight to a callee, never stepped (vsnprintf's
    // va_list): R9's spill above it is used by nothing else, which no
    // compiler emits for a fixed parameter.
    let handed_to = |r9_used: bool, callee: Effect| {
        let mut effects = vec![
            store(based("rsp", 0x18), read("r8")),
            store(based("rsp", 0x20), read("r9")),
            write("rax", read("rdx")),
        ];
        if r9_used {
            effects.push(write("rax", add(read("rdx"), read("r9"))));
        }
        effects.push(write("rcx", add(read("rsp"), constant(0x18))));
        effects.push(callee);
        effects.push(ret());
        program(effects)
    };
    let handed = |r9_used: bool| handed_to(r9_used, call(ms, None));
    let body = reads(&handed(false), ms);
    assert_eq!(body.direct & 0b1100, 0);
    // R9 reaches the call as a candidate argument: the spills are unread
    // only if the callee (0x9000) does not read R9.
    assert_eq!(body.variadic_unless, vec![(0x9000, 0b1000)]);
    assert_eq!(body.variadic_registers, 0b1100);
    assert_eq!(body.resolve(|_| Some(0b1)) & 0b1100, 0);
    assert_eq!(body.resolve(|_| Some(0b1001)) & 0b1100, 0b1100);
    assert_eq!(body.resolve(|_| None) & 0b1100, 0b1100);
    // A callee through a pointer may read it: the spills stay reads.
    let indirect = Effect::AbiCall {
        target: crate::ir::ControlTarget::Indirect { value: read("rax") },
        convention: ms,
        link_address: None,
        go_evidence: None,
    };
    assert_eq!(
        reads(&handed_to(false, indirect), ms).direct & 0b1100,
        0b1100
    );
    // R9 also read by value: `&c` of a fixed f(a, b, c, d); the reads stay.
    assert_eq!(reads(&handed(true), ms).direct & 0b1100, 0b1100);
    // Two home addresses let go of (`g2(&c, &d)`), even with a step.
    let two = program(vec![
        store(based("rsp", 0x18), read("r8")),
        store(based("rsp", 0x20), read("r9")),
        write("rax", read("rdx")),
        store(based("rsp", -8), add(read("rsp"), constant(0x18))),
        store(based("rsp", -16), add(read("rsp"), constant(0x20))),
        store(based("rsp", -8), add(load(based("rsp", -8)), constant(8))),
        ret(),
    ]);
    assert_eq!(reads(&two, ms).direct & 0b1100, 0b1100);
    // No address escapes: the spills are reads.
    let ir = program(vec![
        store(based("rsp", 0x10), read("rdx")),
        store(based("rsp", 0x18), read("r8")),
        store(based("rsp", 0x20), read("r9")),
        ret(),
    ]);
    assert_eq!(reads(&ir, ms).direct, 0b1110);
}

#[test]
fn a_register_saved_only_to_be_restored_is_not_read() {
    // push rdx; ... mov rdx, [slot]; ret: RDX is preserved, not read.
    let ir = program(vec![
        store(based("rsp", -8), read("rdx")),
        write("rax", load(based("rdi", 0))),
        write("rdx", load(based("rsp", -8))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b1);
    // A spill reloaded for another use is a read: returned in RAX.
    let ir = program(vec![
        store(based("rsp", -8), read("rdx")),
        write("rax", load(based("rsp", -8))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b100);
    // A slot whose address goes to a callee may be read through it: push
    // rsi; mov rdi, rsp; call; pop rsi reads RSI.
    let ir = program(vec![
        store(based("rsp", -8), read("rsi")),
        write("rdi", add(read("rsp"), constant((-8i64) as u64))),
        call(CallConvention::SysvAmd64, None),
        write("rsi", load(based("rsp", -8))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b10);
    // A pointer below a pushed slot reaches it too: push rdx; push rsi;
    // mov rdi, rsp; call; pop rsi; pop rdx reads both.
    let ir = program(vec![
        store(based("rsp", -8), read("rdx")),
        store(based("rsp", -16), read("rsi")),
        write("rdi", add(read("rsp"), constant((-16i64) as u64))),
        call(CallConvention::SysvAmd64, None),
        write("rsi", load(based("rsp", -16))),
        write("rdx", load(based("rsp", -8))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b110);
    // Any frame address let go of below the saves may reach them, across
    // a buffer, a computed push (e12), a pad written only after the call
    // (e13) or a narrow store into a pad (e14): the save is read.
    let below = |between: Vec<Effect>, after: Vec<Effect>| {
        let mut effects = vec![store(based("rsp", -8), read("rdx"))];
        effects.extend(between);
        effects.extend([
            store(based("rsp", -24), read("rsi")),
            write("rdi", add(read("rsp"), constant((-24i64) as u64))),
            call(CallConvention::SysvAmd64, None),
        ]);
        effects.extend(after);
        effects.extend([
            write("rsi", load(based("rsp", -24))),
            write("rdx", load(based("rsp", -8))),
            ret(),
        ]);
        reads(&program(effects), CallConvention::SysvAmd64).direct & 0b110
    };
    // e12: push rdx; push rdi + 1; push rsi.
    assert_eq!(
        below(
            vec![store(based("rsp", -16), add(read("rdi"), constant(1)))],
            vec![]
        ),
        0b110
    );
    // e13: the pad written with the call's result after the call.
    assert_eq!(
        below(vec![], vec![store(based("rsp", -16), read("rax"))]),
        0b110
    );
    // e14: a 32-bit store of EDI into the pad.
    let edi = read_bits("rdi", 32);
    assert_eq!(below(vec![store(based("rsp", -16), edi)], vec![]), 0b110);
    // A buffer below the saves (libgcc's unwinder pushes RDX and RAX and
    // fills its context below them): the saves are read too, a register
    // shown that may be no argument rather than one dropped.
    let ir = program(vec![
        store(based("rsp", -8), read("rdx")),
        store(based("rsp", -0x10), add(read("rcx"), constant(1))),
        store(based("rsp", -0x40), constant(0)),
        write("rdi", add(read("rsp"), constant((-0x40i64) as u64))),
        call(CallConvention::SysvAmd64, None),
        write("rdx", load(based("rsp", -8))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct & 0b100, 0b100);
    // A push the callee reads as its stack argument (e17: push rsi; call
    // g; pop rsi, g reading [rsp + 8]) is read unless the callee is known
    // not to read that slot.
    let handed = |callee: Effect| {
        program(vec![
            store(based("rsp", -8), read("rsi")),
            write("rsp", add(read("rsp"), constant((-8i64) as u64))),
            callee,
            write("rsi", load(based("rsp", 0))),
            write("rsp", add(read("rsp"), constant(8))),
            ret(),
        ])
    };
    let body = reads(
        &handed(call(CallConvention::SysvAmd64, None)),
        CallConvention::SysvAmd64,
    );
    assert_eq!(body.direct & 0b10, 0);
    assert_eq!(body.stack_handed, vec![(0x9000, 0b1, 0b10)]);
    assert_eq!(body.resolve_with(|_| Some(0), |_| Some(0b1)) & 0b10, 0b10);
    assert_eq!(body.resolve_with(|_| Some(0), |_| Some(0b10)) & 0b10, 0);
    assert_eq!(body.resolve_with(|_| Some(0), |_| None) & 0b10, 0b10);
    // (Through R11: a call through RAX would read AL's register, which
    // makes the body a variadic prologue.)
    let indirect = Effect::AbiCall {
        target: crate::ir::ControlTarget::Indirect { value: read("r11") },
        convention: CallConvention::SysvAmd64,
        link_address: None,
        go_evidence: None,
    };
    assert_eq!(
        reads(&handed(indirect), CallConvention::SysvAmd64).direct & 0b10,
        0b10
    );
    // The flags of the `sub rsp, N` below the saves do not hand their
    // block's base on (libgcc's unwinder: push rdx; push rax; sub rsp).
    let ir = program(vec![
        store(based("rsp", -8), read("rdx")),
        store(based("rsp", -16), read("rax")),
        Effect::Flags {
            op: crate::ir::BinaryOp::Subtract,
            rule: crate::ir::FlagRule::X86Subtract,
            left: add(read("rsp"), constant((-16i64) as u64)),
            right: constant(0x100),
            bits: 64,
        },
        call(CallConvention::SysvAmd64, None),
        write("rdx", load(based("rsp", -8))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct & 0b100, 0);
    // An address above the save (the frame's CFA, entry RSP + 8) reaches
    // it: push rsi; lea rdi, [rsp + 16]; call g, which reads [rdi - 16].
    let ir = program(vec![
        store(based("rsp", -8), read("rsi")),
        write("rdi", add(read("rsp"), constant(8))),
        call(CallConvention::SysvAmd64, None),
        write("rsi", load(based("rsp", -8))),
        ret(),
    ]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct & 0b10, 0b10);
    // A pad (`sub rsp, 8`, never written) or a pushed immediate between
    // two pushes leaves the block whole: push rdx; pad or push 0; push
    // rsi; mov rdi, rsp reads RDX too.
    for pad in [None, Some(constant(0))] {
        let mut effects = vec![store(based("rsp", -8), read("rdx"))];
        if let Some(value) = pad {
            effects.push(store(based("rsp", -16), value));
        }
        effects.extend([
            store(based("rsp", -24), read("rsi")),
            write("rdi", add(read("rsp"), constant((-24i64) as u64))),
            call(CallConvention::SysvAmd64, None),
            write("rsi", load(based("rsp", -24))),
            write("rdx", load(based("rsp", -8))),
            ret(),
        ]);
        assert_eq!(
            reads(&program(effects), CallConvention::SysvAmd64).direct & 0b110,
            0b110
        );
    }
    // A spill never reloaded is a read (an unused parameter at -O0).
    let ir = program(vec![store(based("rsp", -8), read("rdx")), ret()]);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b100);
}

#[test]
fn a_variadic_prologue_saving_every_register_is_not_a_read_of_each() {
    // The System V variadic prologue: the register save area receives
    // RSI, RDX, RCX, R8 and R9, and AL (the vector register count) is
    // tested. The fixed parameter RDI is used as a pointer.
    // test al, al
    let mut effects = vec![Effect::Flags {
        op: crate::ir::BinaryOp::And,
        rule: crate::ir::FlagRule::X86Logic,
        left: read_bits("rax", 8),
        right: read_bits("rax", 8),
        bits: 8,
    }];
    for (slot, root) in ["rsi", "rdx", "rcx", "r8", "r9"].iter().enumerate() {
        effects.push(store(based("rsp", -0xa8 + 8 * slot as i64), read(root)));
    }
    effects.push(write("rax", load(based("rdi", 0))));
    effects.push(ret());
    let ir = program(effects.clone());
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b1);
    // Without the AL test the stores are reads like any other.
    effects.remove(0);
    let ir = program(effects);
    assert_eq!(reads(&ir, CallConvention::SysvAmd64).direct, 0b11_1111);
}

#[test]
fn a_spill_of_an_argument_register_is_a_read() {
    // mov [rsp+8], rcx: the home-space spill MSVC writes for a parameter.
    let ir = program(vec![store(based("rsp", 8), read("rcx")), ret()]);
    assert_eq!(reads(&ir, CallConvention::MicrosoftX64).direct, 0b0001);
}

#[test]
fn a_register_handed_in_another_position_is_read_where_that_position_is() {
    // mov r8, rdx; mov edx, 2; call 0x9000: RDX's entry value
    // goes in as the third argument, after a new second one.
    let ir = program(vec![
        write("r8", read("rdx")),
        write("rdx", constant(2)),
        call(CallConvention::MicrosoftX64, None),
        ret(),
    ]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!(found.direct, 0);
    assert_eq!(found.moved, vec![(0x9000, 0b0010, 0b0100)]);
    // RDX counts when the destination reads R8, and only then.
    assert_eq!(found.resolve(|_| Some(0b0100)), 0b0010);
    assert_eq!(found.resolve(|_| Some(0b1011)) & 0b0010, 0);
    assert_eq!(found.resolve(|_| None), 0);
}

#[test]
fn moved_registers_are_followed_through_chains() {
    // A hands its RDX to B as R8; B hands its R8 to C in place; C reads
    // R8. RDX is read from A, R8 from B.
    let table = |address: u64| match address {
        0xa => Some(BodyReads {
            moved: vec![(0xb, 0b0010, 0b0100)],
            ..BodyReads::default()
        }),
        0xb => Some(BodyReads {
            forwarded: vec![(0xc, 0b0100)],
            ..BodyReads::default()
        }),
        0xc => Some(BodyReads {
            direct: 0b0100,
            ..BodyReads::default()
        }),
        _ => None,
    };
    assert_eq!(resolve_reads(0xa, table), Some(0b0010));
    assert_eq!(resolve_reads(0xb, table), Some(0b0100));
    // A destination that does not read the position adds nothing.
    let table = |address: u64| match address {
        0xa => Some(BodyReads {
            moved: vec![(0xb, 0b0010, 0b0100)],
            ..BodyReads::default()
        }),
        0xb => Some(BodyReads {
            direct: 0b0011,
            ..BodyReads::default()
        }),
        _ => None,
    };
    assert_eq!(resolve_reads(0xa, table), Some(0));
}

#[test]
fn registers_handed_unchanged_to_a_call_are_forwarded_not_read() {
    // RDX is set for the call; RCX, R8 and R9 still hold their entry
    // values when the call to 0x9000 reads its arguments.
    let ir = program(vec![
        write("rdx", constant(2)),
        call(CallConvention::MicrosoftX64, None),
        ret(),
    ]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!(found.direct, 0);
    assert_eq!(found.forwarded, vec![(0x9000, 0b1101)]);
    // Only what the destination reads of them counts: R8 and R9 here.
    assert_eq!(found.resolve(|_| Some(0b1110)), 0b1100);
    // A destination without an answer contributes nothing.
    assert_eq!(found.resolve(|_| None), 0);
    // A call under another convention hands nothing on.
    let found = reads(&ir, CallConvention::SysvAmd64);
    assert!(found.forwarded.is_empty());
}

#[test]
fn registers_in_place_at_a_jump_out_are_forwarded() {
    // rcx += 8, then a jump to 0x5000, which is not part of the body: RDX,
    // R8 and R9 reach it as they came, RCX does not (and was read).
    let ir = function(vec![block(
        0,
        &[],
        vec![
            write("rcx", add(read("rcx"), constant(8))),
            Effect::Branch {
                target: crate::ir::ControlTarget::Direct { address: 0x5000 },
                condition: None,
            },
        ],
    )]);
    // The jump (instruction 1) is one the graph names as a jump to a
    // function start.
    let found = jump_reads(&ir, CallConvention::MicrosoftX64, &[1]);
    assert_eq!(found.direct, 0b0001);
    assert_eq!(found.forwarded, vec![(0x5000, 0b1110)]);
    // An exit the graph does not name (a traversal cut short) continues
    // in the same function: nothing is handed on there.
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!(found.direct, 0b0001);
    assert!(found.forwarded.is_empty());
}

#[test]
fn a_jump_through_a_pointer_may_load_every_stack_argument_not_stored() {
    // cmp rcx, 100; jne 2; rdx = 0; 2: jmp [0x4000]. The destination is
    // not known: it may load the caller's stack arguments, which the body
    // itself does not. The registers stay the body's own reads.
    let through = || Effect::Branch {
        target: crate::ir::ControlTarget::Indirect {
            value: load(absolute(0x4000)),
        },
        condition: None,
    };
    let ir = function(vec![
        block(
            0,
            &[1, 2],
            vec![compare(read("rcx"), constant(100)), branch(2, Some("ne"))],
        ),
        block(1, &[2], vec![write("rdx", constant(0))]),
        block(2, &[], vec![through()]),
    ]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!((found.direct & 0b1111, found.stack), (0b0001, 0));
    assert!(found.unknown_exit);
    // A slot the body stores is still one it stores.
    let ir = function(vec![block(
        0,
        &[],
        vec![
            store(based("rsp", 0x28), constant(1)),
            write("rdx", constant(0)),
            through(),
        ],
    )]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert!(found.unknown_exit);
    assert_eq!((found.stack, found.stack_stored), (0, 1));
    // The same body returning reads none of them.
    let ir = function(vec![block(
        0,
        &[],
        vec![
            store(based("rsp", 0x28), constant(1)),
            write("rdx", constant(0)),
            ret(),
        ],
    )]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!((found.direct, found.stack), (0, 0));
    assert!(!found.unknown_exit);
    // A thunk that jumps on to such a function hands the stack on to it.
    let mut bodies = std::collections::HashMap::new();
    bodies.insert(
        0x10,
        BodyReads {
            stack_forwarded: vec![0x20],
            ..BodyReads::default()
        },
    );
    bodies.insert(
        0x20,
        BodyReads {
            unknown_exit: true,
            ..BodyReads::default()
        },
    );
    assert!(resolve_unknown_exit(0x10, |address| bodies
        .get(&address)
        .cloned()));
    assert!(!resolve_unknown_exit(0x30, |address| bodies
        .get(&address)
        .cloned()));
}

#[test]
fn stack_slots_loaded_past_their_low_32_bits_are_wide() {
    use crate::decompile::ssa_build::tests::memory;
    let load32 = |displacement: i64| Value::Read {
        location: Box::new(memory(based("rsp", displacement), 32)),
    };
    // Microsoft x64: slot 0 at entry RSP + 0x28. A 32-bit load of slot 0,
    // a 64-bit load of slot 1, a 32-bit load of the high half of slot 2.
    let ir = program(vec![
        write("rax", load32(0x28)),
        write("rdx", load(based("rsp", 0x30))),
        write("r8", load32(0x3c)),
        ret(),
    ]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!(found.stack_wide, 0b110);
    // Every load is past the low 16 bits of its slot.
    assert_eq!(found.stack_wide_narrow, [0b111, 0b111]);
    // An exit to a destination the body does not know may read every slot
    // the body did not store; a tail jump to a body without an answer may
    // too.
    let bodies: std::collections::HashMap<u64, BodyReads> = [
        (
            0x10,
            BodyReads {
                unknown_exit: true,
                stack_stored: 0b1,
                stack_wide: 0b100,
                ..BodyReads::default()
            },
        ),
        (
            0x20,
            BodyReads {
                stack_forwarded: vec![0x30],
                stack_wide: 0b1,
                ..BodyReads::default()
            },
        ),
        (
            0x40,
            BodyReads {
                stack_forwarded: vec![0x10],
                ..BodyReads::default()
            },
        ),
    ]
    .into_iter()
    .collect();
    let all = (1u32 << MAX_STACK_ARGUMENTS) - 1;
    let widths = |entry| {
        resolve_stack_widths(entry, |address| bodies.get(&address).cloned())
            .map(|widths| widths as u32 & all)
    };
    assert_eq!(widths(0x10), Some(all & !1));
    assert_eq!(widths(0x20), Some(all));
    assert_eq!(widths(0x40), Some(all & !1));
    assert_eq!(widths(0x50), None);
}

#[test]
fn stack_slots_loaded_only_in_their_low_bytes_are_narrow() {
    use crate::decompile::ssa_build::tests::memory;
    let load = |displacement: i64, bits: u16| Value::Read {
        location: Box::new(memory(based("rsp", displacement), bits)),
    };
    // Microsoft x64: an 8-bit load of slot 0, a 16-bit load of slot 1, a
    // 32-bit load of slot 2, a byte load of the second byte of slot 3.
    let ir = program(vec![
        write("rax", load(0x28, 8)),
        write("rdx", load(0x30, 16)),
        write("r8", load(0x38, 32)),
        write("r9", load(0x41, 8)),
        ret(),
    ]);
    let found = reads(&ir, CallConvention::MicrosoftX64);
    assert_eq!(found.stack_wide, 0b1000);
    assert_eq!(found.stack_wide_narrow, [0b1110, 0b1100]);
    let widths = resolve_stack_widths(0x10, |_| Some(found.clone())).unwrap();
    let within = |slot, bits| crate::decompile::callee_reads::stack_slot_within(widths, slot, bits);
    assert!(within(0, 8) && within(0, 16) && within(0, 32));
    assert!(!within(1, 8) && within(1, 16) && within(1, 32));
    assert!(!within(2, 8) && !within(2, 16) && within(2, 32));
    assert!(!within(3, 8) && !within(3, 16) && !within(3, 32));
    // A slot not loaded is within every width; one an unknown exit may
    // reach is within none.
    assert!(within(4, 8));
    let handed = BodyReads {
        unknown_exit: true,
        ..found
    };
    let widths = resolve_stack_widths(0x10, |_| Some(handed.clone())).unwrap();
    assert!(!crate::decompile::callee_reads::stack_slot_within(
        widths, 4, 8
    ));
    assert!(!crate::decompile::callee_reads::stack_slot_within(
        widths, 0, 32
    ));
    // The loads that were seen are still told apart from those only that
    // exit may do.
    let seen =
        |slot, bits| crate::decompile::callee_reads::stack_slot_seen_within(widths, slot, bits);
    assert!(seen(0, 8) && seen(0, 32));
    assert!(!seen(1, 8) && seen(1, 16));
    assert!(!seen(2, 16) && seen(2, 32));
    assert!(!seen(3, 32));
    assert!(!crate::decompile::callee_reads::stack_slot_single(
        widths, 0
    ));
}

#[test]
fn a_wide_load_past_a_tail_jump_is_seen_and_an_unknown_one_is_not() {
    let body = |stack_forwarded: Vec<u64>, stack_wide: u32| BodyReads {
        stack: 0b1,
        stack_forwarded,
        stack_wide,
        stack_wide_narrow: [0b1; 2],
        ..BodyReads::default()
    };
    // 0x10 jumps to a function without an answer, 0x20 to one that loads
    // the whole slot.
    let widths = |entry| {
        resolve_stack_widths(entry, |address| match address {
            0x10 => Some(body(vec![0x40], 0)),
            0x20 => Some(body(vec![0x30], 0)),
            0x30 => Some(body(Vec::new(), 0b1)),
            _ => None,
        })
        .unwrap()
    };
    use crate::decompile::callee_reads::{stack_slot_seen_within, stack_slot_within};
    assert!(!stack_slot_within(widths(0x10), 0, 32));
    assert!(stack_slot_seen_within(widths(0x10), 0, 32));
    assert!(!stack_slot_seen_within(widths(0x10), 0, 16));
    assert!(!stack_slot_within(widths(0x20), 0, 32));
    assert!(!stack_slot_seen_within(widths(0x20), 0, 32));
}

#[test]
fn a_jump_in_tail_position_hands_on_the_stack_arguments() {
    let jump = || Effect::Branch {
        target: crate::ir::ControlTarget::Direct { address: 0x5000 },
        condition: None,
    };
    let adjust = |by: i64| write("rsp", add(read("rsp"), constant(by as u64)));
    // An adjustor thunk: rcx -= 0x10, then the jump with RSP as it came.
    let ir = function(vec![block(
        0,
        &[],
        vec![
            write("rcx", add(read("rcx"), constant(-0x10i64 as u64))),
            jump(),
        ],
    )]);
    let found = jump_reads(&ir, CallConvention::MicrosoftX64, &[1]);
    assert_eq!(found.stack_forwarded, vec![0x5000]);
    assert_eq!(found.stack_stored, 0);
    // The same jump the graph does not name leaves the body in no other
    // function.
    assert!(
        reads(&ir, CallConvention::MicrosoftX64)
            .stack_forwarded
            .is_empty()
    );
    // A jump with RSP moved is no tail call: the frame is not the
    // caller's.
    let ir = function(vec![block(0, &[], vec![adjust(-8), jump()])]);
    let found = jump_reads(&ir, CallConvention::MicrosoftX64, &[1]);
    assert!(found.stack_forwarded.is_empty());
    // A thunk that overwrites its first stack parameter (System V: entry
    // RSP + 8) hands on a value of its own there.
    let ir = function(vec![block(
        0,
        &[],
        vec![store(based("rsp", 8), constant(1)), jump()],
    )]);
    let found = jump_reads(&ir, CallConvention::SysvAmd64, &[1]);
    assert_eq!(found.stack_forwarded, vec![0x5000]);
    assert_eq!((found.stack, found.stack_stored), (0, 0b1));
}

#[test]
fn stack_reads_follow_tail_jumps_less_the_slots_stored() {
    let body = |stack: u32, stack_stored: u32, stack_forwarded: Vec<u64>| BodyReads {
        stack,
        stack_stored,
        stack_forwarded,
        ..BodyReads::default()
    };
    // A jumps to B, which jumps to C; A stores slot 1. C loads slots 0 to
    // 2, B loads slot 3.
    let table = |address: u64| match address {
        0xa => Some(body(0, 0b10, vec![0xb])),
        0xb => Some(body(0b1000, 0, vec![0xc, 0xa])),
        0xc => Some(body(0b111, 0, Vec::new())),
        _ => None,
    };
    assert_eq!(resolve_stack_reads(0xc, table), Some(0b111));
    assert_eq!(resolve_stack_reads(0xb, table), Some(0b1111));
    assert_eq!(resolve_stack_reads(0xa, table), Some(0b1101));
    assert_eq!(resolve_stack_reads(0xd, table), None);
    // A destination without an answer adds nothing.
    let table = |address: u64| (address == 0xa).then(|| body(0b1, 0, vec![0xe]));
    assert_eq!(resolve_stack_reads(0xa, table), Some(0b1));
}

#[test]
fn forwarding_is_followed_through_chains_without_looping() {
    let body = |direct: u32, forwarded: Vec<(u64, u32)>| BodyReads {
        direct,
        forwarded,
        stack: 0,
        ..BodyReads::default()
    };
    // A hands RCX and RDX to B; B reads RDX and hands RCX back to A. Only
    // RDX is read anywhere on the chain.
    let table = |address: u64| match address {
        0xa => Some(body(0, vec![(0xb, 0b11)])),
        0xb => Some(body(0b10, vec![(0xa, 0b01)])),
        _ => None,
    };
    assert_eq!(resolve_reads(0xa, table), Some(0b10));
    assert_eq!(resolve_reads(0xb, table), Some(0b10));
    assert_eq!(resolve_reads(0xc, table), None);
    // Each function hands RCX on to the next, and only the last reads it:
    // read however far away, up to the bodies one answer looks at.
    let chain = |reader: u64| {
        move |address: u64| {
            (address <= reader).then(|| {
                if address == reader {
                    body(1, Vec::new())
                } else {
                    body(0, vec![(address + 1, 1)])
                }
            })
        }
    };
    assert_eq!(resolve_reads(0, chain(4)), Some(1));
    assert_eq!(resolve_reads(0, chain(63)), Some(1));
    assert_eq!(resolve_reads(0, chain(64)), Some(0));
}

#[test]
fn a_body_is_looked_at_once_for_all_the_registers_it_receives() {
    // 0 hands eight registers to each of a chain of three functions that
    // read none of them, and a ninth to 9, which reads it. Asked anew for
    // every register, the chain alone would be 8 * 8 * 8 bodies.
    let asked = std::cell::Cell::new(0);
    let table = |address: u64| {
        asked.set(asked.get() + 1);
        let eight = |to: u64| (16..24).map(move |bit| (to, 1u32 << bit, 1u32 << bit));
        Some(match address {
            0..=2 => BodyReads {
                moved: eight(address + 1)
                    .chain((address == 0).then_some((9, 0b100, 0b1)))
                    .collect(),
                ..BodyReads::default()
            },
            9 => BodyReads {
                direct: 0b1,
                ..BodyReads::default()
            },
            _ => BodyReads::default(),
        })
    };
    assert_eq!(resolve_reads(0, table), Some(0b100));
    assert_eq!(asked.get(), 5);
}

#[test]
fn a_register_never_named_is_not_handed_on_after_an_unmodeled_instruction() {
    // An unmodeled instruction, then a jump to the function at 0x5000.
    // The body names no argument register; without the instruction all
    // four Microsoft x64 registers reach the jump as they came, after it
    // none is known to.
    let jump = |first: Vec<Effect>| {
        let mut effects = first;
        effects.push(Effect::Branch {
            target: crate::ir::ControlTarget::Direct { address: 0x5000 },
            condition: None,
        });
        let jump = effects.len() as u64 - 1;
        jump_reads(
            &function(vec![block(0, &[], effects)]),
            CallConvention::MicrosoftX64,
            &[jump],
        )
    };
    assert_eq!(jump(Vec::new()).forwarded, vec![(0x5000, 0b1111)]);
    let mut found = jump(vec![Effect::Opaque {
        reason: "not modeled".to_owned(),
    }]);
    // They may still be there, and the instruction may read them.
    assert!(found.handed_on.open);
    assert_eq!(
        found.handed_on.registers,
        (0..4)
            .map(|bit| (Destination::Function(0x5000), 1 << bit, 1 << bit))
            .collect::<Vec<_>>()
    );
    found.handed_on = HandedOn::default();
    assert_eq!(found, BodyReads::default());
}

#[test]
fn one_answer_looks_at_a_bounded_number_of_bodies() {
    // Function 0 hands RCX to the functions 1 to 200, and only `reader`
    // reads it. One answer looks at no more than MAX_BODIES bodies (64:
    // function 0 and the destinations 1 to 63, in order).
    fn body(
        reader: u64,
        asked: &std::cell::Cell<usize>,
    ) -> impl FnMut(u64) -> Option<BodyReads> + '_ {
        move |address: u64| {
            asked.set(asked.get() + 1);
            Some(if address == 0 {
                BodyReads {
                    direct: 0,
                    forwarded: (1..=200).map(|destination| (destination, 1)).collect(),
                    stack: 0,
                    ..BodyReads::default()
                }
            } else {
                BodyReads {
                    direct: u32::from(address == reader),
                    forwarded: Vec::new(),
                    stack: 0,
                    ..BodyReads::default()
                }
            })
        }
    }
    assert_eq!(MAX_BODIES, 64);
    let asked = std::cell::Cell::new(0);
    assert_eq!(resolve_reads(0, body(63, &asked)), Some(1));
    assert_eq!(asked.get(), 64);
    let asked = std::cell::Cell::new(0);
    assert_eq!(resolve_reads(0, body(64, &asked)), Some(0));
    assert_eq!(asked.get(), 64);
    let asked = std::cell::Cell::new(0);
    assert_eq!(resolve_reads(0, body(200, &asked)), Some(0));
    assert_eq!(asked.get(), 64);
}

#[test]
fn a_body_read_while_the_capture_failed_is_not_remembered() {
    use sha2::{Digest, Sha256};
    use std::sync::atomic::{AtomicU64, Ordering};

    // An x86-64 ELF whose one segment maps `mov rax, rdi; ret` at 0x1000
    // (read, execute): under System V the function reads its first argument.
    let code = [0x48_u8, 0x89, 0xf8, 0xc3];
    let mut bytes = vec![0_u8; 0x100 + code.len()];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&2_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&62_u16.to_le_bytes());
    bytes[24..32].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[72..80].copy_from_slice(&0x100_u64.to_le_bytes());
    bytes[80..88].copy_from_slice(&0x1000_u64.to_le_bytes());
    bytes[96..104].copy_from_slice(&(code.len() as u64).to_le_bytes());
    bytes[104..112].copy_from_slice(&(code.len() as u64).to_le_bytes());
    bytes[0x100..].copy_from_slice(&code);
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "zword-callee-reads-{}-{}.elf",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, &bytes).unwrap();
    let pages = crate::image::input::PagedSnapshot::capture(
        std::fs::File::open(&path).unwrap(),
        bytes.len() as u64,
        &format!("{:x}", Sha256::digest(&bytes)),
        16,
    )
    .unwrap();
    let handle = Image::open_paged_snapshot(&path, std::sync::Arc::clone(&pages)).unwrap();
    let _ = std::fs::remove_file(&path);

    let mut reads = StoredReads::new(PathBuf::from("unused"), "unused".to_owned());
    reads.use_owned_snapshot(handle.owned_snapshot().expect("a verified capture"));
    let convention = CallConvention::SysvAmd64;
    let key = (0x1000_u64, std::mem::discriminant(&convention));
    let remembered = |reads: &StoredReads| reads.bodies.lock().unwrap().contains_key(&key);
    // The reader's own handle opens while the capture reads well.
    assert!(reads.image().is_some());
    assert_eq!(handle.capture_failure(), None);

    // The function's bytes cannot be read: there is no answer, the capture
    // is marked, and "no answer" is not what later callers are told.
    pages.forget_resident_pages();
    pages.inject_read_failures(usize::MAX);
    assert!(reads.body(0x1000, convention).is_none());
    assert_eq!(reads.argument_reads(0x1000, convention), None);
    let cause = handle.capture_failure().expect("the capture is marked");
    assert!(cause.contains("injected page read failure"), "{cause}");
    assert!(!remembered(&reads));

    // Reads work again: the body is analyzed and answered, and still not
    // remembered for a capture that failed once.
    pages.inject_read_failures(0);
    assert!(reads.body(0x1000, convention).is_some());
    assert!(reads.argument_reads(0x1000, convention).is_some());
    assert!(!remembered(&reads));
}

#[test]
fn an_argument_register_copied_to_another_is_read() {
    use crate::decompile::ssa_build::tests::location;
    // `double second(double a, double b) { return b; }` is movapd xmm0, xmm1;
    // `return a;` has no instruction, and says nothing of XMM0.
    let copy = |to: &str, from: &str| Effect::Write {
        destination: location(to, 0, 128),
        value: read_bits(from, 128),
        zero_extend_upper: false,
    };
    assert_eq!(
        copied_floats(&program(vec![copy("xmm0", "xmm1"), ret()]), 6),
        0b10
    );
    assert_eq!(copied_floats(&program(vec![ret()]), 6), 0);
    // XMM1 holds the function's own value.
    let own = vec![copy("xmm1", "xmm2"), copy("xmm0", "xmm1"), ret()];
    assert_eq!(copied_floats(&program(own), 6), 0b100);
    // Kept over a call: `movaps xmm6, xmm2`.
    let kept = || program(vec![copy("xmm6", "xmm2"), ret()]);
    assert_eq!(copied_floats(&kept(), 6), 0);
    assert_eq!(copied_floats(&kept(), u8::MAX), 0b100);
}

#[test]
fn floating_point_argument_registers_read_at_entry_are_read() {
    // rax = low half of XMM1 + 1 reads XMM1. Writing XMM0's low half over
    // its upper lanes and reading the result back reads none of XMM0's
    // entry value as a number.
    let ir = program(vec![
        write("rax", add(read("xmm1"), constant(1))),
        write("xmm0", load(based("rsp", 8))),
        write("rcx", read("xmm0")),
        ret(),
    ]);
    let found = reads(&ir, CallConvention::SysvAmd64);
    assert_eq!(found.direct >> FLOAT_READS_SHIFT, 0b10);
    assert_eq!(found.direct & ((1 << FLOAT_READS_SHIFT) - 1), 0);
    // Microsoft x64 bodies answer for XMM0 to XMM3, its argument
    // registers: a read of XMM5 is none.
    assert_eq!(
        reads(&ir, CallConvention::MicrosoftX64).direct >> FLOAT_READS_SHIFT,
        0b10
    );
    let ir = program(vec![
        write("rax", add(read("xmm5"), constant(1))),
        write("rcx", add(read("xmm3"), constant(1))),
        ret(),
    ]);
    assert_eq!(
        reads(&ir, CallConvention::MicrosoftX64).direct >> FLOAT_READS_SHIFT,
        0b1000
    );
    assert_eq!(
        reads(&ir, CallConvention::SysvAmd64).direct >> FLOAT_READS_SHIFT,
        0b10_1000
    );
}

#[test]
fn float_results_are_kept_only_where_nothing_uses_the_register() {
    use super::super::xmm_results::ResultPaths;
    // (paths that write, keep the entry value, go through these, are not
    // known; instructions that write anywhere; direct calls anywhere)
    let paths =
        |written: bool, entry: bool, via: &[u64], unknown: bool, writes: bool, callees: &[u64]| {
            ResultPaths {
                written,
                entry,
                via: via.to_vec(),
                unknown,
                writes,
                callees: callees.to_vec(),
                slots: Vec::new(),
            }
        };
    let body = |xmm0: ResultPaths| BodyReads {
        results: Some([xmm0, paths(false, false, &[], true, false, &[])]),
        ..BodyReads::default()
    };
    // 0xa writes; 0xb keeps; 0xc never returns; 0xd writes on one path
    // and keeps on the other; 0xe returns what 0xa or 0xc leave; 0xf
    // returns what 0xb leaves; 0x20 writes the register, then returns what
    // 0xb leaves; 0x21 keeps it on its paths but calls 0xa; 0x22 has an
    // instruction of unknown effect; 0x23 has one and writes the register
    // elsewhere; 0x11 keeps or returns what it returns itself; 0x12
    // returns what an import leaves; 0x24 calls a function without an
    // answer; 0x25 calls 0xb and returns only through 0xc; 0x26 calls an
    // imported stack probe; 0x27 jumps to one; 0x28 calls one through its
    // import slot and returns what it leaves; 0x29 calls through a slot
    // that is no stack probe's.
    let through_slot = |slot: u64| ResultPaths {
        via: vec![slot],
        slots: vec![slot],
        ..ResultPaths::default()
    };
    // 0x50 to 0x53 return what the next one leaves, and 0x54 writes the
    // register: five functions, the depth followed; 0x56 returns what
    // 0x55 leaves, and 0x55 0x50's, two more.
    let table = |address: u64| match address {
        0x50..=0x53 => Some(body(paths(
            false,
            false,
            &[address + 1],
            false,
            false,
            &[address + 1],
        ))),
        0x54 => Some(body(paths(true, false, &[], false, true, &[]))),
        0x55 => Some(body(paths(false, false, &[0x50], false, false, &[0x50]))),
        0x56 => Some(body(paths(false, false, &[0x55], false, false, &[0x55]))),
        0x28 => Some(body(through_slot(0x98))),
        0x29 => Some(body(through_slot(0x97))),
        0xa => Some(body(paths(true, false, &[], false, true, &[]))),
        0xb => Some(body(paths(false, true, &[], false, false, &[]))),
        0xc => Some(body(paths(false, false, &[], false, false, &[]))),
        0xd => Some(body(paths(true, true, &[], false, true, &[]))),
        0xe => Some(body(paths(
            false,
            false,
            &[0xa, 0xc],
            false,
            false,
            &[0xa, 0xc],
        ))),
        0xf => Some(body(paths(false, false, &[0xb], false, false, &[0xb]))),
        0x20 => Some(body(paths(false, false, &[0xb], false, true, &[0xb]))),
        0x21 => Some(body(paths(false, true, &[], false, false, &[0xa]))),
        0x22 => Some(body(paths(false, false, &[], true, false, &[]))),
        0x23 => Some(body(paths(false, false, &[], true, true, &[]))),
        0x11 => Some(body(paths(false, true, &[0x11], false, false, &[0x11]))),
        0x12 => Some(body(paths(false, false, &[0x99], false, false, &[]))),
        0x24 => Some(body(paths(false, true, &[], false, false, &[0x13]))),
        0x25 => Some(body(paths(false, false, &[0xc], false, false, &[0xb, 0xc]))),
        0x26 => Some(body(paths(false, true, &[], false, false, &[0x98]))),
        0x27 => Some(body(paths(false, false, &[0x98], false, false, &[]))),
        _ => None,
    };
    let import = |address: u64| match address {
        0x99 => Some(super::Import::Convention),
        0x98 => Some(super::Import::StackProbe),
        _ => None,
    };
    let xmm0 = |address: u64| {
        resolve_float_results(address, table, import).map(|found| (found.written, found.kept))
    };
    assert_eq!(xmm0(0xa), Some((1, 0)));
    assert_eq!(xmm0(0xb), Some((0, 1)));
    assert_eq!(xmm0(0xc), Some((0, 0)));
    assert_eq!(xmm0(0xd), Some((1, 0)));
    assert_eq!(xmm0(0xe), Some((1, 0)));
    assert_eq!(xmm0(0xf), Some((0, 1)));
    assert_eq!(xmm0(0x20), Some((1, 0)));
    assert_eq!(xmm0(0x21), Some((1, 0)));
    assert_eq!(xmm0(0x22), Some((0, 0)));
    assert_eq!(xmm0(0x23), Some((1, 0)));
    assert_eq!(xmm0(0x11), Some((0, 1)));
    assert_eq!(xmm0(0x12), Some((1, 0)));
    assert_eq!(xmm0(0x24), Some((0, 0)));
    assert_eq!(xmm0(0x25), Some((0, 0)));
    assert_eq!(xmm0(0x26), Some((0, 1)));
    assert_eq!(xmm0(0x27), Some((0, 1)));
    assert_eq!(xmm0(0x28), Some((0, 1)));
    assert_eq!(xmm0(0x29), Some((1, 0)));
    assert_eq!(MAX_RESULT_DEPTH, 5);
    assert_eq!(xmm0(0x50), Some((1, 0)));
    assert_eq!(xmm0(0x56), Some((0, 0)));
    assert_eq!(xmm0(0x13), None);
}

#[test]
fn a_long_function_past_many_unwind_rows_is_traversed_with_the_larger_bounds() {
    use crate::image::test_pe::{FILLERS, long_and_short, open};
    for fillers in [0, FILLERS] {
        let (bytes, long, short) = long_and_short(fillers);
        let opened = open(&bytes, &format!("callee-reads-{fillers}")).unwrap();
        assert_eq!(owner_limits(&opened.image, long).max_instructions, 16384);
        assert_eq!(owner_limits(&opened.image, short).max_instructions, 8192);
    }
}

/// What a function reads with those it hands its arguments on to, and
/// whether all of them were followed.
#[test]
fn all_reads_say_when_the_walk_was_cut() {
    // 0 hands its second register on, down a chain whose last function
    // reads it.
    let chain = |length: u64| {
        move |address: u64| {
            Some(BodyReads {
                direct: if address == length { 0b10 } else { 0 },
                forwarded: (address < length)
                    .then_some((address + 1, 0b10))
                    .into_iter()
                    .collect(),
                ..BodyReads::default()
            })
        }
    };
    assert_eq!(resolve_all_reads(0, 3, chain(3)), Some((0b10, 0, true)));
    assert_eq!(resolve_all_reads(0, 3, chain(4)), Some((0, 0, false)));
    assert_eq!(resolve_all_reads(0, 64, chain(63)), Some((0b10, 0, true)));
    // One body more than are read.
    assert_eq!(resolve_all_reads(0, 64, chain(64)), Some((0, 0, false)));
    // 1 and 2 hand the register round; 2 also hands it to 3 in another
    // place, which reads it there. 1 is asked first, and still learns it.
    let ring = |address: u64| {
        Some(match address {
            1 => BodyReads {
                forwarded: vec![(2, 0b1)],
                ..BodyReads::default()
            },
            2 => BodyReads {
                forwarded: vec![(1, 0b1)],
                moved: vec![(3, 0b1, 0b100)],
                ..BodyReads::default()
            },
            3 => BodyReads {
                direct: 0b100,
                ..BodyReads::default()
            },
            _ => return None,
        })
    };
    assert_eq!(resolve_all_reads(1, 64, ring), Some((0b1, 0, true)));
    // A destination without an answer: a lower bound.
    let open = |address: u64| {
        (address == 0).then(|| BodyReads {
            direct: 0b1,
            forwarded: vec![(9, 0b10)],
            ..BodyReads::default()
        })
    };
    assert_eq!(resolve_all_reads(0, 64, open), Some((0b1, 0, false)));
    assert_eq!(resolve_all_reads(9, 64, open), None);
    // A register the body reads itself needs no one else.
    let settled = |address: u64| {
        (address == 0).then(|| BodyReads {
            direct: 0b10,
            forwarded: vec![(9, 0b10)],
            ..BodyReads::default()
        })
    };
    assert_eq!(resolve_all_reads(0, 64, settled), Some((0b10, 0, true)));
}

/// `note(); return keep(d) ^ 3;` with four parameters, as MSVC compiles it:
/// `note` leaves R9 alone, and R9 goes to `keep` as its first argument.
#[test]
fn a_register_left_by_a_call_may_be_handed_on_in_another() {
    const REGISTERS: CallConvention = CallConvention::MicrosoftX64;
    let calls = |address: u64| Effect::AbiCall {
        target: crate::ir::ControlTarget::Direct { address },
        convention: REGISTERS,
        link_address: None,
        go_evidence: None,
    };
    let own = reads(
        &program(vec![
            calls(0x10),
            write("rcx", read("r9")),
            calls(0x20),
            ret(),
        ]),
        REGISTERS,
    );
    let handed = (Destination::Function(0x20), 0b1000, 0b1);
    assert!(own.handed_on.registers.contains(&handed), "{own:?}");
}

/// [`unread_may_take`] by each way a body ends or hands a register on. Bit 0
/// is the register its prototype lists, bit 1 the one asked about.
#[test]
fn a_register_may_be_taken_unless_every_way_out_is_read() {
    const REGISTERS: CallConvention = CallConvention::SysvAmd64;
    let calls = |address: u64| Effect::AbiCall {
        target: crate::ir::ControlTarget::Direct { address },
        convention: REGISTERS,
        link_address: None,
        go_evidence: None,
    };
    let stack = std::cell::Cell::new(true);
    // 0x10 does not read the second register, 0x20 does, 0x30 has no body.
    let taken = |ir: &FunctionIr, jumps: &[u64]| {
        let own = jump_reads(ir, REGISTERS, jumps);
        unread_may_take(
            0x1000,
            (0b10, stack.get()),
            MAX_DEPTH,
            |address| match address {
                0x1000 => Some(own.clone()),
                0x10 | 0x40 => Some(BodyReads::default()),
                0x20 => Some(BodyReads {
                    direct: 0b10,
                    ..BodyReads::default()
                }),
                _ => None,
            },
            |slot| (slot == 0x5000).then_some(Bound::Takes(1)),
        )
    };
    let to = |address: u64, before: Vec<Effect>| {
        let mut effects = before;
        effects.push(calls(address));
        effects.push(ret());
        program(effects)
    };
    assert!(!taken(
        &program(vec![write("rax", read("rdi")), ret()]),
        &[]
    ));
    assert!(!taken(&to(0x10, vec![]), &[]));
    assert!(taken(&to(0x20, vec![]), &[]));
    assert!(taken(&to(0x30, vec![]), &[]));
    // Another value in the register at the call, also after a first call,
    // which leaves at most that value.
    let eight = || write("rsi", constant(8));
    assert!(!taken(&to(0x30, vec![eight()]), &[]));
    assert!(!taken(&to(0x30, vec![eight(), calls(0x10)]), &[]));
    // Its own value after a first call, which may leave it.
    assert!(taken(&to(0x30, vec![calls(0x10)]), &[]));
    // After the call of an import that takes one register and, as the
    // convention says, leaves none.
    let import = || Effect::AbiCall {
        target: crate::ir::ControlTarget::Indirect {
            value: load(absolute(0x5000)),
        },
        convention: REGISTERS,
        link_address: None,
        go_evidence: None,
    };
    assert!(!taken(&to(0x30, vec![import()]), &[]));
    assert!(!taken(&to(0x30, vec![import(), calls(0x10)]), &[]));
    assert!(taken(&to(0x30, vec![calls(0x30), import()]), &[]));
    // A function of the image that writes the register, and only that one.
    assert!(!taken(&to(0x30, vec![calls(0x40)]), &[]));
    let moved = || write("rsi", read("rdx"));
    assert!(!taken(&to(0x30, vec![calls(0x40), moved()]), &[]));
    assert!(taken(
        &to(0x30, vec![calls(0x10), write("rdx", read("rsi"))]),
        &[]
    ));
    // The register named by the body, or saved over the call.
    let named = vec![import(), write("rsi", add(read("rsi"), constant(0)))];
    assert!(!taken(&to(0x30, named), &[]));
    let saved = vec![
        write("rbx", read("rsi")),
        import(),
        write("rsi", read("rbx")),
    ];
    assert!(taken(&to(0x30, saved), &[]));
    // On one of two paths only, and on both.
    let paths = |first: Vec<Effect>, second: Vec<Effect>| {
        function(vec![
            block(
                0,
                &[2, 0x20],
                vec![compare(read("rdi"), constant(0)), branch(0x20, Some("e"))],
            ),
            block(2, &[0x30], [first, vec![branch(0x30, None)]].concat()),
            block(0x20, &[0x30], [second, vec![branch(0x30, None)]].concat()),
            block(0x30, &[], vec![calls(0x30), ret()]),
        ])
    };
    assert!(taken(&paths(vec![import()], vec![]), &[]));
    assert!(taken(&paths(vec![], vec![import()]), &[]));
    let both = paths(vec![import()], vec![import()]);
    assert!(!taken(&both, &[]), "{:?}", reads(&both, REGISTERS));
    // Moved on two paths after a call that leaves it.
    let moved = || vec![calls(0x10), write("rdi", read("rsi"))];
    let own = reads(&paths(moved(), moved()), REGISTERS);
    let handed = (Destination::Function(0x30), 0b10, 0b1);
    assert!(own.handed_on.registers.contains(&handed), "{own:?}");
    // Read after a call, which may leave it, or another value put there.
    let after = |first: Vec<Effect>| {
        let mut effects = first;
        effects.extend([calls(0x10), write("rax", load(based("rsi", 0))), ret()]);
        program(effects)
    };
    assert!(taken(&after(vec![]), &[]));
    assert!(!taken(&after(vec![eight()]), &[]));
    // Kept in another register over a call.
    let kept = vec![
        write("rbx", read("rsi")),
        calls(0x10),
        write("rsi", read("rbx")),
    ];
    assert!(taken(&to(0x30, kept), &[]));
    let other = vec![
        write("rax", read("rsi")),
        calls(0x10),
        write("rsi", read("rax")),
    ];
    assert!(taken(&to(0x30, other), &[]));
    // An instruction that is not modeled.
    let opaque = Effect::Opaque {
        reason: "not modeled".to_owned(),
    };
    assert!(taken(&program(vec![opaque, ret()]), &[]));
    // Jumps: to an address the graph names as a function's, and one it does
    // not (a traversal cut short), which goes on in unread code.
    let jump = |address: u64| {
        function(vec![block(
            0,
            &[],
            vec![Effect::Branch {
                target: crate::ir::ControlTarget::Direct { address },
                condition: None,
            }],
        )])
    };
    assert!(!taken(&jump(0x10), &[0]));
    assert!(taken(&jump(0x20), &[0]));
    assert!(taken(&jump(0x30), &[0]));
    assert!(taken(&jump(0x10), &[]));
    // Through a pointer, whatever is in the registers.
    let through = |address: EffectiveAddress, before: Vec<Effect>| {
        let mut effects = before;
        effects.push(Effect::Branch {
            target: crate::ir::ControlTarget::Indirect {
                value: load(address),
            },
            condition: None,
        });
        function(vec![block(0, &[], effects)])
    };
    assert!(taken(&through(absolute(0x4000), vec![eight()]), &[]));
    assert!(taken(&through(based("rdi", 0x10), vec![eight()]), &[]));
    // Not asked about a stack argument: where another value is in the
    // register and nothing copied its own, which a switch may go on with.
    stack.set(false);
    let slot = |before: Vec<Effect>| through(absolute(0x4000), before);
    assert!(!taken(&slot(vec![eight()]), &[]));
    assert!(!taken(&through(based("rdi", 0x10), vec![eight()]), &[]));
    assert!(taken(&slot(vec![]), &[]));
    assert!(taken(&through(based("rdi", 0x10), vec![]), &[]));
    let copied = || vec![write("rbx", read("rsi")), eight()];
    assert!(taken(&through(based("rdi", 0x10), copied()), &[]));
    stack.set(true);
    // Through a slot the loader binds to a function of one parameter.
    assert!(!taken(&through(absolute(0x5000), vec![]), &[]));
    let moved = vec![write("rdi", read("rsi"))];
    assert!(taken(&through(absolute(0x5000), moved), &[]));
    // A call that does not come back ends the path.
    let mut ends = program(vec![calls(0x10), ret()]);
    ends.blocks[0].instructions.truncate(1);
    ends.blocks[0].successors.clear();
    assert!(!taken(&ends, &[]));
}

/// What a call that may leave a register alone comes before keeps the
/// register from being unread, and proves a late read of it only where the
/// call is shown to leave it alone.
#[test]
fn a_read_after_a_call_counts_unless_the_call_destroys_the_register() {
    let answer = |late: LateUses, destroys: fn(u64, u8) -> bool, keeps: fn(u64, u8) -> bool| {
        let mut late = Some(Arc::new(late));
        let uses = resolve_argument_uses(
            1,
            |address| match address {
                1 => Some(BodyReads {
                    uses: Some(RegisterUses {
                        late: late.take().unwrap(),
                        ..RegisterUses::default()
                    }),
                    ..BodyReads::default()
                }),
                // Reads its first.
                2 => Some(BodyReads {
                    uses: Some(RegisterUses {
                        used: 1,
                        read: 1,
                        ..RegisterUses::default()
                    }),
                    ..BodyReads::default()
                }),
                _ => None,
            },
            destroys,
            keeps,
        );
        assert_eq!(uses.used, 0);
        (uses.unread & 0xf, uses.late & 0xf)
    };
    // The fourth (R9 or RCX, whatever number 9 is) is read after a call of
    // function 7, the third handed on to function 2 after one of 7 and 8.
    let late = || LateUses {
        conditions: vec![(7, 9), (7, 8), (8, 8)],
        facts: vec![
            (0b1000, Late::Used, 0b001),
            (0b0100, Late::Passed(2, 0b0001), 0b110),
            // Function 2 does not use its second.
            (0b0010, Late::Passed(2, 0b0010), 0),
        ],
    };
    let (none, seven): (fn(u64, u8) -> bool, _) = (|_, _| false, |callee, _| callee == 7);
    assert_eq!(answer(late(), none, none), (0b0011, 0));
    assert_eq!(answer(late(), |callee, _| callee == 8, none), (0b0111, 0));
    assert_eq!(answer(late(), seven, none), (0b1111, 0));
    // Function 7 is shown to leave both registers alone, or every callee is.
    assert_eq!(answer(late(), none, seven), (0b0011, 0b1000));
    assert_eq!(answer(late(), none, |_, _| true), (0b0011, 0b1100));
}

/// A body's address, and what it uses and passes on.
type Uses = (u64, u32, &'static [(u64, u32, u32, bool)]);

fn uses_of(bodies: &'static [Uses]) -> impl FnMut(u64) -> Option<BodyReads> {
    move |address| {
        let &(_, used, passed) = bodies.iter().find(|body| body.0 == address)?;
        Some(BodyReads {
            uses: Some(RegisterUses {
                used,
                read: used,
                passed: passed.to_vec(),
                ..RegisterUses::default()
            }),
            ..BodyReads::default()
        })
    }
}

#[test]
fn a_register_is_unread_only_where_every_function_it_reaches_leaves_it() {
    let answer = |bodies| {
        let uses = resolve_argument_uses(1, uses_of(bodies), |_, _| false, |_, _| false);
        (uses.unread & 0xf, uses.used & 0xf)
    };
    // Function 1 uses its first and hands its third on as 2's second.
    assert_eq!(
        answer(&[(1, 0b0001, &[(2, 0b0100, 0b0010, false)]), (2, 0b0001, &[])]),
        (0b1110, 0b0001)
    );
    assert_eq!(
        answer(&[(1, 0b0001, &[(2, 0b0100, 0b0010, false)]), (2, 0b0010, &[])]),
        (0b1010, 0b0101)
    );
    // Function 2 has no body: neither.
    assert_eq!(
        answer(&[(1, 0b0001, &[(2, 0b0100, 0b0010, false)])]),
        (0b1010, 0b0001)
    );
    // Recursion: in its own place a register says nothing new, in another
    // it is not followed.
    assert_eq!(
        answer(&[(
            1,
            0b0001,
            &[(1, 0b0010, 0b0010, false), (1, 0b1000, 0b0100, false)]
        )]),
        (0b0110, 0b0001)
    );
    // Nothing known of the function itself.
    assert_eq!(answer(&[]), (0, 0));
}

#[test]
fn an_unmodeled_instruction_reads_the_registers_an_argument_was_copied_to() {
    let instruction = |address: u64, bytes: &str, effects: Vec<Effect>| crate::ir::InstructionIr {
        address,
        size: (bytes.len() / 2) as u32,
        bytes: bytes.into(),
        status: if effects.is_empty() {
            LiftStatus::Exact
        } else {
            LiftStatus::Opaque
        },
        effects,
        pe_import: None,
    };
    let bounded = || {
        vec![Effect::BoundedOpaque {
            reason: "test".into(),
            registers: vec!["xmm0".into()],
            segment_bases: Vec::new(),
            flags: false,
            direction_flag: false,
            memory: false,
        }]
    };
    let answer = |code: &[(&str, bool)]| {
        let mut ir = program(vec![ret()]);
        let start = ir.blocks[0].start;
        let mut address = start;
        ir.blocks[0].instructions = code
            .iter()
            .map(|&(bytes, unmodeled)| {
                let effects = if unmodeled { bounded() } else { Vec::new() };
                let made = instruction(address, bytes, effects);
                address += u64::from(made.size);
                made
            })
            .collect();
        unmodeled_reads(&ir, CallConvention::MicrosoftX64)
    };
    // vmovdqu ymm0, [rdx]
    const LOAD_RDX: (&str, bool) = ("c5fe6f02", true);
    // vmovdqu ymm0, [r10]
    const LOAD_R10: (&str, bool) = ("c4c17e6f02", true);
    assert_eq!(answer(&[LOAD_RDX]), Some(0b0010));
    // mov r10, r9 before it.
    assert_eq!(answer(&[("4d89ca", false), LOAD_R10]), Some(0b1000));
    // xor edx, edx before it: the entry value is gone.
    assert_eq!(answer(&[("31d2", false), LOAD_RDX]), Some(0));
    // mov dl, 1 leaves the rest of it.
    assert_eq!(answer(&[("b201", false), LOAD_RDX]), Some(0b0010));
    // Every instruction has a model.
    assert_eq!(answer(&[("4d89ca", false)]), Some(0));
}

#[test]
fn the_registers_a_body_uses_or_passes_on_are_all_listed() {
    let uses = |ir: &FunctionIr, convention, jumps: &[u64]| {
        let options = BuildOptions {
            call_results: true,
            ..BuildOptions::default()
        };
        let build = ssa_build::build(ir, &options).expect("builds");
        register_uses(&build.function, convention, jumps)
    };
    const X64: CallConvention = CallConvention::MicrosoftX64;
    // RCX is read, RDX stored and never loaded: a store is a use. R8 is
    // overwritten and R9 never named.
    let ir = program(vec![
        write("rax", add(read("rcx"), constant(1))),
        store(absolute(0x4000), read("rdx")),
        write("r8", constant(1)),
        ret(),
    ]);
    let found = uses(&ir, X64, &[]).unwrap();
    assert_eq!((found.used, found.passed), (0b0011, vec![]));
    // RAX returned is the entry value of RCX: the caller may read it.
    let ir = program(vec![write("rax", read("rcx")), ret()]);
    assert_eq!(uses(&ir, X64, &[]).unwrap().used, 0b0001);
    // A System V function returns RDX as it came: a caller may take it for
    // the second half of a result.
    let ir = program(vec![write("rax", constant(0)), ret()]);
    assert_eq!(uses(&ir, X64, &[]).unwrap().used, 0);
    assert_eq!(
        uses(&ir, CallConvention::SysvAmd64, &[]).unwrap().used,
        0b0100
    );
    // A call of 0x9000 receives every register the body leaves, named or
    // not, and R8 in RDX's place; after it nothing of them is left.
    let ir = program(vec![
        write("rdx", read("r8")),
        call(X64, None),
        write("rax", read("r9")),
        ret(),
    ]);
    let found = uses(&ir, X64, &[]).unwrap();
    assert_eq!(found.used, 0);
    assert_eq!(
        found.passed,
        vec![
            (0x9000, 0b0001, 0b0001, false),
            (0x9000, 0b0100, 0b0010, false),
            (0x9000, 0b0100, 0b0100, false),
            (0x9000, 0b1000, 0b1000, false),
        ]
    );
    // A jump through a pointer hands every register to code not known, and
    // an exit the graph does not explain gives no answer.
    let through = |target| {
        function(vec![block(
            0,
            &[],
            vec![Effect::Branch {
                target,
                condition: None,
            }],
        )])
    };
    let ir = through(crate::ir::ControlTarget::Indirect {
        value: load(absolute(0x4000)),
    });
    assert_eq!(uses(&ir, X64, &[]).unwrap().used, 0b1111);
    let ir = through(crate::ir::ControlTarget::Direct { address: 0x5000 });
    assert_eq!(uses(&ir, X64, &[]), None);
    let found = uses(&ir, X64, &[0]).unwrap();
    assert_eq!((found.used, found.passed.len()), (0, 4));
}

#[test]
fn setting_every_bit_of_a_register_is_not_a_read() {
    let with = |op, root: &str, by: u64, bits: u16| crate::ir::Value::Binary {
        op,
        left: Box::new(read_bits(root, bits as u8)),
        right: Box::new(crate::ir::Value::Constant { value: by, bits }),
        bits,
    };
    let of = |value: crate::ir::Value| {
        let ir = program(vec![write("r8", value), write("rax", read("r8")), ret()]);
        reads(&ir, CallConvention::MicrosoftX64).direct
    };
    use crate::ir::BinaryOp::{And, Or};
    // or r8, -1; and r8, 0
    assert_eq!(of(with(Or, "r8", u64::MAX, 64)), 0);
    assert_eq!(of(with(And, "r8", 0, 64)), 0);
    // or r8, 0xff; and r8, 0xff: the other bits are what the caller passed.
    assert_eq!(of(with(Or, "r8", 0xff, 64)), 0b100);
    assert_eq!(of(with(And, "r8", 0xff, 64)), 0b100);
}

/// Positions from the second on, asked of bodies known by address.
#[test]
fn a_jump_to_unknown_code_hands_on_what_a_call_does_not() {
    let takes = |bodies: &[(u64, BodyReads)], first: usize| {
        takes_past(
            0x1000,
            first,
            |at| {
                (bodies.iter())
                    .find(|(address, _)| *address == at)
                    .map(|(_, reads)| reads.clone())
            },
            |_| None,
            &|_| None,
            |_| None,
        )
    };
    let body = BodyReads::default;
    // RCX alone is read.
    let one = BodyReads {
        direct: 1,
        ..body()
    };
    assert!(!takes(&[(0x1000, one.clone())], 1));
    assert!(takes(&[(0x1000, one)], 0));
    // Code that is not known.
    assert!(takes(&[], 1));
    // A number in XMM2 is the third argument.
    let number = BodyReads {
        direct: 4 << FLOAT_READS_SHIFT,
        ..body()
    };
    assert!(takes(&[(0x1000, number.clone())], 2));
    assert!(!takes(&[(0x1000, number)], 3));
    // `jmp [table]` with R9 as it came.
    let jump = BodyReads {
        handed_unknown: 8,
        unknown_exit: true,
        ..body()
    };
    assert!(takes(&[(0x1000, jump.clone())], 3));
    // The same in a function that is called on the way: as a call would.
    let through = BodyReads {
        forwarded: vec![(0x2000, 8)],
        ..body()
    };
    assert!(!takes(&[(0x1000, through), (0x2000, jump.clone())], 3));
    // One with R8 and R9 written before it.
    let written = BodyReads {
        handed_unknown: 3,
        unknown_exit: true,
        ..body()
    };
    assert!(!takes(&[(0x1000, written)], 2));
    // It may load the caller's fifth argument.
    let fifth = BodyReads {
        unknown_exit: true,
        ..body()
    };
    assert!(takes(&[(0x1000, fifth)], 4));
    let loads = BodyReads { stack: 2, ..body() };
    assert!(takes(&[(0x1000, loads.clone())], 5));
    assert!(!takes(&[(0x1000, loads)], 6));
    // Handed to a function by address: its code says, or is not known.
    for forwarded in [8, 8 << FLOAT_READS_SHIFT] {
        let hands = BodyReads {
            forwarded: vec![(0x2000, forwarded)],
            ..body()
        };
        let reads = BodyReads {
            direct: forwarded,
            ..body()
        };
        assert!(takes(&[(0x1000, hands.clone())], 3));
        assert!(takes(&[(0x1000, hands.clone()), (0x2000, reads)], 3));
        assert!(!takes(&[(0x1000, hands), (0x2000, body())], 3));
    }
    // R9 handed on as RDX.
    let moved = BodyReads {
        moved: vec![(0x2000, 8, 2)],
        ..body()
    };
    let second = |direct| BodyReads { direct, ..body() };
    assert!(takes(&[(0x1000, moved.clone()), (0x2000, second(2))], 3));
    assert!(!takes(&[(0x1000, moved), (0x2000, second(9))], 3));
    // XMM3 as it came at a call that sets R9: the callee reads R9 alone.
    let number = BodyReads {
        forwarded: vec![(0x2000, 8 << FLOAT_READS_SHIFT)],
        ..body()
    };
    let reads = |direct| BodyReads { direct, ..body() };
    assert!(!takes(&[(0x1000, number.clone()), (0x2000, reads(8))], 3));
    let there = reads(8 << FLOAT_READS_SHIFT);
    assert!(takes(&[(0x1000, number), (0x2000, there)], 3));
    // `...`.
    let variadic = BodyReads {
        variadic_saves: 14,
        ..body()
    };
    assert!(takes(&[(0x1000, variadic)], 1));
}

/// `test ecx, ecx; je L; call 0x9000; L: jmp 0x3000`: the jump finds in R8
/// what the caller set where the call was left out.
#[test]
fn a_way_without_a_call_hands_a_register_on() {
    const X64: CallConvention = CallConvention::MicrosoftX64;
    type Code<'a> = (u64, &'a [&'a str], &'a [u64]);
    let of = |blocks: &[Code]| {
        let mut ir = program(vec![ret()]);
        let model = ir.blocks.remove(0);
        for &(start, code, successors) in blocks {
            let mut one = model.clone();
            one.start = start;
            one.successors = successors.to_vec();
            let mut address = start;
            one.instructions = (code.iter())
                .map(|bytes| {
                    let effects = if bytes.starts_with("e8") {
                        vec![call(X64, None)]
                    } else {
                        Vec::new()
                    };
                    let mut made = instruction(address, LiftStatus::Exact, effects);
                    made.bytes = (*bytes).into();
                    made.size = (bytes.len() / 2) as u32;
                    address += u64::from(made.size);
                    made
                })
                .collect();
            ir.blocks.push(one);
        }
        ir.entry = blocks[0].0;
        let found = register_flow::passed_on(&ir, X64, |_| None);
        assert!(!found.open && found.lost == 0);
        found.to
    };
    let every: Vec<u32> = (0..4).chain(16..20).map(|bit| 1 << bit).collect();
    let all = |to: u64| -> Vec<_> {
        (every.iter())
            .map(|&bit| (Destination::Function(to), bit, bit))
            .collect()
    };
    let to = |found: &[(Destination, u32, u32)], at: u64| -> Vec<_> {
        (found.iter().copied())
            .filter(|one| one.0 == Destination::Function(at))
            .collect()
    };
    let some = of(&[
        (0x1000, &["85c9", "7405"], &[0x1004, 0x1009]),
        (0x1004, &["e8f70f0000"], &[0x1009]),
        (0x1009, &["e9f21f0000"], &[]),
    ]);
    assert_eq!(to(&some, 0x3000), all(0x3000));
    assert_eq!(to(&some, 0x9000), all(0x9000));
    // The call on every way.
    let none = of(&[
        (0x1004, &["e8f70f0000"], &[0x1009]),
        (0x1009, &["e9f21f0000"], &[]),
    ]);
    assert_eq!(to(&none, 0x3000), []);
    // Round a loop: the first time it is still there, in R9 too.
    let round = of(&[
        (0x1001, &["4d89c1"], &[0x1004]),
        (0x1004, &["e8f70f0000"], &[0x1004, 0x1009]),
        (0x1009, &["c3"], &[]),
    ]);
    let there = Destination::Function(0x9000);
    assert!(round.contains(&(there, 4, 4)) && round.contains(&(there, 4, 8)));
    assert!(!round.contains(&(there, 8, 8)));
    // `jmp [rip + 0x100]`, `jmp rax`: a pointer at a
    // known place, and one anywhere.
    let slot = of(&[(0x1000, &["ff2500010000"], &[])]);
    assert!(slot.contains(&(Destination::Slot(0x1106), 4, 4)));
    let anywhere = of(&[(0x1000, &["ffe0"], &[])]);
    assert!(anywhere.contains(&(Destination::Unknown, 4, 4)));

    let takes = |to: Destination, bound: Option<Bound>, stated: Option<u32>| {
        let hands = BodyReads {
            passed_on: PassedOn {
                to: vec![(to, 4, 4)],
                ..PassedOn::default()
            },
            ..BodyReads::default()
        };
        takes_past(
            0x1000,
            2,
            |at| match at {
                0x1000 => Some(hands.clone()),
                0x4000 => Some(BodyReads {
                    direct: 4,
                    ..BodyReads::default()
                }),
                _ => None,
            },
            |_| bound,
            &|asked| stated.filter(|_| asked == to),
            |_| None,
        )
    };
    // To a function that reads it, and to one whose code is not known.
    assert!(takes(Destination::Function(0x4000), None, None));
    assert!(takes(Destination::Function(0x3000), None, None));
    // Through a pointer to a function of three, of two, of three whose last is a
    // number in XMM2.
    let slot = Destination::Slot(0x7000);
    assert!(takes(slot, None, Some(7)) && !takes(slot, None, Some(3)));
    assert!(!takes(slot, None, Some(3 | 4 << FLOAT_READS_SHIFT)));
    // One at a known place of which nothing says what it takes, and one from
    // nowhere known.
    assert!(takes(slot, None, None) && !takes(Destination::Unknown, None, None));
    // It points to a function that reads the third register, or to an import
    // that is declared to take three arguments, or two.
    assert!(takes(slot, Some(Bound::Function(0x4000)), None));
    assert!(takes(slot, Some(Bound::Takes(7)), None));
    assert!(!takes(slot, Some(Bound::Takes(3)), None));
    assert!(takes(slot, Some(Bound::Any), None));
}

/// 0x1000 calls 0x2000, which calls the variadic 0x3000 with R8 as it came and
/// a text in RCX: R8 is taken where the text asks for two more arguments.
#[test]
fn a_format_says_what_a_variadic_function_takes_of_a_callee() {
    const TEXT: u64 = 0x7000;
    let to = |to: u64, text: Option<u64>| BodyReads {
        passed_on: PassedOn {
            to: vec![(Destination::Function(to), 4, 4)],
            texts: vec![(to, [text, None, None, None])],
            ..PassedOn::default()
        },
        ..BodyReads::default()
    };
    let takes = |entry: u64, text: Option<u64>, asked: Option<usize>| {
        takes_past(
            entry,
            2,
            |at| {
                Some(match at {
                    0x1000 => to(0x2000, None),
                    0x2000 => to(0x3000, text),
                    _ => BodyReads {
                        variadic_registers: 14,
                        variadic_saves: 14,
                        ..BodyReads::default()
                    },
                })
            },
            |_| None,
            // Of 0x3000 the prototype says that the first parameter is named.
            &|to| (to == Destination::Function(0x3000)).then_some(14 | 14 << FLOAT_READS_SHIFT),
            |at| asked.filter(|_| at == TEXT),
        )
    };
    assert!(!takes(0x1000, Some(TEXT), Some(0)) && !takes(0x1000, Some(TEXT), Some(1)));
    assert!(takes(0x1000, Some(TEXT), Some(2)));
    // No text, and one that cannot be read.
    assert!(takes(0x1000, None, None) && takes(0x1000, Some(TEXT), None));
    // The function that is called gives it to the variadic one itself.
    assert!(takes(0x2000, Some(TEXT), Some(0)));

    // `say(int, const char *, ...)`: the second is the format, and a text in
    // the first or the third register says nothing where that is not known.
    let second = |texts: [Option<u64>; 4], named: u32| {
        let hands = BodyReads {
            passed_on: PassedOn {
                to: vec![(Destination::Function(0x3000), 8, 8)],
                texts: vec![(0x3000, texts)],
                ..PassedOn::default()
            },
            ..BodyReads::default()
        };
        takes_past(
            0x1000,
            3,
            |at| {
                Some(match at {
                    0x1000 => BodyReads {
                        forwarded: vec![(0x2000, 8)],
                        ..BodyReads::default()
                    },
                    0x2000 => hands.clone(),
                    _ => BodyReads {
                        variadic_registers: 15,
                        variadic_saves: 15,
                        ..BodyReads::default()
                    },
                })
            },
            |_| None,
            &|to| (to == Destination::Function(0x3000)).then_some(15 & !((1 << named) - 1)),
            |at| Some((at - TEXT) as usize).filter(|&count| count < 9),
        )
    };
    let text = |count: u64| Some(TEXT + count);
    assert!(!second([None, text(0), None, None], 2) && !second([None, text(1), None, None], 2));
    assert!(second([None, text(2), None, None], 2));
    assert!(second([text(0), None, None, None], 2) && second([None, None, text(0), None], 2));
    assert!(second([text(9), text(0), None, None], 2));
    // Nothing says which parameter is the format.
    assert!(second([text(0), None, None, None], 0));
}

/// `lea r9, [image]; add r9, rax; call r9` goes to code nobody knows: it may
/// take a register the called function itself hands on so, and is a call
/// through any pointer in a function further on.
#[test]
fn a_call_counted_from_the_image_counts_in_the_function_itself() {
    let mut hands = PassedOn {
        to: vec![
            (Destination::Function(0x1000), 4, 4),
            (Destination::Function(0x3000), 8, 8),
        ],
        ..PassedOn::default()
    };
    hands.set_computed_apart(|at| at >= 0x2000);
    assert_eq!(hands.to, [(Destination::Function(0x3000), 8, 8)]);
    assert_eq!(hands.computed, 4);
    hands.to.clear();
    let takes = |entry: u64, first: usize| {
        takes_past(
            entry,
            first,
            |at| {
                Some(BodyReads {
                    forwarded: Vec::from_iter((at == 0x4000).then_some((0x5000, 12))),
                    passed_on: match at {
                        0x5000 => hands.clone(),
                        _ => PassedOn::default(),
                    },
                    ..BodyReads::default()
                })
            },
            |_| None,
            &|_| None,
            |_| None,
        )
    };
    assert!(takes(0x5000, 2) && !takes(0x5000, 3) && !takes(0x4000, 2));
}

/// A format of characters of two bytes asks for what it says, not for what its
/// first byte does.
#[test]
fn a_wide_format_is_read_as_one() {
    let wide = |text: &str| -> Vec<u8> {
        (text.encode_utf16().chain([0]))
            .flat_map(u16::to_le_bytes)
            .collect()
    };
    assert_eq!(text_conversions(&wide("%d %d")), Some(2));
    assert_eq!(text_conversions(&wide("no")), Some(0));
    assert_eq!(text_conversions(b"%d %d %s\0\0\0\0"), Some(3));
    assert_eq!(text_conversions(b"x\0\0\0"), Some(0));
    // U+6162 is "ba" as one byte each.
    assert_eq!(text_conversions(&wide("\u{6162} %d")), Some(1));
    // Neither ends, and no text of one byte.
    assert_eq!(text_conversions(b"%d"), None);
    assert_eq!(text_conversions(b"\xff\xfe%\0\0\0"), None);
}

/// The places a pointer that is called may come from.
#[test]
fn a_pointer_loaded_first_is_known_by_its_place() {
    let computed = std::cell::Cell::new(0);
    let through = |blocks: &[(u64, &[&str], &[u64])]| {
        let mut ir = program(vec![ret()]);
        let model = ir.blocks.remove(0);
        for &(start, code, successors) in blocks {
            let mut one = model.clone();
            one.start = start;
            one.successors = successors.to_vec();
            let mut address = start;
            one.instructions = (code.iter())
                .map(|bytes| {
                    let mut made = instruction(address, LiftStatus::Exact, Vec::new());
                    made.bytes = (*bytes).into();
                    made.size = (bytes.len() / 2) as u32;
                    address += u64::from(made.size);
                    made
                })
                .collect();
            ir.blocks.push(one);
        }
        ir.entry = blocks[0].0;
        let found = register_flow::passed_on(&ir, CallConvention::MicrosoftX64, |to| match to {
            Destination::Slot(0x8000) => Some(Guard::Dispatch),
            Destination::Slot(0x8008) => Some(Guard::Check),
            _ => None,
        });
        assert!(!found.open);
        computed.set(found.computed);
        (found.to.iter())
            .filter(|(_, from, _)| *from == 4)
            .map(|(to, _, _)| *to)
            .collect::<Vec<_>>()
    };
    let slot = Destination::Slot;
    // mov rax, [rip + 0x100]; test rax, rax; jmp rax
    let loaded = through(&[(0x1000, &["488b0500010000", "4885c0", "ffe0"], &[])]);
    assert!(loaded.contains(&slot(0x1107)), "{loaded:?}");
    // lea rax, [rip + 0x100]; jmp [rax + rcx*8 + 8]: a table, by an index
    // counted from one before or behind.
    let table = through(&[(0x1000, &["488d0500010000", "ff64c808"], &[])]);
    assert!(table.contains(&slot(0x1107)) && table.contains(&slot(0x110f)));
    // mov rax, [rip + 0x100] or mov rax, [rip + 0x200], then jmp rax.
    let either = through(&[
        (0x1000, &["85c9", "7409"], &[0x1004, 0x100d]),
        (0x1004, &["488b0500010000", "eb07"], &[0x1014]),
        (0x100d, &["488b0500020000"], &[0x1014]),
        (0x1014, &["ffe0"], &[]),
    ]);
    assert!(either.contains(&slot(0x110b)) && either.contains(&slot(0x1214)));
    // mov rax, [rip + 0x100]; mov rax, [rax + 8]; jmp rax: a member of what
    // the pointer there points to, at no known place.
    let member = through(&[(0x1000, &["488b0500010000", "488b4008", "ffe0"], &[])]);
    assert_eq!(member, [Destination::Unknown]);
    // lea rax, [rip + 0x100]; call rax: the function itself.
    let itself = through(&[(0x1000, &["488d0500010000", "ffe0"], &[])]);
    assert!(itself.contains(&Destination::Function(0x1107)));
    // The same, and add rax, rcx before the jump: another function.
    let counted = |code: &[&str]| {
        through(&[(0x1000, code, &[])]);
        computed.get()
    };
    assert_eq!(counted(&["488d0500010000", "ffe0"]), 0);
    let every = 15 | 15 << FLOAT_READS_SHIFT;
    assert_eq!(counted(&["488d0500010000", "4801c8", "ffe0"]), every);
    // Copied after that: mov r10, rax; jmp r10. Loaded after it: mov rax, [rcx].
    let copied = ["488d0500010000", "4801c8", "4989c2", "41ffe2"];
    assert_eq!(counted(&copied), every);
    assert_eq!(counted(&["488d0500010000", "4801c8", "488b01", "ffe0"]), 0);
    // mov eax, [rip + 0x100]; add rax, rcx: half an address, or an offset.
    assert_eq!(counted(&["8b0500010000", "4801c8", "ffe0"]), every);
    // mov rax, [rip + 0x100]; jmp [0x8000], the dispatch slot of Control Flow
    // Guard: the jump is one through RAX, and none to what the slot holds.
    let guarded = through(&[(0x1000, &["488b0500010000", "ff25f36f0000"], &[])]);
    assert!(guarded.contains(&slot(0x1107)) && guarded.contains(&Destination::Unknown));
    assert!(!guarded.contains(&slot(0x8000)), "{guarded:?}");
}

#[test]
fn a_register_is_wide_where_a_function_it_reaches_uses_its_upper_half() {
    // By function: what is used past the low 32 bits, what between, and
    // where registers go on.
    let uses = |wide, word, passed: &[(u64, u32, u32, bool)]| BodyReads {
        uses: Some(RegisterUses {
            wide,
            word,
            passed: passed.to_vec(),
            whole: (passed.iter())
                .map(|&(address, from, to, _)| (address, from, to))
                .collect(),
            ..RegisterUses::default()
        }),
        ..BodyReads::default()
    };
    let table = |address: u64| match address {
        // 0xa hands RCX on as 0xb's RDX, RDX as its own and R8 to itself.
        0xa => Some(uses(
            0,
            0b1,
            &[
                (0xb, 0b1, 0b10, false),
                (0xc, 0b10, 0b10, true),
                (0xa, 0b100, 0b100, false),
            ],
        )),
        0xb => Some(uses(0b1, 0b10, &[])),
        0xc => Some(uses(0b1, 0b10, &[(0xd, 0b10, 0b1, true)])),
        0xd => Some(uses(0b1, 0, &[])),
        // Round in a circle, RCX and RDX changing places.
        0xe => Some(uses(0, 0b1, &[(0xe, 0b1, 0b10, false)])),
        // To a body nobody has.
        0xf => Some(uses(0, 0b11, &[(0x99, 0b1, 0b1, false)])),
        _ => None,
    };
    let never = |_: u64, _: u8| false;
    // RCX goes to a second argument of which 0xb uses bits 16 to 31 only;
    // RDX reaches 0xd's first through 0xc, and that is used whole.
    assert_eq!(resolve_wide_arguments(0xa, table, never), (0b10, 0b11));
    assert_eq!(resolve_wide_arguments(0xb, table, never), (0b1, 0b10));
    assert_eq!(resolve_wide_arguments(0xe, table, never), (0b1, 0b1));
    assert_eq!(resolve_wide_arguments(0xf, table, never), (0b1, 0b11));
    assert_eq!(resolve_wide_arguments(0x99, table, never), (u32::MAX, 0));
    // A register a call may have left alone, and that is read after it.
    let late = |_: u64| {
        let mut reads = uses(0, 0, &[]);
        reads.uses.as_mut().unwrap().late =
            std::sync::Arc::new(super::super::register_flow::LateUses {
                conditions: vec![(0x20, 8)],
                facts: vec![(0b100, Late::Used, 1)],
            });
        Some(reads)
    };
    assert_eq!(resolve_wide_arguments(0xa, late, never), (0b100, 0));
    // Unless the call destroys it.
    let destroys = |callee: u64, register: u8| (callee, register) == (0x20, 8);
    assert_eq!(resolve_wide_arguments(0xa, late, destroys), (0, 0));
}

#[test]
fn the_bits_a_body_uses_of_its_arguments() {
    let uses = |effects| {
        let build = ssa_build::build(&program(effects), &BuildOptions::default()).expect("builds");
        let uses =
            register_uses(&build.function, CallConvention::MicrosoftX64, &[]).expect("known");
        (uses.wide, uses.word)
    };
    let sum = || add(read("rcx"), read("rdx"));
    let cut = |mask| Value::Binary {
        op: crate::ir::BinaryOp::And,
        left: Box::new(sum()),
        right: Box::new(constant(mask)),
        bits: 64,
    };
    let stored = |value| uses(vec![store(based("r8", 0), value), ret()]);
    // 32 bits of the sum of two registers, stored where a third points.
    assert_eq!(stored(cut(0xffff_ffff)), (0b100, 0b111));
    // 16 bits of it: nothing from bit 16 to 31.
    assert_eq!(stored(cut(0xffff)), (0b100, 0b100));
    // `movzx eax, cx; xor ecx, ecx`: the second reads nothing of RCX.
    let of = |op, bits, left, right| Value::Binary {
        op,
        left: Box::new(left),
        right: Box::new(right),
        bits,
    };
    let low = || of(crate::ir::BinaryOp::And, 64, read("rcx"), constant(0xffff));
    let cleared = |right| {
        uses(vec![
            store(based("r8", 0), low()),
            write("rcx", of(crate::ir::BinaryOp::Xor, 64, read("rcx"), right)),
            store(based("r8", 8), read("rcx")),
            ret(),
        ])
    };
    assert_eq!(cleared(read("rcx")), (0b100, 0b100));
    assert_eq!(cleared(read("rdx")), (0b111, 0b111));
    // Bit 40, which the bits below carry into, and all of it.
    assert_eq!(stored(cut(1 << 40)), (0b111, 0b111));
    assert_eq!(stored(sum()), (0b111, 0b111));
}
