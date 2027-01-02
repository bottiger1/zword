use super::*;
use crate::decompile::hir::{Arg, CallSite, Class, Preserved, RetLoc, Target};
use crate::decompile::rules::tests::Sketch;
use crate::ir::BinaryOp;

/// A routine under construction: `rsp` at entry is the function's.
struct Code {
    sketch: Sketch,
    sp: ValueId,
    sp_var: VarId,
    mem: ValueId,
}

impl Code {
    fn new() -> Self {
        let mut sketch = Sketch::new();
        let (sp, sp_var) = register(&mut sketch, "rsp");
        let mem = sketch.memory();
        Self {
            sketch,
            sp,
            sp_var,
            mem,
        }
    }

    /// `rsp - below`.
    fn slot(&mut self, below: i64) -> ValueId {
        let offset = self.sketch.k((-below) as u128, 64);
        self.sketch.bin(BinaryOp::Add, self.sp, offset, 64)
    }

    fn store(&mut self, below: i64, v: ValueId) {
        let addr = self.slot(below);
        self.store_at(addr, v);
    }

    fn store_at(&mut self, addr: ValueId, v: ValueId) {
        let mem = self.mem;
        self.mem = (self.sketch).place(
            Op::Store {
                mem_in: mem,
                addr,
                v,
            },
            0,
            Class::Mem,
        );
    }

    /// Stores 64 bits that are no address.
    fn set(&mut self, below: i64) {
        let v = self.sketch.k(5, 64);
        self.store(below, v);
    }

    fn load(&mut self, below: i64, bits: u16) -> ValueId {
        let addr = self.slot(below);
        let mem = self.mem;
        self.sketch.op(Op::Load { mem, addr }, bits)
    }

    /// Calls a function with `args`, at an instruction of its own.
    /// Returns where.
    fn call(&mut self, args: &[ValueId]) -> u64 {
        let at = self.sketch.insn();
        let args = (args.iter().enumerate())
            .map(|(index, &value)| {
                let root = ["rdi", "rsi"][index].to_owned();
                let var = self.sketch.var(Variable::Register { root }, 64, Class::Int);
                Arg {
                    loc: ArgLoc::Register(var),
                    value,
                    written: true,
                    spare: false,
                    elsewhere: false,
                    for_more: false,
                    carried: false,
                    copied: false,
                    moved_back: false,
                }
            })
            .collect();
        self.sketch.op(
            Op::Call(Box::new(CallSite {
                target: Target::Direct { address: 0x9000 },
                convention: None,
                args,
                mem: self.mem,
                link_address: None,
                assumption: None,
                preserved: Preserved::default(),
                stack: Vec::new(),
            })),
            64,
        );
        self.sketch.insn();
        self.sketch.function.insns[at as usize].address
    }

    /// Ends `block` by going on at `target`, with rsp as it was.
    fn goes_to(&mut self, block: u32, target: u64) {
        let values = vec![(RetLoc::Integer(self.sp_var), self.sp)];
        self.sketch.terminate(
            block,
            Terminator::Unrecovered {
                target: Some(target),
                targets: Vec::new(),
                values,
            },
        );
    }

    fn returns(mut self, block: u32, values: &[ValueId]) -> Function {
        self.sketch.returns(block, values);
        self.sketch.finish()
    }
}

fn register(sketch: &mut Sketch, root: &str) -> (ValueId, VarId) {
    let value = sketch.int(64);
    let Op::LiveIn(var) = sketch.function.values[value as usize].op else {
        unreachable!("an entry value");
    };
    sketch.function.vars[usize::from(var)].variable = Variable::Register {
        root: root.to_owned(),
    };
    (value, var)
}

const PAD: u64 = 0x5000;
const OTHER: u64 = 0x6000;

fn placed_entry() -> Entry {
    Entry {
        registers: vec![("rsp".to_owned(), Held::Frame(0))],
        var_number_base: 0,
    }
}

fn found(body: &Function, pads: &[(u64, &Function, &[u64])]) -> Vec<Vec<Bytes>> {
    let entry = placed_entry();
    let mut routines = vec![Routine {
        address: None,
        function: body,
        sites: &[],
        entry: None,
    }];
    routines.extend(pads.iter().map(|&(address, function, sites)| Routine {
        address: Some(address),
        function,
        sites,
        entry: Some(&entry),
    }));
    shared(&routines)
}

/// A body that calls, goes on in its second block (0x1100), and there reads
/// 8 bytes at each of `reads` after setting each of `sets`.
fn body(sets: &[i64], reads: &[i64]) -> (Function, u64) {
    let mut code = Code::new();
    let at = code.call(&[]);
    let next = code.sketch.block();
    code.sketch.terminate(0, Terminator::Jump(next));
    sets.iter().for_each(|&below| code.set(below));
    let read: Vec<ValueId> = reads.iter().map(|&below| code.load(below, 64)).collect();
    (code.returns(next, &read), at)
}

/// A pad that sets 8 bytes at each of `sets` and goes on in the body's
/// second block.
fn pad(sets: &[i64]) -> Function {
    let mut code = Code::new();
    sets.iter().for_each(|&below| code.set(below));
    code.goes_to(0, 0x1100);
    code.sketch.finish()
}

/// `catch (..) { q = ..; } use(q);`: the handler's store is the value the
/// body reads. What the body does not read, or writes first, stays the
/// pad's.
#[test]
fn a_slot_a_pad_sets_and_the_body_reads_is_shared() {
    let (reads, at) = body(&[], &[0x40]);
    let pad = pad(&[0x40, 0x50]);
    let bytes = vec![(-0x40, -0x38)];
    assert_eq!(
        found(&reads, &[(PAD, &pad, &[at])]),
        [bytes.clone(), bytes.clone()]
    );
    let (sets, at) = body(&[0x40], &[0x40]);
    let none: [Vec<Bytes>; 2] = [vec![], vec![]];
    assert_eq!(found(&sets, &[(PAD, &pad, &[at])]), none);
    let (neither, at) = body(&[], &[0x30]);
    assert_eq!(found(&neither, &[(PAD, &pad, &[at])]), none);
}

/// Only the bytes both take are shared, where the widths differ.
#[test]
fn a_part_of_a_slot_is_shared() {
    let (reads, at) = body(&[], &[0x44]);
    let found = found(&reads, &[(PAD, &pad(&[0x40]), &[at])]);
    assert_eq!(found, [vec![(-0x40, -0x3c)], vec![(-0x40, -0x3c)]]);
}

/// The body's store in front of a call is read by the pad of that call, and
/// by no pad of another call when it is written again between the two.
#[test]
fn a_slot_the_body_sets_and_the_pad_of_the_next_call_reads_is_shared() {
    let mut code = Code::new();
    code.set(0x40);
    let first = code.call(&[]);
    code.set(0x40);
    let second = code.call(&[]);
    code.set(0x48);
    let body = code.returns(0, &[]);
    let mut code = Code::new();
    let read = code.load(0x40, 64);
    let other = code.load(0x48, 64);
    let pad = code.returns(0, &[read, other]);
    let bytes = vec![(-0x40, -0x38)];
    // The store to 0x48 is behind both calls.
    for at in [first, second] {
        assert_eq!(
            found(&body, &[(PAD, &pad, &[at])]),
            [bytes.clone(), bytes.clone()]
        );
    }
    assert_eq!(
        found(&body, &[(PAD, &pad, &[])]),
        [Vec::<Bytes>::new(), vec![]]
    );
}

/// One pad sets what a routine it goes on in reads, or what the pad of its
/// own call reads: the body has no part in it.
#[test]
fn two_routines_share_a_slot() {
    let (body, at) = body(&[0x40], &[0x40]);
    let mut code = Code::new();
    let read = code.load(0x40, 64);
    let reader = code.returns(0, &[read]);
    let mut code = Code::new();
    code.set(0x40);
    code.goes_to(0, OTHER);
    let goes = code.sketch.finish();
    let bytes = vec![(-0x40, -0x38)];
    let expected = [vec![], bytes.clone(), bytes];
    assert_eq!(
        found(&body, &[(PAD, &goes, &[at]), (OTHER, &reader, &[])]),
        expected
    );
    let mut code = Code::new();
    code.set(0x40);
    let inner = code.call(&[]);
    let calls = code.returns(0, &[]);
    assert_eq!(
        found(&body, &[(PAD, &calls, &[at]), (OTHER, &reader, &[inner])]),
        expected
    );
}

/// A callee that was given the address of an object may read and write all
/// of it, up to the next address handed on: also the callee of another
/// routine, and later.
#[test]
fn an_object_a_callee_has_the_address_of_is_shared() {
    let mut code = Code::new();
    let object = code.slot(0x40);
    let next = code.slot(0x20);
    let at = code.call(&[object, next]);
    let second = code.sketch.block();
    code.sketch.terminate(0, Terminator::Jump(second));
    code.call(&[]);
    let body = code.returns(second, &[]);
    let found = found(&body, &[(PAD, &pad(&[0x50, 0x38]), &[at])]);
    assert_eq!(found, [vec![(-0x38, -0x30)], vec![(-0x38, -0x30)]]);
}

/// An address with an index may be any byte: what it reads may be each slot,
/// and a store through it ends no value.
#[test]
fn an_unknown_address_in_the_frame_reads_all_and_ends_nothing() {
    let (reads, at) = body(&[], &[0x40]);
    let mut code = Code::new();
    code.set(0x40);
    let index = code.sketch.int(64);
    let base = code.slot(0x80);
    let addr = code.sketch.bin(BinaryOp::Add, base, index, 64);
    let v = code.sketch.k(7, 64);
    code.store_at(addr, v);
    code.goes_to(0, 0x1100);
    let pad = code.sketch.finish();
    let bytes = vec![(-0x40, -0x38)];
    assert_eq!(
        found(&reads, &[(PAD, &pad, &[at])]),
        [bytes.clone(), bytes.clone()]
    );
    // The other way round: the body's indexed read.
    let mut code = Code::new();
    let at = code.call(&[]);
    let next = code.sketch.block();
    code.sketch.terminate(0, Terminator::Jump(next));
    let index = code.sketch.int(64);
    let base = code.slot(0x80);
    let addr = code.sketch.bin(BinaryOp::Add, base, index, 64);
    let mem = code.mem;
    let read = code.sketch.op(Op::Load { mem, addr }, 64);
    let body = code.returns(next, &[read]);
    assert_eq!(
        found(&body, &[(PAD, &self::pad(&[0x40]), &[at])]),
        [bytes.clone(), bytes]
    );
}

/// A pad whose stack pointer is not known addresses no known slot.
#[test]
fn a_pad_without_a_place_in_the_frame_may_read_every_slot() {
    let mut code = Code::new();
    code.set(0x40);
    let at = code.call(&[]);
    let body = code.returns(0, &[]);
    let mut code = Code::new();
    let read = code.load(-0x10, 64);
    let pad = code.returns(0, &[read]);
    let routines = [
        Routine {
            address: None,
            function: &body,
            sites: &[],
            entry: None,
        },
        Routine {
            address: Some(PAD),
            function: &pad,
            sites: &[at],
            entry: None,
        },
    ];
    assert_eq!(shared(&routines), [vec![(-0x40, -0x38)], Vec::new()]);
}

/// `catch (..) { f(1, 2, 3, 4, 5, 6, 7); }` in a function that calls `alloca`:
/// the pad pushes the seventh argument below its `rsp`, which is no place of
/// the function's frame, whatever slots of the function have that offset.
#[test]
fn what_a_pad_without_a_place_in_the_frame_pushes_is_its_own() {
    let (body, at) = body(&[], &[0x10]);
    let mut code = Code::new();
    code.set(0x10);
    let argument = code.slot(0x10);
    code.call(&[argument]);
    code.goes_to(0, 0x1100);
    let pad = code.sketch.finish();
    let routines = [
        Routine {
            address: None,
            function: &body,
            sites: &[],
            entry: None,
        },
        Routine {
            address: Some(PAD),
            function: &pad,
            sites: &[at],
            entry: None,
        },
    ];
    assert_eq!(shared(&routines), [Vec::new(), Vec::new()]);
}

/// Where a routine ends by a jump to an address nobody knows, each of the
/// others may go on.
#[test]
fn an_unknown_way_out_leads_everywhere() {
    let (reads, at) = body(&[], &[0x40]);
    let mut code = Code::new();
    code.set(0x40);
    code.sketch.terminate(
        0,
        Terminator::Unrecovered {
            target: None,
            targets: Vec::new(),
            values: Vec::new(),
        },
    );
    let pad = code.sketch.finish();
    let bytes = vec![(-0x40, -0x38)];
    // The body's first block comes before its read.
    assert_eq!(found(&reads, &[(PAD, &pad, &[at])]), [bytes.clone(), bytes]);
}
