//! The soft double extended operations against the host's x87 unit.

use std::cmp::Ordering;

use super::*;

/// A small deterministic generator (xorshift64*).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A double extended value: a mix of special, small and wide
    /// exponents, normal and denormal.
    fn extended(&mut self) -> u128 {
        let bits = self.next();
        let sign = u128::from(bits & 1) << 79;
        let mantissa = self.next();
        let exponent = match bits >> 1 & 7 {
            0 => 0,
            1 => 0x7fff,
            2 => 16383 + (bits >> 8) as u32 % 8,
            3 => 1 + (bits >> 8) as u32 % 200,
            4 => 0x7ffe - (bits >> 8) as u32 % 200,
            _ => 16383 - 90 + (bits >> 8) as u32 % 180,
        };
        let mantissa = match exponent {
            0 => mantissa >> (1 + (bits >> 20) % 63),
            0x7fff if bits >> 40 & 1 == 0 => 1 << 63,
            _ => mantissa | 1 << 63,
        };
        sign | u128::from(exponent) << 64 | u128::from(mantissa)
    }
}

fn to_bytes(value: u128) -> [u8; 10] {
    let mut bytes = [0; 10];
    bytes.copy_from_slice(&value.to_le_bytes()[..10]);
    bytes
}

fn from_bytes(bytes: [u8; 10]) -> u128 {
    let mut wide = [0; 16];
    wide[..10].copy_from_slice(&bytes);
    u128::from_le_bytes(wide)
}

#[cfg(target_arch = "x86_64")]
mod host {
    use std::arch::asm;

    use super::{from_bytes, to_bytes};

    /// FLD of a single (32), double (64) or double extended (80) value.
    pub(super) fn extend(raw: u128, bits: u16) -> u128 {
        let source = raw.to_le_bytes();
        let mut out = [0u8; 10];
        // SAFETY (each block): the instructions read `source` (16 bytes)
        // and write `out` (10 bytes), and leave the x87 stack as they found
        // it.
        match bits {
            32 => unsafe {
                asm!("fld dword ptr [{s}]", "fstp tbyte ptr [{d}]",
                    s = in(reg) source.as_ptr(), d = in(reg) out.as_mut_ptr(), out("st(0)") _)
            },
            64 => unsafe {
                asm!("fld qword ptr [{s}]", "fstp tbyte ptr [{d}]",
                    s = in(reg) source.as_ptr(), d = in(reg) out.as_mut_ptr(), out("st(0)") _)
            },
            _ => unsafe {
                asm!("fld tbyte ptr [{s}]", "fstp tbyte ptr [{d}]",
                    s = in(reg) source.as_ptr(), d = in(reg) out.as_mut_ptr(), out("st(0)") _)
            },
        }
        from_bytes(out)
    }

    /// FSTP to a single or double under the rounding control `rc`, and C1.
    pub(super) fn round(raw: u128, bits: u16, rc: u16) -> (u128, bool) {
        let source = to_bytes(raw);
        let mut out = [0u8; 8];
        let mut saved = 0u16;
        let control = 0x037f | rc << 10;
        let status: u16;
        // SAFETY (each block): the instructions read `source` and `control`,
        // write `out` and `saved`, restore the control word they changed,
        // clear the exception flags they raised and leave the x87 stack as
        // they found it.
        match bits {
            32 => unsafe {
                asm!(
                    "fnstcw word ptr [{saved}]",
                    "fldcw word ptr [{control}]",
                    "fld tbyte ptr [{s}]",
                    "fstp dword ptr [{d}]",
                    "fnstsw ax",
                    "fnclex",
                    "fldcw word ptr [{saved}]",
                    saved = in(reg) &mut saved, control = in(reg) &control,
                    s = in(reg) source.as_ptr(), d = in(reg) out.as_mut_ptr(),
                    out("ax") status, out("st(0)") _)
            },
            _ => unsafe {
                asm!(
                    "fnstcw word ptr [{saved}]",
                    "fldcw word ptr [{control}]",
                    "fld tbyte ptr [{s}]",
                    "fstp qword ptr [{d}]",
                    "fnstsw ax",
                    "fnclex",
                    "fldcw word ptr [{saved}]",
                    saved = in(reg) &mut saved, control = in(reg) &control,
                    s = in(reg) source.as_ptr(), d = in(reg) out.as_mut_ptr(),
                    out("ax") status, out("st(0)") _)
            },
        }
        let mut wide = [0; 16];
        wide[..8].copy_from_slice(&out);
        let value = u128::from_le_bytes(wide) & ((1 << bits) - 1);
        (value, status & 1 << 9 != 0)
    }

    /// One FPREM (FPREM1) of `a` by `b`: the result and the status word.
    pub(super) fn partial_remainder(a: u128, b: u128, ieee: bool) -> (u128, u16) {
        let (a, b) = (to_bytes(a), to_bytes(b));
        let mut out = [0u8; 10];
        let status: u16;
        // SAFETY (each block): the instructions read `a` and `b`, write
        // `out`, clear the exception flags they raised and leave the x87
        // stack as they found it.
        if ieee {
            unsafe {
                asm!(
                    "fld tbyte ptr [{b}]",
                    "fld tbyte ptr [{a}]",
                    "fprem1",
                    "fnstsw ax",
                    "fstp tbyte ptr [{d}]",
                    "fstp st(0)",
                    "fnclex",
                    a = in(reg) a.as_ptr(), b = in(reg) b.as_ptr(), d = in(reg) out.as_mut_ptr(),
                    out("ax") status, out("st(0)") _, out("st(1)") _);
            }
        } else {
            unsafe {
                asm!(
                    "fld tbyte ptr [{b}]",
                    "fld tbyte ptr [{a}]",
                    "fprem",
                    "fnstsw ax",
                    "fstp tbyte ptr [{d}]",
                    "fstp st(0)",
                    "fnclex",
                    a = in(reg) a.as_ptr(), b = in(reg) b.as_ptr(), d = in(reg) out.as_mut_ptr(),
                    out("ax") status, out("st(0)") _, out("st(1)") _);
            }
        }
        (from_bytes(out), status)
    }

    /// The remainder loop compilers emit for `fmodl`.
    pub(super) fn remainder(a: u128, b: u128, ieee: bool) -> u128 {
        let mut value = a;
        for _ in 0..1000 {
            let (next, status) = partial_remainder(value, b, ieee);
            value = next;
            if status & 1 << 10 == 0 {
                return value;
            }
        }
        panic!("the remainder loop did not finish");
    }

    /// FUCOMI's flags: ZF, PF and CF.
    pub(super) fn compare(a: u128, b: u128) -> (bool, bool, bool) {
        let (a, b) = (to_bytes(a), to_bytes(b));
        let flags: u64;
        // SAFETY: the instructions read `a` and `b`, push and pop one word,
        // clear the exception flags they raised and leave the x87 stack as
        // they found it.
        unsafe {
            asm!(
                "fld tbyte ptr [{b}]",
                "fld tbyte ptr [{a}]",
                "fucomip st, st(1)",
                "pushfq",
                "pop {f}",
                "fstp st(0)",
                "fnclex",
                a = in(reg) a.as_ptr(), b = in(reg) b.as_ptr(), f = out(reg) flags,
                out("st(0)") _, out("st(1)") _);
        }
        (flags & 0x40 != 0, flags & 0x4 != 0, flags & 1 != 0)
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn extends_singles_and_doubles_as_the_host() {
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let specials32: [u32; 10] = [
        0,
        0x8000_0000,
        1,
        0x007f_ffff,
        0x0080_0000,
        0x3f80_0000,
        0x7f80_0000,
        0xff80_0000,
        0x7fc0_0001,
        0x7f80_0001,
    ];
    for raw in specials32
        .into_iter()
        .chain((0..20_000).map(|_| rng.next() as u32))
    {
        let expected = host::extend(u128::from(raw), 32);
        assert_eq!(extend(u128::from(raw), 32).unwrap(), expected, "{raw:#x}");
    }
    let specials64: [u64; 6] = [
        0,
        1,
        0x000f_ffff_ffff_ffff,
        0x7ff0_0000_0000_0000,
        0x7ff0_0000_0000_0001,
        0xfff8_0000_0000_0000,
    ];
    for raw in specials64
        .into_iter()
        .chain((0..20_000).map(|_| rng.next()))
    {
        let expected = host::extend(u128::from(raw), 64);
        assert_eq!(extend(u128::from(raw), 64).unwrap(), expected, "{raw:#x}");
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn rounds_to_singles_and_doubles_as_the_host() {
    let mut rng = Rng(0x0fed_cba9_8765_4321);
    for _ in 0..20_000 {
        let value = rng.extended();
        if classify(value).is_none() {
            continue;
        }
        for bits in [32, 64] {
            for rc in 0..4u16 {
                let rounding = Rounding::of_control(u128::from(rc) << 10);
                let (raw, _, away) = round(value, bits, rounding).unwrap();
                let (expected, c1) = host::round(value, bits, rc);
                assert_eq!(raw, expected, "{value:#x} to {bits} under {rc}");
                // C1 is the rounding direction only for an inexact result;
                // the host leaves it clear otherwise as the model does.
                assert_eq!(away, c1, "C1 of {value:#x} to {bits} under {rc}");
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[test]
fn partial_remainders_match_the_host_when_complete() {
    let mut rng = Rng(0x5555_aaaa_1234_8765);
    let mut checked = 0;
    for _ in 0..40_000 {
        let (a, b) = (rng.extended(), rng.extended());
        for ieee in [false, true] {
            let Some((value, quotient)) = partial_remainder(a, b, ieee) else {
                continue;
            };
            let (expected, status) = host::partial_remainder(a, b, ieee);
            assert_eq!(
                status & 1 << 10,
                0,
                "{a:#x} {b:#x}: the host did not finish"
            );
            assert_eq!(value, expected, "{a:#x} rem {b:#x} ieee {ieee}");
            let bits = |status: u16| {
                u8::from(status & 1 << 8 != 0) << 2
                    | u8::from(status & 1 << 14 != 0) << 1
                    | u8::from(status & 1 << 9 != 0)
            };
            assert_eq!(quotient, bits(status), "{a:#x} rem {b:#x} ieee {ieee}");
            checked += 1;
        }
    }
    assert!(checked > 10_000, "{checked}");
}

#[cfg(target_arch = "x86_64")]
#[test]
fn complete_remainders_match_the_host_loop() {
    let mut rng = Rng(0x7777_1111_2222_3333);
    let mut checked = 0;
    for _ in 0..20_000 {
        let (a, b) = (rng.extended(), rng.extended());
        for ieee in [false, true] {
            let Some((value, _)) = remainder(a, b, ieee) else {
                continue;
            };
            assert_eq!(
                value,
                host::remainder(a, b, ieee),
                "{a:#x} rem {b:#x} ieee {ieee}"
            );
            checked += 1;
        }
    }
    assert!(checked > 5_000, "{checked}");
}

#[cfg(target_arch = "x86_64")]
#[test]
fn compares_as_the_host() {
    let mut rng = Rng(0x9999_8888_7777_6666);
    for _ in 0..20_000 {
        let a = rng.extended();
        let b = if rng.next() & 3 == 0 {
            a ^ SIGN
        } else {
            rng.extended()
        };
        let Some(order) = compare(a, b) else {
            continue;
        };
        let expected = match order {
            None => (true, true, true),
            Some(Ordering::Less) => (false, false, true),
            Some(Ordering::Equal) => (true, false, false),
            Some(Ordering::Greater) => (false, false, false),
        };
        assert_eq!(host::compare(a, b), expected, "{a:#x} {b:#x}");
    }
}

#[test]
fn refuses_what_the_operands_do_not_determine() {
    let one = extend(0x3ff0_0000_0000_0000, 64).unwrap();
    let huge = extend(0x7fe0_0000_0000_0000, 64).unwrap();
    // The reduction of 2^1023 by 1 takes more than one FPREM.
    assert_eq!(partial_remainder(huge, one, false), None);
    assert_eq!(remainder(huge, one, false), Some((0, 0)));
    // Division by zero and an infinite dividend are invalid operations.
    assert_eq!(remainder(one, 0, false), None);
    assert_eq!(
        remainder(extend(0x7ff0_0000_0000_0000, 64).unwrap(), one, false),
        None
    );
    // A pseudo-denormal is not a value the model takes.
    assert_eq!(compare(1 << 63, one), None);
}

#[test]
fn evaluates_the_narrow_remainder() {
    // fmodf(5.5f, 2.0f) == 1.5f and remainderf(5.5f, 2.0f) == -0.5f.
    assert_eq!(
        evaluate(
            X86FloatOp::Remainder { ieee: false },
            32,
            &[(0x40b0_0000, 32), (0x4000_0000, 32)]
        ),
        Some(0x3fc0_0000)
    );
    assert_eq!(
        evaluate(
            X86FloatOp::Remainder { ieee: true },
            32,
            &[(0x40b0_0000, 32), (0x4000_0000, 32)]
        ),
        Some(0xbf00_0000)
    );
}
