//! SSE2 packed conversions (IR schema 48) against the host processor.
//!
//! Unlike the rest of the emulator tests, the expected values here are not
//! worked out by hand: each instruction's bytes run on the CPU this test
//! runs on, and the emulator lifts and evaluates the same bytes. The two
//! 128-bit results must be equal for every input, in the register form and
//! in the memory form. The destination register holds all ones before the
//! instruction, so a lane the model failed to write shows.
//!
//! The comparison covers the default MXCSR (round to nearest even, all
//! exceptions masked), which is the only state the emulator models.

use std::arch::asm;

use super::*;

const TEXT: u64 = 0x1_4000_1000;

/// `movdqu xmm0, [rcx]`; `movdqu xmm1, [rdx]`; the conversion
/// `xmm1 <- xmm0`; `movdqu [rdx], xmm1`; `ret`.
fn register_form(conversion: &[u8]) -> Vec<u8> {
    let mut code = vec![0xf3, 0x0f, 0x6f, 0x01, 0xf3, 0x0f, 0x6f, 0x0a];
    code.extend_from_slice(conversion);
    code.extend_from_slice(&[0xf3, 0x0f, 0x7f, 0x0a, 0xc3]);
    code
}

/// `movdqu xmm1, [rdx]`; the conversion `xmm1 <- [rcx]`;
/// `movdqu [rdx], xmm1`; `ret`.
fn memory_form(conversion: &[u8]) -> Vec<u8> {
    let mut code = vec![0xf3, 0x0f, 0x6f, 0x0a];
    code.extend_from_slice(conversion);
    code.extend_from_slice(&[0xf3, 0x0f, 0x7f, 0x0a, 0xc3]);
    code
}

fn hex(value: u128) -> String {
    value
        .to_le_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The 16 bytes the emulated routine leaves in its second argument.
fn emulated(fixture: &Fixture, input: u128) -> u128 {
    emulated_over(fixture, input, u128::MAX)
}

/// As `emulated`, with `destination` in the second argument: the
/// destination register's value before the instruction.
fn emulated_over(fixture: &Fixture, input: u128, destination: u128) -> u128 {
    let arguments = [
        format!("hex:{}", hex(input)),
        format!("hex:{}", hex(destination)),
    ];
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (status, body) = go(fixture, &request(TEXT, &arguments));
    assert_eq!(status, "complete", "{body:?}");
    assert_eq!(reason(&body), "returned", "{body:?}");
    let ranges = body["memory_written"]["ranges"].as_array().unwrap();
    let row = ranges
        .iter()
        .find(|row| row["region"] == "buffer arg:2")
        .unwrap_or_else(|| panic!("no write to the output buffer: {body:?}"));
    assert_eq!(row["length"], 16, "{body:?}");
    let text = row["bytes"].as_str().unwrap();
    let mut bytes = [0_u8; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).unwrap();
    }
    u128::from_le_bytes(bytes)
}

/// One conversion: its register form `xmm1 <- xmm0` and its memory form
/// `xmm1 <- [rcx]`, each as the bytes the emulator lifts and as a routine
/// that executes the same bytes on the host.
struct Conversion {
    name: &'static str,
    register_bytes: &'static [u8],
    memory_bytes: &'static [u8],
    register_native: fn(u128) -> u128,
    memory_native: fn(u128) -> u128,
}

macro_rules! conversion {
    ($name:literal, [$($register:literal),+], [$($memory:literal),+]) => {{
        fn register_native(input: u128) -> u128 {
            let input = input.to_le_bytes();
            let mut output = [0_u8; 16];
            // SAFETY: SSE2 is part of the x86-64 baseline. The block reads
            // 16 bytes of `input`, writes 16 bytes of `output`, and
            // declares the two vector registers it changes.
            unsafe {
                asm!(
                    "movdqu xmm0, xmmword ptr [{input}]",
                    "pcmpeqd xmm1, xmm1",
                    concat!(".byte ", stringify!($($register),+)),
                    "movdqu xmmword ptr [{output}], xmm1",
                    input = in(reg) input.as_ptr(),
                    output = in(reg) output.as_mut_ptr(),
                    out("xmm0") _,
                    out("xmm1") _,
                    options(nostack),
                );
            }
            u128::from_le_bytes(output)
        }
        fn memory_native(input: u128) -> u128 {
            let input = input.to_le_bytes();
            let mut output = [0_u8; 16];
            // SAFETY: as above; the instruction reads at most the 16
            // bytes RCX points to.
            unsafe {
                asm!(
                    "pcmpeqd xmm1, xmm1",
                    concat!(".byte ", stringify!($($memory),+)),
                    "movdqu xmmword ptr [{output}], xmm1",
                    in("rcx") input.as_ptr(),
                    output = in(reg) output.as_mut_ptr(),
                    out("xmm1") _,
                    options(nostack),
                );
            }
            u128::from_le_bytes(output)
        }
        Conversion {
            name: $name,
            register_bytes: &[$($register),+],
            memory_bytes: &[$($memory),+],
            register_native,
            memory_native,
        }
    }};
}

fn conversions() -> Vec<Conversion> {
    vec![
        conversion!(
            "cvtdq2pd",
            [0xf3, 0x0f, 0xe6, 0xc8],
            [0xf3, 0x0f, 0xe6, 0x09]
        ),
        conversion!("cvtdq2ps", [0x0f, 0x5b, 0xc8], [0x0f, 0x5b, 0x09]),
        conversion!("cvtps2pd", [0x0f, 0x5a, 0xc8], [0x0f, 0x5a, 0x09]),
        conversion!(
            "cvtpd2ps",
            [0x66, 0x0f, 0x5a, 0xc8],
            [0x66, 0x0f, 0x5a, 0x09]
        ),
        conversion!(
            "cvtps2dq",
            [0x66, 0x0f, 0x5b, 0xc8],
            [0x66, 0x0f, 0x5b, 0x09]
        ),
        conversion!(
            "cvtpd2dq",
            [0xf2, 0x0f, 0xe6, 0xc8],
            [0xf2, 0x0f, 0xe6, 0x09]
        ),
        conversion!(
            "cvttps2dq",
            [0xf3, 0x0f, 0x5b, 0xc8],
            [0xf3, 0x0f, 0x5b, 0x09]
        ),
        conversion!(
            "cvttpd2dq",
            [0x66, 0x0f, 0xe6, 0xc8],
            [0x66, 0x0f, 0xe6, 0x09]
        ),
    ]
}

/// Doubleword lanes: signed integers at the limits and at the precision
/// edge of single precision, and single-precision values at the rounding
/// ties, the doubleword range limits, the subnormals, the infinities and
/// quiet, signaling and negative NaNs.
fn doublewords() -> Vec<u32> {
    let mut lanes: Vec<u32> = [
        0_i32,
        1,
        -1,
        i32::MIN,
        i32::MAX,
        i32::MIN + 1,
        16_777_216,
        16_777_217,
        16_777_219,
        -16_777_217,
        0x7fff_ffc0,
        0x7fff_ffbf,
        123_456_789,
        -987_654_321,
    ]
    .iter()
    .map(|value| *value as u32)
    .collect();
    lanes.extend(
        [
            0.0_f32,
            -0.0,
            0.5,
            -0.5,
            1.5,
            2.5,
            -2.5,
            0.499_999_97,
            1.0e-10,
            2_147_483_520.0,
            2_147_483_648.0,
            -2_147_483_648.0,
            -2_147_483_904.0,
            4_294_967_296.0,
            1.0e10,
            -1.0e10,
            f32::MAX,
            f32::MIN,
            f32::MIN_POSITIVE,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ]
        .iter()
        .map(|value| value.to_bits()),
    );
    lanes.extend([
        0x0000_0001, // smallest subnormal
        0x807f_ffff, // largest negative subnormal
        0x7fc0_0000, // quiet NaN
        0x7fa1_2345, // signaling NaN with a payload
        0xffc0_0001, // negative quiet NaN with a payload
        0xff80_0001, // negative signaling NaN
        0x7fff_ffff, // quiet NaN, full payload
    ]);
    lanes
}

/// Quadword lanes: double-precision values at the doubleword range limits
/// and rounding ties, at the single-precision rounding ties, overflow and
/// underflow, and NaNs whose payload does and does not fit a single.
fn quadwords() -> Vec<u64> {
    let mut lanes: Vec<u64> = [
        0.0_f64,
        -0.0,
        0.5,
        -0.5,
        1.5,
        2.5,
        -2.5,
        0.499_999_999_999_999_94,
        2_147_483_647.0,
        2_147_483_647.4,
        2_147_483_647.5,
        2_147_483_648.0,
        -2_147_483_648.0,
        -2_147_483_648.5,
        -2_147_483_648.9,
        -2_147_483_649.0,
        4_294_967_296.5,
        1.0e300,
        -1.0e300,
        1.0e-300,
        1.0e-320,
        f64::MAX,
        f64::MIN_POSITIVE,
        f64::INFINITY,
        f64::NEG_INFINITY,
        // Halfway between two singles (ties to even), and just above it.
        1.0 + 1.0 / 16_777_216.0,
        1.0 + 1.0 / 16_777_216.0 + 1.0 / 1_125_899_906_842_624.0,
        1.0 + 3.0 / 16_777_216.0,
        // Just below and at the value that rounds to single infinity.
        3.402_823_567_797_336_5e38,
        3.402_823_567_797_336_6e38,
        // The single subnormal range.
        1.0e-40,
        7.0e-46,
        1.401_298_464_324_817e-45,
        16_777_217.0,
    ]
    .iter()
    .map(|value| value.to_bits())
    .collect();
    lanes.extend([
        0x0000_0000_0000_0001, // smallest subnormal
        0x7ff8_0000_0000_0000, // quiet NaN
        0x7ff4_0000_1234_5678, // signaling NaN, payload beyond a single
        0xfff0_0000_0000_0001, // negative signaling NaN, low payload only
        0xfff8_1234_5678_9abc, // negative quiet NaN with a payload
        0x7fff_ffff_ffff_ffff, // quiet NaN, full payload
    ]);
    lanes
}

/// Every lane value in every lane position: four doublewords or two
/// quadwords per input, rotating through the list.
fn inputs() -> Vec<u128> {
    let doublewords = doublewords();
    let quadwords = quadwords();
    let mut inputs = Vec::new();
    for start in 0..doublewords.len() {
        let lane = |offset: usize| u128::from(doublewords[(start + offset) % doublewords.len()]);
        inputs.push(lane(0) | (lane(1) << 32) | (lane(5) << 64) | (lane(11) << 96));
    }
    for start in 0..quadwords.len() {
        let lane = |offset: usize| u128::from(quadwords[(start + offset) % quadwords.len()]);
        inputs.push(lane(0) | (lane(7) << 64));
        inputs.push(lane(7) | (lane(0) << 64));
    }
    inputs
}

#[test]
fn packed_conversions_match_the_host_processor() {
    let inputs = inputs();
    let mut compared = 0;
    for conversion in conversions() {
        let register = open(
            &format!("emu-native-{}-register", conversion.name),
            &pe(&register_form(conversion.register_bytes)),
        );
        let memory = open(
            &format!("emu-native-{}-memory", conversion.name),
            &pe(&memory_form(conversion.memory_bytes)),
        );
        for &input in &inputs {
            let expected = (conversion.register_native)(input);
            assert_eq!(
                (conversion.memory_native)(input),
                expected,
                "{}: the host's two forms differ for {input:#034x}",
                conversion.name
            );
            for (form, fixture) in [("register", &register), ("memory", &memory)] {
                let actual = emulated(fixture, input);
                assert_eq!(
                    actual, expected,
                    "{} ({form} form) of {input:#034x}: emulator {actual:#034x}, host {expected:#034x}",
                    conversion.name
                );
                compared += 1;
            }
        }
    }
    // Eight instructions, two forms, every input.
    assert_eq!(compared, 8 * 2 * inputs.len());
    assert!(inputs.len() >= 100);
}

#[test]
fn the_host_executes_the_instruction_the_bytes_decode_to() {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic};
    let expected = [
        Mnemonic::Cvtdq2pd,
        Mnemonic::Cvtdq2ps,
        Mnemonic::Cvtps2pd,
        Mnemonic::Cvtpd2ps,
        Mnemonic::Cvtps2dq,
        Mnemonic::Cvtpd2dq,
        Mnemonic::Cvttps2dq,
        Mnemonic::Cvttpd2dq,
    ];
    for (conversion, mnemonic) in conversions().iter().zip(expected) {
        for bytes in [conversion.register_bytes, conversion.memory_bytes] {
            let instruction = Decoder::with_ip(64, bytes, TEXT, DecoderOptions::NONE).decode();
            assert_eq!(instruction.len(), bytes.len(), "{}", conversion.name);
            assert_eq!(instruction.mnemonic(), mnemonic, "{}", conversion.name);
            assert_eq!(
                format!("{mnemonic:?}").to_ascii_lowercase(),
                conversion.name
            );
        }
    }
    // A hand-checked anchor, independent of the emulator: 1 and -2 as
    // doublewords are 1.0 and -2.0 as doubles.
    let all = conversions();
    let input = 1_u128 | (u128::from(-2_i32 as u32) << 32) | (0xdead_beef_u128 << 64);
    assert_eq!(
        (all[0].register_native)(input),
        u128::from(1.0_f64.to_bits()) | (u128::from((-2.0_f64).to_bits()) << 64)
    );
}

/// One packed arithmetic operation, compare mask or lane duplication of IR
/// schema 61: its register form `xmm1 <- op(xmm1, xmm0)` and memory form
/// `xmm1 <- op(xmm1, [rcx])`, as bytes and as host routines of the source
/// operand and the destination's earlier value.
struct Arithmetic {
    name: &'static str,
    register_bytes: &'static [u8],
    memory_bytes: &'static [u8],
    register_native: fn(u128, u128) -> u128,
    memory_native: fn(u128, u128) -> u128,
}

macro_rules! arithmetic {
    ($name:expr, [$($register:literal),+], [$($memory:literal),+]) => {{
        fn register_native(input: u128, destination: u128) -> u128 {
            let input = input.to_le_bytes();
            let mut output = destination.to_le_bytes();
            // SAFETY: SSE3 is checked by the caller. The block reads 16
            // bytes of `input` and of `output`, writes 16 bytes of
            // `output`, and declares the two vector registers it changes.
            unsafe {
                asm!(
                    "movdqu xmm0, xmmword ptr [{input}]",
                    "movdqu xmm1, xmmword ptr [{output}]",
                    concat!(".byte ", stringify!($($register),+)),
                    "movdqu xmmword ptr [{output}], xmm1",
                    input = in(reg) input.as_ptr(),
                    output = in(reg) output.as_mut_ptr(),
                    out("xmm0") _,
                    out("xmm1") _,
                    options(nostack),
                );
            }
            u128::from_le_bytes(output)
        }
        fn memory_native(input: u128, destination: u128) -> u128 {
            let input = input.to_le_bytes();
            let mut output = destination.to_le_bytes();
            // SAFETY: as above; the instruction reads at most the 16
            // bytes RCX points to.
            unsafe {
                asm!(
                    "movdqu xmm1, xmmword ptr [{output}]",
                    concat!(".byte ", stringify!($($memory),+)),
                    "movdqu xmmword ptr [{output}], xmm1",
                    in("rcx") input.as_ptr(),
                    output = in(reg) output.as_mut_ptr(),
                    out("xmm1") _,
                    options(nostack),
                );
            }
            u128::from_le_bytes(output)
        }
        Arithmetic {
            name: $name,
            register_bytes: &[$($register),+],
            memory_bytes: &[$($memory),+],
            register_native,
            memory_native,
        }
    }};
}

/// The eight predicates of a compare instruction: `$prefix 0F C2 /r ib`.
macro_rules! compares {
    ($name:literal, $($prefix:literal)?) => {
        [
            arithmetic!(concat!($name, "/0"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 0], [$($prefix,)? 0x0f, 0xc2, 0x09, 0]),
            arithmetic!(concat!($name, "/1"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 1], [$($prefix,)? 0x0f, 0xc2, 0x09, 1]),
            arithmetic!(concat!($name, "/2"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 2], [$($prefix,)? 0x0f, 0xc2, 0x09, 2]),
            arithmetic!(concat!($name, "/3"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 3], [$($prefix,)? 0x0f, 0xc2, 0x09, 3]),
            arithmetic!(concat!($name, "/4"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 4], [$($prefix,)? 0x0f, 0xc2, 0x09, 4]),
            arithmetic!(concat!($name, "/5"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 5], [$($prefix,)? 0x0f, 0xc2, 0x09, 5]),
            arithmetic!(concat!($name, "/6"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 6], [$($prefix,)? 0x0f, 0xc2, 0x09, 6]),
            arithmetic!(concat!($name, "/7"), [$($prefix,)? 0x0f, 0xc2, 0xc8, 7], [$($prefix,)? 0x0f, 0xc2, 0x09, 7]),
        ]
    };
}

fn arithmetic() -> Vec<Arithmetic> {
    let mut all = vec![
        arithmetic!("addps", [0x0f, 0x58, 0xc8], [0x0f, 0x58, 0x09]),
        arithmetic!("addpd", [0x66, 0x0f, 0x58, 0xc8], [0x66, 0x0f, 0x58, 0x09]),
        arithmetic!("mulps", [0x0f, 0x59, 0xc8], [0x0f, 0x59, 0x09]),
        arithmetic!("mulpd", [0x66, 0x0f, 0x59, 0xc8], [0x66, 0x0f, 0x59, 0x09]),
        arithmetic!("subps", [0x0f, 0x5c, 0xc8], [0x0f, 0x5c, 0x09]),
        arithmetic!("subpd", [0x66, 0x0f, 0x5c, 0xc8], [0x66, 0x0f, 0x5c, 0x09]),
        arithmetic!("minps", [0x0f, 0x5d, 0xc8], [0x0f, 0x5d, 0x09]),
        arithmetic!("minpd", [0x66, 0x0f, 0x5d, 0xc8], [0x66, 0x0f, 0x5d, 0x09]),
        arithmetic!("divps", [0x0f, 0x5e, 0xc8], [0x0f, 0x5e, 0x09]),
        arithmetic!("divpd", [0x66, 0x0f, 0x5e, 0xc8], [0x66, 0x0f, 0x5e, 0x09]),
        arithmetic!("maxps", [0x0f, 0x5f, 0xc8], [0x0f, 0x5f, 0x09]),
        arithmetic!("maxpd", [0x66, 0x0f, 0x5f, 0xc8], [0x66, 0x0f, 0x5f, 0x09]),
        arithmetic!("sqrtps", [0x0f, 0x51, 0xc8], [0x0f, 0x51, 0x09]),
        arithmetic!("sqrtpd", [0x66, 0x0f, 0x51, 0xc8], [0x66, 0x0f, 0x51, 0x09]),
        arithmetic!(
            "addsubps",
            [0xf2, 0x0f, 0xd0, 0xc8],
            [0xf2, 0x0f, 0xd0, 0x09]
        ),
        arithmetic!(
            "addsubpd",
            [0x66, 0x0f, 0xd0, 0xc8],
            [0x66, 0x0f, 0xd0, 0x09]
        ),
        arithmetic!("haddps", [0xf2, 0x0f, 0x7c, 0xc8], [0xf2, 0x0f, 0x7c, 0x09]),
        arithmetic!("haddpd", [0x66, 0x0f, 0x7c, 0xc8], [0x66, 0x0f, 0x7c, 0x09]),
        arithmetic!("hsubps", [0xf2, 0x0f, 0x7d, 0xc8], [0xf2, 0x0f, 0x7d, 0x09]),
        arithmetic!("hsubpd", [0x66, 0x0f, 0x7d, 0xc8], [0x66, 0x0f, 0x7d, 0x09]),
        arithmetic!(
            "movsldup",
            [0xf3, 0x0f, 0x12, 0xc8],
            [0xf3, 0x0f, 0x12, 0x09]
        ),
        arithmetic!(
            "movshdup",
            [0xf3, 0x0f, 0x16, 0xc8],
            [0xf3, 0x0f, 0x16, 0x09]
        ),
        arithmetic!(
            "movddup",
            [0xf2, 0x0f, 0x12, 0xc8],
            [0xf2, 0x0f, 0x12, 0x09]
        ),
    ];
    all.extend(compares!("cmpps",));
    all.extend(compares!("cmppd", 0x66));
    all.extend(compares!("cmpss", 0xf3));
    all.extend(compares!("cmpsd", 0xf2));
    all
}

#[test]
fn packed_arithmetic_matches_the_host_processor() {
    if !std::arch::is_x86_feature_detected!("sse3") {
        return;
    }
    let inputs = inputs();
    let mut compared = 0;
    for operation in arithmetic() {
        let label = operation.name.replace('/', "-");
        let register = open(
            &format!("emu-native-{label}-register"),
            &pe(&register_form(operation.register_bytes)),
        );
        let memory = open(
            &format!("emu-native-{label}-memory"),
            &pe(&memory_form(operation.memory_bytes)),
        );
        // Each input against two others, so that every pair of lane
        // values meets in some lane, NaNs and zeros on either side.
        for (index, &input) in inputs.iter().enumerate() {
            for step in [3, 17] {
                let destination = inputs[(index + step) % inputs.len()];
                let expected = (operation.register_native)(input, destination);
                assert_eq!(
                    (operation.memory_native)(input, destination),
                    expected,
                    "{}: the host's two forms differ for {input:#034x}",
                    operation.name
                );
                for (form, fixture) in [("register", &register), ("memory", &memory)] {
                    let actual = emulated_over(fixture, input, destination);
                    assert_eq!(
                        actual, expected,
                        "{} ({form} form) of {input:#034x} into {destination:#034x}: emulator \
                         {actual:#034x}, host {expected:#034x}",
                        operation.name
                    );
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, (23 + 32) * 2 * 2 * inputs.len());
}

#[test]
fn the_host_executes_the_arithmetic_the_bytes_decode_to() {
    use iced_x86::{Decoder, DecoderOptions};
    for operation in arithmetic() {
        let name = operation.name.split('/').next().unwrap();
        for bytes in [operation.register_bytes, operation.memory_bytes] {
            let instruction = Decoder::with_ip(64, bytes, TEXT, DecoderOptions::NONE).decode();
            assert_eq!(instruction.len(), bytes.len(), "{}", operation.name);
            assert_eq!(
                format!("{:?}", instruction.mnemonic()).to_ascii_lowercase(),
                name,
                "{}",
                operation.name
            );
        }
    }
    // A hand-checked anchor: addps of 1.0 and 2.0 in every lane is 3.0.
    let all = arithmetic();
    let splat = |value: f32| {
        (0..4).fold(0_u128, |acc, lane| {
            acc | (u128::from(value.to_bits()) << (32 * lane))
        })
    };
    assert_eq!((all[0].register_native)(splat(1.0), splat(2.0)), splat(3.0));
}

#[test]
fn approximations_stop_the_emulator() {
    // rcpps, rsqrtps, rcpss, rsqrtss: the processor chooses the bits.
    for bytes in [
        &[0x0f, 0x53, 0xc8][..],
        &[0x0f, 0x52, 0xc8],
        &[0xf3, 0x0f, 0x53, 0xc8],
        &[0xf3, 0x0f, 0x52, 0xc8],
    ] {
        let fixture = open(
            &format!("emu-native-approx-{:02x}", bytes[bytes.len() - 2]),
            &pe(&register_form(bytes)),
        );
        let arguments = [
            format!("hex:{}", hex(1.0_f32.to_bits().into())),
            format!("hex:{}", hex(0)),
        ];
        let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let (_, body) = go(&fixture, &request(TEXT, &arguments));
        assert_ne!(reason(&body), "returned", "{bytes:02x?}: {body:?}");
    }
}

/// The SSE2 packed integer instructions of IR schema 62 in register and
/// memory form (`66 0F xx /r`).
fn packed_integer() -> Vec<Arithmetic> {
    vec![
        arithmetic!(
            "pcmpeqb",
            [0x66, 0x0f, 0x74, 0xc8],
            [0x66, 0x0f, 0x74, 0x09]
        ),
        arithmetic!(
            "pcmpeqw",
            [0x66, 0x0f, 0x75, 0xc8],
            [0x66, 0x0f, 0x75, 0x09]
        ),
        arithmetic!(
            "pcmpeqd",
            [0x66, 0x0f, 0x76, 0xc8],
            [0x66, 0x0f, 0x76, 0x09]
        ),
        arithmetic!(
            "pcmpgtb",
            [0x66, 0x0f, 0x64, 0xc8],
            [0x66, 0x0f, 0x64, 0x09]
        ),
        arithmetic!(
            "pcmpgtw",
            [0x66, 0x0f, 0x65, 0xc8],
            [0x66, 0x0f, 0x65, 0x09]
        ),
        arithmetic!(
            "pcmpgtd",
            [0x66, 0x0f, 0x66, 0xc8],
            [0x66, 0x0f, 0x66, 0x09]
        ),
        arithmetic!(
            "packsswb",
            [0x66, 0x0f, 0x63, 0xc8],
            [0x66, 0x0f, 0x63, 0x09]
        ),
        arithmetic!(
            "packssdw",
            [0x66, 0x0f, 0x6b, 0xc8],
            [0x66, 0x0f, 0x6b, 0x09]
        ),
        arithmetic!(
            "packuswb",
            [0x66, 0x0f, 0x67, 0xc8],
            [0x66, 0x0f, 0x67, 0x09]
        ),
        arithmetic!("paddsb", [0x66, 0x0f, 0xec, 0xc8], [0x66, 0x0f, 0xec, 0x09]),
        arithmetic!("paddsw", [0x66, 0x0f, 0xed, 0xc8], [0x66, 0x0f, 0xed, 0x09]),
        arithmetic!("psubsb", [0x66, 0x0f, 0xe8, 0xc8], [0x66, 0x0f, 0xe8, 0x09]),
        arithmetic!("psubsw", [0x66, 0x0f, 0xe9, 0xc8], [0x66, 0x0f, 0xe9, 0x09]),
        arithmetic!(
            "paddusb",
            [0x66, 0x0f, 0xdc, 0xc8],
            [0x66, 0x0f, 0xdc, 0x09]
        ),
        arithmetic!(
            "paddusw",
            [0x66, 0x0f, 0xdd, 0xc8],
            [0x66, 0x0f, 0xdd, 0x09]
        ),
        arithmetic!(
            "psubusb",
            [0x66, 0x0f, 0xd8, 0xc8],
            [0x66, 0x0f, 0xd8, 0x09]
        ),
        arithmetic!(
            "psubusw",
            [0x66, 0x0f, 0xd9, 0xc8],
            [0x66, 0x0f, 0xd9, 0x09]
        ),
        arithmetic!("pminsw", [0x66, 0x0f, 0xea, 0xc8], [0x66, 0x0f, 0xea, 0x09]),
        arithmetic!("pmaxsw", [0x66, 0x0f, 0xee, 0xc8], [0x66, 0x0f, 0xee, 0x09]),
        arithmetic!("pminub", [0x66, 0x0f, 0xda, 0xc8], [0x66, 0x0f, 0xda, 0x09]),
        arithmetic!("pmaxub", [0x66, 0x0f, 0xde, 0xc8], [0x66, 0x0f, 0xde, 0x09]),
        arithmetic!("pavgb", [0x66, 0x0f, 0xe0, 0xc8], [0x66, 0x0f, 0xe0, 0x09]),
        arithmetic!("pavgw", [0x66, 0x0f, 0xe3, 0xc8], [0x66, 0x0f, 0xe3, 0x09]),
        arithmetic!("pmulhw", [0x66, 0x0f, 0xe5, 0xc8], [0x66, 0x0f, 0xe5, 0x09]),
        arithmetic!(
            "pmulhuw",
            [0x66, 0x0f, 0xe4, 0xc8],
            [0x66, 0x0f, 0xe4, 0x09]
        ),
        arithmetic!(
            "pmuludq",
            [0x66, 0x0f, 0xf4, 0xc8],
            [0x66, 0x0f, 0xf4, 0x09]
        ),
        arithmetic!(
            "pmaddwd",
            [0x66, 0x0f, 0xf5, 0xc8],
            [0x66, 0x0f, 0xf5, 0x09]
        ),
        arithmetic!("psadbw", [0x66, 0x0f, 0xf6, 0xc8], [0x66, 0x0f, 0xf6, 0x09]),
    ]
}

/// Integer vectors: the lane boundaries of every width (zero, one, the
/// signed limits, all ones) repeated in every lane, and xorshift values.
fn integer_inputs() -> Vec<u128> {
    let repeat = |pattern: u128, bits: u32| {
        (0..128 / bits).fold(0_u128, |acc, lane| acc | (pattern << (lane * bits)))
    };
    let mut inputs = Vec::new();
    for (bits, patterns) in [
        (8, &[0x00, 0x01, 0x7f, 0x80, 0xfe, 0xff][..]),
        (16, &[0x0001, 0x7fff, 0x8000, 0x00ff, 0xff00, 0xffff]),
        (32, &[0x7fff_ffff, 0x8000_0000, 0x0000_8000, 0xffff_7fff]),
    ] {
        for &pattern in patterns {
            inputs.push(repeat(pattern, bits));
        }
    }
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..24 {
        inputs.push(u128::from(next()) | (u128::from(next()) << 64));
    }
    inputs
}

#[test]
fn packed_integer_operations_match_the_host_processor() {
    let inputs = integer_inputs();
    let mut compared = 0;
    for operation in packed_integer() {
        let register = open(
            &format!("emu-native-{}-register", operation.name),
            &pe(&register_form(operation.register_bytes)),
        );
        let memory = open(
            &format!("emu-native-{}-memory", operation.name),
            &pe(&memory_form(operation.memory_bytes)),
        );
        for (index, &input) in inputs.iter().enumerate() {
            for step in [1, 7, 19] {
                let destination = inputs[(index + step) % inputs.len()];
                let expected = (operation.register_native)(input, destination);
                assert_eq!(
                    (operation.memory_native)(input, destination),
                    expected,
                    "{}: the host's two forms differ for {input:#034x}",
                    operation.name
                );
                for (form, fixture) in [("register", &register), ("memory", &memory)] {
                    let actual = emulated_over(fixture, input, destination);
                    assert_eq!(
                        actual, expected,
                        "{} ({form} form) of {input:#034x} into {destination:#034x}: emulator \
                         {actual:#034x}, host {expected:#034x}",
                        operation.name
                    );
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 28 * 3 * 2 * inputs.len());
}

#[test]
fn the_host_executes_the_integer_operation_the_bytes_decode_to() {
    use iced_x86::{Decoder, DecoderOptions};
    for operation in packed_integer() {
        for bytes in [operation.register_bytes, operation.memory_bytes] {
            let instruction = Decoder::with_ip(64, bytes, TEXT, DecoderOptions::NONE).decode();
            assert_eq!(instruction.len(), bytes.len(), "{}", operation.name);
            assert_eq!(
                format!("{:?}", instruction.mnemonic()).to_ascii_lowercase(),
                operation.name
            );
        }
    }
    // Hand-checked anchors: packuswb clamps 0x0100 to 0xff and -1 to 0;
    // psadbw of 3 and 1 in every byte is 16 in each half.
    let all = packed_integer();
    let words = |value: u128| (0..8).fold(0_u128, |acc, lane| acc | (value << (16 * lane)));
    let bytes = |value: u128| (0..16).fold(0_u128, |acc, lane| acc | (value << (8 * lane)));
    let pack = all.iter().find(|op| op.name == "packuswb").unwrap();
    assert_eq!(
        (pack.register_native)(words(0xffff), words(0x0100)),
        bytes(0xff) & u128::from(u64::MAX)
    );
    let sad = all.iter().find(|op| op.name == "psadbw").unwrap();
    assert_eq!((sad.register_native)(bytes(1), bytes(3)), 16 | (16 << 64));
}

/// VEX.128 forms and FMA3 fused multiply-adds of IR schema 63. The register
/// form is `xmm1 <- op(xmm0, xmm1)` (the first source differs from the
/// destination, and the second is the destination itself); the memory
/// form `xmm1 <- op(xmm1, [rcx])`. The immediate shifts shift `xmm0`, then
/// `xmm1` in place, VMOVSD and VMOVSS load in their memory form, and
/// VMOVHLPS's memory slot is VMOVLPD.
fn vex() -> Vec<Arithmetic> {
    vec![
        arithmetic!("vaddsd", [0xc5, 0xfb, 0x58, 0xc9], [0xc5, 0xf3, 0x58, 0x09]),
        arithmetic!("vsubsd", [0xc5, 0xfb, 0x5c, 0xc9], [0xc5, 0xf3, 0x5c, 0x09]),
        arithmetic!("vmulsd", [0xc5, 0xfb, 0x59, 0xc9], [0xc5, 0xf3, 0x59, 0x09]),
        arithmetic!("vdivsd", [0xc5, 0xfb, 0x5e, 0xc9], [0xc5, 0xf3, 0x5e, 0x09]),
        arithmetic!("vminsd", [0xc5, 0xfb, 0x5d, 0xc9], [0xc5, 0xf3, 0x5d, 0x09]),
        arithmetic!("vmaxsd", [0xc5, 0xfb, 0x5f, 0xc9], [0xc5, 0xf3, 0x5f, 0x09]),
        arithmetic!(
            "vsqrtsd",
            [0xc5, 0xfb, 0x51, 0xc9],
            [0xc5, 0xf3, 0x51, 0x09]
        ),
        arithmetic!("vaddss", [0xc5, 0xfa, 0x58, 0xc9], [0xc5, 0xf2, 0x58, 0x09]),
        arithmetic!("vsubss", [0xc5, 0xfa, 0x5c, 0xc9], [0xc5, 0xf2, 0x5c, 0x09]),
        arithmetic!("vmulss", [0xc5, 0xfa, 0x59, 0xc9], [0xc5, 0xf2, 0x59, 0x09]),
        arithmetic!("vdivss", [0xc5, 0xfa, 0x5e, 0xc9], [0xc5, 0xf2, 0x5e, 0x09]),
        arithmetic!(
            "vsqrtss",
            [0xc5, 0xfa, 0x51, 0xc9],
            [0xc5, 0xf2, 0x51, 0x09]
        ),
        arithmetic!(
            "vcvtss2sd",
            [0xc5, 0xfa, 0x5a, 0xc9],
            [0xc5, 0xf2, 0x5a, 0x09]
        ),
        arithmetic!(
            "vcvtsd2ss",
            [0xc5, 0xfb, 0x5a, 0xc9],
            [0xc5, 0xf3, 0x5a, 0x09]
        ),
        arithmetic!("vaddpd", [0xc5, 0xf9, 0x58, 0xc9], [0xc5, 0xf1, 0x58, 0x09]),
        arithmetic!("vsubps", [0xc5, 0xf8, 0x5c, 0xc9], [0xc5, 0xf0, 0x5c, 0x09]),
        arithmetic!("vmulpd", [0xc5, 0xf9, 0x59, 0xc9], [0xc5, 0xf1, 0x59, 0x09]),
        arithmetic!("vdivps", [0xc5, 0xf8, 0x5e, 0xc9], [0xc5, 0xf0, 0x5e, 0x09]),
        arithmetic!("vminpd", [0xc5, 0xf9, 0x5d, 0xc9], [0xc5, 0xf1, 0x5d, 0x09]),
        arithmetic!("vmaxps", [0xc5, 0xf8, 0x5f, 0xc9], [0xc5, 0xf0, 0x5f, 0x09]),
        arithmetic!("vandpd", [0xc5, 0xf9, 0x54, 0xc9], [0xc5, 0xf1, 0x54, 0x09]),
        arithmetic!(
            "vandnpd",
            [0xc5, 0xf9, 0x55, 0xc9],
            [0xc5, 0xf1, 0x55, 0x09]
        ),
        arithmetic!("vorps", [0xc5, 0xf8, 0x56, 0xc9], [0xc5, 0xf0, 0x56, 0x09]),
        arithmetic!("vxorpd", [0xc5, 0xf9, 0x57, 0xc9], [0xc5, 0xf1, 0x57, 0x09]),
        arithmetic!("vpaddq", [0xc5, 0xf9, 0xd4, 0xc9], [0xc5, 0xf1, 0xd4, 0x09]),
        arithmetic!("vpsubd", [0xc5, 0xf9, 0xfa, 0xc9], [0xc5, 0xf1, 0xfa, 0x09]),
        arithmetic!("vpand", [0xc5, 0xf9, 0xdb, 0xc9], [0xc5, 0xf1, 0xdb, 0x09]),
        arithmetic!("vpor", [0xc5, 0xf9, 0xeb, 0xc9], [0xc5, 0xf1, 0xeb, 0x09]),
        arithmetic!("vpxor", [0xc5, 0xf9, 0xef, 0xc9], [0xc5, 0xf1, 0xef, 0x09]),
        arithmetic!(
            "vpcmpeqd",
            [0xc5, 0xf9, 0x76, 0xc9],
            [0xc5, 0xf1, 0x76, 0x09]
        ),
        arithmetic!(
            "vpunpckldq",
            [0xc5, 0xf9, 0x62, 0xc9],
            [0xc5, 0xf1, 0x62, 0x09]
        ),
        arithmetic!(
            "vunpcklpd",
            [0xc5, 0xf9, 0x14, 0xc9],
            [0xc5, 0xf1, 0x14, 0x09]
        ),
        arithmetic!(
            "vunpckhps",
            [0xc5, 0xf8, 0x15, 0xc9],
            [0xc5, 0xf0, 0x15, 0x09]
        ),
        arithmetic!(
            "vpmuludq",
            [0xc5, 0xf9, 0xf4, 0xc9],
            [0xc5, 0xf1, 0xf4, 0x09]
        ),
        arithmetic!(
            "vpminsw",
            [0xc5, 0xf9, 0xea, 0xc9],
            [0xc5, 0xf1, 0xea, 0x09]
        ),
        arithmetic!(
            "vpackssdw",
            [0xc5, 0xf9, 0x6b, 0xc9],
            [0xc5, 0xf1, 0x6b, 0x09]
        ),
        arithmetic!(
            "vcmpltsd",
            [0xc5, 0xfb, 0xc2, 0xc9, 0x01],
            [0xc5, 0xf3, 0xc2, 0x09, 0x01]
        ),
        arithmetic!(
            "vcmpnlepd",
            [0xc5, 0xf9, 0xc2, 0xc9, 0x06],
            [0xc5, 0xf1, 0xc2, 0x09, 0x06]
        ),
        arithmetic!(
            "vaddsubps",
            [0xc5, 0xfb, 0xd0, 0xc9],
            [0xc5, 0xf3, 0xd0, 0x09]
        ),
        arithmetic!(
            "vhaddpd",
            [0xc5, 0xf9, 0x7c, 0xc9],
            [0xc5, 0xf1, 0x7c, 0x09]
        ),
        arithmetic!(
            "vfmadd132sd",
            [0xc4, 0xe2, 0xf9, 0x99, 0xc9],
            [0xc4, 0xe2, 0xf1, 0x99, 0x09]
        ),
        arithmetic!(
            "vfmadd213sd",
            [0xc4, 0xe2, 0xf9, 0xa9, 0xc9],
            [0xc4, 0xe2, 0xf1, 0xa9, 0x09]
        ),
        arithmetic!(
            "vfmadd231sd",
            [0xc4, 0xe2, 0xf9, 0xb9, 0xc9],
            [0xc4, 0xe2, 0xf1, 0xb9, 0x09]
        ),
        arithmetic!(
            "vfmsub213sd",
            [0xc4, 0xe2, 0xf9, 0xab, 0xc9],
            [0xc4, 0xe2, 0xf1, 0xab, 0x09]
        ),
        arithmetic!(
            "vfnmadd231sd",
            [0xc4, 0xe2, 0xf9, 0xbd, 0xc9],
            [0xc4, 0xe2, 0xf1, 0xbd, 0x09]
        ),
        arithmetic!(
            "vfnmsub132sd",
            [0xc4, 0xe2, 0xf9, 0x9f, 0xc9],
            [0xc4, 0xe2, 0xf1, 0x9f, 0x09]
        ),
        arithmetic!(
            "vfmadd213ss",
            [0xc4, 0xe2, 0x79, 0xa9, 0xc9],
            [0xc4, 0xe2, 0x71, 0xa9, 0x09]
        ),
        arithmetic!(
            "vfmsub231ss",
            [0xc4, 0xe2, 0x79, 0xbb, 0xc9],
            [0xc4, 0xe2, 0x71, 0xbb, 0x09]
        ),
        arithmetic!(
            "vfmadd231pd",
            [0xc4, 0xe2, 0xf9, 0xb8, 0xc9],
            [0xc4, 0xe2, 0xf1, 0xb8, 0x09]
        ),
        arithmetic!(
            "vfmsub213ps",
            [0xc4, 0xe2, 0x79, 0xaa, 0xc9],
            [0xc4, 0xe2, 0x71, 0xaa, 0x09]
        ),
        arithmetic!(
            "vfnmadd132pd",
            [0xc4, 0xe2, 0xf9, 0x9c, 0xc9],
            [0xc4, 0xe2, 0xf1, 0x9c, 0x09]
        ),
        arithmetic!(
            "vfnmsub231ps",
            [0xc4, 0xe2, 0x79, 0xbe, 0xc9],
            [0xc4, 0xe2, 0x71, 0xbe, 0x09]
        ),
        arithmetic!(
            "vshufps",
            [0xc5, 0xf8, 0xc6, 0xc9, 0x1b],
            [0xc5, 0xf0, 0xc6, 0x09, 0x1b]
        ),
        arithmetic!("vmovsd", [0xc5, 0xfb, 0x10, 0xc9], [0xc5, 0xfb, 0x10, 0x09]),
        arithmetic!("vmovss", [0xc5, 0xfa, 0x10, 0xc9], [0xc5, 0xfa, 0x10, 0x09]),
        arithmetic!(
            "vmovhlps",
            [0xc5, 0xf8, 0x12, 0xc9],
            [0xc5, 0xf1, 0x12, 0x09]
        ),
        arithmetic!(
            "vpsrlq",
            [0xc5, 0xf1, 0x73, 0xd0, 0x03],
            [0xc5, 0xf1, 0x73, 0xd1, 0x03]
        ),
        arithmetic!(
            "vpslld",
            [0xc5, 0xf1, 0x72, 0xf0, 0x05],
            [0xc5, 0xf1, 0x72, 0xf1, 0x05]
        ),
        arithmetic!(
            "vpshufd",
            [0xc5, 0xf9, 0x70, 0xc8, 0x4e],
            [0xc5, 0xf9, 0x70, 0x09, 0x4e]
        ),
        arithmetic!(
            "vcvtdq2pd",
            [0xc5, 0xfa, 0xe6, 0xc8],
            [0xc5, 0xfa, 0xe6, 0x09]
        ),
        arithmetic!(
            "vcvttpd2dq",
            [0xc5, 0xf9, 0xe6, 0xc8],
            [0xc5, 0xf9, 0xe6, 0x09]
        ),
    ]
}

/// The emulated result of `fixture` over `input` and `destination`, or
/// `None` when the emulator stops at an operation of a NaN, which it does
/// not model for a fused multiply-add.
fn emulated_or_nan_stop(fixture: &Fixture, input: u128, destination: u128) -> Option<u128> {
    let arguments = [
        format!("hex:{}", hex(input)),
        format!("hex:{}", hex(destination)),
    ];
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let (status, body) = go(fixture, &request(TEXT, &arguments));
    if status != "complete" && format!("{body:?}").contains("NaN") {
        return None;
    }
    Some(emulated_over(fixture, input, destination))
}

#[test]
fn vex_forms_match_the_host_processor() {
    if !std::arch::is_x86_feature_detected!("avx") || !std::arch::is_x86_feature_detected!("fma") {
        return;
    }
    let inputs = inputs();
    let mut compared = 0;
    let mut skipped = 0;
    for operation in vex() {
        let fused = operation.name.starts_with("vfm") || operation.name.starts_with("vfnm");
        let register = open(
            &format!("emu-native-{}-register", operation.name),
            &pe(&register_form(operation.register_bytes)),
        );
        let memory = open(
            &format!("emu-native-{}-memory", operation.name),
            &pe(&memory_form(operation.memory_bytes)),
        );
        for (index, &input) in inputs.iter().enumerate() {
            for step in [3, 17] {
                let destination = inputs[(index + step) % inputs.len()];
                for (form, fixture, native) in [
                    ("register", &register, operation.register_native),
                    ("memory", &memory, operation.memory_native),
                ] {
                    let expected = native(input, destination);
                    let actual = if fused {
                        match emulated_or_nan_stop(fixture, input, destination) {
                            Some(actual) => actual,
                            None => {
                                skipped += 1;
                                continue;
                            }
                        }
                    } else {
                        emulated_over(fixture, input, destination)
                    };
                    assert_eq!(
                        actual, expected,
                        "{} ({form} form) of {input:#034x} with {destination:#034x}: emulator \
                         {actual:#034x}, host {expected:#034x}",
                        operation.name
                    );
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared + skipped, 61 * 2 * 2 * inputs.len());
    // Most fused cases have no NaN operand and are compared.
    assert!(skipped < 11 * 2 * 2 * inputs.len() / 2, "{skipped} skipped");
}

#[test]
fn the_host_executes_the_vex_form_the_bytes_decode_to() {
    use iced_x86::{Decoder, DecoderOptions, EncodingKind};
    for operation in vex() {
        for bytes in [operation.register_bytes, operation.memory_bytes] {
            let instruction = Decoder::with_ip(64, bytes, TEXT, DecoderOptions::NONE).decode();
            assert_eq!(instruction.len(), bytes.len(), "{}", operation.name);
            assert_eq!(
                instruction.encoding(),
                EncodingKind::VEX,
                "{}",
                operation.name
            );
            let mnemonic = format!("{:?}", instruction.mnemonic()).to_ascii_lowercase();
            // VCMPLTSD and VCMPNLEPD are VCMPSD and VCMPPD with a predicate.
            let mut name = operation
                .name
                .replace("vcmplt", "vcmp")
                .replace("vcmpnle", "vcmp");
            // VMOVHLPS has no memory form; its memory slot is VMOVLPD.
            if name == "vmovhlps" && bytes == operation.memory_bytes {
                name = "vmovlpd".to_owned();
            }
            assert_eq!(mnemonic, name, "{}", operation.name);
        }
    }
}

/// The instructions of IR schema 65 in register form `xmm1 <- op(xmm1,
/// xmm0)` and memory form `xmm1 <- op(xmm1, [rcx])`: the lane shifts by the
/// count in the source's low quadword, PSHUFB, PMOVSX and PMOVZX (which
/// read only the source), the SSE4.1 compares and bounds and PCMPGTQ, and
/// VEX.128 forms of some of them.
fn sse4() -> Vec<Arithmetic> {
    vec![
        arithmetic!("psllw", [0x66, 0x0f, 0xf1, 0xc8], [0x66, 0x0f, 0xf1, 0x09]),
        arithmetic!("pslld", [0x66, 0x0f, 0xf2, 0xc8], [0x66, 0x0f, 0xf2, 0x09]),
        arithmetic!("psllq", [0x66, 0x0f, 0xf3, 0xc8], [0x66, 0x0f, 0xf3, 0x09]),
        arithmetic!("psrlw", [0x66, 0x0f, 0xd1, 0xc8], [0x66, 0x0f, 0xd1, 0x09]),
        arithmetic!("psrld", [0x66, 0x0f, 0xd2, 0xc8], [0x66, 0x0f, 0xd2, 0x09]),
        arithmetic!("psrlq", [0x66, 0x0f, 0xd3, 0xc8], [0x66, 0x0f, 0xd3, 0x09]),
        arithmetic!("psraw", [0x66, 0x0f, 0xe1, 0xc8], [0x66, 0x0f, 0xe1, 0x09]),
        arithmetic!("psrad", [0x66, 0x0f, 0xe2, 0xc8], [0x66, 0x0f, 0xe2, 0x09]),
        arithmetic!(
            "pshufb",
            [0x66, 0x0f, 0x38, 0x00, 0xc8],
            [0x66, 0x0f, 0x38, 0x00, 0x09]
        ),
        arithmetic!(
            "pmovsxbw",
            [0x66, 0x0f, 0x38, 0x20, 0xc8],
            [0x66, 0x0f, 0x38, 0x20, 0x09]
        ),
        arithmetic!(
            "pmovsxbd",
            [0x66, 0x0f, 0x38, 0x21, 0xc8],
            [0x66, 0x0f, 0x38, 0x21, 0x09]
        ),
        arithmetic!(
            "pmovsxbq",
            [0x66, 0x0f, 0x38, 0x22, 0xc8],
            [0x66, 0x0f, 0x38, 0x22, 0x09]
        ),
        arithmetic!(
            "pmovsxwd",
            [0x66, 0x0f, 0x38, 0x23, 0xc8],
            [0x66, 0x0f, 0x38, 0x23, 0x09]
        ),
        arithmetic!(
            "pmovsxwq",
            [0x66, 0x0f, 0x38, 0x24, 0xc8],
            [0x66, 0x0f, 0x38, 0x24, 0x09]
        ),
        arithmetic!(
            "pmovsxdq",
            [0x66, 0x0f, 0x38, 0x25, 0xc8],
            [0x66, 0x0f, 0x38, 0x25, 0x09]
        ),
        arithmetic!(
            "pmovzxbw",
            [0x66, 0x0f, 0x38, 0x30, 0xc8],
            [0x66, 0x0f, 0x38, 0x30, 0x09]
        ),
        arithmetic!(
            "pmovzxbd",
            [0x66, 0x0f, 0x38, 0x31, 0xc8],
            [0x66, 0x0f, 0x38, 0x31, 0x09]
        ),
        arithmetic!(
            "pmovzxbq",
            [0x66, 0x0f, 0x38, 0x32, 0xc8],
            [0x66, 0x0f, 0x38, 0x32, 0x09]
        ),
        arithmetic!(
            "pmovzxwd",
            [0x66, 0x0f, 0x38, 0x33, 0xc8],
            [0x66, 0x0f, 0x38, 0x33, 0x09]
        ),
        arithmetic!(
            "pmovzxwq",
            [0x66, 0x0f, 0x38, 0x34, 0xc8],
            [0x66, 0x0f, 0x38, 0x34, 0x09]
        ),
        arithmetic!(
            "pmovzxdq",
            [0x66, 0x0f, 0x38, 0x35, 0xc8],
            [0x66, 0x0f, 0x38, 0x35, 0x09]
        ),
        arithmetic!(
            "pcmpeqq",
            [0x66, 0x0f, 0x38, 0x29, 0xc8],
            [0x66, 0x0f, 0x38, 0x29, 0x09]
        ),
        arithmetic!(
            "pcmpgtq",
            [0x66, 0x0f, 0x38, 0x37, 0xc8],
            [0x66, 0x0f, 0x38, 0x37, 0x09]
        ),
        arithmetic!(
            "pminsb",
            [0x66, 0x0f, 0x38, 0x38, 0xc8],
            [0x66, 0x0f, 0x38, 0x38, 0x09]
        ),
        arithmetic!(
            "pmaxsb",
            [0x66, 0x0f, 0x38, 0x3c, 0xc8],
            [0x66, 0x0f, 0x38, 0x3c, 0x09]
        ),
        arithmetic!(
            "pminuw",
            [0x66, 0x0f, 0x38, 0x3a, 0xc8],
            [0x66, 0x0f, 0x38, 0x3a, 0x09]
        ),
        arithmetic!(
            "pmaxuw",
            [0x66, 0x0f, 0x38, 0x3e, 0xc8],
            [0x66, 0x0f, 0x38, 0x3e, 0x09]
        ),
        arithmetic!(
            "pminsd",
            [0x66, 0x0f, 0x38, 0x39, 0xc8],
            [0x66, 0x0f, 0x38, 0x39, 0x09]
        ),
        arithmetic!(
            "pmaxsd",
            [0x66, 0x0f, 0x38, 0x3d, 0xc8],
            [0x66, 0x0f, 0x38, 0x3d, 0x09]
        ),
        arithmetic!(
            "pminud",
            [0x66, 0x0f, 0x38, 0x3b, 0xc8],
            [0x66, 0x0f, 0x38, 0x3b, 0x09]
        ),
        arithmetic!(
            "pmaxud",
            [0x66, 0x0f, 0x38, 0x3f, 0xc8],
            [0x66, 0x0f, 0x38, 0x3f, 0x09]
        ),
        arithmetic!("vpsrld", [0xc5, 0xf1, 0xd2, 0xc8], [0xc5, 0xf1, 0xd2, 0x09]),
        arithmetic!("vpsraw", [0xc5, 0xf1, 0xe1, 0xc8], [0xc5, 0xf1, 0xe1, 0x09]),
        arithmetic!(
            "vpshufb",
            [0xc4, 0xe2, 0x71, 0x00, 0xc8],
            [0xc4, 0xe2, 0x71, 0x00, 0x09]
        ),
        arithmetic!(
            "vpmovsxwd",
            [0xc4, 0xe2, 0x79, 0x23, 0xc8],
            [0xc4, 0xe2, 0x79, 0x23, 0x09]
        ),
        arithmetic!(
            "vpcmpeqq",
            [0xc4, 0xe2, 0x71, 0x29, 0xc8],
            [0xc4, 0xe2, 0x71, 0x29, 0x09]
        ),
    ]
}

/// Sources for the instructions of IR schema 65: shift counts around each
/// lane width, 128 and above in the low quadword (with other bits above
/// it), then the integer inputs, which as counts are mostly large.
fn sse4_inputs() -> Vec<u128> {
    let mut inputs: Vec<u128> = [
        0_u64,
        1,
        3,
        7,
        8,
        15,
        16,
        17,
        31,
        32,
        33,
        63,
        64,
        65,
        127,
        128,
        1 << 32,
        u64::MAX,
    ]
    .iter()
    .map(|&count| u128::from(count) | (0x8000_0001_dead_beef_u128 << 64))
    .collect();
    inputs.extend(integer_inputs());
    inputs
}

#[test]
fn sse4_forms_match_the_host_processor() {
    if !std::arch::is_x86_feature_detected!("sse4.2")
        || !std::arch::is_x86_feature_detected!("ssse3")
        || !std::arch::is_x86_feature_detected!("avx")
    {
        return;
    }
    let sources = sse4_inputs();
    let destinations = integer_inputs();
    let mut compared = 0;
    for operation in sse4() {
        let register = open(
            &format!("emu-native-{}-register", operation.name),
            &pe(&register_form(operation.register_bytes)),
        );
        let memory = open(
            &format!("emu-native-{}-memory", operation.name),
            &pe(&memory_form(operation.memory_bytes)),
        );
        for (index, &input) in sources.iter().enumerate() {
            for step in [0, 5] {
                let destination = destinations[(index + step) % destinations.len()];
                let expected = (operation.register_native)(input, destination);
                assert_eq!(
                    (operation.memory_native)(input, destination),
                    expected,
                    "{}: the host's two forms differ for {input:#034x}",
                    operation.name
                );
                for (form, fixture) in [("register", &register), ("memory", &memory)] {
                    let actual = emulated_over(fixture, input, destination);
                    assert_eq!(
                        actual, expected,
                        "{} ({form} form) of {input:#034x} into {destination:#034x}: emulator \
                         {actual:#034x}, host {expected:#034x}",
                        operation.name
                    );
                    compared += 1;
                }
            }
        }
    }
    assert_eq!(compared, 36 * 2 * 2 * sources.len());
}

#[test]
fn the_host_executes_the_sse4_form_the_bytes_decode_to() {
    use iced_x86::{Decoder, DecoderOptions};
    for operation in sse4() {
        for bytes in [operation.register_bytes, operation.memory_bytes] {
            let instruction = Decoder::with_ip(64, bytes, TEXT, DecoderOptions::NONE).decode();
            assert_eq!(instruction.len(), bytes.len(), "{}", operation.name);
            assert_eq!(
                format!("{:?}", instruction.mnemonic()).to_ascii_lowercase(),
                operation.name
            );
        }
    }
    // Hand-checked anchors: PSRLD by 4 halves each byte pair's high
    // nibble away; PSRAW by 200 is each word's sign; PSHUFB with a top
    // bit set clears the byte and otherwise picks by the low four bits.
    let all = sse4();
    let find = |name: &str| all.iter().find(|op| op.name == name).unwrap();
    let words = |value: u128| (0..8).fold(0_u128, |acc, lane| acc | (value << (16 * lane)));
    let dwords = |value: u128| (0..4).fold(0_u128, |acc, lane| acc | (value << (32 * lane)));
    assert_eq!(
        (find("psrld").register_native)(4, dwords(0xf000_00f0)),
        dwords(0x0f00_000f)
    );
    assert_eq!(
        (find("psraw").register_native)(200, words(0x8001)),
        words(0xffff)
    );
    let picks = u128::from_le_bytes(core::array::from_fn(|index| match index {
        1 => 0x01,
        3 => 0x0f,
        5 => 0x7a,
        _ => 0x80 | index as u8,
    }));
    let bytes = u128::from_le_bytes(core::array::from_fn(|index| index as u8 + 0x10));
    assert_eq!(
        (find("pshufb").register_native)(picks, bytes),
        (0x11 << 8) | (0x1f << 24) | (0x1a << 40)
    );
}

/// ROUNDSS or ROUNDSD (`66 0F 3A $opcode /r ib`) with every immediate the
/// SDM defines (bits 3:0).
macro_rules! rounds {
    ($name:literal, $opcode:literal) => {
        [
            arithmetic!(
                concat!($name, "/0"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 0],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 0]
            ),
            arithmetic!(
                concat!($name, "/1"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 1],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 1]
            ),
            arithmetic!(
                concat!($name, "/2"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 2],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 2]
            ),
            arithmetic!(
                concat!($name, "/3"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 3],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 3]
            ),
            arithmetic!(
                concat!($name, "/4"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 4],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 4]
            ),
            arithmetic!(
                concat!($name, "/5"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 5],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 5]
            ),
            arithmetic!(
                concat!($name, "/6"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 6],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 6]
            ),
            arithmetic!(
                concat!($name, "/7"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 7],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 7]
            ),
            arithmetic!(
                concat!($name, "/8"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 8],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 8]
            ),
            arithmetic!(
                concat!($name, "/9"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 9],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 9]
            ),
            arithmetic!(
                concat!($name, "/10"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 10],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 10]
            ),
            arithmetic!(
                concat!($name, "/11"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 11],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 11]
            ),
            arithmetic!(
                concat!($name, "/12"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 12],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 12]
            ),
            arithmetic!(
                concat!($name, "/13"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 13],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 13]
            ),
            arithmetic!(
                concat!($name, "/14"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 14],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 14]
            ),
            arithmetic!(
                concat!($name, "/15"),
                [0x66, 0x0f, 0x3a, $opcode, 0xc8, 15],
                [0x66, 0x0f, 0x3a, $opcode, 0x09, 15]
            ),
        ]
    };
}

/// The instructions of IR schema 66 that are not extensions (which the
/// SSE4 test runs): ROUNDSS and ROUNDSD with every immediate and two VEX
/// forms, `vroundss xmm1, xmm1, xmm0, 9` and `vroundsd xmm1, xmm1, xmm0,
/// 12`.
fn rounding() -> Vec<Arithmetic> {
    let mut all = Vec::new();
    all.extend(rounds!("roundss", 0x0a));
    all.extend(rounds!("roundsd", 0x0b));
    all.push(arithmetic!(
        "vroundss/9",
        [0xc4, 0xe3, 0x71, 0x0a, 0xc8, 9],
        [0xc4, 0xe3, 0x71, 0x0a, 0x09, 9]
    ));
    all.push(arithmetic!(
        "vroundsd/12",
        [0xc4, 0xe3, 0x71, 0x0b, 0xc8, 12],
        [0xc4, 0xe3, 0x71, 0x0b, 0x09, 12]
    ));
    all
}

#[test]
fn rounding_matches_the_host_processor() {
    if !std::arch::is_x86_feature_detected!("sse4.1") || !std::arch::is_x86_feature_detected!("avx")
    {
        return;
    }
    let inputs = inputs();
    let mut compared = 0;
    for operation in rounding() {
        let label = operation.name.replace('/', "-");
        let register = open(
            &format!("emu-native-{label}-register"),
            &pe(&register_form(operation.register_bytes)),
        );
        let memory = open(
            &format!("emu-native-{label}-memory"),
            &pe(&memory_form(operation.memory_bytes)),
        );
        for (index, &input) in inputs.iter().enumerate() {
            let destination = inputs[(index + 3) % inputs.len()];
            let expected = (operation.register_native)(input, destination);
            assert_eq!(
                (operation.memory_native)(input, destination),
                expected,
                "{}: the host's two forms differ for {input:#034x}",
                operation.name
            );
            for (form, fixture) in [("register", &register), ("memory", &memory)] {
                let actual = emulated_over(fixture, input, destination);
                assert_eq!(
                    actual, expected,
                    "{} ({form} form) of {input:#034x} into {destination:#034x}: emulator \
                     {actual:#034x}, host {expected:#034x}",
                    operation.name
                );
                compared += 1;
            }
        }
    }
    assert_eq!(compared, 34 * 2 * inputs.len());
}

#[test]
fn the_host_executes_the_rounding_the_bytes_decode_to() {
    use iced_x86::{Decoder, DecoderOptions};
    for operation in rounding() {
        let name = operation.name.split('/').next().unwrap();
        for bytes in [operation.register_bytes, operation.memory_bytes] {
            let instruction = Decoder::with_ip(64, bytes, TEXT, DecoderOptions::NONE).decode();
            assert_eq!(instruction.len(), bytes.len(), "{}", operation.name);
            assert_eq!(
                format!("{:?}", instruction.mnemonic()).to_ascii_lowercase(),
                name,
                "{}",
                operation.name
            );
        }
    }
    // Hand-checked anchors: -2.5 rounds to -2 (nearest even), -3 (floor),
    // -2 (ceil and trunc); the destination's upper lanes are kept.
    let all = rounding();
    let find = |name: &str| all.iter().find(|op| op.name == name).unwrap();
    let upper = 0x1234_5678_9abc_def0_1122_3344_0000_0000_u128;
    let single = |value: f32| u128::from(value.to_bits());
    for (name, result) in [
        ("roundss/8", -2.0),
        ("roundss/9", -3.0),
        ("roundss/10", -2.0),
        ("roundss/11", -2.0),
    ] {
        assert_eq!(
            (find(name).register_native)(single(-2.5), upper),
            upper | single(result),
            "{name}"
        );
    }
}

/// Calls `$body!(control)` for every immediate byte, `control` a constant.
macro_rules! every_immediate {
    ($body:ident) => {
        every_immediate!(@high $body, 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15);
    };
    (@high $body:ident, $($high:literal)+) => {
        $(every_immediate!(@low $body, $high, 0 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15);)+
    };
    (@low $body:ident, $high:literal, $($low:literal)+) => {
        $($body!({ $high * 16 + $low });)+
    };
}

/// DPPS of `a` and `b` on the host.
///
/// # Safety
/// The host has SSE4.1.
unsafe fn host_dot<const CONTROL: u8>(a: u128, b: u128) -> u128 {
    let b = b.to_le_bytes();
    let mut a = a.to_le_bytes();
    // SAFETY: the caller checked SSE4.1. The block reads 16 bytes of `a` and
    // of `b`, writes 16 bytes of `a`, and declares the registers it changes.
    unsafe {
        asm!(
            "movdqu xmm0, xmmword ptr [{b}]",
            "movdqu xmm1, xmmword ptr [{a}]",
            "dpps xmm1, xmm0, {control}",
            "movdqu xmmword ptr [{a}], xmm1",
            a = in(reg) a.as_mut_ptr(),
            b = in(reg) b.as_ptr(),
            control = const CONTROL,
            out("xmm0") _,
            out("xmm1") _,
            options(nostack),
        );
    }
    u128::from_le_bytes(a)
}

/// The evaluation of DPPS is the host's for every immediate: the lanes it
/// multiplies, the order it adds them in, the lanes it writes, zeros of
/// either sign, infinities, denormals and NaNs.
#[test]
fn dot_products_match_the_host_processor() {
    use crate::decompile::eval::x86_packed_arithmetic;
    use crate::ir::X86FloatOp;
    if !std::arch::is_x86_feature_detected!("sse4.1") {
        return;
    }
    let mut values = inputs();
    let lanes = |lanes: [f32; 4]| {
        lanes
            .iter()
            .rev()
            .fold(0u128, |all, lane| all << 32 | u128::from(lane.to_bits()))
    };
    // Sums whose rounding depends on the order of the additions, zeros of
    // both signs, and one infinity or NaN at a time.
    values.extend([
        lanes([1.0, 16_777_216.0, -16_777_216.0, 1.0]),
        lanes([16_777_216.0, 1.0, 1.0, -16_777_216.0]),
        lanes([1.0e30, -1.0e30, 3.0e-8, 1.0]),
        lanes([-0.0, -0.0, -0.0, -0.0]),
        lanes([1.0, 1.0, 1.0, 1.0]),
        lanes([f32::INFINITY, 1.0, 2.0, f32::NEG_INFINITY]),
        lanes([1.0, f32::NAN, 2.0, 3.0]),
        lanes([0.1, 0.2, 0.3, 0.4]),
        lanes([f32::MAX, f32::MAX, f32::MIN, 1.0e-45]),
    ]);
    let (mut equal, mut open) = (0u32, 0u32);
    macro_rules! compare {
        ($control:expr) => {{
            const CONTROL: u8 = $control;
            let op = X86FloatOp::PackedDotProduct { control: CONTROL };
            for (index, &a) in values.iter().enumerate() {
                for step in [0, 1, 4, 9] {
                    let b = values[(index + step) % values.len()];
                    // SAFETY: SSE4.1 is checked above.
                    let expected = unsafe { host_dot::<CONTROL>(a, b) };
                    match x86_packed_arithmetic(op, 32, a, b) {
                        Some(actual) => {
                            assert_eq!(
                                actual, expected,
                                "dpps {CONTROL:#04x} of {a:#034x} and {b:#034x}: {actual:#034x}, \
                                 host {expected:#034x}"
                            );
                            equal += 1;
                        }
                        // Two NaNs in one sum: the host gives a NaN too.
                        None => {
                            let selected = (0..4).filter(|lane| CONTROL & (1 << lane) != 0);
                            for lane in selected {
                                assert!(f32::from_bits((expected >> (lane * 32)) as u32).is_nan());
                            }
                            open += 1;
                        }
                    }
                }
            }
        }};
    }
    every_immediate!(compare);
    assert_eq!(equal + open, 256 * 4 * values.len() as u32);
    assert!(open * 5 < equal, "{open} of {equal} not compared");
}

/// BLENDVPS or BLENDVPD (`66 0F 38 $opcode /r`) on the host: `destination`
/// after it, with `source` and the mask in XMM0.
macro_rules! host_blend {
    ($name:ident, $instruction:literal) => {
        /// # Safety
        /// The host has SSE4.1.
        unsafe fn $name(destination: u128, source: u128, mask: u128) -> u128 {
            let (source, mask) = (source.to_le_bytes(), mask.to_le_bytes());
            let mut output = destination.to_le_bytes();
            // SAFETY: the caller checked SSE4.1. The block reads 16 bytes of
            // each value, writes 16 bytes of `output`, and declares the
            // registers it changes.
            unsafe {
                asm!(
                    "movdqu xmm0, xmmword ptr [{mask}]",
                    "movdqu xmm1, xmmword ptr [{output}]",
                    "movdqu xmm2, xmmword ptr [{source}]",
                    concat!($instruction, " xmm1, xmm2, xmm0"),
                    "movdqu xmmword ptr [{output}], xmm1",
                    mask = in(reg) mask.as_ptr(),
                    source = in(reg) source.as_ptr(),
                    output = in(reg) output.as_mut_ptr(),
                    out("xmm0") _,
                    out("xmm1") _,
                    out("xmm2") _,
                    options(nostack),
                );
            }
            u128::from_le_bytes(output)
        }
    };
}
host_blend!(host_blend_single, "blendvps");
host_blend!(host_blend_double, "blendvpd");

/// Every mask sign pattern, with mask bits below the sign set and clear.
#[test]
fn blends_match_the_host_processor() {
    use crate::decompile::eval::packed_blend;
    if !std::arch::is_x86_feature_detected!("sse4.1") {
        return;
    }
    let values = inputs();
    let mut masks = values.clone();
    for signs in 0..16u32 {
        let lanes = (0..4)
            .filter(|lane| signs & (1 << lane) != 0)
            .fold(0u128, |mask, lane| mask | 0x8000_0000 << (lane * 32));
        // The signs alone, over all other bits, and over a lane's low half.
        masks.extend([
            lanes,
            lanes | !(0x8000_0000_u128 * 0x1_0000_0001_0000_0001_0000_0001),
        ]);
        masks.push(lanes ^ 0x0000_ffff_0000_ffff_0000_ffff_0000_ffff);
    }
    for (index, &mask) in masks.iter().enumerate() {
        for step in [1, 5] {
            let left = values[index % values.len()];
            let right = values[(index + step) % values.len()];
            // SAFETY: SSE4.1 is checked above.
            let (single, double) = unsafe {
                (
                    host_blend_single(left, right, mask),
                    host_blend_double(left, right, mask),
                )
            };
            assert_eq!(packed_blend(32, left, right, mask), single, "{mask:#034x}");
            assert_eq!(packed_blend(64, left, right, mask), double, "{mask:#034x}");
        }
    }
}

/// From the bytes: DPPS with some immediates in both forms, its VEX form,
/// and the blends, whose mask is the source in XMM0 (register form), the
/// destination register holding the kept lanes.
#[test]
fn lifted_dot_products_and_blends_match_the_host_processor() {
    if !std::arch::is_x86_feature_detected!("sse4.1") || !std::arch::is_x86_feature_detected!("avx")
    {
        return;
    }
    macro_rules! dot {
        ($control:literal) => {
            arithmetic!(
                concat!("dpps/", $control),
                [0x66, 0x0f, 0x3a, 0x40, 0xc8, $control],
                [0x66, 0x0f, 0x3a, 0x40, 0x09, $control]
            )
        };
    }
    let operations = [
        dot!(0x7f),
        dot!(0x71),
        dot!(0xff),
        dot!(0x31),
        dot!(0x9a),
        dot!(0xe5),
        dot!(0x0f),
        dot!(0xf0),
        arithmetic!(
            "vdpps/0x7f",
            [0xc4, 0xe3, 0x71, 0x40, 0xc8, 0x7f],
            [0xc4, 0xe3, 0x71, 0x40, 0x09, 0x7f]
        ),
    ];
    // One NaN at most: which of two a sum keeps is not modeled.
    let inputs: Vec<u128> = inputs()
        .into_iter()
        .filter(|&value| (0..4).all(|lane| !f32::from_bits((value >> (lane * 32)) as u32).is_nan()))
        .collect();
    assert!(inputs.len() > 10);
    for operation in operations {
        let label = operation.name.replace('/', "-");
        let register = open(
            &format!("emu-native-{label}-register"),
            &pe(&register_form(operation.register_bytes)),
        );
        let memory = open(
            &format!("emu-native-{label}-memory"),
            &pe(&memory_form(operation.memory_bytes)),
        );
        for (index, &input) in inputs.iter().enumerate() {
            let destination = inputs[(index + 3) % inputs.len()];
            let expected = (operation.register_native)(input, destination);
            for (form, fixture) in [("register", &register), ("memory", &memory)] {
                let actual = emulated_over(fixture, input, destination);
                assert_eq!(
                    actual, expected,
                    "{} ({form} form) of {input:#034x} into {destination:#034x}",
                    operation.name
                );
            }
        }
    }
    // blendvps xmm1, xmm2, xmm0 and blendvpd: XMM0 the input, XMM2 its
    // lanes in reverse (pshufd xmm2, xmm0, 0x1b).
    let shuffled = |value: u128| {
        (0..4).fold(0u128, |all, lane| {
            all | (value >> (lane * 32) & 0xffff_ffff) << ((3 - lane) * 32)
        })
    };
    for (name, opcode) in [("blendvps", 0x14), ("blendvpd", 0x15)] {
        let code = [0x66, 0x0f, 0x70, 0xd0, 0x1b, 0x66, 0x0f, 0x38, opcode, 0xca];
        let fixture = open(&format!("emu-native-{name}"), &pe(&register_form(&code)));
        for (index, &input) in self::inputs().iter().enumerate() {
            let destination = inputs[index % inputs.len()];
            // SAFETY: SSE4.1 is checked above.
            let expected = unsafe {
                if opcode == 0x14 {
                    host_blend_single(destination, shuffled(input), input)
                } else {
                    host_blend_double(destination, shuffled(input), input)
                }
            };
            assert_eq!(
                emulated_over(&fixture, input, destination),
                expected,
                "{name} of {input:#034x} into {destination:#034x}"
            );
        }
    }
}
