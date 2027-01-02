//! Tests of the registers a caller leaves unset, on hand-assembled x86-64.

use super::*;

const BASE: u64 = 0x1000;
/// The function asked about.
const ASKED: u64 = 0x1100;
/// The function called before it.
const EARLIER: u64 = 0x1180;

const POSITIONS: u16 = 0b1111;
const ALL_LOST: Registers = 0xff_0000 | 0b1111_0000_0111;

const fn lost(lost: Registers) -> Left {
    Left {
        lost,
        no_number: false,
    }
}

/// `call EARLIER`, or `call ASKED`, as a placeholder in the code of a caller.
#[derive(Clone, Copy)]
enum Piece {
    Code(&'static [u8]),
    Earlier,
    Asked,
}
use Piece::{Asked, Code, Earlier};

/// The index of an image with one caller at `BASE` of these pieces.
fn index(pieces: &[Piece], row: bool) -> CallerIndex {
    let mut bytes = vec![0xcc_u8; 0x200];
    let mut at = 0;
    for piece in pieces {
        let code = match piece {
            Code(code) => code.to_vec(),
            Earlier | Asked => {
                let to = if matches!(piece, Earlier) {
                    EARLIER
                } else {
                    ASKED
                };
                let distance = (to - BASE) as i32 - (at as i32 + 5);
                [&[0xe8][..], &distance.to_le_bytes()].concat()
            }
        };
        bytes[at..at + code.len()].copy_from_slice(&code);
        at += code.len();
    }
    bytes[(ASKED - BASE) as usize] = 0xc3;
    bytes[(EARLIER - BASE) as usize] = 0xc3;
    let mut rows = vec![(ASKED, ASKED + 1, Some(ASKED))];
    if row {
        rows.insert(0, (BASE, BASE + at as u64, Some(BASE)));
    }
    let mut index = CallerIndex::scan(vec![(BASE, bytes)], &[], None, 0);
    index.set_rows(rows);
    index
}

fn unset_under(convention: CallConvention, pieces: &[Piece]) -> UnsetArguments {
    index(pieces, true).unset_at_a_call(ASKED, convention, &mut |called| {
        assert!(matches!(
            called,
            Called::Function(EARLIER | ASKED) | Called::Pointer
        ));
        lost(ALL_LOST)
    })
}

/// The integer registers only ever left unset.
fn unset(pieces: &[Piece]) -> u16 {
    unset_under(CallConvention::MicrosoftX64, pieces).unset & 0xff
}

fn no_stack(pieces: &[Piece]) -> bool {
    unset_under(CallConvention::MicrosoftX64, pieces).no_stack
}

const ENTER: Piece = Code(&[0x48, 0x83, 0xec, 0x28]); // sub rsp, 0x28
const LEAVE: Piece = Code(&[0x48, 0x83, 0xc4, 0x28, 0xc3]); // add rsp, 0x28; ret

#[test]
fn a_register_an_earlier_call_destroyed_is_unset_until_it_is_used() {
    // The first call of a function says nothing: its caller may hand on
    // what it received.
    assert_eq!(unset(&[ENTER, Asked, LEAVE]), 0);
    assert_eq!(unset(&[ENTER, Earlier, Asked, LEAVE]), POSITIONS);
    // A call through a pointer: call [rax].
    assert_eq!(
        unset(&[ENTER, Code(&[0xff, 0x10]), Asked, LEAVE]),
        POSITIONS
    );
    // mov rcx, rbx
    assert_eq!(
        unset(&[ENTER, Earlier, Code(&[0x48, 0x89, 0xd9]), Asked, LEAVE]),
        0b1110
    );
    // mov dl, 1: a part of RDX.
    assert_eq!(
        unset(&[ENTER, Earlier, Code(&[0xb2, 0x01]), Asked, LEAVE]),
        0b1101
    );
    // mov rbx, r8: what the earlier call left in R8 is used.
    assert_eq!(
        unset(&[ENTER, Earlier, Code(&[0x4c, 0x89, 0xc3]), Asked, LEAVE]),
        0b1011
    );
    // One call of two is enough.
    let first = Code(&[0x31, 0xc9]); // xor ecx, ecx
    assert_eq!(unset(&[ENTER, first, Asked, first, Asked, LEAVE]), 0b1110);
}

#[test]
fn a_register_another_call_sets_is_not_claimed() {
    // xor edx, edx; call; call
    let set = Code(&[0x31, 0xd2]);
    assert_eq!(unset(&[ENTER, set, Asked, Asked, LEAVE]), 0b1101);
    // The value may as well be left over: the register is disputed.
    let both = unset_under(
        CallConvention::MicrosoftX64,
        &[ENTER, set, Asked, Asked, LEAVE],
    );
    assert_eq!(both.disputed, 0b0010);
    // mov [rbx], rdx: the value is stored and passed.
    let read = Code(&[0x31, 0xd2, 0x48, 0x89, 0x13]);
    assert_eq!(unset(&[ENTER, read, Asked, Asked, LEAVE]), 0b1101);
    // test ebx, ebx; je over the call
    let other = Code(&[0x31, 0xd2, 0x85, 0xdb, 0x74, 0x05]);
    assert_eq!(unset(&[ENTER, other, Asked, Earlier, Asked, LEAVE]), 0b1101);
    // The second call alone sets it, behind a jump: jmp over int3.
    let jumped = Code(&[0x31, 0xd2, 0xeb, 0x01, 0xcc]);
    assert_eq!(
        unset(&[ENTER, Earlier, Asked, jumped, Asked, LEAVE]),
        0b1101
    );
    // A call that is not known to destroy RDX lies between: it may still be
    // set. `xor edx, edx; call earlier; call asked; call asked`
    let over = index(&[ENTER, set, Earlier, Asked, Asked, LEAVE], true);
    let known = over.unset_at_a_call(ASKED, CallConvention::MicrosoftX64, &mut |called| {
        lost(match called {
            Called::Function(EARLIER) => ALL_LOST & !(1 << 2),
            _ => ALL_LOST,
        })
    });
    assert_eq!((known.unset & 0xff, known.disputed), (0b1101, 0b0010));
    // inc edx: set from what it held.
    let changed = Code(&[0x31, 0xd2, 0xff, 0xc2]);
    assert_eq!(unset(&[ENTER, changed, Asked, Asked, LEAVE]), 0b1101);
}

#[test]
fn an_earlier_call_that_keeps_a_register_says_nothing_of_it() {
    let index = index(&[ENTER, Earlier, Asked, LEAVE], true);
    let kept = index.unset_at_a_call(ASKED, CallConvention::MicrosoftX64, &mut |_| lost(1 << 2));
    assert_eq!(kept.unset, 0b0010);
}

#[test]
fn a_label_between_the_calls_ends_the_claim() {
    // test ebx, ebx; je L; call earlier; L: call asked
    let label = [
        ENTER,
        Code(&[0x85, 0xdb, 0x74, 0x05]),
        Earlier,
        Asked,
        LEAVE,
    ];
    assert_eq!(unset(&label), 0);
    // A branch out of the run does not: the call is reached past it only.
    // call earlier; test ebx, ebx; je over the call
    let out = [
        ENTER,
        Earlier,
        Code(&[0x85, 0xdb, 0x74, 0x05]),
        Asked,
        LEAVE,
    ];
    assert_eq!(unset(&out), POSITIONS);
    // xor edx, edx; test ebx, ebx; jne back to the call in front of it.
    let back = [
        ENTER,
        Asked,
        Code(&[0x31, 0xd2, 0x85, 0xdb, 0x75, 0xf5]),
        Earlier,
        Asked,
        LEAVE,
    ];
    assert_eq!(unset(&back), 0b1101);
    // jmp rax, which may be the jump of a switch to any place.
    let switch = [ENTER, Earlier, Asked, Code(&[0xff, 0xe0])];
    assert_eq!(unset(&switch), 0);
    // rex.W jmp rax leaves the function.
    let tail = [
        ENTER,
        Earlier,
        Asked,
        Code(&[0x48, 0x83, 0xc4, 0x28, 0x48, 0xff, 0xe0]),
    ];
    assert_eq!(unset(&tail), POSITIONS);
}

/// `goto *p` of GNU C: `jmp [rax]`, as a tail call through a table, but the
/// address of a label is in the data.
#[test]
fn a_function_whose_labels_have_their_address_taken_says_nothing() {
    let pieces = [ENTER, Earlier, Asked, Code(&[0xff, 0x20])];
    assert_eq!(unset(&pieces), POSITIONS);
    let mut labels = index(&pieces, true);
    labels.taken = vec![BASE + 9];
    let answer =
        labels.unset_at_a_call(ASKED, CallConvention::MicrosoftX64, &mut |_| lost(ALL_LOST));
    assert_eq!((answer.unset, answer.no_stack), (0, false));
}

/// `lea rax, [descriptor]; call [rax]` keeps RDI and RSI.
#[test]
fn a_call_of_a_tls_descriptor_destroys_nothing() {
    let all = |pieces: &[Piece]| {
        index(pieces, true)
            .unset_at_a_call(ASKED, CallConvention::SysvAmd64, &mut |called| {
                lost(match called {
                    Called::Pointer => ALL_LOST | 1 << 6 | 1 << 7,
                    _ => 0,
                })
            })
            .unset
            & 0xff
    };
    let descriptor = Code(&[0x48, 0x8d, 0x05, 0, 0, 0, 0, 0xff, 0x10]);
    assert_eq!(all(&[ENTER, descriptor, Asked, LEAVE]), 0);
    // mov rax, [rdi]; call [rax]: the first function of a table.
    let table = Code(&[0x48, 0x8b, 0x07, 0xff, 0x10]);
    assert_eq!(all(&[ENTER, table, Asked, LEAVE]), 0b11_1111);
    // mov rax, [rsp+8]: the address of the descriptor may be kept there.
    let kept = Code(&[0x48, 0x8b, 0x44, 0x24, 0x08, 0xff, 0x10]);
    assert_eq!(all(&[ENTER, kept, Asked, LEAVE]), 0);
}

#[test]
fn a_tail_call_that_sets_a_register_counts() {
    // call earlier; call asked; xor edx, edx; jmp asked (0x1100)
    let jump = Code(&[0x31, 0xd2, 0xe9, 0xeb, 0, 0, 0]);
    let index = index(&[ENTER, Earlier, Asked, jump], true);
    let answer =
        index.unset_at_a_call(ASKED, CallConvention::MicrosoftX64, &mut |_| lost(ALL_LOST));
    assert_eq!((answer.unset & 0xff, answer.disputed), (0b1101, 0b0010));
}

/// A Microsoft x64 function that calls nothing has no row: its code is read
/// from the end of the row before to the start of the next.
#[test]
fn a_tail_call_between_the_rows_is_followed() {
    let asked = |leaves: &[u8]| {
        let mut index = index(&[ENTER, Earlier, Asked, LEAVE], true);
        let code = [&[0xcc; 0x40][..], leaves].concat();
        let mut bytes = index.code[0].1.clone();
        bytes[0x40..0x40 + code.len()].copy_from_slice(&code);
        let rows = vec![
            (BASE, BASE + 0x13, Some(BASE)),
            (ASKED, ASKED + 1, Some(ASKED)),
        ];
        index = CallerIndex::scan(vec![(BASE, bytes)], &[], None, 0);
        index.set_rows(rows);
        index.image_base = Some(0);
        let answer =
            index.unset_at_a_call(ASKED, CallConvention::MicrosoftX64, &mut |_| lost(ALL_LOST));
        (answer.unset & 0xff, answer.disputed)
    };
    // add rcx, rcx; jmp asked. The code begins at 0x1080.
    let hands_on = [0x48, 0x01, 0xc9, 0xe9, 0x78, 0, 0, 0];
    assert_eq!(asked(&hands_on), (0b1110, 0b0001));
    // xor edx, edx; rex.W jmp [rax] does not lead to what is behind it.
    let other = [0x31, 0xd2, 0x48, 0xff, 0x20];
    let jump = [0x48, 0x01, 0xc9, 0xe9, 0x73, 0, 0, 0];
    assert_eq!(asked(&[&other[..], &jump].concat()), (0b1110, 0b0001));
    // xor edx, edx; jmp asked
    let sets = [0x31, 0xd2, 0xe9, 0x79, 0, 0, 0];
    assert_eq!(asked(&sets), (0b1101, 0b0010));
    // xor edx, edx; jmp [rax] may lead anywhere.
    let dispatch = [0x31, 0xd2, 0xff, 0x24, 0xc8];
    assert_eq!(asked(&[&dispatch[..], &jump].concat()), (0b1100, 0b0011));
    // Code that does not decode: nothing is claimed.
    assert_eq!(asked(&[&hands_on[..], &[0x06]].concat()), (0, 0));
}

#[test]
fn a_caller_without_an_unwind_row_says_nothing() {
    let index = index(&[ENTER, Earlier, Asked, LEAVE], false);
    let answer =
        index.unset_at_a_call(ASKED, CallConvention::MicrosoftX64, &mut |_| lost(ALL_LOST));
    assert_eq!(answer, UnsetArguments::default());
}

#[test]
fn a_result_of_the_earlier_call_is_not_unset() {
    let all = |pieces: &[Piece]| unset_under(CallConvention::MicrosoftX64, pieces).unset;
    // mov rbx, rax: the earlier call returned in RAX, so not in XMM0.
    let integer = [ENTER, Earlier, Code(&[0x48, 0x89, 0xc3]), Asked, LEAVE];
    assert_eq!(all(&integer), POSITIONS | 0b1111 << 8);
    // xor eax, eax reads nothing. `__vectorcall` returns in XMM0 to XMM3.
    let cleared = [ENTER, Earlier, Code(&[0x31, 0xc0]), Asked, LEAVE];
    assert_eq!(all(&cleared), POSITIONS);
    // or eax, -1 and sbb eax, eax set RAX whatever it held.
    for made in [&[0x83, 0xc8, 0xff][..], &[0x19, 0xc0]] {
        let made = [ENTER, Earlier, Code(made), Asked, LEAVE];
        assert_eq!(all(&made), POSITIONS);
    }
    // mov rax, [rax]
    let followed = [ENTER, Earlier, Code(&[0x48, 0x8b, 0x00]), Asked, LEAVE];
    assert_eq!(all(&followed), POSITIONS | 0b1111 << 8);
    // mov rbx, rax; movaps xmm0, xmm6
    let set = [
        ENTER,
        Earlier,
        Code(&[0x48, 0x89, 0xc3, 0x0f, 0x28, 0xc6]),
        Asked,
        LEAVE,
    ];
    assert_eq!(all(&set), POSITIONS | 0b1110 << 8);
    // System V returns the second half of a structure in RDX, which is not
    // found unset. RDI, RSI, RDX, RCX, R8 and R9 are positions 0 to 5.
    let sysv = |pieces: &[Piece], lost: Registers| {
        let index = index(pieces, true);
        let known = index.unset_at_a_call(ASKED, CallConvention::SysvAmd64, &mut |_| super::Left {
            lost,
            no_number: false,
        });
        (known.unset, known.disputed)
    };
    let (rcx, rdx, rsi) = (1 << 1, 1 << 2, 1 << 6);
    assert_eq!(sysv(&integer, rdx), (0, 0b100));
    assert_eq!(sysv(&integer, rcx), (0b11_1000, 0));
    // No register is skipped: behind RSI, RDX passes nothing either.
    assert_eq!(sysv(&integer, rsi), (0b11_1110, 0));
    // xor ecx, ecx before another call: R8 and R9 are left, and what is
    // between RSI and RCX is as disputed as RCX.
    let set = Code(&[0x31, 0xc9]);
    assert_eq!(
        sysv(&[ENTER, set, Asked, Asked, LEAVE], rcx | rsi | 1 << 8),
        (0b11_0000, 0b1110)
    );
    // A structure of an integer and a number is returned in RAX and XMM0, one
    // of two numbers in XMM0 and XMM1: only a declared result says more.
    assert_eq!(sysv(&integer, 1 << 16 | 1 << 17), (0, 0));
    assert_eq!(sysv(&cleared, 1 << 18), (1 << 10, 0));
    let index = index(&cleared, true);
    let declared = |lost: Registers| {
        let mut left = |_| Left {
            lost,
            no_number: true,
        };
        index
            .unset_at_a_call(ASKED, CallConvention::SysvAmd64, &mut left)
            .unset
    };
    assert_eq!(declared(1 << 16 | 1 << 17), 0b11 << 8);
    assert_eq!(declared(0), 0);
}

#[test]
fn a_register_a_call_sets_is_behind_a_shorter_list() {
    let known = |pieces: &[Piece]| unset_under(CallConvention::MicrosoftX64, pieces);
    let read = Code(&[0x48, 0x89, 0xc3]); // mov rbx, rax
    let bare = known(&[ENTER, Earlier, read, Asked, LEAVE]);
    assert!(bare.nothing_behind(true, 0, 0, 0));
    // The XMM registers may hold what the earlier call returned.
    let returned = known(&[ENTER, Earlier, Asked, LEAVE]);
    assert!(!returned.nothing_behind(true, 0, 0, 0));
    assert!(!returned.nothing_behind(true, 1, 0, 0));
    assert!(returned.nothing_behind(true, 0, 0, 0b1111));
    // xor edx, edx
    let set = known(&[ENTER, Earlier, read, Code(&[0x31, 0xd2]), Asked, LEAVE]);
    assert!(!set.nothing_behind(true, 1, 0, 0));
    assert!(set.nothing_behind(true, 2, 0, 0));
    // xorps xmm2, xmm2; test ebx, ebx; je over the call
    let number = known(&[
        ENTER,
        Earlier,
        read,
        Code(&[0x0f, 0x57, 0xd2, 0x85, 0xdb, 0x74, 0x05]),
        Asked,
        LEAVE,
    ]);
    assert!(!number.nothing_behind(true, 2, 0, 0));
    assert!(number.nothing_behind(true, 3, 0, 0));
    // System V counts the two kinds by themselves.
    let apart = UnsetArguments {
        unset: 1 << 9,
        set: 1 << 8 | 0b11,
        ..Default::default()
    };
    assert!(apart.nothing_behind(false, 2, 1, 0));
    assert!(!apart.nothing_behind(false, 1, 1, 0));
    assert!(!apart.nothing_behind(false, 2, 0, 0));
}

#[test]
fn a_caller_that_stores_nothing_in_its_frame_passes_nothing_on_the_stack() {
    assert!(no_stack(&[ENTER, Asked, LEAVE]));
    // mov [rsp+8], rcx; push rdi; sub rsp, 0x20; mov rdi, [rsp+0x30]; call
    let home = Code(&[
        0x48, 0x89, 0x4c, 0x24, 0x08, 0x57, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b, 0x7c, 0x24, 0x30,
    ]);
    let end = Code(&[0x48, 0x83, 0xc4, 0x20, 0x5f, 0xc3]);
    assert!(no_stack(&[home, Asked, end]));
    // mov [rsp+0x20], rax: the slot of a fifth argument.
    let stored = Code(&[0x48, 0x89, 0x44, 0x24, 0x20]);
    assert!(!no_stack(&[ENTER, stored, Asked, LEAVE]));
    // Nor where another call stores one.
    assert!(!no_stack(&[ENTER, Asked, stored, Asked, LEAVE]));
    // lea rax, [rsp+0x20]: a store through it is not seen.
    let taken = Code(&[0x48, 0x8d, 0x44, 0x24, 0x20]);
    assert!(!no_stack(&[ENTER, taken, Asked, LEAVE]));
    // mov rax, rsp before the frame is made.
    let named = Code(&[0x48, 0x89, 0xe0]);
    assert!(!no_stack(&[named, ENTER, Asked, LEAVE]));
    // No frame, and one of a size not seen: sub rsp, rax.
    assert!(!no_stack(&[Asked, Code(&[0xc3])]));
    assert!(!no_stack(&[Code(&[0x48, 0x29, 0xc4]), Asked, LEAVE]));
    // push rax after the frame is made.
    assert!(!no_stack(&[ENTER, Code(&[0x50]), Asked, LEAVE]));
}

#[test]
fn a_system_v_caller_that_pushes_only_registers_it_saves_passes_nothing_on_the_stack() {
    let no_stack = |pieces: &[Piece]| unset_under(CallConvention::SysvAmd64, pieces).no_stack;
    assert!(no_stack(&[ENTER, Asked, LEAVE]));
    // push rbx; call; pop rbx; ret
    let end = Code(&[0x5b, 0xc3]);
    assert!(no_stack(&[Code(&[0x53]), Asked, end]));
    // push rbx; push rbx: the second one is an argument.
    assert!(!no_stack(&[Code(&[0x53, 0x53]), Asked, end]));
    // push rsi; push 1; push [rdi].
    assert!(!no_stack(&[Code(&[0x56]), Asked, end]));
    assert!(!no_stack(&[Code(&[0x6a, 0x01]), Asked, end]));
    assert!(!no_stack(&[Code(&[0xff, 0x37]), Asked, end]));
    // sub rsp, 0x28; push rbx
    assert!(!no_stack(&[ENTER, Code(&[0x53]), Asked, LEAVE]));
    // mov [rsp], rdi: the first slot.
    assert!(!no_stack(&[
        ENTER,
        Code(&[0x48, 0x89, 0x3c, 0x24]),
        Asked,
        LEAVE
    ]));
}
