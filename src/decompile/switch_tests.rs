//! Switch statements from jump tables: recognition, layout, text and the
//! tree evaluator. Expected values are computed by hand from the fixture.

use crate::decompile::emit::tests::{check_citations, run, run_profile, side, text};
use crate::decompile::emit_text::case_labels;
use crate::decompile::eval::{self, Exit, Machine, V};
use crate::decompile::pipeline::{GraphSideInfo, Output};
use crate::decompile::ssa_build::tests::{
    add, based, block, branch, compare, constant, function, load, read, slice, store, write,
};
use crate::ir::{
    BinaryOp, ControlTarget, Effect, EffectiveAddress, EffectiveAddressParts, FunctionIr, IrBlock,
    Location, Value,
};
use crate::jump_table::{IndexRemapEvidence, JumpTableEntry, JumpTableEvidence, SelectorProof};
use crate::ssa::Variable;

const TABLE: u64 = 0x5000;

fn and(left: Value, right: Value) -> Value {
    Value::Binary {
        op: BinaryOp::And,
        left: Box::new(left),
        right: Box::new(right),
        bits: 64,
    }
}

/// `jmp [TABLE + index * 8]`.
pub(crate) fn dispatch(index: &str) -> Effect {
    Effect::Branch {
        target: ControlTarget::Indirect {
            value: Value::Read {
                location: Box::new(Location::Memory {
                    address: EffectiveAddress::from(EffectiveAddressParts {
                        segment: None,
                        linear_bits: None,
                        base: None,
                        index: Some(slice(index, 0, 64)),
                        index_signed: false,
                        scale: 8,
                        displacement: TABLE as i64,
                        address_bits: 64,
                        absolute: None,
                    }),
                    bits: 64,
                }),
            },
        },
        condition: None,
    }
}

fn ret() -> Effect {
    Effect::Return { stack_pop_bytes: 0 }
}

/// Evidence for a table of 8-byte absolute destinations at `TABLE`.
pub(crate) fn evidence(targets: &[u64]) -> JumpTableEvidence {
    JumpTableEvidence {
        encoding: "absolute64".to_owned(),
        selector: "rcx".to_owned(),
        guard_address: 0,
        alternate_guard_address: None,
        index_remap: None,
        selector_proof: None,
        reentry_guards: Vec::new(),
        default_address: Some(0x100),
        table_address: TABLE,
        table_file_offset: TABLE,
        target_base: None,
        entries: targets
            .iter()
            .enumerate()
            .map(|(index, &target)| JumpTableEntry {
                index: index as u32,
                entry_address: TABLE + 8 * index as u64,
                file_offset: TABLE + 8 * index as u64,
                bytes: target
                    .to_le_bytes()
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect(),
                target_address: target,
            })
            .collect(),
        assumptions: Vec::new(),
    }
}

pub(crate) fn pe_side(jump: u64, table: JumpTableEvidence) -> GraphSideInfo {
    GraphSideInfo {
        jump_tables: vec![(jump, table)],
        ..side("pe", "x86_64")
    }
}

/// ```text
/// 0x00: rcx &= 3; if (rcx > 3) goto 0x100      (never taken)
/// 0x03: jmp [0x5000 + rcx * 8]                 0 -> 0x10, 1 -> 0x20, 2 -> 0x10, 3 -> 0x30
/// 0x10: rax = 1; return
/// 0x20: [0x6000] = 2; goto 0x30
/// 0x30: rax = rcx + 7; return
/// 0x100: rax = 0; return
/// ```
pub(crate) fn table_dispatch() -> FunctionIr {
    function(vec![
        block(
            0,
            &[0x100, 3],
            vec![
                write("rcx", and(read("rcx"), constant(3))),
                compare(read("rcx"), constant(3)),
                branch(0x100, Some("a")),
            ],
        ),
        block(3, &[0x10, 0x20, 0x30], vec![dispatch("rcx")]),
        block(0x10, &[], vec![write("rax", constant(1)), ret()]),
        block(
            0x20,
            &[0x30],
            vec![
                store(
                    EffectiveAddress::from(EffectiveAddressParts {
                        absolute: Some(0x6000),
                        ..based("rcx", 0).into_parts()
                    }),
                    constant(2),
                ),
                branch(0x30, None),
            ],
        ),
        block(
            0x30,
            &[],
            vec![
                write(
                    "rax",
                    Value::Binary {
                        op: BinaryOp::Add,
                        left: Box::new(read("rcx")),
                        right: Box::new(constant(7)),
                        bits: 64,
                    },
                ),
                ret(),
            ],
        ),
        block(0x100, &[], vec![write("rax", constant(0)), ret()]),
    ])
}

pub(crate) fn table_side() -> GraphSideInfo {
    pe_side(3, evidence(&[0x10, 0x20, 0x10, 0x30]))
}

/// Run the tree on seeds 1 to 8 and compare each with the IR trace, both
/// with the table as image memory. Returns the trees' traces.
fn traces(ir: &FunctionIr, output: &Output) -> Vec<(u64, eval::TreeTrace)> {
    let emitted = output.emitted.as_ref().expect("the emitter ran");
    let function = output.ssa.hir().expect("native HIR");
    (1..=8)
        .map(|seed| {
            let expected = eval::run_ir_with_image(ir, seed, 64, &emitted.tree.image).unwrap();
            let actual =
                eval::run_tree(function, &emitted.tree, &emitted.calls, seed, 10_000).unwrap();
            eval::check_refines_tree(&expected, &actual)
                .unwrap_or_else(|error| panic!("seed {seed}: {error}\n{}", text(output)));
            (seed, actual)
        })
        .collect()
}

#[test]
fn a_guarded_jump_table_is_a_switch_whose_cases_list_the_table_entries() {
    let ir = table_dispatch();
    let output = run(&ir, Some(table_side()));
    let text = text(&output);
    check_citations("table_dispatch", &output);
    assert!(text.contains("switch ("), "{text}");
    // Entries 0 and 2 share a destination, 1 and 3 have their own; the
    // destinations are laid out in address order 0x10, 0x20, 0x30.
    let first = text.find("case 0: case 2:").expect("entries 0 and 2");
    let second = text.find("case 1:").expect("entry 1");
    let third = text.find("case 3:").expect("entry 3");
    assert!(first < second && second < third, "{text}");
    // 0x20 continues in 0x30, the next case: it falls into it.
    assert!(!text[second..third].contains("break"), "{text}");
    assert!(!text.contains("goto"), "{text}");
    assert!(!text.contains("__jump_indirect"), "{text}");
    // The guard proves the dispatch goes nowhere else: complete.
    assert_eq!(
        output.decompilation.status,
        crate::decompile::DecompilationStatus::Complete,
        "{text}\n{:?}",
        output.decompilation.unknowns
    );
}

#[test]
fn remapped_switch_reads_both_spans_and_keeps_repeated_case_labels() {
    let map = TABLE - 4;
    let mut ir = table_dispatch();
    ir.blocks[1] = block(
        3,
        &[0x10, 0x20, 0x30],
        vec![
            write(
                "r8",
                Value::Extend {
                    value: Box::new(Value::Read {
                        location: Box::new(Location::Memory {
                            address: based("rcx", map as i64),
                            bits: 8,
                        }),
                    }),
                    bits: 64,
                    signed: false,
                },
            ),
            dispatch("r8"),
        ],
    );
    let mut proof = evidence(&[0x10, 0x20, 0x10, 0x30]);
    proof.index_remap = Some(IndexRemapEvidence {
        address: map,
        file_offset: map,
        bytes: "00010002".into(),
    });
    for (entry, slot) in proof.entries.iter_mut().zip([0, 1, 0, 2]) {
        entry.entry_address = TABLE + slot * 8;
        entry.file_offset = entry.entry_address;
    }
    let output = run(&ir, Some(pe_side(4, proof.clone())));
    let source = text(&output);
    assert!(
        source.contains("switch (") && source.contains("case 0: case 2:"),
        "{source}"
    );
    assert!(!source.contains("__jump_indirect"), "{source}");
    let tree = &output.emitted.as_ref().unwrap().tree;
    for (address, byte) in (map..TABLE).zip([0, 1, 0, 2]) {
        assert!(tree.image.contains(&(address, byte)));
    }
    traces(&ir, &output);

    proof.entries[2].bytes = "2000000000000000".into();
    let conflicted = run(&ir, Some(pe_side(4, proof)));
    assert!(text(&conflicted).contains("__jump_indirect"));
}

#[test]
fn rounded_switch_checks_each_original_selector_before_rendering_cases() {
    let mut ir = table_dispatch();
    ir.blocks[1] = block(
        3,
        &[0x10, 0x20, 0x30],
        vec![
            write(
                "r8",
                Value::Binary {
                    op: BinaryOp::ShiftRight,
                    left: Box::new(and(add(read("rcx"), constant(1)), constant(!1))),
                    right: Box::new(constant(1)),
                    bits: 64,
                },
            ),
            dispatch("r8"),
        ],
    );
    let mut proof = evidence(&[0x10, 0x20, 0x30]);
    proof.selector_proof = Some(SelectorProof::RoundedUnsigned {
        compare_address: 1,
        source: "rcx".into(),
        input_upper_bound: 3,
        addend: 1,
        mask: !1,
        shift: 1,
        calculation_addresses: vec![3],
    });
    // CLI and MCP can transport the mask without losing low bits in a JSON number.
    let mut serialized = serde_json::to_value(&proof).unwrap();
    assert_eq!(serialized["selector_proof"]["mask"], "0xfffffffffffffffe");
    let roundtrip: JumpTableEvidence = serde_json::from_value(serialized.clone()).unwrap();
    assert_eq!(roundtrip.selector_proof, proof.selector_proof);
    serialized["selector_proof"]["mask"] = serde_json::Value::from(!1_u64);
    let roundtrip: JumpTableEvidence = serde_json::from_value(serialized).unwrap();
    assert_eq!(roundtrip.selector_proof, proof.selector_proof);
    let output = run(&ir, Some(pe_side(4, proof.clone())));
    let source = text(&output);
    assert!(
        source.contains("switch (") && source.contains("case 1: case 2:"),
        "{source}"
    );
    assert!(!source.contains("__jump_indirect"), "{source}");
    traces(&ir, &output);

    let Some(SelectorProof::RoundedUnsigned { addend, .. }) = &mut proof.selector_proof else {
        unreachable!()
    };
    *addend = 0;
    let mismatched = run(&ir, Some(pe_side(4, proof)));
    assert!(text(&mismatched).contains("__jump_indirect"));
}

/// ```text
/// 0x00: if (rcx <= first) goto 0x05
/// 0x02: rcx &= 7; if (rcx >= 4) goto 0x100
/// 0x05: jmp [0x5000 + ((rcx + 1 & ~1) >> 1) * 8]
/// ```
fn guarded_ways(first: u64) -> FunctionIr {
    let mut ir = table_dispatch();
    ir.blocks[0] = block(
        0,
        &[5, 2],
        vec![compare(read("rcx"), constant(first)), branch(5, Some("be"))],
    );
    ir.blocks[1] = block(
        2,
        &[0x100, 5],
        vec![
            write("rcx", and(read("rcx"), constant(7))),
            compare(read("rcx"), constant(4)),
            branch(0x100, Some("ae")),
        ],
    );
    let index = Value::Binary {
        op: BinaryOp::ShiftRight,
        left: Box::new(and(add(read("rcx"), constant(1)), constant(!1))),
        right: Box::new(constant(1)),
        bits: 64,
    };
    ir.blocks.insert(
        2,
        block(
            5,
            &[0x10, 0x20, 0x30],
            vec![write("r8", index), dispatch("r8")],
        ),
    );
    ir
}

/// Each way into the dispatch bounds the value it brings, by 5 and by 3: the
/// index is 0 to 3 and the switch tests it. With 7 in the first comparison
/// the index can be 4, for which the table has no row.
#[test]
fn a_dispatch_behind_several_guards_is_a_switch_on_its_index() {
    let mut proof = evidence(&[0x10, 0x20, 0x10, 0x30]);
    proof.encoding = "x86_64_pe_rounded_rva_u32".into();
    proof.default_address = None;
    proof.selector_proof = Some(SelectorProof::JoinedUnsigned {
        compare_addresses: vec![0, 3],
        source: "rcx".into(),
        input_upper_bound: 5,
        addend: 1,
        mask: !1,
        shift: 1,
        calculation_addresses: vec![5],
    });
    let ir = guarded_ways(5);
    let output = run(&ir, Some(pe_side(6, proof.clone())));
    let source = text(&output);
    assert!(source.contains(">> 1) {"), "{source}");
    for case in ["case 0: case 2:", "case 1:", "case 3:"] {
        assert!(source.contains(case), "{case}\n{source}");
    }
    assert!(!source.contains("__jump_indirect"), "{source}");
    traces(&ir, &output);

    let wide = run(&guarded_ways(7), Some(pe_side(6, proof.clone())));
    assert!(text(&wide).contains("__jump_indirect"));
    let Some(SelectorProof::JoinedUnsigned { addend, .. }) = &mut proof.selector_proof else {
        unreachable!()
    };
    *addend = 0;
    let mismatched = run(&ir, Some(pe_side(6, proof)));
    assert!(text(&mismatched).contains("__jump_indirect"));
}

#[test]
fn the_tree_of_a_switch_runs_each_case_as_computed_by_hand() {
    let ir = table_dispatch();
    let output = run(&ir, Some(table_side()));
    let rcx = Variable::Register { root: "rcx".into() };
    let rax = Variable::Register { root: "rax".into() };
    let mut seen = [false; 4];
    for (seed, trace) in traces(&ir, &output) {
        let Some(V::Int(Some(entry))) = Some(Machine::new(seed).variable(&rcx)) else {
            panic!("seed {seed}: rcx has an initial value");
        };
        let index = (entry & 3) as usize;
        seen[index] = true;
        // By hand: entries 0 and 2 return 1; entry 1 stores 2 at 0x6000 and
        // returns 1 + 7; entry 3 returns 3 + 7.
        let expected: u128 = match index {
            0 | 2 => 1,
            1 => 8,
            _ => 10,
        };
        assert!(
            matches!(trace.exit, Exit::Return { .. }),
            "{:?}",
            trace.exit
        );
        let returned = trace
            .observed
            .iter()
            .find(|(variable, _)| *variable == rax)
            .map(|(_, value)| value.clone());
        assert_eq!(returned, Some(V::Int(Some(expected))), "seed {seed}");
        let stores = trace
            .events
            .iter()
            .filter(|event| {
                matches!(
                    event,
                    eval::Event::Store {
                        address: 0x6000,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(stores, usize::from(index == 1), "seed {seed}");
    }
    // The seeds reach more than one case.
    assert!(
        seen.iter().filter(|&&reached| reached).count() >= 2,
        "{seen:?}"
    );
}

#[test]
fn a_table_whose_bytes_disagree_with_its_destinations_stays_an_indirect_jump() {
    let ir = table_dispatch();
    let mut table = evidence(&[0x10, 0x20, 0x10, 0x30]);
    // Entry 3's bytes name 0x10, its recorded destination 0x30.
    table.entries[3].bytes = "1000000000000000".to_owned();
    let output = run(&ir, Some(pe_side(3, table)));
    let text = text(&output);
    assert!(!text.contains("switch ("), "{text}");
    assert!(text.contains("__jump_indirect"), "{text}");
}

#[test]
fn a_guard_that_admits_more_values_than_the_table_lists_is_no_switch() {
    let ir = table_dispatch();
    // Three entries, but the guard lets 0 ..= 3 through.
    let output = run(&ir, Some(pe_side(3, evidence(&[0x10, 0x20, 0x10]))));
    let text = text(&output);
    assert!(!text.contains("switch ("), "{text}");
}

/// The dispatch inside a loop: each case goes back to the loop header,
/// one leaves the loop.
///
/// ```text
/// 0x00: rax = 0
/// 0x10: rcx = [0x7000]; rcx &= 1; if (rcx > 1) goto 0x40
/// 0x13: jmp [0x5000 + rcx * 8]            0 -> 0x20, 1 -> 0x30
/// 0x20: rax += 1; [0x7000] = rax; goto 0x10
/// 0x30: return
/// 0x40: return
/// ```
pub(crate) fn looped_dispatch() -> FunctionIr {
    let mut blocks = vec![
        block(
            0,
            &[0x10],
            vec![write("rax", constant(0)), branch(0x10, None)],
        ),
        block(
            0x10,
            &[0x40, 0x14],
            vec![
                write(
                    "rcx",
                    crate::decompile::ssa_build::tests::load(EffectiveAddress::from(
                        EffectiveAddressParts {
                            absolute: Some(0x7000),
                            ..based("rcx", 0).into_parts()
                        },
                    )),
                ),
                write("rcx", and(read("rcx"), constant(1))),
                compare(read("rcx"), constant(1)),
                branch(0x40, Some("a")),
            ],
        ),
        block(0x14, &[0x20, 0x30], vec![dispatch("rcx")]),
        block(
            0x20,
            &[0x10],
            vec![
                write(
                    "rax",
                    Value::Binary {
                        op: BinaryOp::Add,
                        left: Box::new(read("rax")),
                        right: Box::new(constant(1)),
                        bits: 64,
                    },
                ),
                store(
                    EffectiveAddress::from(EffectiveAddressParts {
                        absolute: Some(0x7000),
                        ..based("rcx", 0).into_parts()
                    }),
                    read("rax"),
                ),
                branch(0x10, None),
            ],
        ),
        block(0x30, &[], vec![ret()]),
        block(0x40, &[], vec![ret()]),
    ];
    blocks.sort_by_key(|block: &IrBlock| block.start);
    function(blocks)
}

#[test]
fn a_switch_inside_a_loop_continues_the_loop_and_keeps_the_trace() {
    let ir = looped_dispatch();
    let output = run(&ir, Some(pe_side(0x14, evidence(&[0x20, 0x30]))));
    let text = text(&output);
    check_citations("looped_dispatch", &output);
    assert!(text.contains("switch ("), "{text}");
    assert!(
        text.contains("case 0:") && text.contains("case 1:"),
        "{text}"
    );
    assert!(!text.contains("__jump_indirect"), "{text}");
    traces(&ir, &output);
}

/// A guard that does send values elsewhere, and a table entry that goes
/// where the guard does.
///
/// ```text
/// 0x00: rcx &= 7; if (rcx > 2) goto 0x100      (taken for 3 ..= 7)
/// 0x03: jmp [0x5000 + rcx * 8]                 0 -> 0x10, 1 -> 0x100, 2 -> 0x20
/// 0x10: rax = 1; return
/// 0x20: rax = rcx + 5; return
/// 0x100: rax = 0; return
/// ```
pub(crate) fn defaulted_dispatch() -> FunctionIr {
    function(vec![
        block(
            0,
            &[0x100, 3],
            vec![
                write("rcx", and(read("rcx"), constant(7))),
                compare(read("rcx"), constant(2)),
                branch(0x100, Some("a")),
            ],
        ),
        block(3, &[0x10, 0x20, 0x100], vec![dispatch("rcx")]),
        block(0x10, &[], vec![write("rax", constant(1)), ret()]),
        block(
            0x20,
            &[],
            vec![
                write(
                    "rax",
                    Value::Binary {
                        op: BinaryOp::Add,
                        left: Box::new(read("rcx")),
                        right: Box::new(constant(5)),
                        bits: 64,
                    },
                ),
                ret(),
            ],
        ),
        block(0x100, &[], vec![write("rax", constant(0)), ret()]),
    ])
}

#[test]
fn the_default_of_a_folded_guard_takes_values_past_the_table_and_entries_that_go_there() {
    let ir = defaulted_dispatch();
    let output = run(&ir, Some(pe_side(3, evidence(&[0x10, 0x100, 0x20]))));
    let text = text(&output);
    check_citations("defaulted_dispatch", &output);
    assert!(text.contains("switch ("), "{text}");
    assert!(text.contains("default:"), "{text}");
    // Entry 1 goes where the guard sends 3 ..= 7: it is the default's, and
    // no case lists it.
    assert!(
        text.contains("case 0:") && text.contains("case 2:"),
        "{text}"
    );
    assert!(!text.contains("case 1:"), "{text}");
    assert!(!text.contains("__jump_indirect"), "{text}");
    let rcx = Variable::Register { root: "rcx".into() };
    let rax = Variable::Register { root: "rax".into() };
    let mut reached = [false; 8];
    let emitted = output.emitted.as_ref().expect("the emitter ran");
    let function = output.ssa.hir().expect("native HIR");
    for seed in 1..=64 {
        let Some(V::Int(Some(entry))) = Some(Machine::new(seed).variable(&rcx)) else {
            panic!("seed {seed}: rcx has an initial value");
        };
        let index = (entry & 7) as usize;
        reached[index] = true;
        let expected = eval::run_ir_with_image(&ir, seed, 64, &emitted.tree.image).unwrap();
        let actual = eval::run_tree(function, &emitted.tree, &emitted.calls, seed, 10_000).unwrap();
        eval::check_refines_tree(&expected, &actual)
            .unwrap_or_else(|error| panic!("seed {seed}: {error}\n{text}"));
        // By hand: 0 returns 1, 2 returns 2 + 5, 1 and 3 ..= 7 return 0.
        let value: u128 = match index {
            0 => 1,
            2 => 7,
            _ => 0,
        };
        let returned = actual
            .observed
            .iter()
            .find(|(variable, _)| *variable == rax)
            .map(|(_, value)| value.clone());
        assert_eq!(returned, Some(V::Int(Some(value))), "seed {seed}\n{text}");
    }
    // The seeds reach a case, the entry that goes to the default, and a
    // value past the table.
    assert!(reached[0] || reached[2], "{reached:?}");
    assert!(reached[1], "{reached:?}");
    assert!(reached[3..].iter().any(|&seen| seen), "{reached:?}");
}

/// The shape of a C `switch` without `default`: the guard skips to where the
/// cases meet. With `phi`, the cases set RAX, which the join reads, so the
/// guard's arm copies 0 into the join's variable; without, the cases store
/// and nothing is copied on the guard's arm.
///
/// ```text
/// 0x00: [rax = 0]; rcx &= 3; if (rcx > 1) goto 0x100
/// 0x0n: jmp [0x5000 + rcx * 8]          0 -> 0x10, 1 -> 0x20
/// 0x10: rax = 1  or  [0x7000] = 1; goto 0x100
/// 0x20: rax = 2  or  [0x7008] = 2; goto 0x100
/// 0x100: [0x6000] = rax; ... [0x6078] = rax; return
/// ```
pub(crate) fn joined_dispatch(phi: bool) -> (FunctionIr, u64) {
    let mut guard = Vec::new();
    if phi {
        guard.push(write("rax", constant(0)));
    }
    guard.extend([
        write("rcx", and(read("rcx"), constant(3))),
        compare(read("rcx"), constant(1)),
        branch(0x100, Some("a")),
    ]);
    let jump = guard.len() as u64;
    let case = |value: u64| {
        if phi {
            write("rax", constant(value))
        } else {
            store(
                EffectiveAddress::from(EffectiveAddressParts {
                    absolute: Some(0x7000 + 8 * (value - 1)),
                    ..based("rcx", 0).into_parts()
                }),
                constant(value),
            )
        }
    };
    let ir = function(vec![
        block(0, &[0x100, jump], guard),
        block(jump, &[0x10, 0x20], vec![dispatch("rcx")]),
        block(0x10, &[0x100], vec![case(1), branch(0x100, None)]),
        block(0x20, &[0x100], vec![case(2), branch(0x100, None)]),
        block(0x100, &[], join_tail()),
    ]);
    (ir, jump)
}

/// `[0x6000] = rax; [0x6008] = rax; ... [0x6078] = rax; return`: sixteen
/// stores, too long to be copied into each case.
fn join_tail() -> Vec<Effect> {
    let mut effects: Vec<Effect> = (0..16)
        .map(|index| {
            store(
                EffectiveAddress::from(EffectiveAddressParts {
                    absolute: Some(0x6000 + 8 * index),
                    ..based("rcx", 0).into_parts()
                }),
                read("rax"),
            )
        })
        .collect();
    effects.push(ret());
    effects
}

/// The dispatch loads the table entry into the selector's own register,
/// which the join behind the switch reads:
///
/// ```text
/// 0x00: rax = rcx & 7; if (rax > 3) goto 0x100
/// 0x02: rax = [0x5000 + rax * 8]; jmp rax    0, 2 -> 0x10; 1, 3 -> 0x20
/// 0x10: [0x7000] = 1; goto 0x100
/// 0x20: [0x7008] = 2; goto 0x100
/// 0x100: [0x6000] = rax; ... [0x6078] = rax; return
/// ```
///
/// Behind the switch RAX holds the case's address, or the selector where it
/// was out of range, so all three are one variable if nothing says that the
/// `switch` still reads the selector once the entry is loaded.
#[test]
fn a_switch_reads_its_selector_after_the_table_entry_takes_its_register() {
    let table = EffectiveAddress::from(EffectiveAddressParts {
        index: Some(slice("rax", 0, 64)),
        scale: 8,
        base: None,
        displacement: TABLE as i64,
        ..based("rcx", 0).into_parts()
    });
    let case = |value: u64| {
        vec![
            store(
                EffectiveAddress::from(EffectiveAddressParts {
                    absolute: Some(0x7000 + 8 * (value - 1)),
                    ..based("rcx", 0).into_parts()
                }),
                constant(value),
            ),
            branch(0x100, None),
        ]
    };
    let ir = function(vec![
        block(
            0,
            &[0x100, 3],
            vec![
                write("rax", and(read("rcx"), constant(7))),
                compare(read("rax"), constant(3)),
                branch(0x100, Some("a")),
            ],
        ),
        block(
            3,
            &[0x10, 0x20],
            vec![
                write("rax", load(table)),
                Effect::Branch {
                    target: ControlTarget::Indirect { value: read("rax") },
                    condition: None,
                },
            ],
        ),
        block(0x10, &[0x100], case(1)),
        block(0x20, &[0x100], case(2)),
        block(0x100, &[], join_tail()),
    ]);
    let output = run(&ir, Some(pe_side(4, evidence(&[0x10, 0x20, 0x10, 0x20]))));
    let text = text(&output);
    assert!(text.contains("switch ("), "{text}");
    assert!(text.contains("case 0: case 2:"), "{text}");
    // Each seed stores what the machine code stores: 1 or 2 by the selector
    // in range, and the case's address or the selector behind the switch.
    traces(&ir, &output);
}

#[test]
fn a_guard_that_skips_to_the_join_prints_no_empty_default() {
    let rcx = Variable::Register { root: "rcx".into() };
    let rax = Variable::Register { root: "rax".into() };
    for phi in [true, false] {
        let (ir, jump) = joined_dispatch(phi);
        let output = run(&ir, Some(pe_side(jump, evidence(&[0x10, 0x20]))));
        let text = text(&output);
        check_citations("joined_dispatch", &output);
        assert!(text.contains("switch ("), "{text}");
        assert!(!text.contains("__jump_indirect"), "{text}");
        // C11 6.8.1: a label, `default:` included, labels a statement; one
        // right before `}` labels none, and the text does not compile.
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        for pair in lines.windows(2) {
            assert!(
                !((pair[0] == "default:" || pair[0].starts_with("case ")) && pair[1] == "}"),
                "{text}"
            );
        }
        let emitted = output.emitted.as_ref().expect("the emitter ran");
        let function = output.ssa.hir().expect("native HIR");
        for seed in 1..=16 {
            let machine = Machine::new(seed);
            let (Some(V::Int(Some(entry))), Some(V::Int(Some(initial)))) =
                (Some(machine.variable(&rcx)), Some(machine.variable(&rax)))
            else {
                panic!("seed {seed}: rcx and rax have initial values");
            };
            let expected = eval::run_ir_with_image(&ir, seed, 64, &emitted.tree.image).unwrap();
            let actual =
                eval::run_tree(function, &emitted.tree, &emitted.calls, seed, 10_000).unwrap();
            eval::check_refines_tree(&expected, &actual).unwrap_or_else(|error| {
                panic!(
                    "seed {seed}: {error}
{text}"
                )
            });
            let stored = |address: u64| {
                actual.events.iter().find_map(|event| match event {
                    eval::Event::Store {
                        address: at, value, ..
                    } if *at == address => Some(*value),
                    _ => None,
                })
            };
            // By hand. With the variable: rcx & 3 is 0 -> 1 at 0x6000, 1 ->
            // 2, 2 or 3 -> 0. Without: 0 -> 1 at 0x7000, 1 -> 2 at 0x7008,
            // and 0x6000 receives the entry RAX on every path.
            let index = entry & 3;
            if phi {
                let value = [1, 2, 0, 0][index as usize];
                assert_eq!(
                    stored(0x6000),
                    Some(Some(value)),
                    "seed {seed}
{text}"
                );
            } else {
                assert_eq!(
                    stored(0x6000),
                    Some(Some(initial)),
                    "seed {seed}
{text}"
                );
                assert_eq!(
                    stored(0x7000),
                    (index == 0).then_some(Some(1)),
                    "seed {seed}
{text}"
                );
                assert_eq!(
                    stored(0x7008),
                    (index == 1).then_some(Some(2)),
                    "seed {seed}
{text}"
                );
            }
        }
    }
}

#[test]
fn a_signed_guard_is_no_switch() {
    // `if ((int64_t)rcx > 2) goto 0x100` lets every negative value through
    // to the dispatch, which the three entries do not cover.
    let mut ir = defaulted_dispatch();
    let Effect::Branch { condition, .. } = &mut ir.blocks[0].instructions[2].effects[0] else {
        panic!("the guard's branch");
    };
    *condition = Some("g".to_owned());
    let output = run(&ir, Some(pe_side(3, evidence(&[0x10, 0x100, 0x20]))));
    let text = text(&output);
    assert!(!text.contains("switch ("), "{text}");
    assert!(text.contains("__jump_indirect"), "{text}");
}

#[test]
fn case_labels_merge_runs_of_three_or_more_values() {
    // By hand: 0, 1, 2 is a run of three; 5 stands alone; 7, 8 is a run of
    // two, printed one by one.
    assert_eq!(
        case_labels(&[8, 0, 2, 1, 5, 7]),
        "case 0 ... 2: case 5: case 7: case 8:"
    );
    assert_eq!(case_labels(&[3]), "case 3:");
    assert_eq!(case_labels(&[16, 17, 18, 19]), "case 0x10 ... 0x13:");
}

/// ```text
/// 0x00: rax = 0; if ([rdi + 0xe8] > 3) goto 0x100   the guard reads the field
/// 0x03: rcx = [rdi + 0xe8]; jmp [0x5000 + rcx * 8]   and the dispatch again
/// 0x10: rax = 1; return
/// 0x20: [0x6000] = 2; goto 0x30
/// 0x30: rax = rcx + 7; return
/// 0x100: rax = 0; return
/// ```
fn reloaded_dispatch(store_between: Option<(&str, i64)>) -> FunctionIr {
    let mut ir = table_dispatch();
    ir.blocks[0] = block(
        0,
        &[0x100, 3],
        vec![
            write("rax", constant(0)),
            compare(load(based("rdi", 0xe8)), constant(3)),
            branch(0x100, Some("a")),
        ],
    );
    let mut dispatch_block = Vec::new();
    if let Some((base, offset)) = store_between {
        dispatch_block.push(store(based(base, offset), constant(9)));
    }
    dispatch_block.push(write("rcx", load(based("rdi", 0xe8))));
    dispatch_block.push(dispatch("rcx"));
    ir.blocks[1] = block(3, &[0x10, 0x20, 0x30], dispatch_block);
    ir
}

#[test]
fn a_selector_loaded_again_from_the_guarded_field_is_a_switch() {
    let ir = reloaded_dispatch(None);
    let layer =
        crate::decompile::profile::with_reloaded_selector(crate::decompile::profile::native());
    assert!(layer.has_reloaded_selector());
    // The indirect jump follows the reload, at 4.
    let output = run_profile(
        &ir,
        Some(pe_side(4, evidence(&[0x10, 0x20, 0x10, 0x30]))),
        layer,
    );
    let source = text(&output);
    check_citations("reloaded_dispatch", &output);
    assert!(source.contains("switch ("), "{source}");
    assert!(source.contains("case 0: case 2:"), "{source}");
    assert!(!source.contains("__jump_indirect"), "{source}");
    traces(&ir, &output);

    // Without the layer the dispatch keeps its indirect jump.
    let before = run(&ir, Some(pe_side(4, evidence(&[0x10, 0x20, 0x10, 0x30]))));
    assert!(
        text(&before).contains("__jump_indirect"),
        "{}",
        text(&before)
    );
}

#[test]
fn a_store_between_guard_and_reload_keeps_the_indirect_jump() {
    // The store may write the field: the reload need not be the value the
    // guard compared.
    let ir = reloaded_dispatch(Some(("rsi", 0)));
    let layer =
        crate::decompile::profile::with_reloaded_selector(crate::decompile::profile::native());
    // The indirect jump follows the store and the reload, at 5.
    let output = run_profile(
        &ir,
        Some(pe_side(5, evidence(&[0x10, 0x20, 0x10, 0x30]))),
        layer,
    );
    let source = text(&output);
    assert!(!source.contains("switch ("), "{source}");
    assert!(source.contains("__jump_indirect"), "{source}");
}

#[test]
fn a_store_to_the_frame_or_beside_the_field_before_the_reload_leaves_a_switch() {
    let layer =
        crate::decompile::profile::with_reloaded_selector(crate::decompile::profile::native());
    // A spill to the function's own frame, whose address nothing is given:
    // taken to leave the field alone, which the header says.
    let ir = reloaded_dispatch(Some(("rsp", 0x10)));
    let output = run_profile(
        &ir,
        Some(pe_side(5, evidence(&[0x10, 0x20, 0x10, 0x30]))),
        layer,
    );
    let source = text(&output);
    check_citations("reloaded_dispatch", &output);
    assert!(source.contains("switch ("), "{source}");
    assert!(source.contains("case 0: case 2:"), "{source}");
    assert!(!source.contains("__jump_indirect"), "{source}");
    assert!(
        source.contains("// assumes: stores to the function's own frame between the switch's test and its dispatch leave its selector unchanged"),
        "{source}"
    );
    traces(&ir, &output);

    // A slot below the entry stack pointer, in a frame whose address is
    // stored, still misses a field read through an argument.
    let mut ir = reloaded_dispatch(Some(("rsp", -0x20)));
    ir.blocks[0].instructions[0] = block(
        0,
        &[],
        vec![store(
            based("rsi", 8),
            add(read("rsp"), constant(0x40u64.wrapping_neg())),
        )],
    )
    .instructions
    .remove(0);
    let output = run_profile(
        &ir,
        Some(pe_side(5, evidence(&[0x10, 0x20, 0x10, 0x30]))),
        layer,
    );
    let source = text(&output);
    assert!(source.contains("switch ("), "{source}");
    assert!(source.contains("own frame"), "{source}");

    // Eight bytes at another offset of the same base miss the field's
    // bytes: no assumption.
    let ir = reloaded_dispatch(Some(("rdi", 0xe0)));
    let output = run_profile(
        &ir,
        Some(pe_side(5, evidence(&[0x10, 0x20, 0x10, 0x30]))),
        layer,
    );
    let source = text(&output);
    assert!(source.contains("switch ("), "{source}");
    assert!(!source.contains("own frame"), "{source}");

    // A store over the field's bytes keeps the indirect jump.
    let ir = reloaded_dispatch(Some(("rdi", 0xe4)));
    let output = run_profile(
        &ir,
        Some(pe_side(5, evidence(&[0x10, 0x20, 0x10, 0x30]))),
        layer,
    );
    let source = text(&output);
    assert!(!source.contains("switch ("), "{source}");
    assert!(source.contains("__jump_indirect"), "{source}");
}

/// Under the readable-structure layer a dispatch that stays an indirect
/// jump says which condition of the switch rule it does not meet, in the
/// text and in the function's unknowns.
#[test]
fn a_refused_dispatch_says_why_it_is_no_switch() {
    let current = crate::decompile::profile::current();
    let mut disagreeing = evidence(&[0x10, 0x20, 0x10, 0x30]);
    disagreeing.entries[3].bytes = "1000000000000000".to_owned();
    let mut signed = defaulted_dispatch();
    let Effect::Branch { condition, .. } = &mut signed.blocks[0].instructions[2].effects[0] else {
        panic!("the guard's branch");
    };
    *condition = Some("g".to_owned());
    for (name, ir, table, reason) in [
        (
            "bytes",
            table_dispatch(),
            disagreeing,
            "the target computed for some index is not the table's destination",
        ),
        (
            "rows",
            table_dispatch(),
            evidence(&[0x10, 0x20, 0x10]),
            "the guard's bound differs from the table's rows",
        ),
        (
            "signed",
            signed,
            evidence(&[0x10, 0x100, 0x20]),
            "the block before the dispatch does not compare the index with a constant",
        ),
    ] {
        let output = run_profile(&ir, Some(pe_side(3, table.clone())), current);
        let printed = text(&output);
        assert!(
            printed.contains(&format!("; not a switch: {reason} */")),
            "{name}: {printed}"
        );
        assert!(
            output.decompilation.unknowns.iter().any(|unknown| unknown
                .reason
                .ends_with(&format!("(not a switch: {reason})"))),
            "{name}: {:?}",
            output.decompilation.unknowns
        );
        // The native profile keeps the text it had.
        let printed = text(&run(&ir, Some(pe_side(3, table))));
        assert!(!printed.contains("not a switch"), "{name}: {printed}");
    }
}

/// ```text
/// 0x00: rcx &= 3; if (rcx > 3) goto 0x100     (never taken)
/// 0x03: if (rdx == 0) goto 0x08
/// 0x05: [0x6008] = 1
/// 0x08: jmp [0x5000 + rcx * 8]                 two blocks enter it
/// ```
/// The guard's in-range arm enters 0x03, which dominates the dispatch: on
/// either path into it `rcx` is one of 0 ..= 3.
fn dispatch_after_a_branch() -> FunctionIr {
    let mut blocks = table_dispatch().blocks;
    blocks.retain(|block| block.start != 0 && block.start != 3);
    blocks.push(block(
        0,
        &[0x100, 3],
        vec![
            write("rcx", and(read("rcx"), constant(3))),
            compare(read("rcx"), constant(3)),
            branch(0x100, Some("a")),
        ],
    ));
    blocks.push(block(
        3,
        &[8, 5],
        vec![compare(read("rdx"), constant(0)), branch(8, Some("e"))],
    ));
    blocks.push(block(
        5,
        &[8],
        vec![
            store(
                EffectiveAddress::from(EffectiveAddressParts {
                    absolute: Some(0x6008),
                    ..based("rcx", 0).into_parts()
                }),
                constant(1),
            ),
            branch(8, None),
        ],
    ));
    blocks.push(block(8, &[0x10, 0x20, 0x30], vec![dispatch("rcx")]));
    blocks.sort_by_key(|block: &IrBlock| block.start);
    function(blocks)
}

#[test]
fn a_dispatch_entered_from_two_blocks_below_its_guard_is_a_switch() {
    let ir = dispatch_after_a_branch();
    let table = evidence(&[0x10, 0x20, 0x10, 0x30]);
    let output = run_profile(
        &ir,
        Some(pe_side(8, table.clone())),
        crate::decompile::profile::current(),
    );
    let printed = text(&output);
    assert!(printed.contains("switch ("), "{printed}");
    assert!(!printed.contains("__jump_indirect"), "{printed}");
    traces(&ir, &output);
    check_citations("dispatch_after_a_branch", &output);
    // Without the reloaded-selector rule it stays an indirect jump.
    let printed = text(&run(&ir, Some(pe_side(8, table))));
    assert!(printed.contains("__jump_indirect"), "{printed}");
}

/// ```text
/// 0x00: rcx = (int64_t)(int32_t)edx; if (ecx > 3) goto 0x100
/// 0x03: jmp [0x5000 + rcx * 8]
/// ```
/// `movsxd rcx, edx; cmp ecx, 3; ja`, the extension in the form the
/// lifter gives it: the guard compares the low half of the extension,
/// which is `edx` itself, and the table is indexed with the extension.
fn extended_index_dispatch() -> FunctionIr {
    let mut ir = table_dispatch();
    // The lifter's form: `(zext(edx) ^ 0x80000000) + 0xffffffff80000000`.
    let extended = Value::Extend {
        value: Box::new(crate::decompile::ssa_build::tests::read_bits("rdx", 32)),
        bits: 64,
        signed: false,
    };
    let flipped = Value::Binary {
        op: BinaryOp::Xor,
        left: Box::new(extended),
        right: Box::new(constant(0x8000_0000)),
        bits: 64,
    };
    ir.blocks[0].instructions[0].effects[0] =
        write("rcx", add(flipped, constant(0xffff_ffff_8000_0000)));
    ir.blocks[0].instructions[1].effects[0] = Effect::Flags {
        op: BinaryOp::Subtract,
        rule: crate::ir::FlagRule::X86Subtract,
        left: crate::decompile::ssa_build::tests::read_bits("rcx", 32),
        right: Value::Constant { value: 3, bits: 32 },
        bits: 32,
    };
    ir
}

#[test]
fn a_table_indexed_by_an_extension_of_the_compared_value_is_a_switch() {
    let ir = extended_index_dispatch();
    let output = run_profile(
        &ir,
        Some(table_side()),
        crate::decompile::profile::current(),
    );
    let printed = text(&output);
    assert!(printed.contains("switch ("), "{printed}");
    assert!(!printed.contains("__jump_indirect"), "{printed}");
    traces(&ir, &output);
    // The extension is one operation, so the table is found without the
    // reloaded-selector rule too.
    let output = run(&ir, Some(table_side()));
    let printed = text(&output);
    assert!(printed.contains("switch ("), "{printed}");
    traces(&ir, &output);
}

/// ```text
/// 0x00: ecx &= 7; lea eax, [rcx + by]; if (eax > 3) goto 0x100
/// 0x04: jmp [0x5000 + rax * 8]     0 -> 0x10, 1 -> 0x20, 2 -> 0x10, 3 -> 0x30
/// ```
///
/// and the arms of [`table_dispatch`]; with `again`, 0x100 returns EAX.
fn leaned_dispatch(by: i64, again: bool) -> FunctionIr {
    let narrow = |root| crate::decompile::ssa_build::tests::read_bits(root, 32);
    let mut ir = table_dispatch();
    let lea = Effect::Write {
        destination: Location::Register {
            slice: slice("rax", 0, 32),
        },
        value: Value::Address {
            address: based("rcx", by),
            bits: 32,
        },
        zero_extend_upper: true,
    };
    ir.blocks[0] = block(
        0,
        &[0x100, 4],
        vec![
            write(
                "rcx",
                Value::Extend {
                    value: Box::new(Value::Binary {
                        op: BinaryOp::And,
                        left: Box::new(narrow("rcx")),
                        right: Box::new(Value::Constant { value: 7, bits: 32 }),
                        bits: 32,
                    }),
                    bits: 64,
                    signed: false,
                },
            ),
            lea,
            Effect::Flags {
                op: BinaryOp::Subtract,
                rule: crate::ir::FlagRule::X86Subtract,
                left: narrow("rax"),
                right: Value::Constant { value: 3, bits: 32 },
                bits: 32,
            },
            branch(0x100, Some("a")),
        ],
    );
    ir.blocks[1] = block(4, &[0x10, 0x20, 0x30], vec![dispatch("rax")]);
    if again {
        *ir.blocks.last_mut().unwrap() = block(0x100, &[], vec![ret()]);
    }
    ir
}

#[test]
fn a_selector_moved_by_lea_shows_the_value_it_was() {
    let side = || pe_side(4, evidence(&[0x10, 0x20, 0x10, 0x30]));
    // ECX 2, 3, 4 and 5 are rows 0 to 3.
    let ir = leaned_dispatch(-2, false);
    let output = run(&ir, Some(side()));
    let printed = text(&output);
    for label in ["case 2: case 4:", "case 3:", "case 5:"] {
        assert!(printed.contains(label), "{label}\n{printed}");
    }
    traces(&ir, &output);
    // ECX + 2 is row 0 for 0xfffffffe and row 2 for 0: 32 bits, not 64.
    let ir = leaned_dispatch(2, false);
    let output = run(&ir, Some(side()));
    let printed = text(&output);
    for label in ["case 0: case 0xfffffffe:", "case 0xffffffff:", "case 1:"] {
        assert!(printed.contains(label), "{label}\n{printed}");
    }
    traces(&ir, &output);
    // Where the moved value is returned, the text still names it.
    let ir = leaned_dispatch(-2, true);
    let output = run(&ir, Some(side()));
    let printed = text(&output);
    assert!(printed.contains(" - 2"), "{printed}");
    traces(&ir, &output);
}
