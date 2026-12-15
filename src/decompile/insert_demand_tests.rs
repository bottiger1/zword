//! Partial writes over a callee-saved register on joined paths, run
//! against their IR with the entry values seeded at random. Each function
//! saves RBX first and restores it before it returns, as compiled code
//! does: a merge no reader observes outside its field reads nothing of the
//! caller's register; one a store, a return or a call reads whole keeps
//! it.

use crate::decompile::emit::tests::{check_traces, run, side, text};
use crate::decompile::ssa_build::tests::{
    absolute, block, branch, call, compare, constant, function, load, location, memory, read,
    read_bits, store, write,
};
use crate::ir::{BinaryOp, CallConvention, Effect, FunctionIr, Value};

/// The save of RBX, at a constant address.
const SAVE: u64 = 0x7000;

const MERGE: &str = "(rbx & 0xffffffffffffff00)";

fn set_low_byte(root: &str, value: u64) -> Effect {
    Effect::Write {
        destination: location(root, 0, 8),
        value: Value::Constant { value, bits: 8 },
        zero_extend_upper: false,
    }
}

/// `end`, then RBX restored from its save and a return.
fn restored(mut end: Vec<Effect>) -> Vec<Effect> {
    end.push(write("rbx", load(absolute(SAVE))));
    end.push(Effect::Return { stack_pop_bytes: 0 });
    end
}

/// RBX saved; `if (rcx == 5) bl = 1; else bl = 0;` (a setcc into BL on
/// two paths); then `end`, RBX restored and a return.
fn diamond(end: Vec<Effect>) -> FunctionIr {
    function(vec![
        block(
            0,
            &[3, 0x20],
            vec![
                store(absolute(SAVE), read("rbx")),
                compare(read("rcx"), constant(5)),
                branch(0x20, Some("e")),
            ],
        ),
        // The fall-through path starts after the branch.
        block(3, &[0x30], vec![set_low_byte("rbx", 0), branch(0x30, None)]),
        block(
            0x20,
            &[0x30],
            vec![set_low_byte("rbx", 1), branch(0x30, None)],
        ),
        block(0x30, &[], restored(end)),
    ])
}

/// `mov byte [0x5000], bl`.
fn low_byte_stored() -> Vec<Effect> {
    vec![Effect::Write {
        destination: memory(absolute(0x5000), 8),
        value: read_bits("rbx", 8),
        zero_extend_upper: false,
    }]
}

#[test]
fn a_setcc_into_a_callee_saved_byte_read_only_as_that_byte_reads_nothing_of_the_caller() {
    let ir = diamond(low_byte_stored());
    let output = run(&ir, Some(side("pe", "x86_64")));
    let shown = text(&output);
    eprintln!("{shown}");
    assert!(!shown.contains(MERGE), "{shown}");
    assert!(shown.contains("*(uint8_t*)0x5000 = "), "{shown}");
    assert_eq!(check_traces("setcc diamond", &ir, &output), 6);
}

#[test]
fn a_byte_set_around_a_loop_and_read_only_as_that_byte_reads_nothing_of_the_caller() {
    // bl = 0; rcx = 3; do { if (rdx == rcx) bl = 1; rcx -= 1; } while
    // (rcx != 0); [0x5000] = bl: the loop's partial write joins with the
    // one before it and with itself around the loop.
    let ir = function(vec![
        block(
            0,
            &[0x10],
            vec![
                store(absolute(SAVE), read("rbx")),
                set_low_byte("rbx", 0),
                write("rcx", constant(3)),
                branch(0x10, None),
            ],
        ),
        block(
            0x10,
            &[0x12, 0x20],
            vec![compare(read("rdx"), read("rcx")), branch(0x20, Some("ne"))],
        ),
        block(
            0x12,
            &[0x20],
            vec![set_low_byte("rbx", 1), branch(0x20, None)],
        ),
        block(
            0x20,
            &[0x10, 0x23],
            vec![
                write(
                    "rcx",
                    Value::Binary {
                        op: BinaryOp::Subtract,
                        left: Box::new(read("rcx")),
                        right: Box::new(constant(1)),
                        bits: 64,
                    },
                ),
                compare(read("rcx"), constant(0)),
                branch(0x10, Some("ne")),
            ],
        ),
        // The loop's exit falls through after its branch.
        block(0x23, &[], restored(low_byte_stored())),
    ]);
    let output = run(&ir, Some(side("pe", "x86_64")));
    let shown = text(&output);
    eprintln!("{shown}");
    assert!(!shown.contains(MERGE), "{shown}");
    assert_eq!(check_traces("loop chain", &ir, &output), 6);
}

#[test]
fn a_merge_stored_whole_keeps_the_callers_bits() {
    let ir = diamond(vec![store(absolute(0x5000), read("rbx"))]);
    let output = run(&ir, Some(side("pe", "x86_64")));
    let shown = text(&output);
    assert!(shown.contains(MERGE), "{shown}");
    assert_eq!(check_traces("merge stored whole", &ir, &output), 6);
}

#[test]
fn a_merge_returned_with_no_known_prototype_keeps_the_callers_bits() {
    // mov rax, rbx before the return: the caller may read all of RAX.
    let ir = diamond(vec![write("rax", read("rbx"))]);
    let output = run(&ir, Some(side("pe", "x86_64")));
    let shown = text(&output);
    assert!(shown.contains(MERGE), "{shown}");
    assert_eq!(check_traces("merge returned", &ir, &output), 6);
}

#[test]
fn a_merge_passed_to_a_call_keeps_the_callers_bits() {
    // mov rcx, rbx; call: the callee reads RCX whole.
    let ir = diamond(vec![
        write("rcx", read("rbx")),
        call(CallConvention::MicrosoftX64, None),
    ]);
    let output = run(&ir, Some(side("pe", "x86_64")));
    let shown = text(&output);
    assert!(shown.contains(MERGE), "{shown}");
}
