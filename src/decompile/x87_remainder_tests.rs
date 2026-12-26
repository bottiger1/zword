//! x87 code in the pseudocode: the partial remainder loop of `fmodf`,
//! `fmod` and `fmodl`, loads, stores, compares and `long double` results.
//!
//! Each case is a System V function given by its instruction bytes, laid
//! out as GCC emits them.

use crate::analysis::{AnalysisStatus, Block, FunctionGraph};
use crate::decompile::DecompilationStatus;
use crate::decompile::calls::NoCallees;
use crate::decompile::hir::{Function, IssueKind};
use crate::decompile::pipeline::{GraphSideInfo, Output, SsaDocument, native};
use crate::decompile::profile::{self, SemanticProfile};
use crate::decompile::ssa_build::BuildOptions;
use crate::ir::{FunctionIr, lift_function_for_schema};

const ENTRY: u64 = 0x40_1000;

/// An ELF x86-64 graph: blocks of instruction bytes laid out one after
/// another from `ENTRY`, each with the indexes of its successor blocks.
pub(crate) fn graph(blocks: &[(&[&[u8]], &[usize])]) -> FunctionGraph {
    let mut graph = crate::decompile::macho_cleanup::tests::fixture();
    graph.architecture = "x86_64".to_owned();
    graph.format = "elf".to_owned();
    graph.exception_cleanup = None;
    graph.call_targets.clear();
    graph.status = AnalysisStatus::Complete;
    graph.entry = ENTRY;
    let template = graph.blocks[0].instructions[0].clone();
    let mut starts = Vec::new();
    let mut address = ENTRY;
    for (instructions, _) in blocks {
        starts.push(address);
        address += instructions
            .iter()
            .map(|bytes| bytes.len() as u64)
            .sum::<u64>();
    }
    graph.blocks.clear();
    let mut count = 0;
    for (index, (instructions, successors)) in blocks.iter().enumerate() {
        let mut address = starts[index];
        let mut records = Vec::new();
        for bytes in instructions.iter() {
            let mut record = template.clone();
            record.address = address;
            record.size = bytes.len() as u32;
            record.bytes = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            record.flow = "next".to_owned();
            record.text = String::new();
            record.successors.clear();
            address += bytes.len() as u64;
            records.push(record);
            count += 1;
        }
        graph.blocks.push(Block {
            start: starts[index],
            instructions: records,
            successors: successors.iter().map(|&next| starts[next]).collect(),
        });
    }
    graph.instruction_count = count;
    graph.limits.max_instructions = 4096;
    graph.limits.max_blocks = 256;
    graph
}

pub(crate) struct Run {
    pub(crate) output: Output,
    pub(crate) ir: FunctionIr,
    ir_schema: u32,
}

impl Run {
    pub(crate) fn text(&self) -> String {
        self.output.decompilation.text()
    }

    fn status(&self) -> DecompilationStatus {
        self.output.decompilation.status
    }

    fn function(&self) -> &Function {
        match &self.output.ssa {
            SsaDocument::Pruned(ssa) => &ssa.function,
            SsaDocument::Legacy(_) => panic!("the native pipeline fell back"),
        }
    }

    /// The statements of the text.
    fn body(&self) -> Vec<String> {
        self.text()
            .lines()
            .filter(|line| line.starts_with("    "))
            .map(|line| line.trim().to_owned())
            .collect()
    }
}

fn run(graph: &FunctionGraph) -> Run {
    let run = run_graph(graph);
    assert!(run.ir_schema >= crate::ir::X87_IR_SCHEMA_VERSION);
    run
}

/// Decompile a graph with the profile that fits its instructions.
pub(crate) fn run_graph(graph: &FunctionGraph) -> Run {
    run_graph_with(graph, profile::before_inferred_types())
}

pub(crate) fn run_graph_with(graph: &FunctionGraph, dispatcher: &'static SemanticProfile) -> Run {
    let selected = profile::for_graph(dispatcher, graph);
    let options = BuildOptions {
        call_results: true,
        ..BuildOptions::default()
    };
    let ir = lift_function_for_schema(graph, selected.ir_schema);
    let side = GraphSideInfo::for_semantics(graph, selected, &NoCallees);
    Run {
        output: native(ir.clone(), side, selected, &options, &NoCallees),
        ir,
        ir_schema: selected.ir_schema,
    }
}

const FPREM: &[u8] = &[0xd9, 0xf8];
const FPREM1: &[u8] = &[0xd9, 0xf5];
const FNSTSW_AX: &[u8] = &[0xdf, 0xe0];
const TEST_AH_4: &[u8] = &[0xf6, 0xc4, 0x04];
/// `jne` to the start of the loop block (fprem, fnstsw, test, jne).
const JNE_LOOP: &[u8] = &[0x75, 0xf7];
const FSTP_ST1: &[u8] = &[0xdd, 0xd9];
const RET: &[u8] = &[0xc3];
/// `fnclex`, which some compilers emit before the loop.
const FNCLEX: &[u8] = &[0xdb, 0xe2];

/// `xor eax, eax`: the function returns 0, as code after such a loop
/// usually sets `rax` (here, over the status word `fnstsw` left in `ax`).
const XOR_EAX: &[u8] = &[0x31, 0xc0];

/// `int f(float *a, float *b, float *out)` storing the remainder loop's
/// result, `*out = fmodf(*a, *b)`, and returning 0.
fn remainder_loop(divisor: &[u8], dividend: &[u8], partial: &[u8], store: &[u8]) -> FunctionGraph {
    graph(&[
        (&[divisor, dividend], &[1]),
        (&[partial, FNSTSW_AX, TEST_AH_4, JNE_LOOP], &[1, 2]),
        (&[FSTP_ST1, store, XOR_EAX, RET], &[]),
    ])
}

/// Whether the text stores `name(first, second)` to `destination`, the
/// call and each operand printed in place or as a variable assigned it.
fn stores_call(run: &Run, destination: &str, name: &str, operands: [&str; 2]) -> bool {
    let body = run.body();
    // `x` itself, or a variable assigned `x`.
    let is = |text: &str, expected: &str| {
        text == expected
            || body
                .iter()
                .any(|line| line.ends_with(&format!(" {text} = {expected};")))
    };
    let call = format!(" = {name}(");
    body.iter().any(|line| {
        let Some(at) = line.find(&call) else {
            return false;
        };
        let target = line[..at].rsplit(' ').next().unwrap_or_default();
        let inner = line[at + call.len()..].trim_end_matches(");");
        let args: Vec<&str> = inner.split(", ").collect();
        let stored = line.starts_with(&format!("{destination} = "))
            || body.contains(&format!("{destination} = {target};"));
        stored
            && args.len() == 2
            && args
                .iter()
                .zip(operands)
                .all(|(arg, expected)| is(arg, expected))
    })
}

fn complete_without_helpers(run: &Run) {
    let text = run.text();
    assert_eq!(run.status(), DecompilationStatus::Complete, "{text}");
    assert!(!text.contains("__x86"), "{text}");
    assert!(!text.contains("while"), "{text}");
    assert!(!text.contains("goto"), "{text}");
    assert!(!text.contains("x87_status"), "{text}");
}

#[test]
fn fmodf_loop_prints_fmodf() {
    // fld dword [rsi]; fld dword [rdi]; ...; fstp dword [rdx]
    let run = run(&remainder_loop(
        &[0xd9, 0x06],
        &[0xd9, 0x07],
        FPREM,
        &[0xd9, 0x1a],
    ));
    complete_without_helpers(&run);
    assert!(
        stores_call(
            &run,
            "*(float*)rdx",
            "fmodf",
            ["*(float*)rdi", "*(float*)rsi"]
        ),
        "{}",
        run.text()
    );
}

#[test]
fn the_status_word_left_in_ax_is_no_result() {
    // void f(float *a, float *b, float *out): nothing sets rax after the
    // loop, so `ax` still holds the status word at the return.
    let run = run(&graph(&[
        (&[&[0xd9, 0x06], &[0xd9, 0x07], FNCLEX], &[1]),
        (&[FPREM, FNSTSW_AX, TEST_AH_4, JNE_LOOP], &[1, 2]),
        (&[FSTP_ST1, &[0xd9, 0x1a], RET], &[]),
    ]));
    complete_without_helpers(&run);
    let text = run.text();
    assert!(text.contains("void "), "{text}");
    assert!(!text.contains("    return "), "{text}");
    assert!(
        stores_call(
            &run,
            "*(float*)rdx",
            "fmodf",
            ["*(float*)rdi", "*(float*)rsi"]
        ),
        "{text}"
    );
}

#[test]
fn a_byte_set_over_the_status_word_is_the_result() {
    // bool f(float *a, float *b, float *out, int c): `sete al` writes the
    // result over the low byte of the status word.
    let run = run(&graph(&[
        (&[&[0xd9, 0x06], &[0xd9, 0x07]], &[1]),
        (&[FPREM, FNSTSW_AX, TEST_AH_4, JNE_LOOP], &[1, 2]),
        (
            &[
                FSTP_ST1,
                &[0xd9, 0x1a],
                &[0x85, 0xc9],
                &[0x0f, 0x94, 0xc0],
                RET,
            ],
            &[],
        ),
    ]));
    // Bits 8 to 15 of the register are what the status word left there:
    // the function returns the byte.
    let text = run.text();
    assert_eq!(run.status(), DecompilationStatus::Complete, "{text}");
    assert!(text.contains("uint8_t sub_401000("), "{text}");
    assert!(
        text.contains("return (uint8_t)((uint32_t)rcx == 0);"),
        "{text}"
    );
    assert!(!text.contains("unknown_"), "{text}");
    assert!(!text.contains("__x8"), "{text}");
    assert!(!text.contains("x87_status"), "{text}");
    assert!(
        stores_call(
            &run,
            "*(float*)rdx",
            "fmodf",
            ["*(float*)rdi", "*(float*)rsi"]
        ),
        "{text}"
    );
}

#[test]
fn fmod_and_remainder_loops() {
    // fld qword [rsi]; fld qword [rdi]; ...; fstp qword [rdx]
    let run = run(&remainder_loop(
        &[0xdd, 0x06],
        &[0xdd, 0x07],
        FPREM,
        &[0xdd, 0x1a],
    ));
    complete_without_helpers(&run);
    assert!(
        stores_call(
            &run,
            "*(double*)rdx",
            "fmod",
            ["*(double*)rdi", "*(double*)rsi"]
        ),
        "{}",
        run.text()
    );
    let run = self::run(&remainder_loop(
        &[0xd9, 0x06],
        &[0xd9, 0x07],
        FPREM1,
        &[0xd9, 0x1a],
    ));
    complete_without_helpers(&run);
    assert!(run.text().contains("remainderf("), "{}", run.text());
}

#[test]
fn fmodf_by_one() {
    // fld1; fld dword [rdi]; ...; fstp dword [rdx]
    let run = run(&remainder_loop(
        &[0xd9, 0xe8],
        &[0xd9, 0x07],
        FPREM,
        &[0xd9, 0x1a],
    ));
    complete_without_helpers(&run);
    assert!(
        stores_call(&run, "*(float*)rdx", "fmodf", ["*(float*)rdi", "1.0f"]),
        "{}",
        run.text()
    );
}

#[test]
fn fmodl_loop_prints_fmodl() {
    // fld tbyte [rsi]; fld tbyte [rdi]; ...; fstp tbyte [rdx]
    let run = run(&remainder_loop(
        &[0xdb, 0x2e],
        &[0xdb, 0x2f],
        FPREM,
        &[0xdb, 0x3a],
    ));
    complete_without_helpers(&run);
    assert!(
        stores_call(
            &run,
            "*(long double*)rdx",
            "fmodl",
            ["*(long double*)rdi", "*(long double*)rsi"]
        ),
        "{}",
        run.text()
    );
}

#[test]
fn a_loop_on_another_status_bit_stays() {
    // test ah, 1 tests C0, which is no remainder loop.
    let graph = graph(&[
        (&[&[0xd9, 0x06], &[0xd9, 0x07]], &[1]),
        (&[FPREM, FNSTSW_AX, &[0xf6, 0xc4, 0x01], JNE_LOOP], &[1, 2]),
        (&[FSTP_ST1, &[0xd9, 0x1a], XOR_EAX, RET], &[]),
    ]);
    let run = run(&graph);
    assert!(!run.text().contains("fmodf("), "{}", run.text());
}

#[test]
fn long_double_negate_compare_and_convert() {
    // fld tbyte [rdi]; fchs; fld tbyte [rsi]; fucomip st, st(1);
    // fstp qword [rdx]; seta al; ret
    let graph = graph(&[(
        &[
            &[0xdb, 0x2f],
            &[0xd9, 0xe0],
            &[0xdb, 0x2e],
            &[0xdf, 0xe9],
            &[0xdd, 0x1a],
            &[0x0f, 0x97, 0xc0],
            RET,
        ],
        &[],
    )]);
    let run = run(&graph);
    let text = run.text();
    assert_eq!(run.status(), DecompilationStatus::Complete, "{text}");
    assert!(!text.contains("__x86"), "{text}");
    // `-x` is read twice, so it is a variable.
    let negated = run
        .body()
        .into_iter()
        .find(|line| line.ends_with(" = -*(long double*)rdi;"))
        .unwrap_or_else(|| panic!("{text}"));
    assert!(negated.starts_with("long double "), "{text}");
    let name = negated
        .trim_start_matches("long double ")
        .split(' ')
        .next()
        .unwrap()
        .to_owned();
    assert!(
        text.contains(&format!("*(double*)rdx = (double){name};")),
        "{text}"
    );
    // SETA writes AL only; RAX carries nothing in, so the comparison is
    // the result (`entry_merge`).
    assert!(text.contains(&format!("> {name};")), "{text}");
    assert!(
        text.contains("rax read as 0 where code writes only part of it"),
        "{text}"
    );
    assert!(text.contains("default x87 control word"), "{text}");
}

#[test]
fn a_long_double_result_is_reported() {
    // fld tbyte [rdi]; ret: returns a long double in ST0.
    let run = run(&graph(&[(&[&[0xdb, 0x2f], RET], &[])]));
    assert_eq!(run.status(), DecompilationStatus::Partial, "{}", run.text());
    assert!(
        run.function()
            .issues
            .iter()
            .any(|issue| issue.kind == IssueKind::X87ReturnNotRendered
                && issue.address == Some(ENTRY)),
        "{:?}",
        run.function().issues
    );
    // A balanced stack is no result.
    let run = self::run(&graph(&[(&[&[0xdb, 0x2f], &[0xdb, 0x3e], RET], &[])]));
    assert_eq!(
        run.status(),
        DecompilationStatus::Complete,
        "{}",
        run.text()
    );
}
