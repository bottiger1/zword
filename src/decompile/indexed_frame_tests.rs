//! Which frame addresses with an index may reach a slot the text shows by a
//! name of its own (`indexed_frame`). The frames are those of source like
//! `int numbers[4]; numbers[i] = x;` beside `int kept` on the stack, and of
//! `seen[c - '0']`, where the constant is 48 elements below the array.

use super::hir::{Arg, ArgLoc, CallSite, Class, Op, RetLoc, Target, Terminator, ValueId, VarId};
use super::indexed_frame::{Facts, IndexedFrame, Slot, indexed_frame};
use super::rules::tests::Sketch;
use crate::ir::BinaryOp;

fn site(mem: ValueId) -> CallSite {
    CallSite {
        target: Target::Direct { address: 0x2000 },
        convention: None,
        args: Vec::new(),
        mem,
        link_address: None,
        assumption: None,
        preserved: Default::default(),
        stack: Vec::new(),
    }
}

/// A return with the stack pointer at `at`.
fn returned(sp: VarId, at: ValueId) -> Terminator {
    Terminator::Return {
        values: vec![(RetLoc::Preserved(sp), at)],
        target: None,
        stack_pop_bytes: 0,
    }
}

/// A frame, 0x60 bytes below the entry stack pointer.
struct Frame {
    sketch: Sketch,
    sp: VarId,
    entry: ValueId,
    memory: ValueId,
}

impl Frame {
    fn new() -> Self {
        let mut sketch = Sketch::new();
        let entry = sketch.int(64);
        let memory = sketch.memory();
        let Op::LiveIn(sp) = sketch.function.values[entry as usize].op else {
            unreachable!()
        };
        sketch.function.lowest_stack_pointer = Some(-0x60);
        sketch.function.blocks[0].term = returned(sp, entry);
        Self {
            sketch,
            sp,
            entry,
            memory,
        }
    }

    /// `rsp + offset`.
    fn at(&mut self, offset: i64) -> ValueId {
        let offset = self.sketch.k(offset as u64 as u128, 64);
        self.sketch.bin(BinaryOp::Add, self.entry, offset, 64)
    }

    /// `rsp + offset + i * 4` for a new `i`.
    fn indexed(&mut self, offset: i64) -> ValueId {
        let base = self.at(offset);
        let index = self.sketch.int(64);
        let two = self.sketch.k(2, 8);
        let scaled = self.sketch.bin(BinaryOp::ShiftLeft, index, two, 64);
        self.sketch.bin(BinaryOp::Add, base, scaled, 64)
    }

    fn load(&mut self, addr: ValueId) -> ValueId {
        let mem = self.memory;
        self.sketch.op(Op::Load { mem, addr }, 32)
    }

    fn store(&mut self, addr: ValueId) {
        let v = self.sketch.int(32);
        let mem_in = self.memory;
        self.memory = self
            .sketch
            .place(Op::Store { mem_in, addr, v }, 0, Class::Mem);
    }

    /// The join of `inputs`.
    fn phi(&mut self, inputs: &[ValueId]) -> ValueId {
        let sp = self.sp;
        let inputs = inputs.iter().map(|&input| (0, input)).collect();
        self.sketch.op(Op::Phi { var: sp, inputs }, 64)
    }

    /// `next` comes to `phi` round a loop.
    fn back(&mut self, phi: ValueId, next: ValueId) {
        let Op::Phi { inputs, .. } = &mut self.sketch.function.values[phi as usize].op else {
            unreachable!()
        };
        let mut all = inputs.to_vec();
        all.push((0, next));
        *inputs = all.into();
    }

    /// A call made with the stack pointer at `at`.
    fn call(&mut self, at: i64) -> ValueId {
        let value = self.at(at);
        let site = CallSite {
            args: vec![Arg {
                loc: ArgLoc::Register(self.sp),
                value,
                written: true,
                spare: false,
                elsewhere: false,
                for_more: false,
                carried: false,
                copied: false,
                moved_back: false,
            }],
            ..site(self.memory)
        };
        self.memory = self.sketch.place(Op::Call(Box::new(site)), 0, Class::Mem);
        self.memory
    }

    fn found(&self, microsoft: bool, saves: &[Slot], reach: Option<(i128, i128)>) -> IndexedFrame {
        let facts = Facts {
            sp: self.sp,
            microsoft,
            saves,
            printed: &[],
            handed: &[],
            checks: &[],
        };
        indexed_frame(&self.sketch.function, &facts, |_, _| reach)
    }
}

/// `numbers[i] = x` with the array at rsp - 0x40 and `kept` at rsp + 0x28.
#[test]
fn an_unbounded_index_may_reach_a_stack_argument() {
    let mut frame = Frame::new();
    let element = frame.indexed(-0x40);
    frame.store(element);
    // Nothing is shown apart yet.
    assert_eq!(frame.found(true, &[], None).unproven(&[]).count(), 0);
    let kept = frame.at(0x28);
    frame.load(kept);
    let found = frame.found(true, &[], None);
    let unproven: Vec<_> = found.unproven(&[]).collect();
    assert_eq!(unproven.len(), 1);
    assert_eq!(unproven[0].bases, [-0x40]);
    assert!(unproven[0].stored_only && !unproven[0].outside);
    // `numbers[i & 3]` reaches 16 bytes, `kept` is not among them.
    let bounded = frame.found(true, &[], Some((-0x40, -0x30)));
    assert_eq!(bounded.unproven(&[]).count(), 0);
    // An index of 0 to 26 reaches 0x68 bytes, up to rsp + 0x28; one more
    // reaches the first byte of `kept`.
    let short = frame.found(true, &[], Some((-0x40, 0x28)));
    assert_eq!(short.unproven(&[]).count(), 0);
    let reaching = frame.found(true, &[], Some((-0x40, 0x29)));
    assert_eq!(reaching.unproven(&[]).count(), 1);
    // A read of an element is no store.
    frame.load(element);
    let read = frame.found(true, &[], None);
    assert!(read.unproven(&[]).all(|address| !address.stored_only));
}

/// The slot of a register's save shows nothing the program computes with;
/// a value the text has in the place of a slot's loads does.
#[test]
fn a_save_is_not_shown_apart_and_a_parked_value_is() {
    let mut frame = Frame::new();
    let element = frame.indexed(-0x40);
    frame.load(element);
    let home = frame.at(8);
    frame.load(home);
    assert_eq!(frame.found(true, &[(8, 8)], None).unproven(&[]).count(), 0);
    assert_eq!(frame.found(true, &[], None).unproven(&[]).count(), 1);
    frame.sketch.function.forwarded_slots.push((-0x50, 4));
    let found = frame.found(true, &[(8, 8)], None);
    assert_eq!(found.unproven(&[]).count(), 1);
}

/// A named slot is reached by another object's index, not by its own.
#[test]
fn an_array_reaches_the_names_beside_it() {
    let mut frame = Frame::new();
    let element = frame.indexed(-0x40);
    frame.load(element);
    let found = frame.found(true, &[], None);
    assert_eq!(found.unproven(&[(-0x40, 0x10)]).count(), 0);
    assert_eq!(found.unproven(&[(-0x40, 0x10), (-0x20, 4)]).count(), 1);
}

/// Where no object starts: `seen[c - '0']` for a structure in the home slot
/// at rsp + 8 is at rsp + 8 - 192, below the frame of 0x60 bytes.
#[test]
fn a_bias_that_leaves_every_object_is_told() {
    let accessed = |base: i64, microsoft: bool, tail: bool, saves: &[Slot], at: Option<i64>| {
        let mut frame = Frame::new();
        if let Some(at) = at {
            let slot = frame.at(at);
            frame.store(slot);
        }
        let element = frame.indexed(base);
        frame.store(element);
        if tail {
            frame.sketch.function.blocks[0].term = Terminator::TailCall {
                site: Box::new(site(frame.memory)),
                values: Vec::new(),
            };
        }
        frame.found(microsoft, saves, None).addresses[0].outside
    };
    let outside =
        |base, microsoft, tail, saves: &[Slot]| accessed(base, microsoft, tail, saves, None);
    assert!(outside(8 - 192, true, false, &[]));
    // The lowest byte of a function that calls nothing holds its array; under
    // Microsoft x64 one that calls, or did until the call became a jump,
    // leaves the 32 bytes there to the callee.
    assert!(!outside(-0x60, true, false, &[]));
    assert!(outside(-0x60, true, true, &[]));
    assert!(outside(-0x41, true, true, &[]));
    assert!(!outside(-0x40, true, true, &[]));
    assert!(!outside(-0x60, false, true, &[]));
    // A slot the function keeps there itself: it left nothing to a callee.
    assert!(!accessed(-0x60, true, true, &[], Some(-0x58)));
    assert!(accessed(-0x60, true, true, &[], Some(-0x40)));
    // The red zone of System V.
    assert!(!outside(-0x60 - 128, false, false, &[]));
    assert!(outside(-0x60 - 129, false, false, &[]));
    // The return address, and a register's save.
    assert!(outside(0, true, false, &[]) && outside(7, false, false, &[]));
    assert!(!outside(8, true, false, &[]));
    assert!(outside(-0x10, true, false, &[(-0x10, 8)]));
    assert!(!outside(-0x18, true, false, &[(-0x10, 8)]));
}

/// A callee has the 32 bytes above the stack pointer it is called with. The
/// stack probe is called before the frame is allocated, so an array may start
/// at the lowest byte of the frame.
#[test]
fn a_call_before_the_allocation_is_left_nothing_in_the_frame() {
    let outside = |calls: &[i64], microsoft: bool| {
        let mut frame = Frame::new();
        for &at in calls {
            frame.call(at);
        }
        let element = frame.indexed(-0x60);
        frame.store(element);
        frame.found(microsoft, &[], None).addresses[0].outside
    };
    assert!(!outside(&[-8], true));
    assert!(outside(&[-0x60], true));
    assert!(outside(&[-8, -0x60], true));
    assert!(!outside(&[-0x60], false));
}

/// `numbers[i++]` with the step before the access is at `numbers - 4 + (i + 1)
/// * 4`, and a loop from 2 reads `numbers[i - 2]` from the start of the array.
#[test]
fn a_constant_of_the_index_is_no_bias() {
    let outside = |constant: i64, step: i64, first: Option<i64>| {
        let mut frame = Frame::new();
        let index = frame.sketch.int(32);
        let index = match first {
            Some(first) => {
                let first = frame.sketch.k(first as u128, 32);
                frame.phi(&[index, first])
            }
            None => index,
        };
        let step = frame.sketch.k(u128::from(step as u32), 32);
        let stepped = frame.sketch.bin(BinaryOp::Add, index, step, 32);
        let wide = frame.sketch.op(
            Op::Ext {
                signed: true,
                v: stepped,
            },
            64,
        );
        let two = frame.sketch.k(2, 8);
        let scaled = frame.sketch.bin(BinaryOp::ShiftLeft, wide, two, 64);
        let base = frame.at(constant);
        let element = frame.sketch.bin(BinaryOp::Add, base, scaled, 64);
        frame.store(element);
        frame.found(true, &[], None).addresses[0].outside
    };
    assert!(outside(-0x64, 0, None));
    assert!(!outside(-0x64, 1, None));
    assert!(outside(-0x68, 1, None));
    assert!(outside(-0x64, -1, None));
    assert!(!outside(-0x68, 0, Some(2)));
    assert!(!outside(-0x68, 1, Some(1)));
    assert!(outside(-0x68, 0, Some(1)));
    // `p.n[c - '0']` for a structure on the stack, `c` from '0' in a loop: the
    // constant leads out of the frame, to a slot with a name of its own.
    assert!(outside(0x28 - 192, 0, Some(48)));
    assert!(outside(0x28 - 192, 48, None));
    assert!(!outside(-0x20 - 192, 0, Some(48)));
    // An index that starts at the array does not make another one biased.
    assert!(!outside(-0x60, -1, None));
}

/// `(end - (rsp + 0x1c) - 4) >> 2` counts the elements up to `end`, which is
/// `rsp + 0x20 + i * 4`: the stack pointer cancels, and the 0 left is no
/// address of the return address.
#[test]
fn a_distance_is_no_address() {
    let mut frame = Frame::new();
    let end = frame.indexed(0x20);
    let next = frame.at(0x1c);
    let distance = frame.sketch.bin(BinaryOp::Subtract, end, next, 64);
    let four = frame.sketch.k(4, 64);
    let distance = frame.sketch.bin(BinaryOp::Subtract, distance, four, 64);
    let two = frame.sketch.k(2, 8);
    let count = frame.sketch.bin(BinaryOp::ShiftRight, distance, two, 64);
    frame.sketch.bin(BinaryOp::Add, count, four, 64);
    assert!(frame.found(false, &[], None).addresses.is_empty());
    // The end itself is one where the function reads there.
    frame.load(end);
    let found = frame.found(false, &[], None);
    assert_eq!(found.addresses.len(), 1);
    assert_eq!(found.addresses[0].bases, [0x20]);
    assert!(!found.addresses[0].outside);
}

/// `rsp - n` below the frame is where `alloca(n)` starts, no element of an
/// array; `numbers[3 - i]` is one.
#[test]
fn an_allocation_is_no_element() {
    let mut frame = Frame::new();
    let below = frame.at(-0x60);
    let size = frame.sketch.int(64);
    let start = frame.sketch.bin(BinaryOp::Subtract, below, size, 64);
    let kept = frame.at(0x28);
    frame.load(kept);
    let bottom = frame.at(-0x60);
    frame.load(bottom);
    let mask = frame.sketch.k(0xffff_ffff_ffff_fff0, 64);
    frame.sketch.bin(BinaryOp::And, start, mask, 64);
    assert!(frame.found(false, &[], None).addresses.is_empty());
    let last = frame.at(-0x34);
    let element = frame.sketch.bin(BinaryOp::Subtract, last, size, 64);
    frame.load(element);
    assert_eq!(frame.found(false, &[], None).unproven(&[]).count(), 1);
}

/// `p = c ? a : b; p[i] = x` over arrays at rsp - 0x40 and rsp - 0x20.
#[test]
fn an_index_on_a_chosen_address_starts_at_each() {
    let mut frame = Frame::new();
    let (first, second) = (frame.at(-0x40), frame.at(-0x20));
    let chosen = frame.phi(&[first, second]);
    let member = frame.sketch.k(8, 64);
    let member = frame.sketch.bin(BinaryOp::Add, chosen, member, 64);
    frame.load(member);
    // `p->second` adds no index.
    assert_eq!(frame.found(true, &[], None).addresses, []);
    let index = frame.sketch.int(64);
    let element = frame.sketch.bin(BinaryOp::Add, member, index, 64);
    frame.store(element);
    let found = frame.found(true, &[], None);
    assert_eq!(found.addresses.len(), 1);
    assert_eq!(found.addresses[0].bases, [-0x38, -0x18]);
    // Either array may be indexed into the other.
    assert_eq!(found.unproven(&[(-0x40, 0x10)]).count(), 1);
    assert_eq!(found.unproven(&[(-0x40, 0x40)]).count(), 0);
}

/// `*p++` moves the address, and a loop that swaps two buffers does not.
#[test]
fn a_stepped_address_is_an_index_and_a_swapped_one_is_not() {
    let mut frame = Frame::new();
    let start = frame.at(-0x40);
    let pointer = frame.phi(&[start]);
    let four = frame.sketch.k(4, 64);
    let next = frame.sketch.bin(BinaryOp::Add, pointer, four, 64);
    frame.back(pointer, next);
    frame.store(pointer);
    let found = frame.found(true, &[], None);
    assert_eq!(found.addresses.len(), 1);
    assert_eq!(found.addresses[0].bases, [-0x40]);

    let mut frame = Frame::new();
    let (one, two) = (frame.at(-0x40), frame.at(-0x20));
    let (current, other) = (frame.phi(&[one]), frame.phi(&[two]));
    frame.back(current, other);
    frame.back(other, current);
    let four = frame.sketch.k(4, 64);
    let member = frame.sketch.bin(BinaryOp::Add, current, four, 64);
    frame.store(member);
    assert_eq!(frame.found(true, &[], None).addresses, []);
}

/// A part of another function is entered in the middle of its frame, as is a
/// landing pad: the eight bytes at the stack pointer hold whatever the owner
/// keeps there. A return from another depth, or none, says as much.
#[test]
fn a_return_shows_the_return_address() {
    let mut frame = Frame::new();
    let element = frame.indexed(0);
    frame.store(element);
    assert!(frame.found(false, &[], None).addresses[0].outside);
    let above = frame.at(0x68);
    let returns = std::mem::replace(
        &mut frame.sketch.function.blocks[0].term,
        returned(frame.sp, above),
    );
    assert!(!frame.found(false, &[], None).addresses[0].outside);
    frame.sketch.function.blocks[0].term = Terminator::NoReturn;
    assert!(!frame.found(false, &[], None).addresses[0].outside);
    let Terminator::Return { values, .. } = returns else {
        unreachable!()
    };
    frame.sketch.function.blocks[0].term = Terminator::TailCall {
        site: Box::new(site(frame.memory)),
        values,
    };
    assert!(frame.found(false, &[], None).addresses[0].outside);
}

/// `rsp - 0x28 - n` is an allocation of `n` bytes, and `+ 0x20` is behind the
/// space for a callee: that the constant is a save's says nothing.
#[test]
fn an_allocation_is_not_outside_the_frame() {
    let mut frame = Frame::new();
    let base = frame.at(-8);
    let size = frame.sketch.int(64);
    let allocated = frame.sketch.bin(BinaryOp::Subtract, base, size, 64);
    frame.load(allocated);
    // With a frame of one size it is an index that counts down.
    assert!(frame.found(true, &[(-8, 8)], None).addresses[0].outside);
    frame.sketch.function.lowest_stack_pointer = None;
    assert!(!frame.found(true, &[(-8, 8)], None).addresses[0].outside);
}
