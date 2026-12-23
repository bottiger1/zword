use super::*;

/// Code of blocks of one function at 0x1000: where each starts, its bytes
/// and where it goes on.
fn code(blocks: &[(u64, &[u8], &[u64])]) -> Code {
    let mut out = Code {
        entry: 0x1000,
        blocks: BTreeMap::new(),
        successors: BTreeMap::new(),
        before: BTreeMap::new(),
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
    code(&[(0x1000, &bytes, &[])]).left_over(&[at], 0x2000, 2..3, 0)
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
        .left_over(&[0x1020], 0x2000, 2..3, 0)
    };
    assert!(ways(branch));
    assert!(!ways(set));
    // A block nothing is known to reach, another callee, no call there.
    let lone = code(&[(0x1000, branch, &[]), (0x1020, &call, &[])]);
    assert!(!lone.left_over(&[0x1020], 0x2000, 2..3, 0));
    let one = code(&[(0x1000, branch, &[0x1020]), (0x1020, &call, &[])]);
    assert!(one.left_over(&[0x1020], 0x2000, 1..4, 0));
    assert!(!one.left_over(&[0x1020], 0x3000, 2..3, 0));
    assert!(!one.left_over(&[0x1021], 0x2000, 2..3, 0));
    assert!(!one.left_over(&[], 0x2000, 2..3, 0));
}

#[test]
fn numbers_left_in_xmm_registers_count_where_asked() {
    // Whether XMM0 and RCX at the call after `bytes` hold a leftover.
    let left = |bytes: &[u8]| {
        let at = 0x1000 + bytes.len() as u64;
        let bytes = [bytes, &call(at)].concat();
        code(&[(0x1000, &bytes, &[])]).left_over(&[at], 0x2000, 0..1, 1)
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
