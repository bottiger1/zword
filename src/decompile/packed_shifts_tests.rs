use super::*;
use crate::decompile::eval::{V, run_hir_from};
use crate::decompile::rules::tests::Sketch;

/// The shift of every lane of `v` as the lifter writes it; the lane
/// `other.0` by the count `other.1`.
fn lanes(
    s: &mut Sketch,
    v: ValueId,
    op: BinaryOp,
    bits: u16,
    count: u128,
    other: (u16, u128),
) -> ValueId {
    let part = |s: &mut Sketch, lo: u8| s.op(Op::Extract { lo, v }, bits);
    joined(s, part, op, bits, count, other)
}

/// [`lanes`] of the lanes `part` gives, by the bit each starts at.
fn joined(
    s: &mut Sketch,
    part: impl Fn(&mut Sketch, u8) -> ValueId,
    op: BinaryOp,
    bits: u16,
    count: u128,
    other: (u16, u128),
) -> ValueId {
    let mut all = None;
    for lane in 0..128 / bits {
        let lo = (lane * bits) as u8;
        let part = part(s, lo);
        let count = if lane == other.0 { other.1 } else { count };
        let count = s.k(count, bits);
        let shifted = s.bin(op, part, count, bits);
        let mut wide = s.op(
            Op::Ext {
                signed: false,
                v: shifted,
            },
            128,
        );
        if lo > 0 {
            let at = s.k(u128::from(lo), 128);
            wide = s.bin(BinaryOp::ShiftLeft, wide, at, 128);
        }
        all = Some(match all {
            Some(all) => s.bin(BinaryOp::Or, all, wide, 128),
            None => wide,
        });
    }
    all.unwrap()
}

fn result(function: &Function, value: u128) -> Vec<V> {
    let trace = run_hir_from(function, 7, 100, Some(&[V::Int(Some(value))])).unwrap();
    trace.observed.into_iter().map(|(_, value)| value).collect()
}

/// Every shift with an immediate SSE2 has, by the smallest, a middle and the
/// greatest count, is the packed operation and computes the same.
#[test]
fn shifted_lanes_read_whole_are_one_operation() {
    let input = 0x8000_7fff_0123_4567_89ab_cdef_ffff_0001_u128;
    for (op, widths) in [
        (BinaryOp::ShiftLeft, &[16, 32, 64][..]),
        (BinaryOp::ShiftRight, &[16, 32, 64]),
        (BinaryOp::ShiftArithmeticRight, &[16, 32]),
    ] {
        for &bits in widths {
            for count in [1, u128::from(bits) / 2, u128::from(bits) - 1] {
                let mut s = Sketch::new();
                let v = s.int(128);
                let root = lanes(&mut s, v, op, bits, count, (0, count));
                let mut function = s.returning(root);
                let before = result(&function, input);
                assert!(run(&mut function), "{op:?} {bits} {count}");
                assert!(matches!(
                    function.value(root).op,
                    Op::Intrinsic { ref args, .. } if args[0] == v
                ));
                assert_eq!(result(&function, input), before, "{op:?} {bits} {count}");
            }
        }
    }
}

/// Another count in one lane, a shift SSE2 does not have, lanes that change
/// places and lanes that are missing are none.
#[test]
fn other_joins_of_lanes_stay() {
    let mut s = Sketch::new();
    let v = s.int(128);
    let root = lanes(&mut s, v, BinaryOp::ShiftLeft, 32, 4, (3, 5));
    assert!(!run(&mut s.returning(root)));
    let mut s = Sketch::new();
    let v = s.int(128);
    let root = lanes(&mut s, v, BinaryOp::ShiftArithmeticRight, 64, 4, (0, 4));
    assert!(!run(&mut s.returning(root)));
    // The low 32 bits of each half, shifted, in their halves: PSLLD's lanes
    // 0 and 2 alone.
    let mut s = Sketch::new();
    let v = s.int(128);
    let count = s.k(4, 32);
    let mut half = |lo: u8| {
        let part = s.op(Op::Extract { lo, v }, 32);
        let shifted = s.bin(BinaryOp::ShiftLeft, part, count, 32);
        let wide = s.op(
            Op::Ext {
                signed: false,
                v: shifted,
            },
            128,
        );
        let at = s.k(u128::from(lo), 128);
        s.bin(BinaryOp::ShiftLeft, wide, at, 128)
    };
    let (low, high) = (half(0), half(64));
    let root = s.bin(BinaryOp::Or, low, high, 128);
    assert!(!run(&mut s.returning(root)));
    // Swapped 64-bit halves.
    let mut s = Sketch::new();
    let v = s.int(128);
    let count = s.k(4, 64);
    let mut half = |from: u8, to: u128| {
        let part = s.op(Op::Extract { lo: from, v }, 64);
        let shifted = s.bin(BinaryOp::ShiftRight, part, count, 64);
        let wide = s.op(
            Op::Ext {
                signed: false,
                v: shifted,
            },
            128,
        );
        let at = s.k(to, 128);
        s.bin(BinaryOp::ShiftLeft, wide, at, 128)
    };
    let (low, high) = (half(64, 0), half(0, 64));
    let root = s.bin(BinaryOp::Or, low, high, 128);
    assert!(!run(&mut s.returning(root)));
}

/// Loads of the lanes are the one load of 16 bytes where one instruction
/// made them of adjacent bytes of the same memory, and nothing else.
#[test]
fn lanes_loaded_for_the_shift_alone_are_one_load() {
    // The step from lane to lane in bytes, whether a store stands between
    // two of the loads, whether each has an instruction of its own.
    for (step, stored, apart, one) in [
        (4, false, false, true),
        (8, false, false, false),
        (4, true, false, false),
        (4, false, true, false),
    ] {
        let mut s = Sketch::new();
        let base = s.int(64);
        let mem = s.memory();
        let value = s.k(5, 32);
        let written = s.place(
            Op::Store {
                mem_in: mem,
                addr: base,
                v: value,
            },
            0,
            Class::Mem,
        );
        let part = |s: &mut Sketch, lo: u8| {
            if apart {
                s.insn();
            }
            let offset = s.k(16 + u128::from(lo / 32) * step, 64);
            let addr = s.bin(BinaryOp::Add, base, offset, 64);
            let mem = if stored && lo == 64 { written } else { mem };
            s.op(Op::Load { mem, addr }, 32)
        };
        let root = joined(&mut s, part, BinaryOp::ShiftLeft, 32, 31, (0, 31));
        let mut function = s.returning(root);
        let live = [V::Int(Some(0x5000)), V::Mem(0)];
        let before = run_hir_from(&function, 7, 100, Some(&live)).unwrap();
        assert_eq!(run(&mut function), one, "{step} {stored} {apart}");
        if one {
            let (_, bits, source, count) = shift(&function, root).unwrap();
            assert_eq!((bits, count), (32, 31));
            assert!(matches!(function.value(source).op, Op::Load { .. }));
            assert_eq!(function.value(source).bits, 128);
        }
        let after = run_hir_from(&function, 7, 100, Some(&live)).unwrap();
        assert_eq!(after.observed, before.observed, "{step} {stored} {apart}");
    }
}
