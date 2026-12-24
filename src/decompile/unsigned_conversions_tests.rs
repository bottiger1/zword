//! `(float)x` and `(double)x` of a `uint64_t x`, given by the instruction
//! bytes of the sequence GCC and MSVC emit, and sequences that differ from it
//! in one instruction.

use crate::decompile::emit::tests::check_traces;
use crate::decompile::x87_remainder::tests::{Run, graph, run_graph};

/// `(float)x` is F3-prefixed, `(double)x` F2.
const SINGLE: u8 = 0xf3;
const DOUBLE: u8 = 0xf2;

/// ```text
///     pxor     xmm0, xmm0
///     mov      rax, rdi
///     test     rax, rax
///     js       L
///     cvtsi2ss xmm0, rax
/// M:  movss    [rsi], xmm0
///     xor      eax, eax
///     ret
/// L:  mov      rcx, rax
///     and      eax, ONE
///     shr      rcx, HALF
///     or       rcx, rax
///     cvtsi2ss xmm0, rcx
///     addss    xmm0, xmm0
///     jmp      M
/// ```
fn conversion(kind: u8, one: u8, half: u8) -> Run {
    let run = run_graph(&graph(&[
        (
            &[
                &[0x66, 0x0f, 0xef, 0xc0],
                &[0x48, 0x89, 0xf8],
                &[0x48, 0x85, 0xc0],
                &[0x78, 0x0c],
            ],
            &[1, 3],
        ),
        (&[&[kind, 0x48, 0x0f, 0x2a, 0xc0]], &[2]),
        (&[&[kind, 0x0f, 0x11, 0x06], &[0x31, 0xc0], &[0xc3]], &[]),
        (
            &[
                &[0x48, 0x89, 0xc1],
                &[0x83, 0xe0, one],
                &[0x48, 0xc1, 0xe9, half],
                &[0x48, 0x09, 0xc1],
                &[kind, 0x48, 0x0f, 0x2a, 0xc1],
                &[kind, 0x0f, 0x58, 0xc0],
                &[0xeb, 0xe1],
            ],
            &[2],
        ),
    ]));
    // Whatever the text is, it computes what the instructions do.
    assert!(check_traces("conversion", &run.ir, &run.output) > 0);
    run
}

#[test]
fn an_unsigned_integer_is_converted_by_one_operation() {
    for (kind, cast) in [(SINGLE, "(float)"), (DOUBLE, "(double)")] {
        let text = conversion(kind, 1, 1).text();
        assert!(text.contains(&format!("{cast}(uint64_t)rdi")), "{text}");
        assert!(!text.contains("if (") && !text.contains(" + "), "{text}");
    }
}

#[test]
fn another_mask_or_shift_is_no_unsigned_conversion() {
    for (one, half) in [(3, 1), (1, 2)] {
        let text = conversion(SINGLE, one, half).text();
        assert!(!text.contains("(uint64_t)rdi)"), "{text}");
        assert!(text.contains("if ("), "{text}");
    }
}

/// The fast number is stored on both ways: it stays the signed conversion.
///
/// ```text
///     pxor     xmm0, xmm0
///     cvtsi2ss xmm0, rdi
///     movss    [rsi + 4], xmm0
///     test     rdi, rdi
///     jns      M
///     mov      rax, rdi
///     and      edi, 1
///     shr      rax, 1
///     or       rax, rdi
///     cvtsi2ss xmm0, rax
///     addss    xmm0, xmm0
/// M:  movss    [rsi], xmm0
///     ret
/// ```
#[test]
fn a_signed_conversion_something_else_reads_stays() {
    let run = run_graph(&graph(&[
        (
            &[
                &[0x66, 0x0f, 0xef, 0xc0],
                &[0xf3, 0x48, 0x0f, 0x2a, 0xc7],
                &[0xf3, 0x0f, 0x11, 0x46, 0x04],
                &[0x48, 0x85, 0xff],
                &[0x79, 0x16],
            ],
            &[1, 2],
        ),
        (
            &[
                &[0x48, 0x89, 0xf8],
                &[0x83, 0xe7, 0x01],
                &[0x48, 0xc1, 0xe8, 0x01],
                &[0x48, 0x09, 0xf8],
                &[0xf3, 0x48, 0x0f, 0x2a, 0xc0],
                &[0xf3, 0x0f, 0x58, 0xc0],
            ],
            &[2],
        ),
        (&[&[0xf3, 0x0f, 0x11, 0x06], &[0xc3]], &[]),
    ]));
    assert!(check_traces("signed", &run.ir, &run.output) > 0);
    let text = run.text();
    assert!(text.contains("(float)(int64_t)rdi"), "{text}");
    assert!(text.contains("if ("), "{text}");
}
