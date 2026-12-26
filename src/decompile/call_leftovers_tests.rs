use super::*;

/// Code of blocks of one function at 0x1000: where each starts, its bytes
/// and where it goes on.
pub(crate) fn code(blocks: &[(u64, &[u8], &[u64])]) -> Code {
    let mut out = Code {
        entry: 0x1000,
        blocks: BTreeMap::new(),
        successors: BTreeMap::new(),
        before: BTreeMap::new(),
        open: Vec::new(),
        parts: BTreeMap::from([(0x1000, 0x2000)]),
    };
    for &(start, bytes, next) in blocks {
        let decoder = Decoder::with_ip(64, bytes, start, DecoderOptions::NONE);
        out.blocks.insert(start, decoder.into_iter().collect());
        out.successors.insert(start, next.to_vec());
        for &next in next {
            out.before.entry(next).or_default().push(start);
        }
    }
    out
}

/// `call 0x2000` at `at`.
fn call(at: u64) -> [u8; 5] {
    let [a, b, c, d] = (0x2000u32 - at as u32 - 5).to_le_bytes();
    [0xe8, a, b, c, d]
}

/// R8 at the call after `bytes`, in one block.
fn after(bytes: &[u8]) -> bool {
    let at = 0x1000 + bytes.len() as u64;
    let bytes = [bytes, &call(at)].concat();
    code(&[(0x1000, &bytes, &[])]).left_over(&[at], Called::Function(0x2000), 2..3, 0)
}

#[test]
fn a_register_written_for_the_call_alone_is_an_argument() {
    // Nothing writes R8: the function's own caller did.
    assert!(after(&[]));
    // mov r8d, 5; mov r8, rax; xor r8d, r8d; mov r8b, 1
    assert!(!after(&[0x41, 0xb8, 5, 0, 0, 0]));
    assert!(!after(&[0x49, 0x89, 0xc0]));
    assert!(!after(&[0x45, 0x31, 0xc0]));
    assert!(!after(&[0x41, 0xb0, 1]));
    // mov r8d, [rcx]; cmp eax, r8d
    assert!(after(&[0x44, 0x8b, 0x01, 0x44, 0x39, 0xc0]));
    // The same, then mov r8d, 5
    assert!(!after(&[
        0x44, 0x8b, 0x01, 0x44, 0x39, 0xc0, 0x41, 0xb8, 5, 0, 0, 0
    ]));
    // mov r8d, 5; call 0x2000: the one before took it.
    let taken = [&[0x41, 0xb8, 5, 0, 0, 0][..], &call(0x1006)].concat();
    assert!(after(&taken));
}

/// `mul` writes RDX whether or not the code wants the high half: where it
/// goes on with the low one, the high one is left over. Where it uses neither
/// the call may be what they are for.
#[test]
fn the_other_half_of_a_product_is_left_over() {
    let rdx = |bytes: &[u8]| {
        let at = 0x1000 + bytes.len() as u64;
        let bytes = [bytes, &call(at)].concat();
        code(&[(0x1000, &bytes, &[])]).left_over(&[at], Called::Function(0x2000), 1..2, 0)
    };
    // mul r9; mov rcx, rax
    assert!(rdx(&[0x49, 0xf7, 0xe1, 0x48, 0x89, 0xc1]));
    // mul r9
    assert!(!rdx(&[0x49, 0xf7, 0xe1]));
    // mul r9; mov rcx, rax; mov rdx, r9
    assert!(!rdx(&[
        0x49, 0xf7, 0xe1, 0x48, 0x89, 0xc1, 0x4c, 0x89, 0xca
    ]));
}

#[test]
fn every_way_to_the_call_counts() {
    let set: &[u8] = &[0x41, 0xb8, 5, 0, 0, 0]; // mov r8d, 5
    let branch: &[u8] = &[0x85, 0xc9]; // test ecx, ecx
    let call = call(0x1020);
    let ways = |arm: &[u8]| {
        code(&[
            (0x1000, branch, &[0x1010, 0x1020]),
            (0x1010, arm, &[0x1020]),
            (0x1020, &call, &[]),
        ])
        .left_over(&[0x1020], Called::Function(0x2000), 2..3, 0)
    };
    assert!(ways(branch));
    assert!(!ways(set));
    // A block nothing is known to reach, another callee, no call there.
    let lone = code(&[(0x1000, branch, &[]), (0x1020, &call, &[])]);
    assert!(!lone.left_over(&[0x1020], Called::Function(0x2000), 2..3, 0));
    let one = code(&[(0x1000, branch, &[0x1020]), (0x1020, &call, &[])]);
    assert!(one.left_over(&[0x1020], Called::Function(0x2000), 1..4, 0));
    assert!(!one.left_over(&[0x1020], Called::Function(0x3000), 2..3, 0));
    assert!(!one.left_over(&[0x1021], Called::Function(0x2000), 2..3, 0));
    // Which calls the line prints is not known: all of them count.
    assert!(one.left_over(&[], Called::Function(0x2000), 2..3, 0));
    assert!(!one.left_over(&[], Called::Function(0x3000), 2..3, 0));
    let two = |arm: &[u8]| {
        let first = [arm, &self::call(0x1000 + arm.len() as u64)].concat();
        code(&[(0x1000, &first, &[0x1020]), (0x1020, &call, &[])]).left_over(
            &[],
            Called::Function(0x2000),
            2..3,
            0,
        )
    };
    assert!(two(branch));
    assert!(!two(set));
}

#[test]
fn numbers_left_in_xmm_registers_count_where_asked() {
    // Whether XMM0 and RCX at the call after `bytes` hold a leftover.
    let left = |bytes: &[u8]| {
        let at = 0x1000 + bytes.len() as u64;
        let bytes = [bytes, &call(at)].concat();
        code(&[(0x1000, &bytes, &[])]).left_over(&[at], Called::Function(0x2000), 0..1, 1)
    };
    // cvtsi2ss xmm0, edx; movss [rcx], xmm0: read by the store.
    let made = [0xf3, 0x0f, 0x2a, 0xc2];
    let stored = [0xf3, 0x0f, 0x11, 0x01];
    assert!(left(&[&made[..], &stored].concat()));
    // For the call alone.
    assert!(!left(&made));
    // xorps xmm0, xmm0; then the conversion, which only keeps the lanes
    // above: neither reads the zero.
    assert!(!left(&[&[0x0f, 0x57, 0xc0][..], &made].concat()));
    // addss xmm0, xmm0: a sum for the call.
    assert!(!left(&[&made[..], &[0xf3, 0x0f, 0x58, 0xc0]].concat()));
}

/// MSVC ends a function in `rex.W jmp [rax]` where it calls through a
/// pointer last, and jumps to the cases of a `switch` without the prefix.
#[test]
fn a_jump_with_a_prefix_leaves_the_function() {
    for (bytes, expected) in [
        (&[0x48, 0xff, 0x20][..], true), // rex.W jmp [rax]
        (&[0x49, 0xff, 0x21], true),     // rex.WB jmp [r9]
        (&[0x48, 0xff, 0x60, 8], true),  // rex.W jmp [rax+8]
        (&[0x48, 0xff, 0xe0], true),     // rex.W jmp rax
        (&[0xff, 0xe0], false),          // jmp rax
        (&[0xff, 0x20], false),          // jmp [rax]
        (&[0x41, 0xff, 0xe0], false),    // jmp r8
        (&[0x48, 0xff, 0x10], false),    // rex.W call [rax]
    ] {
        assert_eq!(super::leaves(bytes), expected, "{bytes:x?}");
    }
}

/// A virtual call: the entry's place in the table tells it from another, but
/// for a call through a register, which may be it.
#[test]
fn a_call_through_a_table_is_known_by_its_entry() {
    let at = |bytes: &[u8]| code(&[(0x1000, bytes, &[])]);
    let load = [0x48, 0x8b, 0x01]; // mov rax, [rcx]
    let third = [0xff, 0x50, 0x10]; // call [rax+0x10]
    let one = at(&[&load[..], &third].concat());
    assert!(one.handed_on(&[], Called::Entry(0x10), &["rcx", "rdx", "r8", "r9"][..4]));
    assert!(one.left_over(&[], Called::Entry(0x10), 1..4, 0));
    assert!(!one.handed_on(&[], Called::Entry(0x18), &["rcx", "rdx", "r8", "r9"][..1]));
    // The second finds what the first left.
    let twice = at(&[&load[..], &third, &load, &third].concat());
    assert!(!twice.handed_on(&[], Called::Entry(0x10), &["rcx", "rdx", "r8", "r9"][..1]));
    // A call of another entry is no matter, one through a register is.
    let other = [0xff, 0x50, 0x18]; // call [rax+0x18]
    let both = at(&[&load[..], &third, &other].concat());
    assert!(both.handed_on(&[], Called::Entry(0x10), &["rcx", "rdx", "r8", "r9"][..1]));
    let register = [0xff, 0xd0]; // call rax
    let both = at(&[&load[..], &third, &register].concat());
    assert!(!both.handed_on(&[], Called::Entry(0x10), &["rcx", "rdx", "r8", "r9"][..1]));
    // mov edx, 5: written for the call.
    let set = at(&[&load[..], &[0xba, 5, 0, 0, 0], &third].concat());
    assert!(set.handed_on(&[], Called::Entry(0x10), &["rcx", "rdx", "r8", "r9"][..1]));
    assert!(!set.handed_on(&[], Called::Entry(0x10), &["rcx", "rdx", "r8", "r9"][..2]));
    assert!(!set.left_over(&[], Called::Entry(0x10), 1..4, 0));
    assert!(set.left_over(&[], Called::Entry(0x10), 2..4, 0));
}

/// `void f(struct s *s, void (*done)(struct s *)) { done(s); done(s); }`: the
/// second call gets `s` back from the register it was kept in.
#[test]
fn a_register_restored_from_a_preserved_one_is_handed_on() {
    let twice = |keep: &[u8], restore: &[u8]| {
        let first = [0xff, 0xd7]; // call rdi
        let bytes = [keep, &first, restore, &[0x48, 0xff, 0xe0]].concat(); // jmp rax
        code(&[(0x1000, &bytes, &[])])
    };
    let keep = [0x48, 0x89, 0xcb]; // mov rbx, rcx
    let restore = [0x48, 0x89, 0xd9]; // mov rcx, rbx
    let handed = |code: &Code| code.handed_on(&[], Called::Pointer, &["rcx"]);
    assert!(handed(&twice(&keep, &restore)));
    // What the first call left there.
    assert!(!handed(&twice(&keep, &[])));
    // mov ecx, ebx: half of it.
    assert!(!handed(&twice(&keep, &[0x89, 0xd9])));
    // mov rbx, rdx: another argument.
    assert!(!handed(&twice(&[0x48, 0x89, 0xd3], &restore)));
    // A register a call may write: mov rsi, rcx ... mov rcx, rsi.
    assert!(!handed(&twice(&[0x48, 0x89, 0xce], &[0x48, 0x89, 0xf1])));
    // Written between the two calls: xor ebx, ebx.
    assert!(!handed(&twice(
        &keep,
        &[&[0x31, 0xdb][..], &restore].concat()
    )));
}

/// `mov ecx, 24; mul rdx; cmovo rax, r8; mov rdx, rax`-like code of an array
/// size: a conditional move reads what it may leave in place.
#[test]
fn a_conditional_move_reads_the_half_of_the_product_it_keeps() {
    // mul r9; mov r8, -1; cmovo rax, r8; mov rcx, rax; call
    let bytes = [
        &[0x49, 0xf7, 0xe1, 0x49, 0xc7, 0xc0, 0xff, 0xff, 0xff, 0xff][..],
        &[0x49, 0x0f, 0x40, 0xc0, 0x48, 0x89, 0xc1],
        &call(0x1011),
    ]
    .concat();
    let code = code(&[(0x1000, &bytes, &[])]);
    // RDX holds the high half, which is left over.
    assert!(code.left_over(&[0x1011], Called::Function(0x2000), 1..2, 0));
}

/// `mov rdx, [rcx]; call [rdx + 8]` loads the table to find the method;
/// `mov rax, [rcx]; mov rdx, rax; call [rax + 8]` passes it.
#[test]
fn the_table_a_call_goes_through_is_left_over() {
    let through = |bytes: &[u8], at: u64| {
        code(&[(0x1000, bytes, &[])]).left_over(&[at], Called::Entry(8), 1..2, 0)
    };
    assert!(through(&[0x48, 0x8b, 0x11, 0xff, 0x52, 0x08], 0x1003));
    assert!(!through(
        &[0x48, 0x8b, 0x01, 0x48, 0x89, 0xc2, 0xff, 0x50, 0x08],
        0x1006
    ));
}
