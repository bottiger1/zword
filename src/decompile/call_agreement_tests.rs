use super::*;
use crate::decompile::call_leftovers::tests::code;

const CALL: [u8; 3] = [0xff, 0x50, 0x08]; // call [rax+8]

/// What a function makes of the result of its call, by the code after it.
fn after(bytes: &[u8]) -> ResultUse {
    let bytes = [&CALL, bytes].concat();
    code(&[(0x1000, &bytes, &[])])
        .result_use(&[0x1000], Called::Entry(8), true)
        .unwrap()
}

#[test]
fn the_width_read_is_that_of_the_instruction() {
    // add r12d, eax; mov eax, r12d; ret
    let sum = after(&[0x41, 0x01, 0xc4, 0x44, 0x89, 0xe0, 0xc3]);
    assert_eq!((sum.needed, sum.returned(8)), (0, 4));
    // add rbx, rax; mov [rdi], rbx; ret
    let wide = after(&[0x48, 0x01, 0xc3, 0x48, 0x89, 0x1f, 0xc3]);
    assert_eq!(wide.needed, 8);
    // cbw; mov [rdi], ax; ret: one byte, extended.
    let one = after(&[0x66, 0x98, 0x66, 0x89, 0x07, 0x31, 0xc0, 0xc3]);
    assert_eq!((one.needed, one.possible, one.returned(8)), (1, 0, 0));
    // add eax, ebx; mov [rdi], al: the sum of more is thrown away.
    let low = after(&[0x01, 0xd8, 0x88, 0x07, 0x31, 0xc0, 0xc3]);
    assert_eq!((low.needed, low.returned(8)), (1, 0));
    // test eax, eax; sete al; ret
    let test = after(&[0x85, 0xc0, 0x0f, 0x94, 0xc0, 0xc3]);
    assert_eq!((test.needed, test.returned(1)), (4, 0));
    // or eax, -1; ret
    let ones = after(&[0x83, 0xc8, 0xff, 0xc3]);
    assert_eq!((ones.needed, ones.returned(4)), (0, 0));
    // shl eax, 16; mov [rdi], eax: the upper half falls off.
    let up = after(&[0xc1, 0xe0, 0x10, 0x89, 0x07, 0x31, 0xc0, 0xc3]);
    assert_eq!(up.needed, 2);
    // shr eax, 16; mov [rdi], ax
    let down = after(&[0xc1, 0xe8, 0x10, 0x66, 0x89, 0x07, 0x31, 0xc0, 0xc3]);
    assert_eq!(down.needed, 4);
    // xor edx, edx; div dword [rsi]; mov [rdi], edx: EAX is divided.
    let rest = after(&[0x31, 0xd2, 0xf7, 0x36, 0x89, 0x17, 0xc3]);
    assert_eq!((rest.needed, rest.possible), (4, 0));
    // nop word [rax+rax+0]; xor eax, eax; ret
    let nothing = after(&[0x66, 0x0f, 0x1f, 0x44, 0, 0, 0x31, 0xc0, 0xc3]);
    assert_eq!((nothing.needed, nothing.possible), (0, 0));
    // mov edx, eax; call [rax+8]: whether it takes it is not known.
    let passed = after(&[0x89, 0xc2, 0x31, 0xc0, 0xff, 0x50, 0x08, 0x31, 0xc0, 0xc3]);
    assert_eq!((passed.needed, passed.possible), (0, 4));
}

#[test]
fn the_width_of_a_number_is_that_of_the_instruction() {
    // addss xmm0, xmm0; ret
    let single = after(&[0xf3, 0x0f, 0x58, 0xc0, 0xc3]);
    assert_eq!((single.number, single.number_returned), (Some(4), false));
    // movaps xmm6, xmm0; addsd xmm6, xmm1; ret
    let copy = after(&[0x0f, 0x28, 0xf0, 0xf2, 0x0f, 0x58, 0xf1, 0xc3]);
    assert_eq!((copy.number, copy.number_returned), (Some(8), true));
    // cvtsi2ss xmm0, eax; ret: XMM0 is only written.
    let written = after(&[0xf3, 0x0f, 0x2a, 0xc0, 0xc3]);
    assert!(!written.number_read && !written.number_returned);
    // pcmpeqd xmm0, xmm0; movups [rdi], xmm0; ret
    let ones = after(&[0x66, 0x0f, 0x76, 0xc0, 0x0f, 0x11, 0x07, 0xc3]);
    assert!(!ones.number_read && !ones.number_returned);
}

/// The arguments before `call [rax+8]` against the registers `taken`.
fn placed(bytes: &[u8], taken: &[(usize, &str, Option<u8>)], win64: bool) -> Placed {
    let at = 0x1000 + bytes.len() as u64;
    let bytes = [bytes, &CALL].concat();
    code(&[(0x1000, &bytes, &[])]).arguments_placed(
        &[at],
        Called::Entry(8),
        taken,
        win64,
        &|name| match name {
            "rcx" | "rdi" => Some(0),
            "xmm1" => Some(4),
            _ => None,
        },
    )
}

#[test]
fn arguments_are_checked_by_the_registers_the_code_sets() {
    let float = [(0, "rcx", None), (1, "xmm1", Some(4))];
    let double = [(0, "rcx", None), (1, "xmm1", Some(8))];
    let integer = [(0, "rcx", None), (1, "rdx", None)];
    // addss xmm1, xmm1
    let single = [0xf3, 0x0f, 0x58, 0xc9];
    assert_eq!(placed(&single, &float, true), Placed::Agrees);
    assert_eq!(placed(&single, &double, true), Placed::OtherNumber(1, 4));
    assert_eq!(placed(&single, &integer, true), Placed::OtherKind);
    // Received as a float and handed on.
    assert_eq!(placed(&[], &float, true), Placed::Agrees);
    assert_eq!(placed(&[], &double, true), Placed::OtherNumber(1, 4));
    // xorps xmm1, xmm1: a zero of either width.
    assert_eq!(placed(&[0x0f, 0x57, 0xc9], &double, true), Placed::Agrees);
    // mov edx, 5
    let five = [0xba, 5, 0, 0, 0];
    assert_eq!(placed(&five, &integer, true), Placed::Agrees);
    assert_eq!(placed(&five, &float, true), Placed::OtherKind);
    // xmm2 of a prototype the code sets nothing for, and rdx beside it.
    let sysv = [(0, "rdi", None), (1, "xmm2", Some(4))];
    assert_eq!(placed(&five, &sysv, false), Placed::OtherKind);
    let both = [(0, "rdi", None), (1, "rdx", None), (2, "xmm2", Some(4))];
    // Not even the caller is known to have given that number.
    assert_eq!(placed(&five, &both, false), Placed::Missing);
    let known = [(0, "rdi", None), (1, "rdx", None), (2, "xmm1", Some(4))];
    assert_eq!(placed(&five, &known, false), Placed::Agrees);
}
