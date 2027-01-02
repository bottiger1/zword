//! Every simplification rule against the reference evaluator.
//!
//! A case builds the pattern a rule rewrites as a one-block function over
//! live-in variables, simplifies a copy, requires that the rule fired, and
//! evaluates the pattern's result before and after with `eval.rs`: for
//! every value of every variable at 8 bits, and for 100,000 seeded random
//! vectors per rule at each of 16, 32 and 64 bits. Constants of a pattern
//! are enumerated like inputs. The expected value never comes from the
//! simplifier: it is the unsimplified pattern, evaluated.

use std::collections::BTreeMap;

use super::*;
use crate::analysis::BoundaryConfidence;
use crate::decompile::conditions::tests::operand;
use crate::decompile::dom;
use crate::decompile::dom::tests::Rng;
use crate::decompile::eval::{self, BlockRun, FlagsValue, V};
use crate::decompile::hir::{
    self, Block, BlockId, BlockKind, Fate, Flag, Function, Insn, RetLoc, Status, Terminator, Var,
    VarId, X86Cc,
};
use crate::decompile::limits::{Budget, WORK_BUDGET};
use crate::decompile::origin::{Basis, InsnIx, OriginTable};
use crate::decompile::simplify::{self, Options, Stats};
use crate::ir::{IR_SCHEMA_VERSION, LiftStatus};

/// A hand-built HIR function for tests.
pub(crate) struct Sketch {
    pub function: Function,
    block: BlockId,
    current: InsnIx,
}

impl Sketch {
    /// A function with one empty block holding one instruction.
    pub(crate) fn new() -> Self {
        let mut sketch = Self {
            function: Function {
                entry: 0x1000,
                source_schema_version: IR_SCHEMA_VERSION,
                status: Status::Complete,
                boundary_confidence: BoundaryConfidence::Unknown,
                insns: Vec::new(),
                blocks: Vec::new(),
                values: Vec::new(),
                vars: Vec::new(),
                intrinsics: Vec::new(),
                symbols: Vec::new(),
                imports: Vec::new(),
                origins: OriginTable::new(),
                assumptions: Vec::new(),
                issues: Vec::new(),
                omitted_issues: 0,
                fragment_exits: Vec::new(),
                routine_exits: Vec::new(),
                source_gap: None,
                assumed_noreturn: Vec::new(),
                handler_entries: Vec::new(),
                handed_reads: Default::default(),
                sysv_float_returns: false,
                sysv_float_shared: false,
                rax_result: None,
                float_result: None,
                result_pair: None,
                pair_declined: None,
                zero_return_assumed: false,
                second_beside: None,
                address_model: Default::default(),
                entry_registers_declared: false,
                own_frame: false,
                direction_assumed: false,
                entry_merges: Vec::new(),
                split_reads: Vec::new(),
                read_only: Default::default(),
                image_masks: false,
                scalar_results: Vec::new(),
                received_numbers: Vec::new(),
                floats_left: Vec::new(),
                forgotten_results: Vec::new(),
                joined_scalars: false,
                rax_kept: false,
                atomics: Vec::new(),
                low_params: Vec::new(),
                vector_result_read: false,
                integer_result_bits: None,
                entry_names: Vec::new(),
                var_number_base: 0,
                entry_held: None,
                shared_slots: Vec::new(),
                landing_pad: false,
                forwarded_returns: Vec::new(),
                ambiguous_returns: Vec::new(),
                kept_tail_results: Vec::new(),
                parked_stores: Vec::new(),
                forwarded_slots: Vec::new(),
                parked_in: Vec::new(),
                lowest_stack_pointer: None,
                prologue_copy_returned: false,
                return_claim: None,
            },
            block: 0,
            current: 0,
        };
        sketch.block();
        sketch
    }

    /// Start a new block with one instruction and make it current.
    pub(crate) fn block(&mut self) -> BlockId {
        let id = self.function.blocks.len() as BlockId;
        let first = self.function.insns.len() as InsnIx;
        self.function.blocks.push(Block {
            start: 0x1000 + 0x100 * u64::from(id),
            kind: BlockKind::Code,
            first_insn: first,
            insn_count: 0,
            phis: Vec::new(),
            body: Vec::new(),
            term: Terminator::NoReturn,
            preds: Vec::new(),
            succs: Vec::new(),
            idom: 0,
            loop_header: None,
        });
        self.block = id;
        self.insn();
        id
    }

    /// Continue in an existing block, at its last instruction.
    pub(crate) fn at(&mut self, block: BlockId) {
        let source = &self.function.blocks[block as usize];
        self.block = block;
        self.current = source.first_insn + source.insn_count - 1;
    }

    /// Start the next instruction of the current block. It must be the
    /// block created last.
    pub(crate) fn insn(&mut self) -> InsnIx {
        let index = self.function.insns.len() as InsnIx;
        let block = &mut self.function.blocks[self.block as usize];
        assert_eq!(block.first_insn + block.insn_count, index);
        block.insn_count += 1;
        self.function.insns.push(Insn {
            address: 0x1000 + 0x100 * u64::from(self.block) + u64::from(block.insn_count - 1),
            size: 1,
            status: LiftStatus::Exact,
            fate: Fate::Lowered,
            ir_block: self.block,
            ir_index: block.insn_count - 1,
            import: None,
            atomic: false,
        });
        self.current = index;
        index
    }

    pub(crate) fn var(&mut self, variable: Variable, bits: u16, class: Class) -> VarId {
        self.function.vars.push(Var {
            variable,
            bits,
            class,
        });
        (self.function.vars.len() - 1) as VarId
    }

    fn leaf(&mut self, op: Op, bits: u16, class: Class, basis: Basis) -> ValueId {
        let origin = self.function.origins.single(self.current);
        self.function.values.push(hir::Value {
            op,
            bits,
            class,
            origin,
            basis,
            uses: 0,
            tainted: false,
            address: 0,
            for_effect: false,
            rule: None,
        });
        (self.function.values.len() - 1) as ValueId
    }

    /// A new integer variable of `bits` bits and its value at entry.
    pub(crate) fn int(&mut self, bits: u16) -> ValueId {
        let root = format!("t{}", self.function.vars.len());
        let var = self.var(Variable::Register { root }, bits, Class::Int);
        self.leaf(Op::LiveIn(var), bits, Class::Int, Basis::Derived)
    }

    pub(crate) fn flags(&mut self) -> ValueId {
        let var = self.var(Variable::Flags, 0, Class::Flags);
        self.leaf(Op::LiveIn(var), 0, Class::Flags, Basis::Derived)
    }

    pub(crate) fn nzcv(&mut self) -> ValueId {
        let var = self.var(Variable::Nzcv, 0, Class::Flags);
        self.leaf(Op::LiveIn(var), 0, Class::Flags, Basis::Derived)
    }

    pub(crate) fn memory(&mut self) -> ValueId {
        let var = self.var(Variable::Memory, 0, Class::Mem);
        self.leaf(Op::LiveIn(var), 0, Class::Mem, Basis::Derived)
    }

    /// An unknown value of a new integer variable.
    pub(crate) fn unknown(&mut self, bits: u16) -> ValueId {
        let root = format!("u{}", self.function.vars.len());
        let var = self.var(Variable::Register { root }, bits, Class::Int);
        let cause = self.current;
        self.leaf(Op::Unknown { var, cause }, bits, Class::Int, Basis::Unknown)
    }

    pub(crate) fn k(&mut self, value: u128, bits: u16) -> ValueId {
        self.leaf(
            Op::constant(value & eval::mask(bits)),
            bits,
            Class::Int,
            Basis::Derived,
        )
    }

    /// A value of the current block and instruction.
    pub(crate) fn place(&mut self, op: Op, bits: u16, class: Class) -> ValueId {
        let id = self.leaf(op, bits, class, Basis::Derived);
        let block = &mut self.function.blocks[self.block as usize];
        if matches!(self.function.values[id as usize].op, Op::Phi { .. }) {
            block.phis.push(id);
        } else {
            block.body.push(id);
        }
        id
    }

    pub(crate) fn op(&mut self, op: Op, bits: u16) -> ValueId {
        self.place(op, bits, Class::Int)
    }

    pub(crate) fn bin(&mut self, op: BinaryOp, a: ValueId, b: ValueId, bits: u16) -> ValueId {
        self.op(Op::Bin(op, a, b), bits)
    }

    pub(crate) fn cmp(&mut self, pred: Pred, a: ValueId, b: ValueId) -> ValueId {
        self.op(Op::Cmp { pred, a, b }, 1)
    }

    pub(crate) fn flag_tuple(
        &mut self,
        rule: FlagRule,
        op: BinaryOp,
        a: ValueId,
        b: ValueId,
        prev: Option<ValueId>,
        bits: u16,
    ) -> ValueId {
        self.place(
            Op::Flags {
                rule,
                op,
                a,
                b,
                prev,
            },
            bits,
            Class::Flags,
        )
    }

    pub(crate) fn terminate(&mut self, block: BlockId, term: Terminator) {
        self.function.blocks[block as usize].term = term;
    }

    /// A return that observes `values` through fresh output variables.
    pub(crate) fn returns(&mut self, block: BlockId, values: &[ValueId]) {
        let observed = values
            .iter()
            .map(|&value| {
                let source = &self.function.values[value as usize];
                let (bits, class) = (source.bits, source.class);
                let root = format!("out{}", self.function.vars.len());
                let var = self.var(Variable::Register { root }, bits, class);
                (RetLoc::Live(var), value)
            })
            .collect();
        self.terminate(
            block,
            Terminator::Return {
                values: observed,
                target: None,
                stack_pop_bytes: 0,
            },
        );
    }

    /// Derive edges and dominators from the terminators and check the
    /// result.
    pub(crate) fn finish(mut self) -> Function {
        let count = self.function.blocks.len();
        let successors: Vec<Vec<u32>> = self
            .function
            .blocks
            .iter()
            .map(|block| {
                let mut targets = block.term.successors();
                targets.sort_unstable();
                targets.dedup();
                targets
            })
            .collect();
        let mut predecessors = vec![Vec::new(); count];
        for (index, targets) in successors.iter().enumerate() {
            for &target in targets {
                predecessors[target as usize].push(index as u32);
            }
        }
        let mut budget = Budget::new(WORK_BUDGET);
        let tree = dom::dominators(&successors, &predecessors, 0, &mut budget).unwrap();
        for (index, block) in self.function.blocks.iter_mut().enumerate() {
            block.succs = successors[index].clone();
            // A phi lists its inputs in predecessor order; keep the order
            // the test gave when the block has phis.
            block.preds = match block.phis.first() {
                Some(&phi) => match &self.function.values[phi as usize].op {
                    Op::Phi { inputs, .. } => inputs.iter().map(|&(from, _)| from).collect(),
                    _ => unreachable!("phi list holds a phi"),
                },
                None => predecessors[index].clone(),
            };
            let mut sorted = block.preds.clone();
            sorted.sort_unstable();
            assert_eq!(
                sorted, predecessors[index],
                "phi inputs name the predecessors"
            );
            block.idom = tree.idom[index];
        }
        self.function.recount();
        self.function
            .validate()
            .unwrap_or_else(|error| panic!("sketch is invalid: {error}"));
        self.function
    }

    /// Finish a one-block function that returns `root`.
    pub(crate) fn returning(mut self, root: ValueId) -> Function {
        self.returns(0, &[root]);
        self.finish()
    }
}

/// The value a block's return observes first.
pub(crate) fn returned(function: &Function, block: BlockId) -> ValueId {
    match &function.blocks[block as usize].term {
        Terminator::Return { values, .. } => values[0].1,
        other => panic!("expected a return, found {other:?}"),
    }
}

pub(crate) fn rules_only() -> Options {
    Options {
        constants: false,
        ..Options::default()
    }
}

// The helpers that fold constants, against the evaluator's operators.

const FOLDED_OPS: [BinaryOp; 14] = [
    BinaryOp::Add,
    BinaryOp::Subtract,
    BinaryOp::Multiply,
    BinaryOp::Xor,
    BinaryOp::And,
    BinaryOp::Or,
    BinaryOp::ShiftLeft,
    BinaryOp::ShiftRight,
    BinaryOp::ShiftArithmeticRight,
    BinaryOp::RotateRight,
    BinaryOp::X86ShiftLeft,
    BinaryOp::X86ShiftRight,
    BinaryOp::X86ShiftArithmeticRight,
    BinaryOp::RotateLeft,
];

const PREDS: [Pred; 10] = [
    Pred::Eq,
    Pred::Ne,
    Pred::Ult,
    Pred::Ule,
    Pred::Ugt,
    Pred::Uge,
    Pred::Slt,
    Pred::Sle,
    Pred::Sgt,
    Pred::Sge,
];

#[test]
fn constant_helpers_equal_the_evaluator_on_all_8_bit_operands() {
    for a in 0..256u128 {
        for b in 0..256u128 {
            for op in FOLDED_OPS {
                assert_eq!(
                    const_binary(op, a, b, 8),
                    Some(eval::binary(op, a, b, 8)),
                    "{op:?} {a:#x} {b:#x}"
                );
            }
            for pred in PREDS {
                assert_eq!(
                    const_compare(pred, a, b, 8),
                    eval::compare(pred, a, b, 8),
                    "{pred:?} {a:#x} {b:#x}"
                );
            }
        }
    }
    // The bit-field and bit-scatter operators are deliberately not folded.
    for op in [
        BinaryOp::X86BitFieldExtract,
        BinaryOp::X86ZeroHighBits,
        BinaryOp::BitDeposit,
        BinaryOp::BitExtract,
    ] {
        assert_eq!(const_binary(op, 0x5a, 0x0f, 8), None);
    }
    assert_eq!(const_binary(BinaryOp::Add, 1, 1, 0), None);
    assert_eq!(const_binary(BinaryOp::Add, 1, 1, 129), None);
}

#[test]
fn constant_helpers_equal_the_evaluator_on_random_wide_operands() {
    let mut rng = Rng(0xf01d_c0de);
    for bits in [16u16, 32, 64, 128] {
        for index in 0..100_000usize {
            let a = operand(&mut rng, bits, index);
            // Counts are small, operands are anything.
            let b = if index % 2 == 0 {
                operand(&mut rng, bits, index / 5)
            } else {
                u128::from(rng.below(300))
            };
            let op = FOLDED_OPS[index % FOLDED_OPS.len()];
            assert_eq!(
                const_binary(op, a, b, bits),
                Some(eval::binary(op, a, b, bits)),
                "{op:?} {a:#x} {b:#x} at {bits}"
            );
            let pred = PREDS[index % PREDS.len()];
            assert_eq!(
                const_compare(pred, a, b, bits),
                eval::compare(pred, a, b, bits),
                "{pred:?} {a:#x} {b:#x} at {bits}"
            );
        }
    }
}

#[test]
fn width_helpers_match_hand_computed_values() {
    // Sign extension copies bit 7 upward; zero extension does not.
    assert_eq!(const_ext(true, 0x80, 8, 32), 0xffff_ff80);
    assert_eq!(const_ext(true, 0x7f, 8, 32), 0x7f);
    assert_eq!(const_ext(false, 0x80, 8, 32), 0x80);
    assert_eq!(const_ext(true, 0xffff_ffff, 32, 64), u128::from(u64::MAX));
    assert_eq!(const_ext(true, 1 << 63, 64, 128), u128::MAX << 63);
    // Bits 4..12 of 0xabcd are 0xbc.
    assert_eq!(const_extract(0xabcd, 4, 8), 0xbc);
    assert_eq!(const_extract(0xabcd, 0, 16), 0xabcd);
    assert_eq!(const_extract(u128::MAX, 127, 1), 1);
    // AH of 0x1122334455667788 replaced by 0xee.
    assert_eq!(
        const_insert(0x1122_3344_5566_7788, 8, 0xee, 8, 64),
        0x1122_3344_5566_ee88
    );
    assert_eq!(const_insert(0xffff, 0, 0x00, 8, 16), 0xff00);
    assert_eq!(const_insert(0, 4, 0xff, 4, 8), 0xf0);
    // Predicate tables: negation flips the truth, swapping flips the sides.
    for pred in PREDS {
        for (a, b) in [(1u128, 2u128), (2, 1), (3, 3), (0x80, 1), (1, 0x80)] {
            assert_eq!(
                const_compare(negate(pred), a, b, 8),
                !const_compare(pred, a, b, 8)
            );
            assert_eq!(
                const_compare(swap(pred), b, a, 8),
                const_compare(pred, a, b, 8)
            );
        }
    }
}

// The rule cases.

type Build = Box<dyn Fn(&mut Sketch, u16, &[u128]) -> Option<ValueId>>;

struct Case {
    rule: RuleId,
    name: String,
    /// Constants the pattern takes; each is enumerated.
    constants: usize,
    /// Widths the case exists at, as multiples applied by the harness.
    widths: &'static [u16],
    /// Builds the pattern, or `None` when the rule does not apply to
    /// these constants.
    build: Build,
}

const ALL_WIDTHS: &[u16] = &[8, 16, 32, 64];
/// For patterns that need a value four times as wide.
const QUARTER_WIDTHS: &[u16] = &[8, 16, 32];

fn case(
    rule: RuleId,
    name: impl Into<String>,
    constants: usize,
    build: impl Fn(&mut Sketch, u16, &[u128]) -> Option<ValueId> + 'static,
) -> Case {
    Case {
        rule,
        name: name.into(),
        constants,
        widths: ALL_WIDTHS,
        build: Box::new(build),
    }
}

fn x86_masked(count: u128, bits: u16) -> u128 {
    count & if bits == 64 { 63 } else { 31 }
}

const SHIFTS: [BinaryOp; 8] = [
    BinaryOp::ShiftLeft,
    BinaryOp::ShiftRight,
    BinaryOp::ShiftArithmeticRight,
    BinaryOp::X86ShiftLeft,
    BinaryOp::X86ShiftRight,
    BinaryOp::X86ShiftArithmeticRight,
    BinaryOp::RotateLeft,
    BinaryOp::RotateRight,
];

fn is_x86_shift(op: BinaryOp) -> bool {
    matches!(
        op,
        BinaryOp::X86ShiftLeft | BinaryOp::X86ShiftRight | BinaryOp::X86ShiftArithmeticRight
    )
}

/// Whether a shift or rotate by `count` leaves its operand as it was, by
/// each operator's definition in `ir.rs`.
fn moves_nothing(op: BinaryOp, count: u128, bits: u16) -> bool {
    match op {
        BinaryOp::RotateLeft | BinaryOp::RotateRight => count % u128::from(bits) == 0,
        op if is_x86_shift(op) => x86_masked(count, bits) == 0,
        _ => count == 0,
    }
}

fn arithmetic_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for op in FOLDED_OPS {
        cases.push(case(
            FOLD_BINARY,
            format!("fold {op:?}"),
            2,
            move |s, bits, k| {
                let (a, b) = (s.k(k[0], bits), s.k(k[1], bits));
                Some(s.bin(op, a, b, bits))
            },
        ));
    }
    for op in [
        BinaryOp::Add,
        BinaryOp::Multiply,
        BinaryOp::Xor,
        BinaryOp::And,
        BinaryOp::Or,
    ] {
        cases.push(case(
            COMMUTE_CONSTANT,
            format!("constant {op:?} x"),
            1,
            move |s, bits, k| {
                let (a, x) = (s.k(k[0], bits), s.int(bits));
                Some(s.bin(op, a, x, bits))
            },
        ));
    }
    let with_right = |rule, name: &str, op, right: fn(u16) -> u128| {
        case(rule, name, 0, move |s: &mut Sketch, bits, _: &[u128]| {
            let (x, k) = (s.int(bits), s.k(right(bits), bits));
            Some(s.bin(op, x, k, bits))
        })
    };
    cases.push(with_right(ADD_ZERO, "x + 0", BinaryOp::Add, |_| 0));
    cases.push(with_right(SUB_ZERO, "x - 0", BinaryOp::Subtract, |_| 0));
    cases.push(with_right(XOR_ZERO, "x ^ 0", BinaryOp::Xor, |_| 0));
    cases.push(with_right(AND_ZERO, "x & 0", BinaryOp::And, |_| 0));
    cases.push(with_right(AND_ONES, "x & ones", BinaryOp::And, |bits| {
        eval::mask(bits)
    }));
    cases.push(case(
        AND_ZERO_EXTENDED,
        "zext(x) & (low ones | k)",
        1,
        |s, bits, k| {
            // Every low bit set, any high bits: but not all ones, which is
            // the other rule's.
            let high = k[0] & eval::mask(bits);
            (high != eval::mask(bits)).then(|| {
                let x = s.int(bits);
                let wide = s.op(
                    Op::Ext {
                        signed: false,
                        v: x,
                    },
                    2 * bits,
                );
                let mask = s.k(eval::mask(bits) | high << bits, 2 * bits);
                s.bin(BinaryOp::And, wide, mask, 2 * bits)
            })
        },
    ));
    cases.push(with_right(OR_ZERO, "x | 0", BinaryOp::Or, |_| 0));
    cases.push(with_right(OR_ONES, "x | ones", BinaryOp::Or, |bits| {
        eval::mask(bits)
    }));
    cases.push(with_right(MUL_ONE, "x * 1", BinaryOp::Multiply, |_| 1));
    cases.push(with_right(MUL_ZERO, "x * 0", BinaryOp::Multiply, |_| 0));
    let with_self = |rule, name: &str, op| {
        case(rule, name, 0, move |s: &mut Sketch, bits, _: &[u128]| {
            let x = s.int(bits);
            Some(s.bin(op, x, x, bits))
        })
    };
    cases.push(with_self(SUB_SELF, "x - x", BinaryOp::Subtract));
    cases.push(with_self(XOR_SELF, "x ^ x", BinaryOp::Xor));
    cases.push(with_self(AND_SELF, "x & x", BinaryOp::And));
    cases.push(with_self(OR_SELF, "x | x", BinaryOp::Or));
    cases.push(case(SUB_CONSTANT, "x - k", 1, |s, bits, k| {
        // Subtracting zero is the other rule's.
        (k[0] & eval::mask(bits) != 0).then(|| {
            let (x, c) = (s.int(bits), s.k(k[0], bits));
            s.bin(BinaryOp::Subtract, x, c, bits)
        })
    }));
    cases.push(case(ADD_ADD_CONSTANT, "(x + k0) + k1", 2, |s, bits, k| {
        (k[0] & eval::mask(bits) != 0 && k[1] & eval::mask(bits) != 0).then(|| {
            let (x, c0, c1) = (s.int(bits), s.k(k[0], bits), s.k(k[1], bits));
            let inner = s.bin(BinaryOp::Add, x, c0, bits);
            s.bin(BinaryOp::Add, inner, c1, bits)
        })
    }));
    cases.push(case(ADD_ADD_CONSTANT, "(x - k0) - k1", 2, |s, bits, k| {
        (k[0] & eval::mask(bits) != 0 && k[1] & eval::mask(bits) != 0).then(|| {
            let (x, c0, c1) = (s.int(bits), s.k(k[0], bits), s.k(k[1], bits));
            let inner = s.bin(BinaryOp::Subtract, x, c0, bits);
            s.bin(BinaryOp::Subtract, inner, c1, bits)
        })
    }));
    for op in SHIFTS {
        cases.push(case(
            SHIFT_ZERO_COUNT,
            format!("{op:?} by a count that moves nothing"),
            1,
            move |s, bits, k| {
                let count = k[0] & 0xff;
                moves_nothing(op, count, bits).then(|| {
                    let (x, c) = (s.int(bits), s.k(count, 8));
                    s.bin(op, x, c, bits)
                })
            },
        ));
        if is_x86_shift(op) {
            cases.push(case(
                X86_SHIFT_CONSTANT_COUNT,
                format!("{op:?} by a constant"),
                1,
                move |s, bits, k| {
                    let count = k[0] & 0xff;
                    (!moves_nothing(op, count, bits)).then(|| {
                        let (x, c) = (s.int(bits), s.k(count, 8));
                        s.bin(op, x, c, bits)
                    })
                },
            ));
        }
    }
    cases.push(case(FOLD_NOT, "not k", 1, |s, bits, k| {
        let c = s.k(k[0], bits);
        Some(s.op(Op::Not(c), bits))
    }));
    cases.push(case(FOLD_NEG, "neg k", 1, |s, bits, k| {
        let c = s.k(k[0], bits);
        Some(s.op(Op::Neg(c), bits))
    }));
    cases.push(case(NOT_NOT, "not not x", 0, |s, bits, _| {
        let x = s.int(bits);
        let inner = s.op(Op::Not(x), bits);
        Some(s.op(Op::Not(inner), bits))
    }));
    cases.push(case(NEG_NEG, "neg neg x", 0, |s, bits, _| {
        let x = s.int(bits);
        let inner = s.op(Op::Neg(x), bits);
        Some(s.op(Op::Neg(inner), bits))
    }));
    cases.push(case(
        VALUE_NUMBERING,
        "x + y computed twice",
        0,
        |s, bits, _| {
            let (x, y) = (s.int(bits), s.int(bits));
            let first = s.bin(BinaryOp::Add, x, y, bits);
            s.insn();
            let second = s.bin(BinaryOp::Add, y, x, bits);
            // Not a difference of the two, which another rule would fold.
            let shifted = s.op(Op::Not(second), bits);
            Some(s.bin(BinaryOp::Multiply, first, shifted, bits))
        },
    ));
    cases
}

fn width_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for signed in [false, true] {
        cases.push(case(
            FOLD_EXT,
            format!("ext signed={signed} k"),
            1,
            move |s, bits, k| {
                let c = s.k(k[0], bits);
                Some(s.op(Op::Ext { signed, v: c }, 2 * bits))
            },
        ));
    }
    for (inner, outer) in [(false, false), (false, true), (true, true)] {
        cases.push(Case {
            widths: QUARTER_WIDTHS,
            ..case(
                EXT_EXT,
                format!("ext signed={outer} of ext signed={inner}"),
                0,
                move |s, bits, _| {
                    let x = s.int(bits);
                    let narrow = s.op(
                        Op::Ext {
                            signed: inner,
                            v: x,
                        },
                        2 * bits,
                    );
                    Some(s.op(
                        Op::Ext {
                            signed: outer,
                            v: narrow,
                        },
                        4 * bits,
                    ))
                },
            )
        });
    }
    for lo in [0u16, 1, 2] {
        cases.push(case(
            FOLD_EXTRACT,
            format!("extract k at {lo}/2"),
            1,
            move |s, bits, k| {
                // The constant is twice as wide: repeat the sample in both halves.
                let wide = k[0] | (!k[0] & eval::mask(bits)) << bits;
                let c = s.k(wide, 2 * bits);
                Some(s.op(
                    Op::Extract {
                        lo: (lo * bits / 2) as u8,
                        v: c,
                    },
                    bits,
                ))
            },
        ));
    }
    cases.push(case(EXTRACT_WHOLE, "extract all of x", 0, |s, bits, _| {
        let x = s.int(bits);
        Some(s.op(Op::Extract { lo: 0, v: x }, bits))
    }));
    for signed in [false, true] {
        // (low bit, width) of the slice in halves of the narrow width, on a
        // value extended from 2 halves to 8.
        for (lo, width) in [(0u16, 2u16), (0, 1), (1, 1), (0, 4), (0, 3)] {
            cases.push(Case {
                widths: QUARTER_WIDTHS,
                ..case(
                    EXTRACT_EXT,
                    format!("extract {width}/2 at {lo}/2 of ext signed={signed}"),
                    0,
                    move |s, bits, _| {
                        let x = s.int(bits);
                        let wide = s.op(Op::Ext { signed, v: x }, 4 * bits);
                        Some(s.op(
                            Op::Extract {
                                lo: (lo * bits / 2) as u8,
                                v: wide,
                            },
                            width * bits / 2,
                        ))
                    },
                )
            });
        }
    }
    cases.push(Case {
        widths: QUARTER_WIDTHS,
        ..case(
            EXTRACT_EXT,
            "extract above a zero extension",
            0,
            |s, bits, _| {
                let x = s.int(bits);
                let wide = s.op(
                    Op::Ext {
                        signed: false,
                        v: x,
                    },
                    4 * bits,
                );
                Some(s.op(
                    Op::Extract {
                        lo: bits as u8,
                        v: wide,
                    },
                    bits,
                ))
            },
        )
    });
    cases.push(Case {
        widths: QUARTER_WIDTHS,
        ..case(EXTRACT_EXTRACT, "extract of extract", 0, |s, bits, _| {
            // A wide value that is not itself an extension: a product.
            let (a, b) = (s.int(bits), s.int(bits));
            let wide_a = s.op(
                Op::Ext {
                    signed: false,
                    v: a,
                },
                4 * bits,
            );
            let wide_b = s.op(Op::Ext { signed: true, v: b }, 4 * bits);
            let x = s.bin(BinaryOp::Multiply, wide_a, wide_b, 4 * bits);
            let middle = s.op(
                Op::Extract {
                    lo: (bits / 2) as u8,
                    v: x,
                },
                2 * bits,
            );
            Some(s.op(
                Op::Extract {
                    lo: (bits / 2) as u8,
                    v: middle,
                },
                bits,
            ))
        })
    });
    // An insertion of a half-width field at a quarter, and a slice that is
    // the field, lies within it, or lies below or above it.
    for (name, lo, width) in [
        ("the field", 1u16, 2u16),
        ("within the field", 2, 1),
        ("below the field", 0, 1),
        ("above the field", 3, 1),
    ] {
        cases.push(case(
            EXTRACT_INSERT,
            format!("extract {name} of an insertion"),
            0,
            move |s, bits, _| {
                let (into, field) = (s.int(bits), s.int(bits / 2));
                let inserted = s.op(
                    Op::Insert {
                        lo: (bits / 4) as u8,
                        into,
                        v: field,
                    },
                    bits,
                );
                Some(s.op(
                    Op::Extract {
                        lo: (lo * bits / 4) as u8,
                        v: inserted,
                    },
                    width * bits / 4,
                ))
            },
        ));
    }
    for lo in [0u16, 1, 2] {
        cases.push(case(
            FOLD_INSERT,
            format!("insert k at {lo}/4"),
            2,
            move |s, bits, k| {
                let (into, field) = (s.k(k[0], bits), s.k(k[1], bits / 2));
                Some(s.op(
                    Op::Insert {
                        lo: (lo * bits / 4) as u8,
                        into,
                        v: field,
                    },
                    bits,
                ))
            },
        ));
    }
    cases.push(case(
        INSERT_WHOLE,
        "insert over all of x",
        0,
        |s, bits, _| {
            let (into, field) = (s.int(bits), s.int(bits));
            Some(s.op(
                Op::Insert {
                    lo: 0,
                    into,
                    v: field,
                },
                bits,
            ))
        },
    ));
    cases.push(case(
        INSERT_SAME_BITS,
        "insert the bits just read",
        0,
        |s, bits, _| {
            let x = s.int(bits);
            let lo = (bits / 4) as u8;
            let field = s.op(Op::Extract { lo, v: x }, bits / 2);
            Some(s.op(
                Op::Insert {
                    lo,
                    into: x,
                    v: field,
                },
                bits,
            ))
        },
    ));
    // The upper insertion covers the lower one exactly, or more than it.
    for (name, under_lo, under_width, lo, width) in [
        ("the same field", 1u16, 2u16, 1u16, 2u16),
        ("a wider field", 1, 1, 0, 2),
        ("a field ending at the same bit", 2, 1, 1, 2),
    ] {
        cases.push(case(
            INSERT_INSERT,
            format!("insert over {name}"),
            0,
            move |s, bits, _| {
                let quarter = bits / 4;
                let (base, under, over) = (
                    s.int(bits),
                    s.int(under_width * quarter),
                    s.int(width * quarter),
                );
                let first = s.op(
                    Op::Insert {
                        lo: (under_lo * quarter) as u8,
                        into: base,
                        v: under,
                    },
                    bits,
                );
                Some(s.op(
                    Op::Insert {
                        lo: (lo * quarter) as u8,
                        into: first,
                        v: over,
                    },
                    bits,
                ))
            },
        ));
    }
    // A field over all a zero extension put into a register, or over zero.
    for (name, under) in [("a field", Some(2u16)), ("less", Some(1)), ("zero", None)] {
        cases.push(case(
            INSERT_EXTENSION,
            format!("insert at 0 over {name} zero-extended"),
            0,
            move |s, bits, _| {
                let quarter = bits / 4;
                let into = match under {
                    Some(width) => {
                        let v = s.int(width * quarter);
                        s.op(Op::Ext { signed: false, v }, bits)
                    }
                    None => s.k(0, bits),
                };
                let v = s.int(2 * quarter);
                Some(s.op(Op::Insert { lo: 0, into, v }, bits))
            },
        ));
    }
    cases
}

fn compare_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for pred in PREDS {
        cases.push(case(
            FOLD_COMPARE,
            format!("fold {pred:?}"),
            2,
            move |s, bits, k| {
                let (a, b) = (s.k(k[0], bits), s.k(k[1], bits));
                Some(s.cmp(pred, a, b))
            },
        ));
        cases.push(case(
            COMPARE_SELF,
            format!("x {pred:?} x"),
            0,
            move |s, bits, _| {
                let x = s.int(bits);
                Some(s.cmp(pred, x, x))
            },
        ));
        cases.push(case(
            COMPARE_CONSTANT_LEFT,
            format!("k {pred:?} x"),
            1,
            move |s, bits, k| {
                let (c, x) = (s.k(k[0], bits), s.int(bits));
                Some(s.cmp(pred, c, x))
            },
        ));
        cases.push(case(
            COMPARE_NEGATE,
            format!("(x {pred:?} y) == 0"),
            0,
            move |s, bits, _| {
                let (x, y) = (s.int(bits), s.int(bits));
                let inner = s.cmp(pred, x, y);
                let zero = s.k(0, 1);
                Some(s.cmp(Pred::Eq, inner, zero))
            },
        ));
        cases.push(case(
            COMPARE_NEGATE,
            format!("(x {pred:?} y) != 1"),
            0,
            move |s, bits, _| {
                let (x, y) = (s.int(bits), s.int(bits));
                let inner = s.cmp(pred, x, y);
                let one = s.k(1, 1);
                Some(s.cmp(Pred::Ne, inner, one))
            },
        ));
    }
    for pred in [Pred::Eq, Pred::Ne] {
        for op in [BinaryOp::Subtract, BinaryOp::Xor] {
            cases.push(case(
                COMPARE_DIFFERENCE_ZERO,
                format!("(x {op:?} y) {pred:?} 0"),
                0,
                move |s, bits, _| {
                    let (x, y, zero) = (s.int(bits), s.int(bits), s.k(0, bits));
                    let difference = s.bin(op, x, y, bits);
                    Some(s.cmp(pred, difference, zero))
                },
            ));
        }
        cases.push(case(
            COMPARE_SUM_CONSTANT,
            format!("(x + k0) {pred:?} k1"),
            2,
            move |s, bits, k| {
                (k[0] & eval::mask(bits) != 0).then(|| {
                    let (x, c0, c1) = (s.int(bits), s.k(k[0], bits), s.k(k[1], bits));
                    let sum = s.bin(BinaryOp::Add, x, c0, bits);
                    s.cmp(pred, sum, c1)
                })
            },
        ));
        for part in [1, 7, 0] {
            // The whole shift, some low bits of it and one bit of it. One
            // bit that differs from zero is that bit (COMPARE_BOOL).
            if part == 1 && pred == Pred::Ne {
                continue;
            }
            cases.push(case(
                COMPARE_SIGN_BIT,
                format!("(x >> top) {pred:?} 0, part {part}"),
                0,
                move |s, bits, _| {
                    let (x, top) = (s.int(bits), s.k(u128::from(bits) - 1, bits));
                    let sign = s.bin(BinaryOp::ShiftRight, x, top, bits);
                    let tested = if part == 0 { bits } else { part };
                    let sign = if part == 0 {
                        sign
                    } else {
                        s.op(Op::Extract { lo: 0, v: sign }, part)
                    };
                    let zero = s.k(0, tested);
                    Some(s.cmp(pred, sign, zero))
                },
            ));
        }
        cases.push(case(
            COMPARE_ZERO_EXTENDED,
            format!("zext(x) {pred:?} 0"),
            0,
            move |s, bits, _| {
                let x = s.int(bits);
                let wide = s.op(
                    Op::Ext {
                        signed: false,
                        v: x,
                    },
                    2 * bits,
                );
                let zero = s.k(0, 2 * bits);
                Some(s.cmp(pred, wide, zero))
            },
        ));
    }
    for (name, pred, right) in [("b != 0", Pred::Ne, 0u128), ("b == 1", Pred::Eq, 1)] {
        cases.push(case(COMPARE_BOOL, name, 0, move |s, _, _| {
            let (b, c) = (s.int(1), s.k(right, 1));
            Some(s.cmp(pred, b, c))
        }));
    }
    for constant in [0u128, 1] {
        cases.push(case(
            SELECT_CONSTANT_CONDITION,
            format!("select on constant {constant}"),
            0,
            move |s, bits, _| {
                let (c, x, y) = (s.k(constant, 1), s.int(bits), s.int(bits));
                Some(s.op(Op::Select { c, t: x, f: y }, bits))
            },
        ));
    }
    cases.push(case(SELECT_SAME, "select of one value", 0, |s, bits, _| {
        let (c, x) = (s.int(1), s.int(bits));
        Some(s.op(Op::Select { c, t: x, f: x }, bits))
    }));
    for (t, f) in [(1u128, 0u128), (0, 1)] {
        for narrow in [false, true] {
            cases.push(case(
                SELECT_BOOL,
                format!("select {t} or {f}, one bit: {narrow}"),
                0,
                move |s, bits, _| {
                    let bits = if narrow { 1 } else { bits };
                    let (c, one, zero) = (s.int(1), s.k(t, bits), s.k(f, bits));
                    Some(s.op(Op::Select { c, t: one, f: zero }, bits))
                },
            ));
        }
    }
    cases
}

const LOGIC_OPS: [BinaryOp; 3] = [BinaryOp::And, BinaryOp::Or, BinaryOp::Xor];

const X86_RULES: [FlagRule; 16] = [
    FlagRule::X86Add,
    FlagRule::X86Subtract,
    FlagRule::X86AddCarry,
    FlagRule::X86SubtractBorrow,
    FlagRule::X86Logic,
    FlagRule::X86Increment,
    FlagRule::X86Decrement,
    FlagRule::X86SignedMultiply,
    FlagRule::X86Rotate,
    FlagRule::X86Andn,
    FlagRule::X86Blsi,
    FlagRule::X86Blsr,
    FlagRule::X86Blsmsk,
    FlagRule::X86Bextr,
    FlagRule::X86Bzhi,
    FlagRule::X86StoreAh,
];

const NZCV_RULES: [FlagRule; 10] = [
    FlagRule::Aarch64Add,
    FlagRule::Aarch64Subtract,
    FlagRule::Aarch64AddCarry,
    FlagRule::Aarch64SubtractCarry,
    FlagRule::Aarch64Logic,
    FlagRule::Arm32Add,
    FlagRule::Arm32Subtract,
    FlagRule::Arm32LogicKeepCv,
    FlagRule::Arm32LogicClearC,
    FlagRule::Arm32LogicSetC,
];

const X86_CODES: [X86Cc; 16] = [
    X86Cc::O,
    X86Cc::No,
    X86Cc::B,
    X86Cc::Ae,
    X86Cc::E,
    X86Cc::Ne,
    X86Cc::Be,
    X86Cc::A,
    X86Cc::S,
    X86Cc::Ns,
    X86Cc::P,
    X86Cc::Np,
    X86Cc::L,
    X86Cc::Ge,
    X86Cc::Le,
    X86Cc::G,
];

const FLAG_BITS: [Flag; 7] = [
    Flag::Carry,
    Flag::Parity,
    Flag::Adjust,
    Flag::Zero,
    Flag::Sign,
    Flag::Overflow,
    Flag::Negative,
];

fn rule_operators(rule: FlagRule) -> Vec<BinaryOp> {
    match rule {
        FlagRule::X86Logic
        | FlagRule::Aarch64Logic
        | FlagRule::Arm32LogicKeepCv
        | FlagRule::Arm32LogicClearC
        | FlagRule::Arm32LogicSetC => LOGIC_OPS.to_vec(),
        FlagRule::X86Rotate => vec![BinaryOp::RotateLeft, BinaryOp::RotateRight],
        FlagRule::X86Subtract
        | FlagRule::X86SubtractBorrow
        | FlagRule::X86Decrement
        | FlagRule::Aarch64Subtract
        | FlagRule::Aarch64SubtractCarry
        | FlagRule::Arm32Subtract => vec![BinaryOp::Subtract],
        _ => vec![BinaryOp::Add],
    }
}

/// The flag tuple of `rule` over two fresh operands, with a live-in
/// previous tuple when the rule reads one. The flag variable exists either
/// way, as it does in every function that sets flags.
fn tuple(s: &mut Sketch, rule: FlagRule, op: BinaryOp, bits: u16) -> ValueId {
    let (x, y) = (s.int(bits), s.int(bits));
    let previous = match (rule.reads_previous(), rule.uses_nzcv()) {
        (true, true) => Some(s.nzcv()),
        (true, false) => Some(s.flags()),
        (false, true) => {
            s.var(Variable::Nzcv, 0, Class::Flags);
            None
        }
        (false, false) => {
            s.var(Variable::Flags, 0, Class::Flags);
            None
        }
    };
    s.flag_tuple(rule, op, x, y, previous, bits)
}

fn rule_widths(rule: FlagRule) -> &'static [u16] {
    if rule == FlagRule::X86StoreAh {
        &[8]
    } else {
        ALL_WIDTHS
    }
}

fn flag_cases() -> Vec<Case> {
    let mut cases = Vec::new();
    for rule in X86_RULES.into_iter().chain(NZCV_RULES) {
        for op in rule_operators(rule) {
            let codes: Vec<CondCode> = if !rule.uses_nzcv() {
                X86_CODES.into_iter().map(CondCode::X86).collect()
            } else if rule.is_arm32() {
                (0..14).map(CondCode::Arm32).collect()
            } else {
                (0..14).map(CondCode::Aarch64).collect()
            };
            for cc in codes {
                if conditions::recipe(rule, cc).is_none() {
                    continue;
                }
                cases.push(Case {
                    widths: rule_widths(rule),
                    ..case(
                        COND_RECIPE,
                        format!("{cc:?} on {rule:?} {op:?}"),
                        0,
                        move |s, bits, _| {
                            let flags = tuple(s, rule, op, bits);
                            Some(s.op(Op::Cond { cc, flags }, 1))
                        },
                    )
                });
            }
            for which in FLAG_BITS {
                if conditions::flag_recipe(rule, which).is_none() {
                    continue;
                }
                cases.push(Case {
                    widths: rule_widths(rule),
                    ..case(
                        FLAG_BIT_RECIPE,
                        format!("{which:?} of {rule:?} {op:?}"),
                        0,
                        move |s, bits, _| {
                            let flags = tuple(s, rule, op, bits);
                            Some(s.op(Op::FlagBit { which, flags }, 1))
                        },
                    )
                });
            }
        }
    }
    for code in 10..=13 {
        for constant_first in [false, true] {
            cases.push(case(
                COND_AARCH64_SIGNED_ADD,
                format!("A64 condition {code} after addition, constant first: {constant_first}"),
                1,
                move |s, bits, constants| {
                    let x = s.int(bits);
                    let k = s.k(constants[0], bits);
                    let (a, b) = if constant_first { (k, x) } else { (x, k) };
                    let flags = s.flag_tuple(FlagRule::Aarch64Add, BinaryOp::Add, a, b, None, bits);
                    Some(s.op(
                        Op::Cond {
                            cc: CondCode::Aarch64(code),
                            flags,
                        },
                        1,
                    ))
                },
            ));
        }
    }
    for op in [
        BinaryOp::X86ShiftLeft,
        BinaryOp::X86ShiftRight,
        BinaryOp::X86ShiftArithmeticRight,
    ] {
        for code in X86_CODES {
            // Parity has no row. The carry conditions have one only where
            // the count can reach the width: 8 and 16 bits, and not SAR.
            let widths: &'static [u16] = match code {
                X86Cc::P | X86Cc::Np => continue,
                X86Cc::B | X86Cc::Ae | X86Cc::Be | X86Cc::A => {
                    if op == BinaryOp::X86ShiftArithmeticRight {
                        continue;
                    }
                    &[8, 16]
                }
                _ => ALL_WIDTHS,
            };
            cases.push(Case {
                widths,
                ..case(
                    COND_SHIFT_RECIPE,
                    format!("{code:?} after {op:?} by a constant"),
                    1,
                    move |s, bits, k| {
                        let raw = k[0] & 0xff;
                        let count = x86_masked(raw, bits) as u32;
                        // A zero count is the flag-forwarding rule's.
                        if count == 0
                            || conditions::x86_shift_recipe(op, count, bits, code).is_none()
                        {
                            return None;
                        }
                        let (x, c, previous) = (s.int(bits), s.k(raw, 8), s.flags());
                        let flags =
                            s.flag_tuple(FlagRule::X86Shift, op, x, c, Some(previous), bits);
                        Some(s.op(
                            Op::Cond {
                                cc: CondCode::X86(code),
                                flags,
                            },
                            1,
                        ))
                    },
                )
            });
        }
        cases.push(case(
            FLAGS_ZERO_COUNT,
            format!("flags of {op:?} by a count of zero"),
            1,
            move |s, bits, k| {
                let raw = k[0] & 0xff;
                (x86_masked(raw, bits) == 0).then(|| {
                    let (x, c, previous) = (s.int(bits), s.k(raw, 8), s.flags());
                    s.flag_tuple(FlagRule::X86Shift, op, x, c, Some(previous), bits)
                })
            },
        ));
    }
    for op in [BinaryOp::RotateLeft, BinaryOp::RotateRight] {
        cases.push(case(
            FLAGS_ZERO_COUNT,
            format!("flags of {op:?} by a count of zero"),
            1,
            move |s, bits, k| {
                let raw = k[0] & 0xff;
                (x86_masked(raw, bits) == 0).then(|| {
                    let (x, c, previous) = (s.int(bits), s.k(raw, 8), s.flags());
                    s.flag_tuple(FlagRule::X86Rotate, op, x, c, Some(previous), bits)
                })
            },
        ));
    }
    // A conditionally updated tuple, as an Arm conditional compare makes.
    let guarded = |s: &mut Sketch, bits: u16| {
        let (c, x, y, previous) = (s.int(1), s.int(bits), s.int(bits), s.nzcv());
        let computed = s.flag_tuple(
            FlagRule::Arm32Subtract,
            BinaryOp::Subtract,
            x,
            y,
            None,
            bits,
        );
        s.place(
            Op::Select {
                c,
                t: computed,
                f: previous,
            },
            bits,
            Class::Flags,
        )
    };
    for code in 0..14u8 {
        cases.push(case(
            COND_OVER_SELECT,
            format!("condition {code} on a guarded tuple"),
            0,
            move |s, bits, _| {
                let flags = guarded(s, bits);
                Some(s.op(
                    Op::Cond {
                        cc: CondCode::Arm32(code),
                        flags,
                    },
                    1,
                ))
            },
        ));
    }
    for which in [Flag::Negative, Flag::Zero, Flag::Carry, Flag::Overflow] {
        cases.push(case(
            FLAG_BIT_OVER_SELECT,
            format!("{which:?} of a guarded tuple"),
            0,
            move |s, bits, _| {
                let flags = guarded(s, bits);
                Some(s.op(Op::FlagBit { which, flags }, 1))
            },
        ));
    }
    cases
}

/// Division by constants as compilers emit it, at the widths the rules
/// take.
fn division_cases() -> Vec<Case> {
    const WIDE: &[u16] = &[32];
    const BOTH: &[u16] = &[32, 64];
    let at = |widths: &'static [u16],
              rule,
              name: &str,
              build: fn(&mut Sketch, u16) -> Option<ValueId>| Case {
        rule,
        name: name.into(),
        constants: 0,
        widths,
        build: Box::new(move |s: &mut Sketch, bits, _: &[u128]| build(s, bits)),
    };
    // (zext(x) * m) >> s at 64 bits, cut to 32.
    fn high(s: &mut Sketch, x: ValueId, m: u128, shift: u128) -> ValueId {
        let wide = s.op(
            Op::Ext {
                signed: false,
                v: x,
            },
            64,
        );
        let m = s.k(m, 64);
        let product = s.bin(BinaryOp::Multiply, wide, m, 64);
        let shift = s.k(shift, 64);
        let shifted = s.bin(BinaryOp::ShiftRight, product, shift, 64);
        s.op(Op::Extract { lo: 0, v: shifted }, 32)
    }
    vec![
        at(
            WIDE,
            UNSIGNED_CONSTANT_DIVISION,
            "x / 10 (multiply high)",
            |s, bits| {
                let x = s.int(bits);
                Some(high(s, x, 0xcccc_cccd, 35))
            },
        ),
        at(
            WIDE,
            UNSIGNED_CONSTANT_DIVISION,
            "x / 7 (add fixup)",
            |s, bits| {
                let x = s.int(bits);
                let t = high(s, x, 0x2492_4925, 32);
                let difference = s.bin(BinaryOp::Subtract, x, t, 32);
                let one = s.k(1, 32);
                let half = s.bin(BinaryOp::ShiftRight, difference, one, 32);
                let sum = s.bin(BinaryOp::Add, t, half, 32);
                let two = s.k(2, 32);
                Some(s.bin(BinaryOp::ShiftRight, sum, two, 32))
            },
        ),
        at(
            WIDE,
            SIGNED_CONSTANT_DIVISION,
            "x / 60 (signed)",
            |s, bits| {
                let x = s.int(bits);
                let wide = s.op(Op::Ext { signed: true, v: x }, 64);
                let m = s.k(0xffff_ffff_8888_8889, 64);
                let product = s.bin(BinaryOp::Multiply, wide, m, 64);
                let k32 = s.k(32, 64);
                let shifted = s.bin(BinaryOp::ShiftRight, product, k32, 64);
                let t = s.op(Op::Extract { lo: 0, v: shifted }, 32);
                let sum = s.bin(BinaryOp::Add, t, x, 32);
                let five = s.k(5, 32);
                let q = s.bin(BinaryOp::ShiftArithmeticRight, sum, five, 32);
                let top = s.k(31, 32);
                let sign = s.bin(BinaryOp::ShiftRight, sum, top, 32);
                Some(s.bin(BinaryOp::Add, q, sign, 32))
            },
        ),
        at(
            BOTH,
            SIGNED_POWER_DIVISION,
            "x / 8 (shifted sign)",
            |s, bits| {
                let x = s.int(bits);
                let top = s.k(u128::from(bits - 1), bits);
                let sign = s.bin(BinaryOp::ShiftArithmeticRight, x, top, bits);
                let down = s.k(u128::from(bits - 3), bits);
                let bias = s.bin(BinaryOp::ShiftRight, sign, down, bits);
                let sum = s.bin(BinaryOp::Add, x, bias, bits);
                let three = s.k(3, bits);
                Some(s.bin(BinaryOp::ShiftArithmeticRight, sum, three, bits))
            },
        ),
        at(
            BOTH,
            SIGNED_POWER_DIVISION,
            "x / 2 (sign bit)",
            |s, bits| {
                let x = s.int(bits);
                let top = s.k(u128::from(bits - 1), bits);
                let sign = s.bin(BinaryOp::ShiftRight, x, top, bits);
                let sum = s.bin(BinaryOp::Add, sign, x, bits);
                let one = s.k(1, bits);
                Some(s.bin(BinaryOp::ShiftArithmeticRight, sum, one, bits))
            },
        ),
        at(WIDE, CONSTANT_REMAINDER, "x - (x / 10) * 10", |s, bits| {
            let x = s.int(bits);
            let q = high(s, x, 0xcccc_cccd, 35);
            let ten = s.k(10, 32);
            let product = s.bin(BinaryOp::Multiply, q, ten, 32);
            Some(s.bin(BinaryOp::Subtract, x, product, 32))
        }),
        // cdq; sub eax, edx; sar eax, 1
        at(
            BOTH,
            SIGNED_POWER_DIVISION,
            "x / 2 (sign subtracted)",
            |s, bits| {
                let x = s.int(bits);
                let top = s.k(u128::from(bits - 1), bits);
                let sign = s.bin(BinaryOp::ShiftArithmeticRight, x, top, bits);
                let sum = s.bin(BinaryOp::Subtract, x, sign, bits);
                let one = s.k(1, bits);
                Some(s.bin(BinaryOp::ShiftArithmeticRight, sum, one, bits))
            },
        ),
        // The dividend of a remainder is itself a sum with a constant.
        at(
            WIDE,
            CONSTANT_REMAINDER,
            "(y + 1) - ((y + 1) / 10) * 10",
            |s, bits| {
                let y = s.int(bits);
                let one = s.k(1, 32);
                let x = s.bin(BinaryOp::Add, y, one, 32);
                let q = high(s, x, 0xcccc_cccd, 35);
                let ten = s.k(10, 32);
                let product = s.bin(BinaryOp::Multiply, q, ten, 32);
                Some(s.bin(BinaryOp::Subtract, x, product, 32))
            },
        ),
        // The quotient's double taken from the multiple before its shift:
        // x - ((t & -2) + (t >> 1)) with t = x * m >> 32.
        at(
            WIDE,
            CONSTANT_REMAINDER,
            "x - ((t & -2) + t / 2)",
            |s, bits| {
                let x = s.int(bits);
                let t = high(s, x, 0xaaaa_aaab, 32);
                let one = s.k(1, 32);
                let q = s.bin(BinaryOp::ShiftRight, t, one, 32);
                let clear = s.k(0xffff_fffe, 32);
                let double = s.bin(BinaryOp::And, t, clear, 32);
                let triple = s.bin(BinaryOp::Add, double, q, 32);
                Some(s.bin(BinaryOp::Subtract, x, triple, 32))
            },
        ),
        at(
            BOTH,
            SIGNED_POWER_REMAINDER,
            "x % 8 (biased, masked)",
            |s, bits| {
                let x = s.int(bits);
                let bias = bias(s, x, bits, 3);
                let sum = s.bin(BinaryOp::Add, x, bias, bits);
                let seven = s.k(7, bits);
                let low = s.bin(BinaryOp::And, sum, seven, bits);
                Some(s.bin(BinaryOp::Subtract, low, bias, bits))
            },
        ),
        at(
            BOTH,
            SIGNED_POWER_REMAINDER,
            "x % 8 (rounded towards zero)",
            |s, bits| {
                let x = s.int(bits);
                let bias = bias(s, x, bits, 3);
                let sum = s.bin(BinaryOp::Add, x, bias, bits);
                let clear = s.k(low_mask(bits) - 7, bits);
                let whole = s.bin(BinaryOp::And, sum, clear, bits);
                Some(s.bin(BinaryOp::Subtract, x, whole, bits))
            },
        ),
        // cqo; and eax, 1; xor rax, rdx; sub rax, rdx
        at(
            BOTH,
            SIGNED_POWER_REMAINDER,
            "x % 2 (parity with the sign)",
            |s, bits| {
                let x = s.int(bits);
                let top = s.k(u128::from(bits - 1), bits);
                let sign = s.bin(BinaryOp::ShiftArithmeticRight, x, top, bits);
                let one = s.k(1, bits);
                let parity = s.bin(BinaryOp::And, x, one, bits);
                let flipped = s.bin(BinaryOp::Xor, parity, sign, bits);
                Some(s.bin(BinaryOp::Subtract, flipped, sign, bits))
            },
        ),
        // The same at a width the mask was computed below: the low half of
        // a 64-bit dividend's sign.
        at(
            &[64],
            SIGNED_POWER_REMAINDER,
            "x % 4 (64-bit, masked at 32)",
            |s, _| {
                let x = s.int(64);
                let top = s.k(63, 64);
                let sign = s.bin(BinaryOp::ShiftArithmeticRight, x, top, 64);
                let half = s.op(Op::Extract { lo: 0, v: sign }, 32);
                let three = s.k(3, 32);
                let bias = s.bin(BinaryOp::And, half, three, 32);
                let bias = s.op(
                    Op::Ext {
                        signed: false,
                        v: bias,
                    },
                    64,
                );
                let sum = s.bin(BinaryOp::Add, x, bias, 64);
                let cut = s.op(Op::Extract { lo: 0, v: sum }, 32);
                let low = s.bin(BinaryOp::And, cut, three, 32);
                let low = s.op(
                    Op::Ext {
                        signed: false,
                        v: low,
                    },
                    64,
                );
                Some(s.bin(BinaryOp::Subtract, low, bias, 64))
            },
        ),
    ]
}

/// `2^k - 1` for a negative `x` and 0 otherwise.
fn bias(s: &mut Sketch, x: ValueId, bits: u16, k: u16) -> ValueId {
    let top = s.k(u128::from(bits - 1), bits);
    let sign = s.bin(BinaryOp::ShiftArithmeticRight, x, top, bits);
    let down = s.k(u128::from(bits - k), bits);
    s.bin(BinaryOp::ShiftRight, sign, down, bits)
}

/// Constant multiples as `lea`, shifts and `imul` compute them, with every
/// factor and count drawn like an input, and the lifter's sign extension.
fn integer_cases() -> Vec<Case> {
    const WIDE: &[u16] = &[32, 64];
    let wide = |rule,
                name: &str,
                constants,
                build: fn(&mut Sketch, u16, &[u128]) -> Option<ValueId>| Case {
        widths: WIDE,
        ..case(rule, name, constants, build)
    };
    fn times(s: &mut Sketch, x: ValueId, by: u128, bits: u16) -> ValueId {
        let by = s.k(by, bits);
        s.bin(BinaryOp::Multiply, x, by, bits)
    }
    // The count bits a shift of the width reads.
    fn read(bits: u16) -> u128 {
        if bits == 64 { 0x3f } else { 0x1f }
    }
    let mut shifts = Vec::new();
    for op in SHIFTS.into_iter().filter(|&op| is_x86_shift(op)) {
        shifts.push(case(
            X86_SHIFT_COUNT,
            format!("{op:?} by a masked count"),
            1,
            move |s, bits, c| {
                let mask = c[0] & 0xff | read(bits);
                (mask != 0xff).then(|| {
                    let (x, y) = (s.int(bits), s.int(8));
                    let mask = s.k(mask, 8);
                    let count = s.bin(BinaryOp::And, y, mask, 8);
                    s.bin(op, x, count, bits)
                })
            },
        ));
        shifts.push(case(
            X86_SHIFT_COUNT,
            format!("{op:?} by the low byte of a wide masked count"),
            0,
            move |s, bits, _| {
                let (x, y) = (s.int(bits), s.int(8));
                let wide = s.op(Op::Ext { signed: true, v: y }, 32);
                let mask = s.k(read(bits), 32);
                let masked = s.bin(BinaryOp::And, wide, mask, 32);
                let count = s.op(Op::Extract { lo: 0, v: masked }, 8);
                Some(s.bin(op, x, count, bits))
            },
        ));
    }
    let mut cases = vec![
        case(SIGN_EXTENSION, "(zext(x) ^ top) - top", 0, |s, bits, _| {
            let x = s.int(bits);
            let top = 1 << (bits - 1);
            let extended = s.op(
                Op::Ext {
                    signed: false,
                    v: x,
                },
                bits * 2,
            );
            let top = s.k(top, bits * 2);
            let flipped = s.bin(BinaryOp::Xor, extended, top, bits * 2);
            Some(s.bin(BinaryOp::Subtract, flipped, top, bits * 2))
        }),
        wide(CONSTANT_MULTIPLE, "x * c + x * d", 2, |s, bits, c| {
            let x = s.int(bits);
            if c.iter().any(|&c| c < 2) {
                return None;
            }
            let (left, right) = (times(s, x, c[0], bits), times(s, x, c[1], bits));
            Some(s.bin(BinaryOp::Add, left, right, bits))
        }),
        wide(CONSTANT_MULTIPLE, "x + x * d", 1, |s, bits, c| {
            let x = s.int(bits);
            let right = (c[0] > 1).then(|| times(s, x, c[0], bits))?;
            Some(s.bin(BinaryOp::Add, x, right, bits))
        }),
        wide(CONSTANT_MULTIPLE, "x * c - x * d", 2, |s, bits, c| {
            let x = s.int(bits);
            if c[1] < 2 || c[0] <= c[1] {
                return None;
            }
            let (left, right) = (times(s, x, c[0], bits), times(s, x, c[1], bits));
            Some(s.bin(BinaryOp::Subtract, left, right, bits))
        }),
        wide(CONSTANT_MULTIPLE, "(x * c) << k", 2, |s, bits, c| {
            let x = s.int(bits);
            let k = c[1] % u128::from(bits);
            if c[0] < 2 || k == 0 {
                return None;
            }
            let inner = times(s, x, c[0], bits);
            let k = s.k(k, bits);
            Some(s.bin(BinaryOp::ShiftLeft, inner, k, bits))
        }),
        wide(CONSTANT_MULTIPLE, "(x << j) << k", 2, |s, bits, c| {
            let x = s.int(bits);
            let (j, k) = (c[0] % u128::from(bits), c[1] % u128::from(bits));
            if j == 0 || k == 0 {
                return None;
            }
            let j = s.k(j, bits);
            let inner = s.bin(BinaryOp::ShiftLeft, x, j, bits);
            let k = s.k(k, bits);
            Some(s.bin(BinaryOp::ShiftLeft, inner, k, bits))
        }),
        // lea eax, [rax+rax*8] after mov eax, edi: the arithmetic is at the
        // register's width, the result its low half.
        Case {
            widths: &[32],
            ..case(
                EXTRACT_CONSTANT_MULTIPLE,
                "low half of zext(x) + zext(x) * d",
                1,
                |s, _, c| {
                    let x = s.int(32);
                    let by = c[0] & low_mask(32);
                    (by > 1).then(|| {
                        let x = s.op(
                            Op::Ext {
                                signed: false,
                                v: x,
                            },
                            64,
                        );
                        let right = times(s, x, by, 64);
                        let sum = s.bin(BinaryOp::Add, x, right, 64);
                        s.op(Op::Extract { lo: 0, v: sum }, 32)
                    })
                },
            )
        },
    ];
    cases.extend(shifts);
    cases
}

/// Integer patterns one constant away from an idiom keep their form.
#[test]
fn integer_rules_do_not_fire_one_constant_away() {
    let zext = |s: &mut Sketch, v| s.op(Op::Ext { signed: false, v }, 32);
    // The flipped bit is not the top bit of the extended value.
    for (flip, less) in [(0x40, 0x40), (0x80, 0x40), (0x40, 0x80), (0x180, 0x180)] {
        let (after, stats) = fired_on(|s| {
            let x = s.int(8);
            let wide = zext(s, x);
            let (flip, less) = (s.k(flip, 32), s.k(less, 32));
            let flipped = s.bin(BinaryOp::Xor, wide, flip, 32);
            s.bin(BinaryOp::Subtract, flipped, less, 32)
        });
        assert_eq!(stats.fired(SIGN_EXTENSION), 0, "{after:?}");
    }
    // A mask that drops a bit the shift reads: 5 bits at 64, 4 at 32.
    for (bits, mask) in [(64, 0x1f), (32, 0xf), (32, 0x2f), (64, 0x3e)] {
        let (after, stats) = fired_on(|s| {
            let (x, y) = (s.int(bits), s.int(8));
            let mask = s.k(mask, 8);
            let count = s.bin(BinaryOp::And, y, mask, 8);
            s.bin(BinaryOp::X86ShiftLeft, x, count, bits)
        });
        assert_eq!(stats.fired(X86_SHIFT_COUNT), 0, "{after:?}");
    }
    // The bias of another power, a mask with a hole, and the bias of
    // another value.
    for (k, mask, other) in [
        (2, 7, false),
        (3, 3, false),
        (3, 5, false),
        (3, 0xf, false),
        (3, 7, true),
    ] {
        for cleared in [false, true] {
            let (after, stats) = fired_on(|s| {
                let (x, y) = (s.int(32), s.int(32));
                let bias = bias(s, if other { y } else { x }, 32, k);
                let sum = s.bin(BinaryOp::Add, x, bias, 32);
                let mask = if cleared { !mask & low_mask(32) } else { mask };
                let mask = s.k(mask, 32);
                let low = s.bin(BinaryOp::And, sum, mask, 32);
                if cleared {
                    s.bin(BinaryOp::Subtract, x, low, 32)
                } else {
                    s.bin(BinaryOp::Subtract, low, bias, 32)
                }
            });
            assert_eq!(stats.fired(SIGNED_POWER_REMAINDER), 0, "{after:?}");
        }
    }
    // `x / 2` rounds towards zero only when the whole sign is subtracted.
    let (after, stats) = fired_on(|s| {
        let (x, y) = (s.int(32), s.int(32));
        let top = s.k(31, 32);
        let sign = s.bin(BinaryOp::ShiftArithmeticRight, y, top, 32);
        let sum = s.bin(BinaryOp::Subtract, x, sign, 32);
        let one = s.k(1, 32);
        s.bin(BinaryOp::ShiftArithmeticRight, sum, one, 32)
    });
    assert_eq!(stats.fired(SIGNED_POWER_DIVISION), 0, "{after:?}");
    // Multiples of two values are no multiple.
    let (after, stats) = fired_on(|s| {
        let (x, y) = (s.int(32), s.int(32));
        let two = s.k(2, 32);
        let double = s.bin(BinaryOp::Multiply, y, two, 32);
        s.bin(BinaryOp::Add, x, double, 32)
    });
    assert_eq!(stats.fired(CONSTANT_MULTIPLE), 0, "{after:?}");
}

fn all_cases() -> Vec<Case> {
    let mut cases = arithmetic_cases();
    cases.extend(division_cases());
    cases.extend(integer_cases());
    cases.extend(width_cases());
    cases.extend(compare_cases());
    cases.extend(flag_cases());
    cases.push(move_mask_case());
    cases.extend(sign_bit_cases());
    cases
}

/// One bit of two gathered as `x86_move_mask` reads them, and the complement
/// of a sign bit.
fn sign_bit_cases() -> Vec<Case> {
    fn bit(s: &mut Sketch, lo: u16, v: ValueId, bits: u16) -> Option<ValueId> {
        let lo = u8::try_from(lo).ok()?;
        let bit = s.op(Op::Extract { lo, v }, 1);
        Some(s.op(
            Op::Ext {
                signed: false,
                v: bit,
            },
            bits,
        ))
    }
    vec![
        case(AND_PARTS, "one of two bits", 1, |s, bits, c| {
            let (x, y) = (s.int(bits), s.int(bits));
            let (low, high) = (bit(s, bits - 1, x, bits)?, bit(s, bits - 1, y, bits)?);
            let one = s.k(1, bits);
            let high = s.bin(BinaryOp::ShiftLeft, high, one, bits);
            let both = s.bin(BinaryOp::Or, low, high, bits);
            let mask = s.k(1 + (c[0] & 1), bits);
            Some(s.bin(BinaryOp::And, both, mask, bits))
        }),
        case(
            EXTRACT_PARTS,
            "a bit of one of two parts",
            1,
            |s, bits, c| {
                if bits < 8 {
                    return None;
                }
                let half = bits / 2;
                let (x, y) = (s.int(half), s.int(half));
                let mut wide = |v| s.op(Op::Ext { signed: false, v }, bits);
                let (low, high) = (wide(x), wide(y));
                let count = s.k(u128::from(half), bits);
                let high = s.bin(BinaryOp::ShiftLeft, high, count, bits);
                let both = s.bin(BinaryOp::Or, low, high, bits);
                let lo = u8::try_from(half - 1 + (c[0] & 1) as u16 * half).ok()?;
                Some(s.op(Op::Extract { lo, v: both }, 1))
            },
        ),
        case(XOR_SIGN, "the complement of a sign bit", 0, |s, bits, _| {
            let x = s.int(bits);
            let sign = bit(s, bits - 1, x, bits)?;
            let one = s.k(1, bits);
            Some(s.bin(BinaryOp::Xor, sign, one, bits))
        }),
    ]
}

/// The sign bits of a vector's lanes gathered into an integer, one shifted
/// bit per lane (PMOVMSKB, MOVMSKPS, MOVMSKPD as lifted): 16 byte lanes at
/// 16 bits, 4 float lanes at 32 and 2 double lanes at 64. The source is
/// 128 bits, so the rule has random vectors only.
fn move_mask_case() -> Case {
    Case {
        rule: X86_MOVE_MASK,
        name: "sign bits of the lanes of a vector".into(),
        constants: 0,
        widths: &[16, 32, 64],
        build: Box::new(|s: &mut Sketch, bits, _: &[u128]| {
            let (lane_bits, result) = match bits {
                16 => (8u16, 32u16),
                32 => (32, 32),
                _ => (64, 64),
            };
            let source = s.int(128);
            let mut terms = Vec::new();
            for lane in 0..128 / lane_bits {
                let sign = s.op(
                    Op::Extract {
                        lo: u8::try_from(lane * lane_bits + lane_bits - 1).ok()?,
                        v: source,
                    },
                    1,
                );
                let wide = s.op(
                    Op::Ext {
                        signed: false,
                        v: sign,
                    },
                    result,
                );
                terms.push(if lane == 0 {
                    wide
                } else {
                    let count = s.k(u128::from(lane), result);
                    s.bin(BinaryOp::ShiftLeft, wide, count, result)
                });
            }
            let mut root = terms[0];
            for &term in &terms[1..] {
                root = s.bin(BinaryOp::Or, root, term, result);
            }
            Some(root)
        }),
    }
}

// The harness.

const SEED: u64 = 0x51f7;

fn x86_state(bits: u32) -> V {
    let bit = |index: u32| Some((bits >> index) & 1 == 1);
    V::Flags(FlagsValue {
        cf: bit(0),
        pf: bit(1),
        af: bit(2),
        zf: bit(3),
        sf: bit(4),
        of: bit(5),
        ..FlagsValue::default()
    })
}

fn nzcv_state(bits: u32) -> V {
    let bit = |index: u32| Some((bits >> index) & 1 == 1);
    V::Flags(FlagsValue {
        n: bit(0),
        z: bit(1),
        c: bit(2),
        v: bit(3),
        ..FlagsValue::default()
    })
}

/// Every value of one variable for the exhaustive run. A flag tuple is
/// every defined state when `all_states`, otherwise two states that set
/// each flag both ways; in both cases also the undefined tuple.
fn domain(var: &Var, all_states: bool) -> Vec<V> {
    match (&var.variable, var.class) {
        (_, Class::Int) => {
            assert!(var.bits <= 8, "exhaustive inputs are at most 8 bits wide");
            (0..1u128 << var.bits)
                .map(|value| V::Int(Some(value)))
                .chain([V::Int(None)])
                .collect()
        }
        (Variable::Nzcv, Class::Flags) => {
            let states: Vec<u32> = if all_states {
                (0..16).collect()
            } else {
                vec![5, 10]
            };
            states
                .into_iter()
                .map(nzcv_state)
                .chain([V::Flags(FlagsValue::default())])
                .collect()
        }
        (_, Class::Flags) => {
            let states: Vec<u32> = if all_states {
                (0..64).collect()
            } else {
                vec![0b101010, 0b010101]
            };
            states
                .into_iter()
                .map(x86_state)
                .chain([V::Flags(FlagsValue::default())])
                .collect()
        }
        (_, Class::Mem) => vec![V::Mem(0)],
        (_, Class::Tuple) => panic!("no tuple inputs"),
    }
}

fn random_value(var: &Var, rng: &mut Rng, index: usize) -> V {
    match (&var.variable, var.class) {
        (_, Class::Int) => {
            // One draw in 64 is poison.
            if rng.below(64) == 0 {
                V::Int(None)
            } else {
                V::Int(Some(operand(rng, var.bits, index)))
            }
        }
        (Variable::Nzcv, Class::Flags) => nzcv_state(rng.below(16) as u32),
        (_, Class::Flags) => x86_state(rng.below(64) as u32),
        (_, Class::Mem) => V::Mem(0),
        (_, Class::Tuple) => panic!("no tuple inputs"),
    }
}

struct Pair {
    before: Function,
    after: Function,
    stats: Stats,
}

fn simplify_pattern(before: Function) -> Pair {
    simplify_pattern_with_options(before, &rules_only())
}

fn simplify_pattern_with_options(before: Function, options: &Options) -> Pair {
    let mut after = before.clone();
    let stats = simplify::run(&mut after, options);
    after
        .validate()
        .unwrap_or_else(|error| panic!("invalid after simplification: {error}"));
    assert_eq!(stats.limit, None);
    Pair {
        before,
        after,
        stats,
    }
}

fn compare_on(
    pair: &Pair,
    runs: &mut (BlockRun<'_>, BlockRun<'_>),
    roots: (ValueId, ValueId),
    vector: &[V],
    context: &dyn Fn() -> String,
) {
    let before = runs
        .0
        .eval(vector, roots.0)
        .unwrap_or_else(|error| panic!("{}: before: {error:?} on {vector:?}", context()));
    let after = runs
        .1
        .eval(vector, roots.1)
        .unwrap_or_else(|error| panic!("{}: after: {error:?} on {vector:?}", context()));
    let events_agree = before.1.len() == after.1.len()
        && before
            .1
            .iter()
            .zip(&after.1)
            .all(|(before, after)| before == after);
    assert!(
        eval::value_refines(&before.0, &after.0) && events_agree,
        "{}: inputs {vector:?}: before {before:?}, after {after:?}\nrules fired: {:?}",
        context(),
        fired_rules(&pair.stats)
    );
}

fn fired_rules(stats: &Stats) -> Vec<&'static str> {
    stats
        .fired
        .iter()
        .enumerate()
        .filter(|(_, count)| **count > 0)
        .map(|(id, _)| rule_name(id as RuleId))
        .collect()
}

/// Build, simplify and compare one pattern on every input vector of the
/// exhaustive domain. Returns the vectors compared, or `None` when the
/// case does not apply to these constants.
fn exhaustive(case: &Case, bits: u16, constants: &[u128]) -> Option<u64> {
    let mut sketch = Sketch::new();
    let root = (case.build)(&mut sketch, bits, constants)?;
    let options = Options {
        aarch64_signed_add: case.rule == COND_AARCH64_SIGNED_ADD,
        ..rules_only()
    };
    let pair = simplify_pattern_with_options(sketch.returning(root), &options);
    let context = || format!("{} at {bits} bits, constants {constants:x?}", case.name);
    assert!(
        pair.stats.fired(case.rule) > 0,
        "{}: {} did not fire; fired {:?}",
        context(),
        rule_name(case.rule),
        fired_rules(&pair.stats)
    );
    let roots = (returned(&pair.before, 0), returned(&pair.after, 0));
    // The variables the pattern reads. Any other variable keeps one value.
    let mut read = vec![false; pair.before.vars.len()];
    for value in &pair.before.values {
        if let Op::LiveIn(var) = value.op {
            read[usize::from(var)] = true;
        }
    }
    let integers: u64 = pair
        .before
        .vars
        .iter()
        .zip(&read)
        .filter(|(var, read)| **read && var.class == Class::Int)
        .map(|(var, _)| (1u64 << var.bits) + 1)
        .product();
    // Every state of the previous flags while that stays within a few
    // million evaluations; the table itself is checked on all of them in
    // the condition tests.
    let all_states = integers <= 4_096;
    let domains: Vec<Vec<V>> = pair
        .before
        .vars
        .iter()
        .zip(&read)
        .map(|(var, read)| {
            if *read {
                domain(var, all_states)
            } else {
                Vec::new()
            }
        })
        .collect();
    let mut runs = (
        BlockRun::new(&pair.before, 0, SEED),
        BlockRun::new(&pair.after, 0, SEED),
    );
    let mut vector: Vec<V> = pair
        .before
        .vars
        .iter()
        .map(|var| match var.class {
            Class::Int => V::Int(None),
            Class::Flags => V::Flags(FlagsValue::default()),
            _ => V::Mem(0),
        })
        .collect();
    let mut position = vec![0usize; domains.len()];
    let mut compared = 0u64;
    let mut visited = 0u64;
    loop {
        for (index, choice) in position.iter().enumerate() {
            if let Some(value) = domains[index].get(*choice) {
                vector[index] = value.clone();
            }
        }
        // Debug builds are an order of magnitude slower and check every
        // seventh vector; release builds, which the suite runs in, check
        // every one.
        if !cfg!(debug_assertions) || visited % 7 == 0 {
            compare_on(&pair, &mut runs, roots, &vector, &context);
            compared += 1;
        }
        visited += 1;
        // Odometer.
        let mut digit = 0;
        loop {
            if digit == position.len() {
                return Some(compared);
            }
            position[digit] += 1;
            if position[digit] < domains[digit].len() {
                break;
            }
            position[digit] = 0;
            digit += 1;
        }
    }
}

fn random(
    case: &Case,
    bits: u16,
    constants: &[u128],
    vectors: usize,
    rng: &mut Rng,
) -> Option<u64> {
    let mut sketch = Sketch::new();
    let root = (case.build)(&mut sketch, bits, constants)?;
    let options = Options {
        aarch64_signed_add: case.rule == COND_AARCH64_SIGNED_ADD,
        ..rules_only()
    };
    let pair = simplify_pattern_with_options(sketch.returning(root), &options);
    let context = || format!("{} at {bits} bits, constants {constants:x?}", case.name);
    assert!(
        pair.stats.fired(case.rule) > 0,
        "{}: {} did not fire; fired {:?}",
        context(),
        rule_name(case.rule),
        fired_rules(&pair.stats)
    );
    let roots = (returned(&pair.before, 0), returned(&pair.after, 0));
    let mut runs = (
        BlockRun::new(&pair.before, 0, SEED),
        BlockRun::new(&pair.after, 0, SEED),
    );
    for index in 0..vectors {
        let vector: Vec<V> = pair
            .before
            .vars
            .iter()
            .map(|var| random_value(var, rng, index))
            .collect();
        compare_on(&pair, &mut runs, roots, &vector, &context);
    }
    Some(vectors as u64)
}

/// The constant tuples of the exhaustive run: every value of each
/// constant. Counts are one byte whatever the width.
fn every_constant(count: usize) -> Vec<Vec<u128>> {
    match count {
        0 => vec![Vec::new()],
        1 => (0..256).map(|a| vec![a]).collect(),
        2 => (0..256)
            .flat_map(|a| (0..256).map(move |b| vec![a, b]))
            .collect(),
        _ => panic!("at most two constants"),
    }
}

fn random_constants(count: usize, bits: u16, rng: &mut Rng, index: usize) -> Vec<u128> {
    (0..count)
        .map(|position| operand(rng, bits, index + 7 * position))
        .collect()
}

#[test]
fn every_rule_keeps_the_value_on_all_8_bit_inputs() {
    let mut compared: BTreeMap<RuleId, u64> = BTreeMap::new();
    for case in all_cases() {
        if !case.widths.contains(&8) {
            continue;
        }
        let mut applied = false;
        for constants in every_constant(case.constants) {
            if let Some(count) = exhaustive(&case, 8, &constants) {
                *compared.entry(case.rule).or_default() += count;
                applied = true;
            }
        }
        assert!(applied, "{} never applied at 8 bits", case.name);
    }
    // Every rule of the table has a case here, except those that need
    // more than one block or an intrinsic operand; those have their own
    // tests (the bit test's against hand-computed SDM values).
    for rule in RULES {
        // The rules over intrinsic effects are checked through the IR
        // evaluator in `compare_exchange_and_bit_test_flags_become_comparisons`
        // and `scalar_float_operations_and_compares_keep_the_ir_values`,
        // and against hand-computed SDM values in
        // `bit_test_conditions_follow_the_sdm`; the direction CLD and STD
        // leave, through the text of `rep stosb` after CLD in
        // `the_direction_flag_a_function_is_entered_with_is_clear_as_the_convention_requires`.
        if matches!(
            rule.id,
            PHI_TRIVIAL
                | COND_FLOAT_COMPARE
                | COND_X86_BIT_TEST
                | COND_COMPARE_EXCHANGE
                | BIT_TEST_UPDATE
                | X86_FLOAT_VALUE
                | X86_PACKED_LANE
                | X86_PACKED_ZERO_UPPER
                | X86_PACKED_VALUE
                | X86_FUSED_VALUE
                | X87_COMPARE_VALUE
                | X86_DIVIDE_VALUE
                | X86_WIDE_MULTIPLY_VALUE
                | X86_WIDE_MULTIPLY_FLAGS
                | DIRECTION_UPDATE
        ) {
            continue;
        }
        // The division and multiple rules exist at 32 and 64 bits only; the
        // bounds of a division are checked on every 16-bit value in
        // `rules::division`. The move mask reads a 128-bit vector.
        if matches!(
            rule.id,
            X86_MOVE_MASK
                | UNSIGNED_CONSTANT_DIVISION
                | SIGNED_CONSTANT_DIVISION
                | SIGNED_POWER_DIVISION
                | CONSTANT_REMAINDER
                | SIGNED_POWER_REMAINDER
                | CONSTANT_MULTIPLE
                | EXTRACT_CONSTANT_MULTIPLE
        ) {
            continue;
        }
        assert!(
            compared.get(&rule.id).copied().unwrap_or(0) > 0,
            "{} has no exhaustive case",
            rule.name
        );
    }
    assert!(compared.contains_key(&VALUE_NUMBERING));
    let total: u64 = compared.values().sum();
    eprintln!("{} rules, {total} input vectors compared", compared.len());
}

/// Random vectors per rule and width. Debug builds are an order of
/// magnitude slower and run a tenth; release builds, which the suite runs
/// in, run all of them.
const VECTORS: u64 = if cfg!(debug_assertions) {
    10_000
} else {
    100_000
};

#[test]
fn every_rule_keeps_the_value_on_100_000_random_inputs_per_width() {
    let cases = all_cases();
    let mut by_rule: BTreeMap<RuleId, Vec<&Case>> = BTreeMap::new();
    for case in &cases {
        by_rule.entry(case.rule).or_default().push(case);
    }
    let mut rng = Rng(0x0010_0000);
    let mut totals: BTreeMap<(RuleId, u16), u64> = BTreeMap::new();
    for (&rule, cases) in &by_rule {
        for bits in [16u16, 32, 64] {
            let cases: Vec<&&Case> = cases
                .iter()
                .filter(|case| case.widths.contains(&bits))
                .collect();
            if cases.is_empty() {
                continue;
            }
            // 100,000 vectors per rule and width, shared among its
            // patterns. A pattern without inputs is one vector per build,
            // so those rules get 2,000 constant tuples here; their value
            // computation has its own 100,000-vector test above.
            let no_inputs = matches!(
                rule,
                FOLD_BINARY
                    | FOLD_NOT
                    | FOLD_NEG
                    | FOLD_EXT
                    | FOLD_EXTRACT
                    | FOLD_INSERT
                    | FOLD_COMPARE
            );
            let target: u64 = if no_inputs { 2_000 } else { VECTORS };
            let per_case = target.div_ceil(cases.len() as u64);
            let mut done = 0u64;
            for case in &cases {
                let builds: u64 = match (case.constants, no_inputs) {
                    (_, true) => per_case,
                    (0, false) => 1,
                    _ => 50,
                };
                let vectors = if no_inputs {
                    1
                } else {
                    per_case.div_ceil(builds) as usize
                };
                let mut applied = 0u64;
                let mut attempt = 0usize;
                while applied < builds && attempt < 40 * builds as usize {
                    let constants = random_constants(case.constants, bits, &mut rng, attempt);
                    attempt += 1;
                    if let Some(count) = random(case, bits, &constants, vectors, &mut rng) {
                        done += count;
                        applied += 1;
                    }
                }
                assert!(applied > 0, "{} never applied at {bits} bits", case.name);
            }
            totals.insert((rule, bits), done);
        }
    }
    for rule in RULES {
        // The rules over intrinsic effects are checked through the IR
        // evaluator in `compare_exchange_and_bit_test_flags_become_comparisons`
        // and `scalar_float_operations_and_compares_keep_the_ir_values`,
        // and against hand-computed SDM values in
        // `bit_test_conditions_follow_the_sdm`; the direction CLD and STD
        // leave, through the text of `rep stosb` after CLD in
        // `the_direction_flag_a_function_is_entered_with_is_clear_as_the_convention_requires`.
        if matches!(
            rule.id,
            PHI_TRIVIAL
                | COND_FLOAT_COMPARE
                | COND_X86_BIT_TEST
                | COND_COMPARE_EXCHANGE
                | BIT_TEST_UPDATE
                | X86_FLOAT_VALUE
                | X86_PACKED_LANE
                | X86_PACKED_ZERO_UPPER
                | X86_PACKED_VALUE
                | X86_FUSED_VALUE
                | X87_COMPARE_VALUE
                | X86_DIVIDE_VALUE
                | X86_WIDE_MULTIPLY_VALUE
                | X86_WIDE_MULTIPLY_FLAGS
                | DIRECTION_UPDATE
        ) {
            continue;
        }
        for bits in [16u16, 32, 64] {
            let done = totals.get(&(rule.id, bits)).copied().unwrap_or(0);
            let needed = match rule.id {
                FOLD_BINARY | FOLD_NOT | FOLD_NEG | FOLD_EXT | FOLD_EXTRACT | FOLD_INSERT
                | FOLD_COMPARE => 2_000,
                // Defined at 8 bits only.
                _ if by_rule[&rule.id]
                    .iter()
                    .all(|case| !case.widths.contains(&bits)) =>
                {
                    0
                }
                _ => VECTORS,
            };
            assert!(
                done >= needed,
                "{} at {bits} bits: {done} vectors",
                rule.name
            );
        }
    }
}

// Rules that must not fire.

/// The high half of a 128-bit product shifted right by 63 and added to the
/// dividend: a multiple of it scaled by 2^-127, past the 126 bits the
/// signed-division rules reason in. They leave it alone, without
/// overflowing on the way.
#[test]
fn a_scaled_product_past_the_rules_width_is_left_alone() {
    let (after, stats) = fired_on(|s| {
        let x = s.int(64);
        let wide = s.op(Op::Ext { signed: true, v: x }, 128);
        let m = s.k(0xffff_ffff_ffff_ffff_8000_0000_0000_0001, 128);
        let product = s.bin(BinaryOp::Multiply, wide, m, 128);
        let high = s.op(Op::Extract { lo: 64, v: product }, 64);
        let k63 = s.k(63, 64);
        let shifted = s.bin(BinaryOp::ShiftArithmeticRight, high, k63, 64);
        let sum = s.bin(BinaryOp::Add, shifted, x, 64);
        let five = s.k(5, 64);
        let q = s.bin(BinaryOp::ShiftArithmeticRight, sum, five, 64);
        let sign = s.bin(BinaryOp::ShiftRight, sum, k63, 64);
        s.bin(BinaryOp::Add, q, sign, 64)
    });
    assert_eq!(stats.fired(SIGNED_CONSTANT_DIVISION), 0, "{after:?}");
    assert_eq!(stats.fired(SIGNED_POWER_DIVISION), 0, "{after:?}");
}

fn fired_on(root_of: impl FnOnce(&mut Sketch) -> ValueId) -> (Function, Stats) {
    let mut sketch = Sketch::new();
    let root = root_of(&mut sketch);
    let pair = simplify_pattern(sketch.returning(root));
    (pair.after, pair.stats)
}

#[test]
fn rules_do_not_fire_outside_their_patterns() {
    // A zero extension of a sign extension is neither extension.
    let (after, stats) = fired_on(|s| {
        let x = s.int(8);
        let inner = s.op(Op::Ext { signed: true, v: x }, 16);
        s.op(
            Op::Ext {
                signed: false,
                v: inner,
            },
            32,
        )
    });
    assert_eq!(stats.fired(EXT_EXT), 0);
    assert_eq!(after.blocks[0].body.len(), 2);

    // A slice that straddles the edge of an inserted field stays.
    let (after, stats) = fired_on(|s| {
        let (into, field) = (s.int(32), s.int(8));
        let inserted = s.op(
            Op::Insert {
                lo: 8,
                into,
                v: field,
            },
            32,
        );
        s.op(Op::Extract { lo: 4, v: inserted }, 8)
    });
    assert_eq!(stats.fired(EXTRACT_INSERT), 0);
    assert_eq!(after.blocks[0].body.len(), 2);

    // An insertion that covers only part of the one below keeps both.
    let (_, stats) = fired_on(|s| {
        let (base, under, over) = (s.int(32), s.int(16), s.int(8));
        let first = s.op(
            Op::Insert {
                lo: 0,
                into: base,
                v: under,
            },
            32,
        );
        s.op(
            Op::Insert {
                lo: 0,
                into: first,
                v: over,
            },
            32,
        )
    });
    assert_eq!(stats.fired(INSERT_INSERT), 0);

    // Nor is one over a part of a zero extension, over a sign extension, or
    // above bit 0 the extension of its field.
    for (signed, width, lo) in [(false, 16, 0), (true, 8, 0), (false, 8, 8)] {
        let (_, stats) = fired_on(|s| {
            let (under, v) = (s.int(width), s.int(8));
            let into = s.op(Op::Ext { signed, v: under }, 32);
            s.op(Op::Insert { lo, into, v }, 32)
        });
        assert_eq!(stats.fired(INSERT_EXTENSION), 0, "{signed} {width} {lo}");
    }

    // A mask that clears a bit the extension can set is not redundant.
    let (after, stats) = fired_on(|s| {
        let x = s.int(8);
        let wide = s.op(
            Op::Ext {
                signed: false,
                v: x,
            },
            32,
        );
        let mask = s.k(0x7f, 32);
        s.bin(BinaryOp::And, wide, mask, 32)
    });
    assert_eq!(stats.fired(AND_ZERO_EXTENDED), 0);
    assert_eq!(after.blocks[0].body.len(), 2);
    // Nor is any mask after a sign extension.
    let (_, stats) = fired_on(|s| {
        let x = s.int(8);
        let wide = s.op(Op::Ext { signed: true, v: x }, 32);
        let mask = s.k(0xff, 32);
        s.bin(BinaryOp::And, wide, mask, 32)
    });
    assert_eq!(stats.fired(AND_ZERO_EXTENDED), 0);

    // A shift by a count that is not a constant keeps its masking operator.
    let (after, stats) = fired_on(|s| {
        let (x, count) = (s.int(32), s.int(8));
        s.bin(BinaryOp::X86ShiftLeft, x, count, 32)
    });
    assert_eq!(stats.rewrites + stats.forwards, 0);
    assert!(matches!(
        after.value(returned(&after, 0)).op,
        Op::Bin(BinaryOp::X86ShiftLeft, ..)
    ));

    // A load is never replaced by the value just stored to its address,
    // and two loads of one address by different instructions stay two.
    let (after, stats) = fired_on(|s| {
        let (memory, address, value) = (s.memory(), s.int(64), s.int(32));
        let stored = s.place(
            Op::Store {
                mem_in: memory,
                addr: address,
                v: value,
            },
            0,
            Class::Mem,
        );
        s.insn();
        let first = s.op(
            Op::Load {
                mem: stored,
                addr: address,
            },
            32,
        );
        s.insn();
        let second = s.op(
            Op::Load {
                mem: stored,
                addr: address,
            },
            32,
        );
        s.bin(BinaryOp::Subtract, first, second, 32)
    });
    assert_eq!(stats.rewrites + stats.forwards + stats.merged, 0);
    assert_eq!(after.blocks[0].body.len(), 4);
    // The two loads of one instruction are one read.
    let (after, stats) = fired_on(|s| {
        let (memory, address) = (s.memory(), s.int(64));
        let first = s.op(
            Op::Load {
                mem: memory,
                addr: address,
            },
            32,
        );
        let second = s.op(
            Op::Load {
                mem: memory,
                addr: address,
            },
            32,
        );
        s.bin(BinaryOp::Multiply, first, second, 32)
    });
    assert_eq!(stats.merged, 1);
    assert_eq!(after.blocks[0].body.len(), 2);

    // Signed comparisons do not fold through a subtraction: a - b < 0 is
    // not a < b when the subtraction overflows.
    let (after, stats) = fired_on(|s| {
        let (x, y, zero) = (s.int(8), s.int(8), s.k(0, 8));
        let difference = s.bin(BinaryOp::Subtract, x, y, 8);
        s.cmp(Pred::Slt, difference, zero)
    });
    assert_eq!(stats.fired(COMPARE_DIFFERENCE_ZERO), 0);
    assert_eq!(after.blocks[0].body.len(), 2);
}

#[test]
fn identities_hold_for_unknown_operands_and_keep_them_out_of_the_result() {
    // `xor eax, eax` after a call: the register is zero whatever it held.
    let (after, stats) = fired_on(|s| {
        let unknown = s.unknown(32);
        s.bin(BinaryOp::Xor, unknown, unknown, 32)
    });
    assert_eq!(stats.fired(XOR_SELF), 1);
    let root = after.value(returned(&after, 0));
    assert_eq!(root.op, Op::constant(0));
    assert!(!root.tainted);
    assert_eq!(after.unknown_count(), 0);

    // An unknown operand that does matter stays, and taints the result.
    let (after, stats) = fired_on(|s| {
        let (unknown, x) = (s.unknown(32), s.int(32));
        s.bin(BinaryOp::Add, unknown, x, 32)
    });
    assert_eq!(stats.rewrites + stats.forwards, 0);
    let root = after.value(returned(&after, 0));
    assert!(root.tainted);
    assert_eq!(after.unknown_count(), 1);
}

#[test]
fn a_rewritten_value_cites_what_it_consumed_and_names_its_rule() {
    // (x + 3) + 5, each addition from its own instruction.
    let mut s = Sketch::new();
    let x = s.int(64);
    let three = s.k(3, 64);
    let inner = s.bin(BinaryOp::Add, x, three, 64);
    let second = s.insn();
    let five = s.k(5, 64);
    let outer = s.bin(BinaryOp::Add, inner, five, 64);
    let pair = simplify_pattern(s.returning(outer));
    let after = &pair.after;
    let root = after.value(returned(after, 0));
    let Op::Bin(BinaryOp::Add, base, sum) = root.op else {
        panic!("expected an addition, found {:?}", root.op);
    };
    assert!(matches!(after.value(base).op, Op::LiveIn(_)));
    assert_eq!(after.value(sum).op, Op::constant(8));
    assert_eq!(root.rule, Some(ADD_ADD_CONSTANT));
    assert_eq!(after.origins.members(root.origin), [0, second]);
    // The constant the rule made cites the same instructions.
    assert_eq!(after.origins.members(after.value(sum).origin), [0, second]);
    assert_eq!(after.value(sum).rule, Some(ADD_ADD_CONSTANT));
    // The inner addition is gone, and its instruction is still cited.
    assert_eq!(after.blocks[0].body.len(), 1);
    assert_eq!(after.insns[0].fate, Fate::Lowered);
}

#[test]
fn float_compare_conditions_become_relations_on_the_compare() {
    use crate::decompile::hir::{FloatPred, IntrinsicDef};
    use crate::ir::{Aarch64FloatOp, Effect};

    let build = |op: Aarch64FloatOp, code: u8| {
        let mut s = Sketch::new();
        let nzcv = s.var(Variable::Nzcv, 0, Class::Flags);
        let register = s.int(128);
        s.function.intrinsics.push(IntrinsicDef::Effect {
            effect: Box::new(Effect::Aarch64Float {
                op,
                bits: 64,
                operands: Vec::new(),
                destination: None,
                merge_from: None,
            }),
            reads: vec![1],
            writes: vec![nzcv],
            side_effect: false,
        });
        let compare = s.place(
            Op::Intrinsic {
                name: 0,
                args: Box::new([register]),
            },
            0,
            Class::Tuple,
        );
        let flags = s.place(
            Op::Result {
                of: compare,
                index: 0,
            },
            0,
            Class::Flags,
        );
        s.insn();
        let condition = s.op(
            Op::Cond {
                cc: CondCode::Aarch64(code),
                flags,
            },
            1,
        );
        (simplify_pattern(s.returning(condition)), compare)
    };
    // b.lt after fcmp: less than or unordered.
    let (pair, _) = build(Aarch64FloatOp::Compare, 11);
    assert_eq!(pair.stats.fired(COND_FLOAT_COMPARE), 1);
    let root = pair.after.value(returned(&pair.after, 0));
    let Op::FloatCmp { pred, compare } = root.op else {
        panic!("expected a float relation, found {:?}", root.op);
    };
    assert_eq!(pred, FloatPred::Ult);
    assert!(matches!(
        pair.after.value(compare).op,
        Op::Intrinsic { name: 0, .. }
    ));
    // The relation cites the compare and the branch that tests it.
    assert_eq!(pair.after.origins.members(root.origin), [0, 1]);
    // The flag tuple is no longer needed.
    assert_eq!(pair.after.blocks[0].body.len(), 2);
    // An operation that is not a compare keeps its exact condition.
    let (pair, _) = build(Aarch64FloatOp::Add, 11);
    assert_eq!(pair.stats.fired(COND_FLOAT_COMPARE), 0);
    assert!(matches!(
        pair.after.value(returned(&pair.after, 0)).op,
        Op::Cond { .. }
    ));
}

#[test]
fn bit_test_conditions_follow_the_sdm() {
    use crate::decompile::hir::IntrinsicDef;
    use crate::ir::{Effect, Location, RegisterSlice, Value as IrValue};

    // `bt r8d, 37` (or `bt r8d, ecx`) then a condition on its flags. The
    // Intel SDM (BT): CF is bit (offset mod 32) of the 32-bit operand, ZF is
    // unaffected, OF/SF/AF/PF are undefined.
    let build = |cc: X86Cc, by_register: bool| {
        let mut s = Sketch::new();
        let flags_var = s.var(Variable::Flags, 0, Class::Flags);
        let flags = s.leaf(Op::LiveIn(flags_var), 0, Class::Flags, Basis::Derived);
        let r8 = s.var(Variable::Register { root: "r8".into() }, 64, Class::Int);
        let r8_value = s.leaf(Op::LiveIn(r8), 64, Class::Int, Basis::Derived);
        let rcx = s.var(Variable::Register { root: "rcx".into() }, 64, Class::Int);
        let rcx_value = s.leaf(Op::LiveIn(rcx), 64, Class::Int, Basis::Derived);
        let slice = |root: &str| RegisterSlice {
            root: root.into(),
            low_bit: 0,
            bits: 32,
        };
        let index = if by_register {
            IrValue::Read {
                location: Box::new(Location::Register {
                    slice: slice("rcx"),
                }),
            }
        } else {
            IrValue::Constant { value: 37, bits: 8 }
        };
        let (reads, args): (Vec<VarId>, Vec<ValueId>) = if by_register {
            (vec![flags_var, r8, rcx], vec![flags, r8_value, rcx_value])
        } else {
            (vec![flags_var, r8], vec![flags, r8_value])
        };
        s.function.intrinsics.push(IntrinsicDef::Effect {
            effect: Box::new(Effect::X86BitTest {
                target: Location::Register { slice: slice("r8") },
                index,
                update: None,
                bits: 32,
            }),
            reads,
            writes: vec![flags_var],
            side_effect: false,
        });
        let test = s.place(
            Op::Intrinsic {
                name: 0,
                args: args.into_boxed_slice(),
            },
            0,
            Class::Tuple,
        );
        let result = s.place(Op::Result { of: test, index: 0 }, 0, Class::Flags);
        s.insn();
        let condition = s.op(
            Op::Cond {
                cc: CondCode::X86(cc),
                flags: result,
            },
            1,
        );
        simplify_pattern(s.returning(condition))
    };
    let value = |pair: &Pair, r8: u128, rcx: u128, zf: bool| {
        let mut run = BlockRun::new(&pair.after, 0, SEED);
        let mut vector = vec![
            V::Flags(FlagsValue {
                zf: Some(zf),
                ..FlagsValue::default()
            }),
            V::Int(Some(r8)),
            V::Int(Some(rcx)),
        ];
        vector.resize(pair.after.vars.len(), V::Int(None));
        match run.eval(&vector, returned(&pair.after, 0)) {
            Ok((V::Int(Some(bit)), _)) => bit,
            other => panic!("expected a bit, found {other:?}"),
        }
    };
    let samples: [u128; 5] = [0, 0x20, 0xffff_ffdf, 0x1_0000_0020, 0xdead_beef_0000_0021];
    for (cc, by_register) in [
        (X86Cc::B, false),
        (X86Cc::Ae, false),
        (X86Cc::B, true),
        (X86Cc::Ae, true),
    ] {
        let pair = build(cc, by_register);
        assert_eq!(
            pair.stats.fired(COND_X86_BIT_TEST),
            1,
            "{cc:?} {:?}",
            fired_rules(&pair.stats)
        );
        for r8 in samples {
            for rcx in [5u128, 37, 0xffff_ffff_0000_0005, 31] {
                // Hand computation: the offset is the immediate 37 or ecx,
                // modulo 32; the operand is the low 32 bits of r8.
                let offset = if by_register {
                    (rcx & 0xffff_ffff) % 32
                } else {
                    37 % 32
                };
                let carry = ((r8 & 0xffff_ffff) >> offset) & 1;
                let expected = if cc == X86Cc::B { carry } else { carry ^ 1 };
                assert_eq!(
                    value(&pair, r8, rcx, false),
                    expected,
                    "{cc:?} r8 {r8:#x} rcx {rcx:#x}"
                );
            }
        }
    }
    // ZF passes through unchanged.
    let pair = build(X86Cc::E, false);
    assert_eq!(pair.stats.fired(COND_X86_BIT_TEST), 1);
    assert_eq!(value(&pair, 0x20, 0, true), 1);
    assert_eq!(value(&pair, 0x20, 0, false), 0);
    // A condition on an undefined flag is left as it is.
    let pair = build(X86Cc::S, false);
    assert_eq!(pair.stats.fired(COND_X86_BIT_TEST), 0);
}

#[test]
fn every_rule_has_a_distinct_identifier_and_name() {
    let mut ids: Vec<RuleId> = RULES.iter().map(|rule| rule.id).collect();
    ids.extend([SCCP_CONSTANT, VALUE_NUMBERING, PHI_CYCLE]);
    let count = ids.len();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), count);
    assert!(ids.iter().all(|&id| usize::from(id) < RULE_ID_LIMIT));
    let mut names: Vec<&str> = ids.iter().map(|&id| rule_name(id)).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), count);
    assert!(!names.contains(&"unknown_rule"));
    assert_eq!(rule_name(9_999), "unknown_rule");
    // Every operation kind a rule names is one `kind_of` can return.
    assert_eq!(kind_of(&Op::constant(0)), None);
    assert_eq!(kind_of(&Op::Not(0)), Some(Kind::Not));
}

/// Programs whose branch tests the flags of CMPXCHG or BT. The expected
/// behaviour is the IR evaluator's, run on the IR; the text must test the
/// accumulator or the bit instead of a flag tuple.
#[test]
fn compare_exchange_and_bit_test_flags_become_comparisons() {
    use crate::decompile::emit::tests::{check_citations, check_traces, run, side, text};
    use crate::decompile::ssa_build::tests::{
        absolute, based, block, branch, constant, function, location, memory, read, store, write,
    };
    use crate::ir::{Effect, Value};

    let ret = || Effect::Return { stack_pop_bytes: 0 };
    let tail = |taken: u64| {
        [
            block(0x10, &[], vec![store(absolute(0x5000), constant(1)), ret()]),
            block(
                taken,
                &[],
                vec![store(absolute(0x5000), read("rax")), ret()],
            ),
        ]
    };
    // lock cmpxchg [rcx], rdx; je: ZF says the accumulator is unchanged.
    for (bits, code) in [(64, "e"), (64, "ne"), (32, "e"), (16, "ne")] {
        let mut blocks = vec![block(
            0,
            &[0x20, 0x10],
            vec![
                write("rax", constant(5)),
                Effect::X86CompareExchange {
                    destination: memory(based("rcx", 0), bits),
                    source: read("rdx"),
                    bits,
                },
                branch(0x20, Some(code)),
            ],
        )];
        blocks.extend(tail(0x20));
        let ir = function(blocks);
        let output = run(&ir, Some(side("pe", "x86_64")));
        let printed = text(&output);
        assert!(!printed.contains("flags_t"), "{bits} {code}\n{printed}");
        assert!(!printed.contains("__x86_cond"), "{bits} {code}\n{printed}");
        assert!(check_traces("cmpxchg", &ir, &output) > 0);
        check_citations("cmpxchg", &output);
    }
    // bts rax, 3; jb / bt ecx, 35; jae: CF is the tested bit before the
    // instruction, and BTS sets it (the count is taken modulo the width).
    for (target, bits, index, update, code) in [
        ("rax", 64u8, 3u64, Some(X86BitUpdate::Set), "b"),
        ("rax", 64, 67, Some(X86BitUpdate::Reset), "ae"),
        ("rax", 64, 1, Some(X86BitUpdate::Complement), "b"),
        ("rcx", 32, 35, None, "ae"),
        ("rcx", 16, 4, None, "b"),
    ] {
        let mut blocks = vec![block(
            0,
            &[0x20, 0x10],
            vec![
                Effect::X86BitTest {
                    target: location(target, 0, bits),
                    index: Value::Constant {
                        value: index,
                        bits: 8,
                    },
                    update,
                    bits: u16::from(bits),
                },
                branch(0x20, Some(code)),
            ],
        )];
        blocks.extend(tail(0x20));
        let ir = function(blocks);
        let output = run(&ir, Some(side("pe", "x86_64")));
        let printed = text(&output);
        assert!(
            !printed.contains("__x86_bit_test"),
            "{target} {index}\n{printed}"
        );
        assert!(
            !printed.contains("__x86_cond"),
            "{target} {index}\n{printed}"
        );
        assert!(check_traces("bit test", &ir, &output) > 0);
        check_citations("bit test", &output);
    }
}
