//! What the frame holds after each rewrite is what it held before it, byte
//! for byte, on random stores and loads; and the stores something may depend
//! on stay.

use super::*;
use crate::decompile::dom::tests::Rng;
use crate::decompile::eval::{Event, V, run_hir_from};
use crate::decompile::rules::tests::Sketch;
use crate::ssa::Variable;

/// A function of `rsp` and another address `p`.
struct Frame {
    s: Sketch,
    memory: ValueId,
    sp: ValueId,
    p: ValueId,
}

impl Frame {
    fn new() -> Self {
        let mut s = Sketch::new();
        let memory = s.memory();
        let sp = s.int(64);
        s.function.vars.last_mut().unwrap().variable = Variable::Register { root: "rsp".into() };
        let p = s.int(64);
        Self { s, memory, sp, p }
    }

    fn at(&mut self, offset: i64) -> ValueId {
        let step = self.s.k(u128::from(offset as u64), 64);
        self.s.bin(BinaryOp::Add, self.sp, step, 64)
    }

    fn store(&mut self, addr: ValueId, v: ValueId) {
        let mem_in = self.memory;
        self.memory = self.s.place(Op::Store { mem_in, addr, v }, 0, Class::Mem);
    }

    fn spill(&mut self, offset: i64, v: ValueId) {
        let addr = self.at(offset);
        self.store(addr, v);
    }

    fn load(&mut self, offset: i64, bits: u16) -> ValueId {
        let (mem, addr) = (self.memory, self.at(offset));
        self.s.op(Op::Load { mem, addr }, bits)
    }

    /// `v` in the low lane of a register, zeros above it.
    fn scalar(&mut self, v: ValueId) -> ValueId {
        self.s.op(Op::Ext { signed: false, v }, 128)
    }

    /// The widths of the stores left, in order.
    fn rewritten(mut self, results: &[ValueId]) -> Vec<u16> {
        self.s.returns(0, results);
        let mut function = self.s.finish();
        rewrite(&mut function);
        function.validate().unwrap();
        widths(&function)
    }
}

/// The rewrite and the removal of what nothing reads after it, as the
/// pipeline runs them. Whether the first changed anything.
fn rewrite(function: &mut Function) -> bool {
    rewrite_of(function, false)
}

fn rewrite_of(function: &mut Function, gnu: bool) -> bool {
    let changed = run(function, gnu);
    if changed {
        let records = crate::decompile::simplify::records_of(function);
        crate::decompile::dce::run(function, &records);
        function.recount();
    }
    changed
}

fn widths(function: &Function) -> Vec<u16> {
    let body = function.blocks.iter().flat_map(|block| &block.body);
    body.filter_map(|&id| match function.value(id).op {
        Op::Store { v, .. } => Some(function.value(v).bits),
        _ => None,
    })
    .collect()
}

/// What a run returns, and the bytes its stores write last.
fn seen(function: &Function, live: &[V]) -> (Vec<V>, HashMap<u64, u8>) {
    let trace = run_hir_from(function, 7, 100, Some(live)).unwrap();
    let mut bytes = HashMap::new();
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
    let values = trace.observed.into_iter().map(|(_, value)| value);
    (values.collect(), bytes)
}

#[test]
fn the_frame_holds_what_it_held() {
    let mut rng = Rng(0x666c_3366);
    let (mut dropped, mut split) = (0, 0);
    for case in 0..6000 {
        let mut f = Frame::new();
        let lane: u16 = if rng.below(3) == 0 { 64 } else { 32 };
        let bytes = i64::from(lane / 8);
        let numbers = [f.s.int(lane), f.s.int(lane)];
        let wide = f.s.int(128);
        let mut results = Vec::new();
        for _ in 0..2 + rng.below(8) {
            let slot = -16 * (1 + rng.below(3) as i64);
            let inside = slot + bytes * rng.below(16 / bytes as u64) as i64;
            let number = numbers[rng.below(2) as usize];
            match rng.below(16) {
                0..=3 => {
                    let v = f.scalar(number);
                    f.spill(slot, v);
                }
                4..=6 => f.spill(inside, number),
                7..=10 => {
                    // A copy onto itself, sometimes with another between.
                    let bits = if rng.below(2) == 0 { lane } else { 128 };
                    let at = if bits == lane { inside } else { slot };
                    let held = f.load(at, bits);
                    if rng.below(3) == 0 {
                        let other = -16 * (1 + rng.below(3) as i64);
                        f.spill(other + bytes, number);
                    }
                    f.spill(at, held);
                }
                11 | 12 => results.push(f.load(inside, lane)),
                13 => f.store(f.p, number),
                14 if rng.below(3) == 0 => f.spill(slot, wide),
                14 if rng.below(3) == 0 => results.push(f.load(slot, 128)),
                // Across two lanes or two slots.
                _ if rng.below(6) == 0 => f.spill(inside + bytes / 2, number),
                _ => results.push(f.load(inside, lane)),
            }
        }
        // What each lane holds in the end.
        for at in 0..48 / bytes {
            results.push(f.load(-48 + at * bytes, lane));
        }
        f.s.returns(0, &results);
        let before = f.s.finish();
        let mut after = before.clone();
        if !rewrite(&mut after) {
            continue;
        }
        after
            .validate()
            .unwrap_or_else(|error| panic!("case {case}: {error}"));
        let count = |function: &Function, wide: bool| {
            let widths = widths(function);
            widths.iter().filter(|&&bits| wide == (bits == 128)).count()
        };
        dropped += usize::from(count(&after, false) < count(&before, false));
        split += usize::from(count(&after, false) > count(&before, false));
        for _ in 0..8 {
            let live: Vec<V> = before
                .vars
                .iter()
                .map(|var| match (&var.variable, var.bits) {
                    (_, 0) => V::Mem(0),
                    (Variable::Register { root }, _) if root == "rsp" => V::Int(Some(0x5040)),
                    // Often into the frame.
                    (_, 64) => V::Int(Some(0x5008 + 4 * u128::from(rng.below(16)))),
                    (_, 32) => V::Int(Some(u128::from(rng.next() as u32))),
                    _ => V::Int(Some(u128::from(rng.next()) << 64 | u128::from(rng.next()))),
                })
                .collect();
            let ((own, old), (new, left)) = (seen(&before, &live), seen(&after, &live));
            assert_eq!(own, new, "case {case}");
            // A store left out wrote what was there.
            for (at, byte) in left {
                assert_eq!(old.get(&at), Some(&byte), "case {case}: {at:#x}");
            }
        }
    }
    assert!(dropped > 500 && split > 500, "{dropped} {split}");
}

#[test]
fn a_copy_onto_itself_is_left_out() {
    let mut f = Frame::new();
    let held = f.load(-0x20, 128);
    let zero = f.s.k(0, 32);
    f.spill(-0x10, zero);
    f.spill(-0x20, held);
    let read = f.load(-0x20, 32);
    assert_eq!(f.rewritten(&[read]), [32]);
}

#[test]
fn a_copy_over_a_store_between_the_two_stays() {
    // Into the slot; through another address, which may be the slot; and to
    // another slot than was read.
    for case in 0..3 {
        let mut f = Frame::new();
        let held = f.load(-0x20, 128);
        let zero = f.s.k(0, 32);
        match case {
            0 => f.spill(-0x18, zero),
            1 => f.store(f.p, zero),
            _ => {}
        }
        f.spill(if case == 2 { -0x30 } else { -0x20 }, held);
        let widths = f.rewritten(&[]);
        assert_eq!(widths.last(), Some(&128), "{case}");
    }
}

#[test]
fn a_copy_an_atomic_instruction_makes_stays() {
    // `lock or [rsp-8], 0` writes back what is there and orders the memory
    // around it. A copy is also not carried over one.
    let mut f = Frame::new();
    let outer = f.load(-0x10, 64);
    let insn = f.s.insn();
    f.s.function.insns[insn as usize].atomic = true;
    let held = f.load(-8, 64);
    f.spill(-8, held);
    f.s.insn();
    f.spill(-0x10, outer);
    assert_eq!(f.rewritten(&[]), [64, 64]);
}

#[test]
fn a_copy_into_a_slot_given_away_stays_in_gnu_code() {
    // `start(&x); x = x;` of a volatile: only the source asks for it. MSVC
    // writes a structure back by itself; a slot whose address stays here is
    // a spilled register; a lane written alone changes the instruction's
    // other bytes.
    for (gnu, given, lane, left) in [
        (true, true, false, 1),
        (false, true, false, 0),
        (true, false, false, 0),
        (true, true, true, 1),
    ] {
        let mut f = Frame::new();
        if given {
            let slot = f.at(-0x20);
            f.store(f.p, slot);
        }
        let held = f.load(-0x20, 32);
        let insn = f.s.insn();
        f.spill(-0x20, held);
        if lane {
            let zero = f.s.k(0, 32);
            f.spill(-0x1c, zero);
            let origins: Vec<_> = (f.s.function.values.iter())
                .filter(|value| matches!(value.op, Op::Store { .. }))
                .map(|value| f.s.function.origins.members(value.origin).to_vec())
                .collect();
            assert_eq!(origins[1], [insn], "one instruction");
            assert_eq!(origins[1], origins[2], "one instruction");
        }
        f.s.returns(0, &[]);
        let mut function = f.s.finish();
        rewrite_of(&mut function, gnu);
        function.validate().unwrap();
        let stores = widths(&function).len() - usize::from(given);
        assert_eq!(stores, left, "{gnu} {given} {lane}");
    }
}

#[test]
fn stores_above_the_return_address_stay() {
    // The caller's memory, which another thread may see.
    let mut f = Frame::new();
    let held = f.load(0x20, 64);
    f.spill(0x20, held);
    let held = f.load(0, 64);
    f.spill(0, held);
    assert_eq!(f.rewritten(&[]), [64, 64]);
}

#[test]
fn a_scalar_is_split_where_its_lanes_are_read() {
    let mut f = Frame::new();
    let x = f.s.int(32);
    let v = f.scalar(x);
    f.spill(-0x20, v);
    let read = f.load(-0x1c, 32);
    assert_eq!(f.rewritten(&[read]), [32; 4]);

    let mut f = Frame::new();
    let x = f.s.int(64);
    let v = f.scalar(x);
    f.spill(-0x20, v);
    let read = f.load(-0x20, 64);
    assert_eq!(f.rewritten(&[read]), [64; 2]);
}

#[test]
fn a_scalar_read_otherwise_stays_whole() {
    // Never read; read whole; by another width; between two lanes.
    let reads: [&[(i64, u16)]; 4] = [
        &[],
        &[(-0x20, 32), (-0x20, 128)],
        &[(-0x20, 32), (-0x20, 64)],
        &[(-0x20, 32), (-0x1e, 32)],
    ];
    for reads in reads {
        let mut f = Frame::new();
        let x = f.s.int(32);
        let v = f.scalar(x);
        f.spill(-0x20, v);
        let results: Vec<_> = reads.iter().map(|&(at, bits)| f.load(at, bits)).collect();
        assert_eq!(f.rewritten(&results), [128], "{reads:?}");
    }
}
