//! The pass against the evaluator: what a rewritten function returns and
//! stores is what the packed one did, bit for bit, on random register
//! graphs over numbers, NaNs with payloads, signed zeros, infinities and
//! integers. Then what must be split and what must stay whole.

use super::*;
use crate::decompile::dom::tests::Rng;
use crate::decompile::eval::{Event, V, run_hir_from};
use crate::decompile::hir::{Arg, ArgLoc, CallSite, MemId, RetLoc, Target, Terminator};
use crate::decompile::rules::tests::Sketch;
use crate::ir::PackedBinaryOp;
use crate::ssa::Variable;

const ONES: u128 = 0x3f800000_3f800000_3f800000_3f800000;
const SIGNS: u128 = 0x80000000_80000000_80000000_80000000;

fn packed(s: &mut Sketch, op: X86FloatOp, bits: u16, args: &[ValueId]) -> ValueId {
    float(s, op, bits, args, 128)
}

fn float(s: &mut Sketch, op: X86FloatOp, bits: u16, args: &[ValueId], to: u16) -> ValueId {
    let name = s.function.intrinsics.len() as u32;
    s.function.intrinsics.push(IntrinsicDef::Value {
        op: ValueOp::X86Float {
            op,
            bits,
            integer_bits: None,
        },
    });
    s.op(
        Op::Intrinsic {
            name,
            args: args.into(),
        },
        to,
    )
}

fn extract(s: &mut Sketch, v: ValueId, lo: u8, bits: u16) -> ValueId {
    s.op(Op::Extract { lo, v }, bits)
}

/// `_mm_shuffle_ps(v, v, _MM_SHUFFLE(n, n, n, n))` as the lifter gives it.
fn splat(s: &mut Sketch, v: ValueId, lane: u8) -> ValueId {
    let part = extract(s, v, lane * 32, 32);
    let mut all = s.op(
        Op::Ext {
            signed: false,
            v: part,
        },
        128,
    );
    for lo in [32, 64, 96] {
        all = s.op(
            Op::Insert {
                lo,
                into: all,
                v: part,
            },
            128,
        );
    }
    all
}

/// The packed operations that a return or a store still rests on.
fn packed_left(function: &Function) -> usize {
    let mut read = vec![false; function.values.len()];
    let mut pending = Vec::new();
    for block in &function.blocks {
        block.term.for_each_operand(|operand| pending.push(operand));
        pending.extend(
            block
                .body
                .iter()
                .filter(|&&id| matches!(function.value(id).op, Op::Store { .. })),
        );
    }
    while let Some(id) = pending.pop() {
        if !std::mem::replace(&mut read[id as usize], true) {
            let op = &function.value(id).op;
            op.for_each_operand(|operand| pending.push(operand));
        }
    }
    (0..function.values.len())
        .filter(|&id| read[id])
        .filter(|&id| {
            matches!(&function.values[id].op, Op::Intrinsic { name, .. }
                if matches!(function.intrinsics.get(*name as usize),
                    Some(IntrinsicDef::Value { op: ValueOp::X86Float { op, .. } }) if op.is_packed()))
        })
        .count()
}

/// Lanes worth a look: numbers, signed zeros, infinities, quiet and
/// signaling NaNs with payloads, a subnormal, small integers.
fn lane(rng: &mut Rng) -> u32 {
    match rng.below(14) {
        0 => 0,
        1 => 0x8000_0000,
        2 => 0x7f80_0000,
        3 => 0xff80_0000,
        4 => 0x7fc0_1234,
        5 => 0xffc0_0777,
        6 => 0x7f80_0055,
        7 => 3,
        8 => 0xffff_fffe,
        9 => 0x0040_0000,
        _ => ((rng.below(4001) as f32 - 2000.0) / 16.0).to_bits(),
    }
}

fn register(rng: &mut Rng) -> u128 {
    (0..4).fold(0, |all, _| all << 32 | u128::from(lane(rng)))
}

/// What a run returns, and the bytes its stores leave.
type Seen = (Vec<V>, std::collections::BTreeMap<u64, u8>);

fn seen(function: &Function, live: &[V]) -> Seen {
    let trace = run_hir_from(function, 7, 100, Some(live)).unwrap();
    let mut bytes = std::collections::BTreeMap::new();
    for event in &trace.events {
        let Event::Store {
            address,
            bits,
            value,
        } = event
        else {
            panic!("{event:?}");
        };
        let value = value.expect("a stored value is known");
        for at in 0..u64::from(bits / 8) {
            bytes.insert(address + at, (value >> (8 * at)) as u8);
        }
    }
    (
        trace.observed.into_iter().map(|(_, value)| value).collect(),
        bytes,
    )
}

fn random_step(s: &mut Sketch, rng: &mut Rng, pool: &[ValueId]) -> ValueId {
    use X86FloatOp::*;
    let mut any = || pool[rng.below(pool.len() as u64) as usize];
    let (a, b) = (any(), any());
    let bits = if rng.below(4) == 0 { 64 } else { 32 };
    match rng.below(18) {
        n @ 0..=6 => {
            let op = [
                PackedAdd,
                PackedSubtract,
                PackedMultiply,
                PackedMinimum,
                PackedMaximum,
                PackedHorizontalAdd,
                PackedAddSubtract,
            ][n as usize];
            packed(s, op, bits, &[a, b])
        }
        7 => packed(s, PackedSquareRoot, bits, &[a]),
        8 | 9 => splat(s, a, rng.below(4) as u8),
        10 => {
            let count = s.k(32 * u128::from(rng.below(5)), 8);
            let op = [BinaryOp::ShiftLeft, BinaryOp::ShiftRight][rng.below(2) as usize];
            s.bin(op, a, count, 128)
        }
        11 => {
            // movhlps, unpckhpd: the upper half of one, or a half of each.
            let high = extract(s, a, 64, 64);
            let lo = [0, 64][rng.below(2) as usize];
            s.op(
                Op::Insert {
                    lo,
                    into: b,
                    v: high,
                },
                128,
            )
        }
        12 => {
            let mask = [
                SIGNS,
                !SIGNS,
                u128::from(u64::MAX),
                0x80000000_00000000_80000000_00000000,
                0x7fffffff_ffffffff_00000000_ffffffff,
                0x00ff00ff_7f800000_80000000_ffffffff,
            ][rng.below(6) as usize];
            let mask = s.k(mask, 128);
            let op = [BinaryOp::Xor, BinaryOp::And, BinaryOp::Or][rng.below(3) as usize];
            s.bin(op, a, mask, 128)
        }
        13 | 14 => {
            // `x < y ? t : f` as gcc spells it.
            let predicate = [
                X86ComparePredicate::Equal,
                X86ComparePredicate::Less,
                X86ComparePredicate::LessEqual,
                X86ComparePredicate::Unordered,
                X86ComparePredicate::NotEqual,
                X86ComparePredicate::NotLess,
                X86ComparePredicate::NotLessEqual,
                X86ComparePredicate::Ordered,
            ][rng.below(8) as usize];
            let mask = packed(s, PackedCompareMask { predicate }, bits, &[a, b]);
            let (t, f) = (
                pool[rng.below(pool.len() as u64) as usize],
                pool[rng.below(pool.len() as u64) as usize],
            );
            let taken = s.bin(BinaryOp::And, mask, t, 128);
            if rng.below(4) == 0 {
                return taken;
            }
            let not = s.op(Op::Not(mask), 128);
            let other = s.bin(BinaryOp::And, not, f, 128);
            s.bin(BinaryOp::Or, taken, other, 128)
        }
        15 => {
            let op = [
                PackedBinaryOp::ShiftLeftByCount,
                PackedBinaryOp::ShiftRightByCount,
                PackedBinaryOp::ShiftRightArithmeticByCount,
            ][rng.below(3) as usize];
            // PSRAD is the widest arithmetic shift SSE2 has.
            let widths = if op == PackedBinaryOp::ShiftRightArithmeticByCount {
                [16, 32, 32, 32]
            } else {
                [16, 32, 32, 64]
            };
            let lane_bits = widths[rng.below(4) as usize];
            let count = s.k(u128::from(rng.below(u64::from(lane_bits))), 128);
            let name = s.function.intrinsics.len() as u32;
            s.function.intrinsics.push(IntrinsicDef::Value {
                op: ValueOp::PackedBinary { op, lane_bits },
            });
            s.op(
                Op::Intrinsic {
                    name,
                    args: [a, count].into(),
                },
                128,
            )
        }
        16 => s.k(0x3f800000_00000000_80000000_00000000, 128),
        _ => {
            let op = [BinaryOp::Xor, BinaryOp::And, BinaryOp::Or][rng.below(3) as usize];
            s.bin(op, a, b, 128)
        }
    }
}

#[test]
fn lanes_compute_what_the_registers_did() {
    let mut rng = Rng(0x666c_3200);
    let (mut split, mut changed) = (0, 0);
    for case in 0..6000 {
        let mut s = Sketch::new();
        let mem = s.memory();
        let (p, q) = (s.int(64), s.int(64));
        let mut pool = vec![s.int(128), s.int(128), s.k(ONES, 128)];
        let flag = s.int(1);
        for address in [p, q] {
            pool.push(s.op(Op::Load { mem, addr: address }, 128));
        }
        for _ in 0..1 + rng.below(6) {
            let step = random_step(&mut s, &mut rng, &pool);
            pool.push(step);
        }
        let mut end = 0;
        if rng.below(3) == 0 {
            // Two paths that join.
            let left = s.block();
            let a = random_step(&mut s, &mut rng, &pool);
            let right = s.block();
            let b = random_step(&mut s, &mut rng, &pool);
            end = s.block();
            let var = s.var(
                crate::ssa::Variable::Register { root: "j".into() },
                128,
                Class::Int,
            );
            let joined = s.op(
                Op::Phi {
                    var,
                    inputs: vec![(left, a), (right, b)].into(),
                },
                128,
            );
            s.terminate(
                0,
                Terminator::Branch {
                    cond: flag,
                    then_: left,
                    else_: right,
                },
            );
            s.terminate(left, Terminator::Jump(end));
            s.terminate(right, Terminator::Jump(end));
            pool.push(joined);
            let last = random_step(&mut s, &mut rng, &pool);
            pool.push(last);
        }
        // Mostly what was computed last is what is read.
        let mut results = Vec::new();
        let recent = pool.len().min(4) as u64;
        let mut state = mem;
        for _ in 0..1 + rng.below(4) {
            let v = pool[pool.len() - 1 - rng.below(recent) as usize];
            match rng.below(8) {
                0 => results.push(v),
                1 | 2 => {
                    let address = if rng.below(2) == 0 { p } else { q };
                    state = s.place(
                        Op::Store {
                            mem_in: state,
                            addr: address,
                            v,
                        },
                        0,
                        Class::Mem,
                    );
                }
                3 => {
                    let lo = 64 * rng.below(2) as u8;
                    results.push(extract(&mut s, v, lo, 64));
                }
                n => {
                    let mut value = extract(&mut s, v, 32 * rng.below(4) as u8, 32);
                    if n > 5 {
                        value = float(&mut s, X86FloatOp::Add, 32, &[value, value], 32);
                    }
                    results.push(value);
                }
            }
        }
        s.returns(end, &results);
        let before = s.finish();
        let mut after = before.clone();
        if !run(&mut after) {
            continue;
        }
        changed += 1;
        after.recount();
        after
            .validate()
            .unwrap_or_else(|error| panic!("case {case}: {error}"));
        split += usize::from(packed_left(&after) < packed_left(&before));
        for _ in 0..12 {
            let live: Vec<V> = before
                .vars
                .iter()
                .map(|var| match (var.class, var.bits) {
                    (Class::Mem, _) => V::Mem(0),
                    (_, 128) => V::Int(Some(register(&mut rng))),
                    (_, 1) => V::Int(Some(u128::from(rng.below(2)))),
                    // Often the same or overlapping places.
                    (_, bits) => V::Int(Some((0x5000 + 4 * u128::from(rng.below(6))) & mask(bits))),
                })
                .collect();
            assert_eq!(seen(&before, &live), seen(&after, &live), "case {case}");
        }
    }
    // The comparison has something to compare.
    assert!(changed > 2500 && split > 1000, "{changed} {split}");
}

/// `mulps; movhlps; addps; shufps; addss`: the lanes of the product, added.
#[test]
fn a_dot_product_is_scalar_products() {
    let mut s = Sketch::new();
    let mem = s.memory();
    let (p, q) = (s.int(64), s.int(64));
    let a = s.op(Op::Load { mem, addr: p }, 128);
    let b = s.op(Op::Load { mem, addr: q }, 128);
    let product = packed(&mut s, X86FloatOp::PackedMultiply, 32, &[a, b]);
    let high = extract(&mut s, product, 64, 64);
    let halves = s.op(
        Op::Insert {
            lo: 0,
            into: product,
            v: high,
        },
        128,
    );
    let sums = packed(&mut s, X86FloatOp::PackedAdd, 32, &[product, halves]);
    let second = splat(&mut s, sums, 1);
    let (x, y) = (extract(&mut s, sums, 0, 32), extract(&mut s, second, 0, 32));
    let dot = float(&mut s, X86FloatOp::Add, 32, &[x, y], 32);
    let mut function = s.returning(dot);
    assert_eq!(packed_left(&function), 2);
    assert!(run(&mut function));
    assert_eq!(packed_left(&function), 0);
}

/// A lane of +0.0 + +0.0 is +0.0 and one of -0.0 * 2.0 is -0.0; one of
/// -0.0 + -0.0 is not +0.0, and a zero times infinity is no zero.
#[test]
fn a_lane_of_zeros_alone_is_a_constant() {
    let (zero, minus) = (0, 0x8000_0000);
    for (op, a, b, known) in [
        (X86FloatOp::PackedAdd, zero, zero, Some(zero)),
        (X86FloatOp::PackedMultiply, minus, 0x4000_0000, Some(minus)),
        (X86FloatOp::PackedAdd, minus, minus, None),
        (X86FloatOp::PackedMultiply, zero, 0x7f80_0000, None),
    ] {
        let mut s = Sketch::new();
        let mem = s.memory();
        let p = s.int(64);
        let loaded = s.op(Op::Load { mem, addr: p }, 128);
        let (a, b) = (s.k(a, 128), s.k(b, 128));
        let part = packed(&mut s, op, 32, &[a, b]);
        let sum = packed(&mut s, X86FloatOp::PackedAdd, 32, &[loaded, part]);
        let low = extract(&mut s, sum, 0, 32);
        let mut function = s.returning(low);
        assert!(run(&mut function));
        let root = crate::decompile::rules::tests::returned(&function, 0);
        let Op::Intrinsic { args, .. } = &function.value(root).op else {
            panic!("{op:?}");
        };
        let found = match function.value(args[1]).op {
            Op::Const(constant) => Some(constant.get()),
            _ => None,
        };
        assert_eq!(found, known, "{op:?}");
    }
}

/// Every lane goes from one array to another: vector code, as is.
#[test]
fn packed_code_no_lane_is_read_of_stays() {
    let mut s = Sketch::new();
    let mem = s.memory();
    let (p, q) = (s.int(64), s.int(64));
    let a = s.op(Op::Load { mem, addr: p }, 128);
    let two = s.k(ONES, 128);
    let product = packed(&mut s, X86FloatOp::PackedMultiply, 32, &[a, two]);
    s.place(
        Op::Store {
            mem_in: mem,
            addr: q,
            v: product,
        },
        0,
        Class::Mem,
    );
    s.returns(0, &[]);
    let mut function = s.finish();
    assert!(!run(&mut function));
}

/// A register a return hands on whole is not computed again by lanes.
#[test]
fn a_register_that_is_returned_keeps_its_operation() {
    let mut s = Sketch::new();
    let (a, b) = (s.int(128), s.int(128));
    let sum = packed(&mut s, X86FloatOp::PackedAdd, 32, &[a, b]);
    let y = extract(&mut s, sum, 32, 32);
    s.returns(0, &[sum, y]);
    let mut function = s.finish();
    run(&mut function);
    assert_eq!(packed_left(&function), 1);
    assert!(matches!(function.value(sum).op, Op::Intrinsic { .. }));
}

/// `movsd; andps; movsd` with a double's mask changes one double in memory,
/// not two floats.
#[test]
fn the_absolute_value_of_a_double_stays_one_lane() {
    let mut s = Sketch::new();
    let mem = s.memory();
    let p = s.int(64);
    let low = s.op(Op::Load { mem, addr: p }, 64);
    let wide = s.op(
        Op::Ext {
            signed: false,
            v: low,
        },
        128,
    );
    let mask = s.k(u128::from(u64::MAX >> 1), 128);
    let absolute = s.bin(BinaryOp::And, wide, mask, 128);
    let stored = extract(&mut s, absolute, 0, 64);
    s.place(
        Op::Store {
            mem_in: mem,
            addr: p,
            v: stored,
        },
        0,
        Class::Mem,
    );
    s.returns(0, &[]);
    let mut function = s.finish();
    run(&mut function);
    for block in &function.blocks {
        for &id in &block.body {
            if let Op::Store { v, .. } = function.value(id).op {
                assert_eq!(function.value(v).bits, 64);
            }
        }
    }
}

/// A call an exception table protects, with the registers its landing pad
/// starts with.
fn protected(mem: MemId, preserved: Vec<Arg>) -> Box<CallSite> {
    Box::new(CallSite {
        target: Target::Direct { address: 0x2000 },
        convention: None,
        args: Vec::new(),
        mem,
        link_address: None,
        assumption: None,
        preserved: preserved.into(),
        stack: Vec::new(),
    })
}

/// A value only a protected call's record names may be removed; its entry
/// then names none. The entries that remain are read whole, the lanes of
/// other registers are split as without the call.
#[test]
fn a_removed_register_of_a_protected_call_is_no_value() {
    for tail in [false, true] {
        for held in [false, true] {
            let mut s = Sketch::new();
            let mem = s.memory();
            let (a, b) = (s.int(128), s.int(128));
            let product = packed(&mut s, X86FloatOp::PackedMultiply, 32, &[a, b]);
            let var = s.var(
                Variable::Register {
                    root: "held".into(),
                },
                128,
                Class::Int,
            );
            let entry = |value| Arg {
                loc: ArgLoc::Register(var),
                value,
                written: false,
                spare: false,
                elsewhere: false,
                for_more: false,
                carried: false,
                copied: false,
                moved_back: false,
            };
            let mut registers = vec![entry(ValueId::MAX)];
            if held {
                registers.push(entry(product));
            }
            let site = protected(mem, registers);
            assert_eq!(site.preserved.recorded(), 1 + usize::from(held));
            assert_eq!(site.preserved.iter().count(), usize::from(held));
            let lane = extract(&mut s, product, 32, 32);
            let out = s.int(64);
            let stored = s.place(
                Op::Store {
                    mem_in: mem,
                    addr: out,
                    v: lane,
                },
                0,
                Class::Mem,
            );
            if tail {
                let var = s.var(Variable::Memory, 0, Class::Mem);
                s.terminate(
                    0,
                    Terminator::TailCall {
                        site,
                        values: vec![(RetLoc::Memory(var), stored)],
                    },
                );
            } else {
                s.place(Op::Call(site), 0, Class::Tuple);
                s.returns(0, &[stored]);
            }
            let mut function = s.finish();
            assert_eq!(run(&mut function), !held, "tail {tail}");
            assert_eq!(packed_left(&function), usize::from(held), "tail {tail}");
        }
    }
}

/// Masks that are ORed and tested lane by lane are relations of the lanes,
/// with the values the registers gave for every relation, a NaN included;
/// one that also chooses lanes stays a mask.
#[test]
fn tested_masks_are_relations() {
    use crate::ir::X86ComparePredicate::*;
    let mut rng = Rng(0x666c_3400);
    for predicate in [
        Equal,
        Less,
        LessEqual,
        Unordered,
        NotEqual,
        NotLess,
        NotLessEqual,
        Ordered,
    ] {
        for (chooses, equal) in [(false, true), (false, false), (true, true)] {
            let mut s = Sketch::new();
            let mem = s.memory();
            let (p, q) = (s.int(64), s.int(64));
            let r = s.int(64);
            let [a, b, c] = [p, q, r].map(|addr| s.op(Op::Load { mem, addr }, 128));
            let first = packed(
                &mut s,
                X86FloatOp::PackedCompareMask { predicate },
                32,
                &[a, b],
            );
            let second = packed(
                &mut s,
                X86FloatOp::PackedCompareMask { predicate },
                32,
                &[c, a],
            );
            let both = s.op(Op::Bin(BinaryOp::Or, first, second), 128);
            let count = s.k(64, 128);
            let shifted = s.op(Op::Bin(BinaryOp::ShiftRight, both, count), 128);
            let (x, y) = (extract(&mut s, both, 0, 32), extract(&mut s, both, 32, 32));
            let z = extract(&mut s, shifted, 0, 32);
            let any = s.op(Op::Bin(BinaryOp::Or, x, y), 32);
            let any = s.op(Op::Bin(BinaryOp::Or, any, z), 32);
            let zero = s.k(0, 32);
            let test = s.cmp(if equal { Pred::Eq } else { Pred::Ne }, any, zero);
            let mut results = vec![test, x];
            if chooses {
                results.push(s.op(Op::Bin(BinaryOp::And, both, b), 128));
            }
            s.returns(0, &results);
            let before = s.finish();
            let mut after = before.clone();
            // Beside a mask that stays, a lane may still be read past the shift.
            assert!(run(&mut after) || chooses, "{predicate:?}");
            assert_eq!(packed_left(&after), if chooses { 2 } else { 0 });
            after.validate().unwrap();
            for _ in 0..200 {
                let live: Vec<V> = before
                    .vars
                    .iter()
                    .map(|var| match (var.class, var.bits) {
                        (Class::Mem, _) => V::Mem(0),
                        // Near ones share lanes, among many are NaNs.
                        _ => {
                            let words = if rng.below(2) == 0 { 6 } else { 4096 };
                            V::Int(Some(0x5000 + 4 * u128::from(rng.below(words))))
                        }
                    })
                    .collect();
                assert_eq!(seen(&before, &live), seen(&after, &live), "{predicate:?}");
            }
        }
    }
}

/// Sixteen bytes copied whole stay one move, unless two or more of their
/// lanes are computed with besides.
#[test]
fn a_copy_is_split_where_its_lanes_are_numbers() {
    for lanes in 0..4 {
        let mut s = Sketch::new();
        let mem = s.memory();
        let (p, q) = (s.int(64), s.int(64));
        let v = s.op(Op::Load { mem, addr: p }, 128);
        let store = s.place(
            Op::Store {
                mem_in: mem,
                addr: q,
                v,
            },
            0,
            Class::Mem,
        );
        let mut sum = s.int(32);
        for lane in 0..lanes {
            let x = extract(&mut s, v, 32 * lane, 32);
            sum = float(&mut s, X86FloatOp::Add, 32, &[sum, x], 32);
        }
        s.returns(0, &[store, sum]);
        let mut function = s.finish();
        run(&mut function);
        let stores = function
            .blocks
            .iter()
            .flat_map(|block| &block.body)
            .filter(|&&id| matches!(function.value(id).op, Op::Store { .. }))
            .count();
        assert_eq!(stores, if lanes > 1 { 4 } else { 1 }, "{lanes}");
    }
}

/// A vector register whose lanes were taken before a call still holds them
/// at the call. It keeps its value there and the note that instructions read
/// it, and no other reader sees the packed operation. A register written for
/// the call alone may be an argument and is read whole; so is one the
/// function returns.
#[test]
fn a_register_left_over_at_a_call_is_no_reader() {
    for (spare, returned, low) in [
        (true, false, false),
        (true, true, false),
        (false, false, false),
        (false, false, true),
    ] {
        let mut s = Sketch::new();
        let mem = s.memory();
        let (a, b) = (s.int(128), s.int(128));
        let product = packed(&mut s, X86FloatOp::PackedMultiply, 32, &[a, b]);
        let (x, y) = (
            extract(&mut s, product, 0, 32),
            extract(&mut s, product, 32, 32),
        );
        let sum = float(&mut s, X86FloatOp::Add, 32, &[x, y], 32);
        // The sum is left in the low lane of the register, or the register is
        // as the packed operation left it.
        let held = if low {
            s.op(
                Op::Insert {
                    lo: 0,
                    into: product,
                    v: sum,
                },
                128,
            )
        } else {
            product
        };
        let var = s.var(
            Variable::Register {
                root: "xmm1".into(),
            },
            128,
            Class::Int,
        );
        let mut site = protected(mem, Vec::new());
        site.convention = Some(crate::ir::CallConvention::MicrosoftX64);
        site.args = vec![Arg {
            loc: ArgLoc::Register(var),
            value: held,
            written: true,
            spare,
            elsewhere: false,
            for_more: false,
            carried: false,
            copied: false,
            moved_back: false,
        }];
        let call = s.place(Op::Call(site), 0, Class::Tuple);
        let mut results = vec![sum];
        if returned {
            results.push(product);
        }
        s.returns(0, &results);
        let mut function = s.finish();
        let apart = (spare || low) && !returned;
        assert_eq!(run(&mut function), apart, "{spare} {returned} {low}");
        let scalar = function
            .values
            .iter()
            .filter(|value| {
                matches!(&value.op, Op::Intrinsic { args, .. }
                    if value.bits == 32 && args.len() == 2)
            })
            .count();
        assert_eq!(scalar, if apart { 3 } else { 1 });
        let Op::Call(site) = &function.value(call).op else {
            panic!("the call stays");
        };
        assert_eq!(site.args[0].value, held);
        if apart && !low {
            assert!(function.split_reads.contains(&product));
        }
    }
}
