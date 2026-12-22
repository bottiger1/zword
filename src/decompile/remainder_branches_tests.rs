//! `x % 2^k` of a signed `x` with MSVC's branch on the sign, given by its
//! instruction bytes, and sequences that differ from it in one constant.

use crate::decompile::emit::tests::check_traces;
use crate::decompile::x87_remainder::tests::{Run, graph, run_graph};

const RET: &[u8] = &[0xc3];

/// ```text
///     mov eax, edi
///     and eax, MASK
///     jCC L
///     dec eax
///     or  eax, HIGH      ; a sign-extended byte
///     inc eax
/// L:  MORE
///     ret
/// ```
fn remainder(mask: u32, jump: u8, high: u8, more: &[u8]) -> Run {
    let mask = mask.to_le_bytes();
    let and = [0x25, mask[0], mask[1], mask[2], mask[3]];
    let or = [0x83, 0xc8, high];
    let last: &[&[u8]] = if more.is_empty() {
        &[RET]
    } else {
        &[more, RET]
    };
    let run = run_graph(&graph(&[
        (&[&[0x89, 0xf8], &and, &[jump, 0x07]], &[1, 2]),
        (&[&[0xff, 0xc8], &or, &[0xff, 0xc0]], &[2]),
        (last, &[]),
    ]));
    // Whatever the text is, it computes what the instructions do.
    assert!(check_traces("remainder", &run.ir, &run.output) > 0);
    run
}

const JGE: u8 = 0x7d;
const JNS: u8 = 0x79;
const JG: u8 = 0x7f;

#[test]
fn a_signed_remainder_with_a_branch_is_one_operation() {
    for (mask, high, divisor) in [
        (0x8000_0001, 0xfe, "2"),
        (0x8000_0003, 0xfc, "4"),
        (0x8000_0007, 0xf8, "8"),
        (0x8000_003f, 0xc0, "0x40"),
    ] {
        for jump in [JGE, JNS] {
            let run = remainder(mask, jump, high, &[]);
            let text = run.text();
            assert!(
                text.contains(&format!("(int32_t)rdi % {divisor})")),
                "{text}"
            );
            assert!(!text.contains("if (") && !text.contains(" ? "), "{text}");
        }
    }
}

#[test]
fn a_64_bit_remainder_with_a_branch_is_one_operation() {
    // mov rax, 0x8000000000000007; and rax, rdi; jge; dec rax;
    // or rax, -8; inc rax
    let run = run_graph(&graph(&[
        (
            &[
                &[0x48, 0xb8, 7, 0, 0, 0, 0, 0, 0, 0x80],
                &[0x48, 0x21, 0xf8],
                &[JGE, 0x0a],
            ],
            &[1, 2],
        ),
        (
            &[
                &[0x48, 0xff, 0xc8],
                &[0x48, 0x83, 0xc8, 0xf8],
                &[0x48, 0xff, 0xc0],
            ],
            &[2],
        ),
        (&[RET], &[]),
    ]));
    assert!(check_traces("remainder64", &run.ir, &run.output) > 0);
    let text = run.text();
    assert!(text.contains("(int64_t)rdi % 8"), "{text}");
    assert!(!text.contains("if (") && !text.contains(" ? "), "{text}");
}

#[test]
fn a_sequence_one_constant_away_is_no_remainder() {
    for (mask, jump, high) in [
        // The bits set again are not the ones the mask cleared.
        (0x8000_0003, JGE, 0xf8),
        (0x8000_0007, JGE, 0xfc),
        // A mask with a hole, and one without the sign.
        (0x8000_0005, JGE, 0xfa),
        (0x0000_0003, JGE, 0xfc),
        // 0 takes the arm too (which gives 0 again, but the test is
        // another one).
        (0x8000_0003, JG, 0xfc),
    ] {
        let text = remainder(mask, jump, high, &[]).text();
        assert!(!text.contains('%'), "{mask:#x} {jump:#x} {high:#x}: {text}");
    }
}

/// The arm also changes `ecx`, which the join reads: the branch stays.
#[test]
fn an_arm_that_computes_something_else_keeps_its_branch() {
    // mov eax, edi; and eax, 0x80000003; mov ecx, esi; (mov keeps flags)
    // jge; dec eax; or eax, -4; inc eax; mov ecx, edx; L: add eax, ecx
    let run = run_graph(&graph(&[
        (
            &[
                &[0x89, 0xf8],
                &[0x25, 3, 0, 0, 0x80],
                &[0x89, 0xf1],
                &[JGE, 0x09],
            ],
            &[1, 2],
        ),
        (
            &[
                &[0xff, 0xc8],
                &[0x83, 0xc8, 0xfc],
                &[0xff, 0xc0],
                &[0x89, 0xd1],
            ],
            &[2],
        ),
        (&[&[0x01, 0xc8], RET], &[]),
    ]));
    assert!(check_traces("two results", &run.ir, &run.output) > 0);
    let text = run.text();
    assert!(!text.contains('%'), "{text}");
    assert!(text.contains("rdx") && text.contains("rsi"), "{text}");
}

/// MSVC's `return x % 4;`: each way has its own `ret`.
#[test]
fn a_remainder_returned_from_both_ways_is_one_operation() {
    // and ecx, 0x80000003; jge L; lea eax, [rcx-1]; or eax, -4; inc eax;
    // ret; L: mov eax, ecx; ret
    let two_returns = |high: u8, store: &[u8]| {
        let mut other: Vec<&[u8]> = vec![&[0x89, 0xc8], RET];
        if !store.is_empty() {
            other.insert(0, store);
        }
        run_graph(&graph(&[
            (&[&[0x81, 0xe1, 3, 0, 0, 0x80], &[JGE, 0x09]], &[1, 2]),
            (
                &[&[0x8d, 0x41, 0xff], &[0x83, 0xc8, high], &[0xff, 0xc0], RET],
                &[],
            ),
            (&other, &[]),
        ]))
    };
    let run = two_returns(0xfc, &[]);
    assert!(check_traces("two returns", &run.ir, &run.output) > 0);
    let text = run.text();
    assert!(text.contains("(int32_t)rcx % 4)"), "{text}");
    assert!(!text.contains("if (") && !text.contains(" ? "), "{text}");
    // Another constant, and a store on one way only (mov [rdx], ecx).
    for (high, store) in [(0xf8, &[][..]), (0xfc, &[0x89, 0x0a][..])] {
        let run = two_returns(high, store);
        assert!(check_traces("two returns", &run.ir, &run.output) > 0);
        let text = run.text();
        assert!(!text.contains('%'), "{text}");
        assert!(text.contains("if ("), "{text}");
    }
}
