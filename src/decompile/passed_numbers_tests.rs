use super::*;

/// What the registers hold after `bytes`, each of them holding what the
/// function received before.
fn run(bytes: &[u8]) -> [Passed; 16] {
    let mut held: [Passed; 16] = std::array::from_fn(|register| Passed::Received(register as u8));
    for instruction in Decoder::with_ip(64, bytes, 0x1000, DecoderOptions::NONE) {
        let (register, value) = after(&instruction, &held).unwrap_or_else(|| {
            let register = xmm_index(instruction.op0_register()).unwrap();
            (register, Passed::Other)
        });
        held[register] = value;
    }
    held
}

#[test]
fn only_a_known_number_is_one() {
    for (bytes, register, expected) in [
        // movss xmm1, [rcx]
        (&[0xf3, 0x0f, 0x10, 0x09][..], 1, Passed::Single),
        // movsd xmm1, [rcx]
        (&[0xf2, 0x0f, 0x10, 0x09], 1, Passed::Loaded),
        // movaps xmm1, [rcx]
        (&[0x0f, 0x28, 0x09], 1, Passed::Other),
        // movaps xmm1, xmm2
        (&[0x0f, 0x28, 0xca], 1, Passed::Received(2)),
        // mulss xmm1, xmm2: the lanes above are still the caller's
        (&[0xf3, 0x0f, 0x59, 0xca], 1, Passed::LowSingle),
        // mulsd xmm1, xmm2
        (&[0xf2, 0x0f, 0x59, 0xca], 1, Passed::Other),
        // xorps xmm1, xmm1; cvtsi2sd xmm1, eax
        (
            &[0x0f, 0x57, 0xc9, 0xf2, 0x0f, 0x2a, 0xc8],
            1,
            Passed::Double,
        ),
        // movd xmm1, eax; cvtdq2pd xmm1, xmm1
        (
            &[0x66, 0x0f, 0x6e, 0xc8, 0xf3, 0x0f, 0xe6, 0xc9],
            1,
            Passed::Other,
        ),
        // movd xmm1, eax; cvtdq2ps xmm1, xmm1
        (
            &[0x66, 0x0f, 0x6e, 0xc8, 0x0f, 0x5b, 0xc9],
            1,
            Passed::Single,
        ),
        // movsd xmm1, [rcx]; andps xmm1, [rcx]
        (
            &[0xf2, 0x0f, 0x10, 0x09, 0x0f, 0x54, 0x09],
            1,
            Passed::Other,
        ),
        // movss xmm1, [rcx]; andps xmm1, [rcx]
        (
            &[0xf3, 0x0f, 0x10, 0x09, 0x0f, 0x54, 0x09],
            1,
            Passed::Single,
        ),
        // andps xmm1, [rcx]
        (&[0x0f, 0x54, 0x09], 1, Passed::Received(1)),
        // xorps xmm1, xmm1
        (&[0x0f, 0x57, 0xc9], 1, Passed::Zero),
        // xorps xmm1, xmm2
        (&[0x0f, 0x57, 0xca], 1, Passed::Other),
        // movss xmm1, [rcx]; shufps xmm1, xmm1, 0
        (
            &[0xf3, 0x0f, 0x10, 0x09, 0x0f, 0xc6, 0xc9, 0x00],
            1,
            Passed::Other,
        ),
        // vmovss xmm3, [rcx]; vmulss xmm1, xmm3, xmm2
        (
            &[0xc5, 0xfa, 0x10, 0x19, 0xc5, 0xe2, 0x59, 0xca],
            1,
            Passed::Single,
        ),
        // vmulss xmm1, xmm2, xmm3
        (&[0xc5, 0xea, 0x59, 0xcb], 1, Passed::LowSingle),
    ] {
        assert_eq!(run(bytes)[register], expected, "{bytes:02x?}");
    }
}

#[test]
fn two_paths_keep_only_what_both_hold() {
    use Passed::*;
    for (one, other, joined) in [
        (Single, Single, Single),
        (Single, Zero, Single),
        (Single, LowSingle, LowSingle),
        (Single, Double, Other),
        (Single, Loaded, Other),
        (Zero, Received(1), Other),
        (Received(1), Received(2), Other),
        (Result(0x1000), Result(0x2000), Other),
    ] {
        assert_eq!(one.joined(other), joined, "{one:?} {other:?}");
        assert_eq!(other.joined(one), joined, "{one:?} {other:?}");
    }
}
