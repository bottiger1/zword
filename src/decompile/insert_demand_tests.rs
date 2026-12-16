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

/// `mov byte [0x6100], bl`.
fn low_byte_stored() -> Vec<Effect> {
    vec![Effect::Write {
        destination: memory(absolute(0x6100), 8),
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
    assert!(shown.contains("*(uint8_t*)0x6100 = "), "{shown}");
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

/// RBX saved; BL set to 0 or 1 on two paths; then `rcx &= 3; if (rcx > 3)
/// return;` and a dispatch through the table at `switch::tests`' TABLE,
/// whose destinations each store BL and return.
fn dispatched() -> FunctionIr {
    use crate::decompile::switch::tests::dispatch;
    let and = Value::Binary {
        op: BinaryOp::And,
        left: Box::new(read("rcx")),
        right: Box::new(constant(3)),
        bits: 64,
    };
    function(vec![
        block(
            0,
            &[3, 0x60],
            vec![
                store(absolute(SAVE), read("rbx")),
                compare(read("rdx"), constant(5)),
                branch(0x60, Some("e")),
            ],
        ),
        block(3, &[0x70], vec![set_low_byte("rbx", 0), branch(0x70, None)]),
        block(
            0x60,
            &[0x70],
            vec![set_low_byte("rbx", 1), branch(0x70, None)],
        ),
        block(
            0x70,
            &[0x73, 0x100],
            vec![
                write("rcx", and),
                compare(read("rcx"), constant(3)),
                branch(0x100, Some("a")),
            ],
        ),
        block(0x73, &[0x10, 0x20, 0x30], vec![dispatch("rcx")]),
        block(0x10, &[], restored(low_byte_stored())),
        block(0x20, &[], restored(low_byte_stored())),
        block(0x30, &[], restored(low_byte_stored())),
        block(0x100, &[], restored(Vec::new())),
    ])
}

#[test]
fn a_merge_only_a_proven_switch_carries_on_is_read_as_its_byte() {
    use crate::decompile::switch::tests::{evidence, pe_side};
    let ir = dispatched();
    // Four entries for the four values the guard lets through.
    let output = run(
        &ir,
        Some(pe_side(0x73, evidence(&[0x10, 0x20, 0x10, 0x30]))),
    );
    let shown = text(&output);
    assert!(shown.contains("switch ("), "{shown}");
    assert!(!shown.contains(MERGE), "{shown}");
}

#[test]
fn a_merge_an_unproven_dispatch_carries_on_keeps_the_callers_bits() {
    use crate::decompile::switch::tests::{evidence, pe_side};
    let ir = dispatched();
    // Three entries, but the guard lets four values through: control may
    // leave through the jump with RBX whole.
    let output = run(&ir, Some(pe_side(0x73, evidence(&[0x10, 0x20, 0x10]))));
    let shown = text(&output);
    assert!(!shown.contains("switch ("), "{shown}");
    assert!(shown.contains(MERGE), "{shown}");
    // A table whose bytes disagree with its destinations is no switch
    // either.
    let mut table = evidence(&[0x10, 0x20, 0x10, 0x30]);
    table.entries[3].bytes = "1000000000000000".to_owned();
    let output = run(&ir, Some(pe_side(0x73, table)));
    let shown = text(&output);
    assert!(!shown.contains("switch ("), "{shown}");
    assert!(shown.contains(MERGE), "{shown}");
}

/// RBX saved; on two paths a setcc into BL and a double written over the
/// low half of XMM0 (`movsd xmm0, [m]`); then BL stored, the double moved
/// to RAX and RBX restored before the return. The return lists RAX only,
/// yet XMM0 may be the result there.
fn double_over_xmm0() -> FunctionIr {
    let double = |address: u64| Effect::Write {
        destination: location("xmm0", 0, 64),
        value: load(absolute(address)),
        zero_extend_upper: false,
    };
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
        block(
            3,
            &[0x30],
            vec![set_low_byte("rbx", 0), double(0x6000), branch(0x30, None)],
        ),
        block(
            0x20,
            &[0x30],
            vec![set_low_byte("rbx", 1), double(0x6008), branch(0x30, None)],
        ),
        block(0x30, &[], {
            let mut end = low_byte_stored();
            end.push(write("rax", read_bits("xmm0", 64)));
            restored(end)
        }),
    ])
}

#[test]
fn a_merge_over_xmm0_a_return_may_leave_as_its_result_keeps_the_callers_bits() {
    let ir = double_over_xmm0();
    let output = run(&ir, Some(side("pe", "x86_64")));
    let shown = text(&output);
    eprintln!("{shown}");
    // XMM0's upper half at the return is still the caller's.
    assert!(shown.contains("xmm0"), "{shown}");
    // BL's merge is read as its byte all the same.
    assert!(!shown.contains(MERGE), "{shown}");
    assert_eq!(check_traces("double over xmm0", &ir, &output), 6);
}

/// RBX saved; `rbx = rcx * 3` (a value the function computed, no entry
/// value); then `if (rdx == 5) bl = 1;`, and with `both` also `else bl =
/// 0;`; then `end`, RBX restored and a return. Without `both`, the join
/// holds the wide product on one path and the merge on the other.
fn over_product(both: bool, end: Vec<Effect>) -> FunctionIr {
    let product = Value::Binary {
        op: BinaryOp::Multiply,
        left: Box::new(read("rcx")),
        right: Box::new(constant(3)),
        bits: 64,
    };
    let other = if both {
        vec![set_low_byte("rbx", 0), branch(0x30, None)]
    } else {
        vec![branch(0x30, None)]
    };
    function(vec![
        block(
            0,
            &[3, 0x20],
            vec![
                store(absolute(SAVE), read("rbx")),
                write("rbx", product),
                compare(read("rdx"), constant(5)),
                branch(0x20, Some("e")),
            ],
        ),
        block(3, &[0x30], other),
        block(
            0x20,
            &[0x30],
            vec![set_low_byte("rbx", 1), branch(0x30, None)],
        ),
        block(0x30, &[], restored(end)),
    ])
}

const UPPER: &str = "& 0xffffffffffffff00)";

#[test]
fn a_byte_set_over_a_computed_value_and_read_only_as_that_byte_keeps_none_of_it() {
    for both in [true, false] {
        let ir = over_product(both, low_byte_stored());
        let output = run(&ir, Some(side("pe", "x86_64")));
        let shown = text(&output);
        assert!(!shown.contains(UPPER), "{shown}");
        assert!(shown.contains("*(uint8_t*)0x6100 = "), "{shown}");
        assert_eq!(check_traces("byte over product", &ir, &output), 6);
    }
}

#[test]
fn a_byte_set_over_a_computed_value_read_whole_keeps_its_upper_bits() {
    for both in [true, false] {
        let ir = over_product(both, vec![store(absolute(0x5000), read("rbx"))]);
        let output = run(&ir, Some(side("pe", "x86_64")));
        let shown = text(&output);
        assert!(shown.contains(UPPER), "{shown}");
        assert_eq!(check_traces("byte over product stored", &ir, &output), 6);
    }
}
