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

#[test]
fn only_the_first_read_is_certain() {
    use super::Read::{Bytes, Returned};
    let certain = |bytes: &[u8]| {
        let used = after(bytes);
        (used.first, used.first_number)
    };
    // ret
    assert_eq!(certain(&[0xc3]), (Some(Returned), Some(Returned)));
    // cdqe; ret
    assert_eq!(certain(&[0x48, 0x98, 0xc3]).0, Some(Bytes(4)));
    // mov rcx, rax; mov [rdi], rcx; ret: a copy may be of more than counts.
    let copied = after(&[0x48, 0x89, 0xc1, 0x48, 0x89, 0x0f, 0xc3]);
    assert_eq!((copied.first, copied.needed), (None, 8));
    // mov [rdi], rax; ret
    assert_eq!(certain(&[0x48, 0x89, 0x07, 0xc3]).0, Some(Bytes(8)));
    // mov [rsp+8], rax; ret: kept, as an int may be.
    assert_eq!(certain(&[0x48, 0x89, 0x44, 0x24, 8, 0xc3]).0, None);
    // test eax, 1; ret
    assert_eq!(certain(&[0xa9, 1, 0, 0, 0, 0xc3]).0, Some(Bytes(1)));
    // xor eax, eax; ret
    assert_eq!(certain(&[0x31, 0xc0, 0xc3]).0, None);
    // addsd xmm0, xmm0; movq [rdi], xmm0; ret
    assert_eq!(
        certain(&[0xf2, 0x0f, 0x58, 0xc0, 0x66, 0x0f, 0xd6, 0x07, 0xc3]).1,
        Some(Bytes(8))
    );
    // movq [rdi], xmm0; ret: one number or two.
    assert_eq!(certain(&[0x66, 0x0f, 0xd6, 0x07, 0xc3]).1, None);
}

/// `call [rax+8]; nop; ret` in a function whose part of the image is
/// `parts`, with `open` jumps nothing says where they go.
fn returned_there(parts: &[(u64, u64)], open: &[u64]) -> Option<super::Read> {
    let mut code = code(&[(0x1000, &[&CALL[..], &[0x90, 0xc3]].concat(), &[])]);
    code.parts = parts.iter().copied().collect();
    code.open = open.to_vec();
    code.result_use(&[0x1000], Called::Entry(8), true)
        .unwrap()
        .first
}

#[test]
fn a_return_behind_the_end_is_another_functions() {
    use super::Read::Returned;
    assert_eq!(returned_there(&[(0x1000, 0x1005)], &[]), Some(Returned));
    // The function ends with the call, or nothing says where it does.
    assert_eq!(returned_there(&[(0x1000, 0x1003)], &[]), None);
    assert_eq!(
        returned_there(&[(0x1000, 0x1003), (0x1003, 0x1005)], &[]),
        None
    );
    assert_eq!(returned_there(&[], &[]), None);
    // The jump may go to what follows the call.
    assert_eq!(returned_there(&[(0x1000, 0x1010)], &[0x1008]), None);
    // A jump may be to what does not come back.
    let jump = [&CALL[..], &[0xff, 0x60, 0x08]].concat();
    let mut next = code(&[(0x1000, &jump, &[])]);
    next.parts = [(0x1000, 0x1006)].into();
    let first = |code: &super::Code| {
        code.result_use(&[0x1003], Called::Entry(8), true)
            .unwrap()
            .first
    };
    assert_eq!(first(&next), None);
    // Straight from the entry, too.
    let used = code(&[(0x1000, &[0xff, 0x60, 0x08], &[])])
        .result_use(&[0x1000], Called::Entry(8), true)
        .unwrap();
    assert_eq!((used.first, used.first_number), (None, None));
    assert_eq!((used.returned(8), used.number_returned), (8, true));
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
    // How wide that is only the function's own type says.
    assert_eq!(placed(&[], &double, true), Placed::AnyNumber(1));
    // movsd xmm1, [rdx]: a double, or two floats of which one is passed.
    let loaded = [0xf2, 0x0f, 0x10, 0x0a];
    assert_eq!(placed(&loaded, &double, true), Placed::Agrees);
    assert_eq!(placed(&loaded, &float, true), Placed::AnyNumber(1));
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
