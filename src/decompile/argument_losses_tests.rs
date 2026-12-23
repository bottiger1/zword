//! The masks are written from the instructions by hand: System V AMD64
//! numbers RDI, RSI, RDX from bit 0. `tests/types.rs` has the cases a
//! compiler makes (fixture `callee_clobbers`).

use super::*;
use crate::decompile::ssa_build::tests::{
    based, block, branch, call, constant, function, load, read, read_bits, store, write,
};

const SYSV: CallConvention = CallConvention::SysvAmd64;

fn losses(effects: Vec<Effect>, tail_jumps: &[u64]) -> OwnLosses {
    losses_of_code(
        &function(vec![block(0x100, &[], effects)]),
        &(0..u64::MAX),
        SYSV,
        tail_jumps,
    )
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
