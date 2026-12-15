//! The texts `entry_merge` changes, run against their IR. A run enters 0
//! only in the registers the text's own `// assumes:` line reads as 0
//! (`eval::assumed_entry`); every other register keeps its seeded value.

use crate::decompile::emit::tests::{check_traces, run, side, text};
use crate::decompile::eval;
use crate::decompile::ssa_build::tests::{
    absolute, instruction, location, read, store, straight_line,
};
use crate::ir::{Effect, FunctionIr, LiftStatus, Value};

/// `mov <root's low byte>, 1; mov [0x5000], <root>; ret`, or without the
/// first instruction.
fn program(root: &str, merge: bool) -> FunctionIr {
    let mut effects = Vec::new();
    if merge {
        effects.push(Effect::Write {
            destination: location(root, 0, 8),
            value: Value::Constant { value: 1, bits: 8 },
            zero_extend_upper: false,
        });
    }
    effects.push(store(absolute(0x5000), read(root)));
    effects.push(Effect::Return { stack_pop_bytes: 0 });
    straight_line(
        effects
            .into_iter()
            .enumerate()
            .map(|(index, effect)| {
                instruction(0x1000 + index as u64, LiftStatus::Exact, vec![effect])
            })
            .collect(),
    )
}

const CLAUSE: &str =
    "rax read as 0 where code writes only part of it: the convention passes nothing in it";

#[test]
fn a_merge_over_rax_runs_with_the_rax_its_clause_states() {
    for image in ["pe", "elf"] {
        let ir = program("rax", true);
        let output = run(&ir, Some(side(image, "x86_64")));
        let shown = text(&output);
        assert!(shown.contains(CLAUSE), "{shown}");
        assert!(shown.contains("*(uint64_t*)0x5000 = 1;"), "{shown}");
        let function = output.ssa.hir().unwrap();
        assert_eq!(eval::assumed_entry(function), ["rax"]);
        assert_eq!(check_traces("merge over rax", &ir, &output), 6);
    }
}

#[test]
fn a_text_without_the_clause_runs_with_the_seeded_entry_values() {
    // RAX stored whole: what the caller left, compared on every seed with
    // its random entry value.
    for image in ["pe", "elf"] {
        let ir = program("rax", false);
        let output = run(&ir, Some(side(image, "x86_64")));
        let shown = text(&output);
        assert!(!shown.contains("read as 0"), "{shown}");
        assert!(shown.contains("*(uint64_t*)0x5000 = rax;"), "{shown}");
        let function = output.ssa.hir().unwrap();
        assert!(eval::assumed_entry(function).is_empty());
        assert_eq!(check_traces("rax whole", &ir, &output), 6);
    }
    // A merge over an argument register and over a callee-saved one keeps
    // the caller's bits, run with random entry values too.
    for root in ["rcx", "rbx"] {
        let ir = program(root, true);
        let output = run(&ir, Some(side("pe", "x86_64")));
        let shown = text(&output);
        assert!(!shown.contains("read as 0"), "{shown}");
        assert!(
            shown.contains(&format!("({root} & 0xffffffffffffff00) | 1")),
            "{shown}"
        );
        let function = output.ssa.hir().unwrap();
        assert!(eval::assumed_entry(function).is_empty());
        assert_eq!(check_traces(root, &ir, &output), 6);
    }
}

#[test]
fn a_run_enters_as_0_only_what_it_is_told() {
    // RAX entered as 0 changes what the store sees; RCX keeps its seed.
    let ir = program("rax", false);
    let zero = eval::run_ir_assuming(&ir, 1, 16, &[], &["rax".to_owned()]).unwrap();
    let seeded = eval::run_ir(&ir, 1, 16).unwrap();
    assert_ne!(zero.events, seeded.events);
    let ir = program("rcx", false);
    let zero = eval::run_ir_assuming(&ir, 1, 16, &[], &["rax".to_owned()]).unwrap();
    let seeded = eval::run_ir(&ir, 1, 16).unwrap();
    assert_eq!(zero.events, seeded.events);
}
