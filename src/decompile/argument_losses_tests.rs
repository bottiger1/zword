//! The masks are written from the instructions by hand: System V AMD64
//! numbers RDI, RSI, RDX from bit 0. `tests/types.rs` has the cases a
//! compiler makes (fixture `callee_clobbers`).

use super::*;
use crate::decompile::ssa_build::tests::{
    based, block, branch, call, constant, function, load, read, read_bits, store, write,
};

const SYSV: CallConvention = CallConvention::SysvAmd64;

fn losses(effects: Vec<Effect>, tail_jumps: &[u64]) -> OwnLosses {
    let mut ir = function(vec![block(0x100, &[], effects)]);
    ir.entry = 0x100;
    losses_of_code(&ir, &(0..u64::MAX), SYSV, tail_jumps)
}

fn ret() -> Effect {
    Effect::Return { stack_pop_bytes: 0 }
}

#[test]
fn a_function_loses_what_it_writes() {
    let own = losses(vec![write("rsi", constant(1)), ret()], &[]);
    assert_eq!((own.lost, own.restored), (0b10, 0));
    // Read or stored only.
    let own = losses(vec![store(based("rdi", 0), read("rsi")), ret()], &[]);
    assert_eq!((own.lost, own.restored), (0, 0));
    // A copy it calls with is not put back.
    let copy = vec![
        write("rbx", read("rsi")),
        call(SYSV, None),
        write("rsi", read("rbx")),
        call(SYSV, None),
        ret(),
    ];
    let own = losses(copy, &[]);
    assert_eq!((own.lost, own.restored), (0b10, 0));
    assert_eq!(own.calls, [0x9000]);
}

/// A profiler's hook: it saves the argument registers, calls C code and
/// puts them back.
#[test]
fn a_register_put_back_before_the_return_is_not_lost() {
    let hook = vec![
        store(based("rsp", -0x10), read("rsi")),
        write("rdx", constant(3)),
        call(SYSV, None),
        write("rsi", load(based("rsp", -0x10))),
        ret(),
    ];
    let own = losses(hook, &[]);
    assert_eq!(own.restored, 0b10);
    assert_eq!(own.lost & !own.restored, 0b100);
    let moved = vec![
        write("r10", read("rsi")),
        write("rsi", constant(3)),
        write("rsi", read("r10")),
        ret(),
    ];
    assert_eq!(losses(moved, &[]).restored, 0b10);
}

#[test]
fn a_jump_to_another_function_loses_what_that_one_does() {
    let jump = || vec![branch(0x200, None)];
    assert_eq!(losses(jump(), &[0x100]).calls, [0x200]);
    assert_eq!(losses(jump(), &[]).calls, [0u64; 0]);
}

#[test]
fn a_write_of_less_than_the_register_is_not_counted() {
    let low = Effect::Write {
        destination: Location::Register {
            slice: crate::decompile::ssa_build::tests::slice("rsi", 0, 8),
        },
        value: read_bits("rdx", 8),
        zero_extend_upper: false,
    };
    assert_eq!(losses(vec![low, ret()], &[]).lost, 0);
}

/// What stands behind the function's end is another function's: a path that
/// cannot go on may run into it.
#[test]
fn code_behind_the_stated_end_is_not_the_functions() {
    let effects = vec![write("rsi", constant(1)), call(SYSV, None), ret()];
    let ir = function(vec![
        block(0x100, &[0x200], vec![write("rdi", constant(1))]),
        block(0x200, &[], effects),
    ]);
    let within = |end: u64| {
        let own = losses_of_code(&ir, &(0x100..end), SYSV, &[]);
        (own.lost, own.calls)
    };
    assert_eq!(within(0x200), (0b1, vec![]));
    assert_eq!(within(0x300), (0b11, vec![0x9000]));
}

/// RAX is counted beside the arguments: written, by a function that returns
/// nothing too, and not where it is put back.
#[test]
fn rax_is_lost_where_it_is_written() {
    let own = losses(vec![write("rax", read("rdi")), ret()], &[]);
    assert_eq!((own.lost, own.restored), (RESULT, 0));
    assert_eq!(losses(vec![write("rbx", constant(1)), ret()], &[]).lost, 0);
    let hook = vec![
        store(based("rsp", -0x10), read("rax")),
        write("rax", constant(3)),
        write("rax", load(based("rsp", -0x10))),
        ret(),
    ];
    assert_eq!(losses(hook, &[]).restored, RESULT);
    // A constructor of MSVC stores its table's address and returns `this`:
    // it saves nothing of its caller's.
    let constructor = vec![
        write("rbx", read("rcx")),
        write("rax", constant(0x7000)),
        store(based("rcx", 0), read("rax")),
        write("rax", read("rbx")),
        ret(),
    ];
    let own = losses(constructor, &[]);
    assert_eq!((own.lost, own.restored), (RESULT, 0));
}

/// `r = f(); free(p); return r;`: the value a compiler keeps over the second
/// call is the function's own, not its caller's, wherever the save stands.
#[test]
fn a_result_kept_over_a_call_is_no_save_of_the_callers_rax() {
    let slot = || based("rsp", -0x10);
    let last = |start| {
        let effects = vec![write("rax", load(slot())), ret()];
        block(start, &[], effects)
    };
    let restored = |blocks| {
        let mut ir = function(blocks);
        ir.entry = 0x100;
        let own = losses_of_code(&ir, &(0..u64::MAX), SYSV, &[]);
        assert_eq!(own.lost & RESULT, RESULT);
        own.restored
    };
    // In the block after the write, and after the call.
    let own = restored(vec![
        block(0x100, &[0x200], vec![write("rax", load(based("rdi", 0)))]),
        block(
            0x200,
            &[0x300],
            vec![store(slot(), read("rax")), call(SYSV, None)],
        ),
        last(0x300),
    ]);
    assert_eq!(own, 0);
    let own = restored(vec![
        block(
            0x100,
            &[0x200],
            vec![call(SYSV, None), store(slot(), read("rax"))],
        ),
        last(0x200),
    ]);
    assert_eq!(own, 0);
    // A jump to an unknown place matters where the caller's value is still
    // there: `after` is what stands before it.
    let cut = |after| {
        let mut ir = function(vec![
            block(0x100, &[0x200, 0x300], vec![write("rbx", constant(1))]),
            block(0x200, &[], vec![after]),
            block(0x300, &[0x400], vec![write("rax", constant(3))]),
            block(
                0x400,
                &[0x500],
                vec![store(slot(), read("rax")), call(SYSV, None)],
            ),
            last(0x500),
        ]);
        ir.entry = 0x100;
        ir.status = AnalysisStatus::Partial;
        losses_of_code(&ir, &(0..u64::MAX), SYSV, &[]).restored
    };
    assert_eq!(cut(write("rax", constant(0x400))), 0);
    assert_eq!(cut(write("rcx", constant(0x400))), RESULT);
    // One path to the save comes from the entry without either: it may keep
    // the caller's value.
    let own = restored(vec![
        block(0x100, &[0x180, 0x200], vec![write("rbx", constant(1))]),
        block(0x180, &[0x200], vec![write("rax", constant(3))]),
        block(
            0x200,
            &[0x300],
            vec![store(slot(), read("rax")), call(SYSV, None)],
        ),
        last(0x300),
    ]);
    assert_eq!(own, RESULT);
}

/// An image checked by Control Flow Guard calls a pointer in RAX through a
/// slot, or jumps to it through a stub: whatever stands there, its callers
/// know nothing of the function that runs.
#[test]
fn a_guarded_call_through_a_pointer_loses_every_register() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/msvc_catch/catch.dll");
    let image = Image::open(&path).unwrap();
    let lost = |address| over_call(&image, address, CallConvention::MicrosoftX64);
    // `GuardCFDispatchFunctionPointer`, the `jmp rax` it points at, and
    // `jmp [slot]`.
    for address in [0x1_8000_20c0, 0x1_8000_1bb0, 0x1_8000_1bd0] {
        assert_eq!(lost(address), ALL, "{address:#x}");
    }
    // The padding between them is no function.
    assert_eq!(lost(0x1_8000_1bb2), 0);
}

/// `tests/fixtures/typed_objects/leaves_o2.dll`: MSVC gives a function that
/// calls nothing no unwind data, so no table states where it ends. Every
/// call runs its first block: the constructor writes RAX there (`this`, which
/// its caller uses), `clear` stores a constant and writes no register.
#[test]
fn a_leaf_without_unwind_data_loses_what_its_first_block_writes() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/typed_objects/leaves_o2.dll");
    let image = Image::open(&path).unwrap();
    let lost = |address| over_call(&image, address, CallConvention::MicrosoftX64);
    assert_eq!(lost(0x1_8000_1000), RESULT);
    assert_eq!(lost(0x1_8000_1020), 0);
}

/// `addss xmm0, [rdi]` writes XMM0, `ucomiss xmm0, [rdi]` does not.
#[test]
fn arithmetic_loses_the_float_result_and_a_comparison_does_not() {
    for (op, lost) in [
        (X86FloatOp::Add, FLOAT_RESULT),
        (X86FloatOp::CompareUnordered, 0),
    ] {
        let effect = Effect::X86Float {
            op,
            bits: 32,
            integer_bits: None,
            register: crate::ir::RegisterSlice {
                root: "xmm0".into(),
                low_bit: 0,
                bits: 128,
            },
            source: load(based("rdi", 0)),
            first: None,
        };
        assert_eq!(losses(vec![effect, ret()], &[]).lost, lost, "{op:?}");
    }
}
